//! Moving, renaming and deleting the files and folders of a server, for its remote
//! clients. Whatever names them by path (saved lists, tabs, carts, categories, clocks)
//! follows a move; the host applies the same [`Moved`] to the list on air and the schedule.

use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

use rusqlite::params;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;

use super::db::MediaLibrary;
use super::folders::{is_audio, prefix_of, prefix_range};
use super::upload::{clean_folder, clean_name};

/// Text columns that hold a path.
const PATH_COLUMNS: [(&str, &str); 4] = [
    ("tracks", "file_path"),
    ("playlist_items", "track_path"),
    ("cart_buttons", "file_path"),
    ("category_rules", "pattern"),
];
/// JSON columns with paths among their strings.
const JSON_COLUMNS: [(&str, &str); 3] =
    [("categories", "filter_json"), ("clocks", "data_json"), ("playlist_tabs", "playlist")];

/// A file or folder that is now somewhere else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moved {
    pub from: String,
    pub to: String,
    pub folder: bool,
}

impl Moved {
    /// Where `path` is now, if it moved.
    pub fn follow(&self, path: &str) -> Option<String> {
        if path == self.from {
            return Some(self.to.clone());
        }
        let rest = path.strip_prefix(&prefix_of(&self.from)).filter(|_| self.folder)?;
        Some(prefix_of(&self.to) + rest)
    }

    /// Update every path inside `value`; whether there was one.
    pub fn follow_in<T: Serialize + DeserializeOwned>(&self, value: &mut T) -> Result<bool, String> {
        let mut json = serde_json::to_value(&*value).map_err(|e| e.to_string())?;
        let changed = self.walk(&mut json);
        if changed {
            *value = serde_json::from_value(json).map_err(|e| e.to_string())?;
        }
        Ok(changed)
    }

    fn walk(&self, value: &mut Value) -> bool {
        match value {
            Value::String(text) => match self.follow(text) {
                Some(new) => {
                    *text = new;
                    true
                }
                None => false,
            },
            Value::Array(items) => items.iter_mut().fold(false, |any, v| self.walk(v) | any),
            Value::Object(map) => map.values_mut().fold(false, |any, v| self.walk(v) | any),
            _ => false,
        }
    }

    fn store(&self, db: &rusqlite::Connection) -> Result<(), String> {
        let fail = |e: rusqlite::Error| format!("DB error: {e}");
        // Nothing was at the destination, so tracks there are of files long gone.
        db.execute("DELETE FROM tracks WHERE file_path = ?1", params![self.to]).map_err(fail)?;
        if self.folder {
            let (lo, hi) = prefix_range(&self.to);
            db.execute("DELETE FROM tracks WHERE file_path >= ?1 AND file_path < ?2", params![lo, hi]).map_err(fail)?;
        }
        for (table, column) in PATH_COLUMNS {
            db.execute(&format!("UPDATE {table} SET {column} = ?2 WHERE {column} = ?1"), params![self.from, self.to])
                .map_err(fail)?;
            if self.folder {
                let (lo, hi) = prefix_range(&self.from);
                let sql = format!(
                    "UPDATE {table} SET {column} = ?3 || substr({column}, length(?1) + 1)
                     WHERE {column} >= ?1 AND {column} < ?2"
                );
                db.execute(&sql, params![lo, hi, prefix_of(&self.to)]).map_err(fail)?;
            }
        }
        // As it is written inside the JSON, to leave the other rows alone.
        let quoted = serde_json::to_string(&self.from).map_err(|e| e.to_string())?;
        let needle = &quoted[1..quoted.len() - 1];
        for (table, column) in JSON_COLUMNS {
            let rows: Vec<(i64, String)> = db
                .prepare(&format!("SELECT rowid, {column} FROM {table} WHERE instr({column}, ?1) > 0"))
                .and_then(|mut stmt| stmt.query_map(params![needle], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
                .map_err(fail)?;
            for (row, text) in rows {
                let mut json: Value = serde_json::from_str(&text).map_err(|e| format!("DB error: {e}"))?;
                if self.walk(&mut json) {
                    db.execute(&format!("UPDATE {table} SET {column} = ?2 WHERE rowid = ?1"), params![row, json.to_string()])
                        .map_err(fail)?;
                }
            }
        }
        Ok(())
    }
}

impl MediaLibrary {
    /// A file or folder a remote client may move or delete, and whether it is a folder:
    /// inside the allowed folders, never one of them, and never a link.
    fn changeable(&self, path: &str) -> Result<(PathBuf, bool), String> {
        let clean: PathBuf = Path::new(path.trim()).components().collect();
        if clean.components().any(|c| c == Component::ParentDir) {
            return Err(format!("Bad path: {path}"));
        }
        // A link is refused below, so only its folder is spelled again.
        let clean = match (clean.parent().and_then(Path::to_str), clean.file_name()) {
            (Some(parent), Some(name)) if !parent.is_empty() => {
                Path::new(&self.stored_path(parent).unwrap_or_else(|_| parent.to_string())).join(name)
            }
            _ => clean,
        };
        let guard = self.media_guard()?;
        guard.check_change(&clean.to_string_lossy())?;
        let meta = std::fs::symlink_metadata(&clean).map_err(|e| format!("Cannot open {path}: {e}"))?;
        if !(meta.is_dir() || meta.is_file() && is_audio(&clean)) {
            return Err(format!("{path} is not a folder or an audio file"));
        }
        Ok((clean, meta.is_dir()))
    }

    /// Give a file or folder another name, in the same folder. A file keeps its extension.
    pub fn rename_media(&mut self, path: &str, name: &str) -> Result<Moved, String> {
        let (from, folder) = self.changeable(path)?;
        let name = if folder {
            clean_folder(name)?
        } else {
            let ext = from.extension().and_then(|e| e.to_str()).ok_or("The file has no extension")?;
            clean_name(&format!("{}.{ext}", name.replace(['/', '\\'], "_")))?
        };
        let to = from.with_file_name(name);
        self.relocate(&from, &to, folder)
    }

    /// Move a file or folder into the folder `into`.
    pub fn move_media(&mut self, path: &str, into: &str) -> Result<Moved, String> {
        let (from, folder) = self.changeable(path)?;
        self.check_media_path(into)?;
        let real = |p: &Path| std::fs::canonicalize(p).map_err(|e| format!("Cannot open {}: {e}", p.display()));
        let into: PathBuf = Path::new(&self.stored_path(into.trim())?).components().collect();
        if into.components().any(|c| c == Component::ParentDir) || !into.is_dir() {
            return Err(format!("{} is not a folder", into.display()));
        }
        if folder && real(&into)?.starts_with(real(&from)?) {
            return Err("A folder cannot go inside itself".to_string());
        }
        let to = into.join(from.file_name().ok_or("Bad path")?);
        self.relocate(&from, &to, folder)
    }

    /// The files change place and the database follows, both or neither. Never over
    /// something else.
    fn relocate(&mut self, from: &Path, to: &Path, folder: bool) -> Result<Moved, String> {
        let text = |p: &Path| p.to_str().map(str::to_string).ok_or_else(|| "Bad path".to_string());
        let moved = Moved { from: text(from)?, to: text(to)?, folder };
        let name = to.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if std::fs::symlink_metadata(to).is_ok() {
            return Err(format!("There is already a {name:?} there"));
        }
        let tx = self.conn_mut().transaction().map_err(|e| format!("DB error: {e}"))?;
        moved.store(&tx)?;
        if !folder {
            // Creating the file claims the name: an upload may want it at the same time.
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(to)
                .map_err(|e| format!("Cannot move to {name:?}: {e}"))?;
        }
        if let Err(e) = std::fs::rename(from, to) {
            if !folder {
                let _ = std::fs::remove_file(to);
            }
            return Err(format!("Cannot move to {name:?}: {e}"));
        }
        if let Err(e) = tx.commit() {
            if let Err(back) = std::fs::rename(to, from) {
                log::error!("{} stayed at {}: {back}", moved.from, moved.to);
            }
            return Err(format!("DB error: {e}"));
        }
        self.bump_revision();
        Ok(moved)
    }
}

/// How many files `path` holds (1 for a file), whatever their kind: what
/// [`delete_media`] would delete.
pub fn count_media(library: &Mutex<MediaLibrary>, path: &str) -> Result<usize, String> {
    let (path, folder) = library.lock().map_err(|e| e.to_string())?.changeable(path)?;
    if !folder {
        return Ok(1);
    }
    let (mut count, mut folders) = (0, vec![path]);
    while let Some(folder) = folders.pop() {
        let entries = std::fs::read_dir(&folder).map_err(|e| format!("Cannot read {}: {e}", folder.display()))?;
        for entry in entries {
            let entry = entry.map_err(|e| e.to_string())?;
            // The type of the entry itself: a link to a folder is not one.
            if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
                folders.push(entry.path());
            } else {
                count += 1;
            }
        }
    }
    Ok(count)
}

/// Delete a file, or a folder with everything inside, from the disk and the library.
/// There is no way back. Links inside go, not what they point to.
pub fn delete_media(library: &Mutex<MediaLibrary>, path: &str) -> Result<(), String> {
    let lock = || library.lock().map_err(|e| e.to_string());
    let (path, folder) = lock()?.changeable(path)?;
    // Outside the lock: a big folder takes a while.
    let deleted = if folder { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
    // Also after a failure, which may come halfway.
    lock()?.forget_gone(&path.to_string_lossy())?;
    deleted.map_err(|e| format!("Cannot delete {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A library over `root/media`, with `Music/one.mp3` and `Music/sub/two.mp3`.
    fn setup(tag: &str) -> (PathBuf, PathBuf, MediaLibrary) {
        let root = std::env::temp_dir().join(format!("riars-manage-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let media = root.join("media");
        std::fs::create_dir_all(media.join("Music/sub")).unwrap();
        std::fs::create_dir_all(media.join("Jingles")).unwrap();
        let media: PathBuf = media.components().collect();
        let mut library = MediaLibrary::open(":memory:").unwrap();
        library.set_media_roots(&[text(&media)]).unwrap();
        for path in [media.join("Music").join("one.mp3"), media.join("Music").join("sub").join("two.mp3")] {
            std::fs::write(&path, b"x").unwrap();
            library
                .conn()
                .execute("INSERT INTO tracks (title, file_path, duration_ms) VALUES ('t', ?1, 1000)", params![text(&path)])
                .unwrap();
        }
        (root, media, library)
    }

    fn text(path: &Path) -> String {
        path.to_str().unwrap().to_string()
    }

    fn column(library: &MediaLibrary, sql: &str) -> Vec<String> {
        library.conn().prepare(sql).unwrap().query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap()
    }

    /// The library knows the folder by a link and the client comes by its real path.
    #[cfg(unix)]
    #[test]
    fn a_folder_added_through_a_link_keeps_its_name() {
        let (root, media, mut library) = setup("link");
        let real = root.join("real");
        std::fs::create_dir_all(real.join("sub")).unwrap();
        std::fs::write(real.join("a.mp3"), b"x").unwrap();
        std::os::unix::fs::symlink(&real, root.join("link")).unwrap();
        let link = library.add_folder(&text(&root.join("link"))).unwrap();
        library
            .conn()
            .execute("INSERT INTO tracks (title, file_path, duration_ms) VALUES ('a', ?1, 1000)", params![format!("{link}/a.mp3")])
            .unwrap();
        let real = text(&std::fs::canonicalize(&real).unwrap());
        assert_eq!(library.stored_path(&real).unwrap(), link);
        assert_eq!(library.stored_path(&text(&media)).unwrap(), text(&media));

        let moved = library.move_media(&format!("{real}/a.mp3"), &format!("{real}/sub")).unwrap();
        assert_eq!(moved.to, format!("{link}/sub/a.mp3"));
        let track = "SELECT file_path FROM tracks WHERE title = 'a'";
        assert_eq!(column(&library, track), [format!("{link}/sub/a.mp3")]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn everything_follows_a_folder() {
        let (root, media, mut library) = setup("follow");
        let two = text(&media.join("Music").join("sub").join("two.mp3"));
        let music = text(&media.join("Music"));
        let mut list = crate::Playlist::new("l".into());
        list.add_item(two.clone(), "two \"t\"".into(), String::new(), 1000);
        library.save_playlist("l", &list).unwrap();
        library.save_tab(&list).unwrap();
        let db = library.conn();
        db.execute("INSERT INTO cart_banks (id, name, updated_at) VALUES (1, 'b', '')", []).unwrap();
        db.execute("INSERT INTO cart_buttons VALUES (1, 0, 0, NULL, ?1, 'l', '', 0, 'Fire', 0)", params![two]).unwrap();
        let filter = serde_json::json!({ "folder": prefix_of(&music) }).to_string();
        db.execute("INSERT INTO categories (id, name, kind, filter_json) VALUES (1, 'c', 'Music', ?1)", params![filter]).unwrap();
        db.execute("INSERT INTO category_rules (category_id, field, pattern) VALUES (1, 'Folder', ?1)", params![music]).unwrap();
        // A neighbour that only starts the same.
        let near = format!("{music} old{}x.mp3", std::path::MAIN_SEPARATOR);
        db.execute("INSERT INTO tracks (file_path) VALUES (?1)", params![near]).unwrap();

        let moved = library.rename_media(&music, "Música").unwrap();
        let after = text(&media.join("Música").join("sub").join("two.mp3"));
        assert!(Path::new(&after).is_file());
        assert_eq!(moved.follow(&two).as_deref(), Some(after.as_str()));
        assert_eq!(moved.follow(&near), None);
        let tracks = column(&library, "SELECT file_path FROM tracks ORDER BY id");
        assert_eq!(tracks, [text(&media.join("Música").join("one.mp3")), after.clone(), near]);
        assert_eq!(column(&library, "SELECT track_path FROM playlist_items"), [after.as_str()]);
        assert_eq!(column(&library, "SELECT file_path FROM cart_buttons"), [after.as_str()]);
        assert_eq!(column(&library, "SELECT pattern FROM category_rules"), [moved.to.as_str()]);
        let tab = library.tab_playlist(&list.id).unwrap();
        assert_eq!((tab.items[0].track_path.as_str(), tab.items[0].title.as_str()), (after.as_str(), "two \"t\""));
        let filter: Value = serde_json::from_str(&column(&library, "SELECT filter_json FROM categories")[0]).unwrap();
        assert_eq!(filter["folder"], prefix_of(&moved.to));

        let file = library.move_media(&after, &text(&media.join("Jingles"))).unwrap();
        assert_eq!(column(&library, "SELECT track_path FROM playlist_items"), [file.to]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn nothing_is_overwritten_or_leaves_the_allowed_folders() {
        let (root, media, mut library) = setup("limits");
        let one = text(&media.join("Music").join("one.mp3"));
        let music = text(&media.join("Music"));
        std::fs::write(media.join("Jingles").join("one.mp3"), b"other").unwrap();
        std::fs::write(media.join("notes.txt"), b"x").unwrap();
        std::fs::write(root.join("out.mp3"), b"x").unwrap();

        assert!(library.move_media(&one, &text(&media.join("Jingles"))).is_err());
        assert_eq!(std::fs::read(media.join("Jingles").join("one.mp3")).unwrap(), b"other");
        assert!(library.move_media(&one, &text(&root)).is_err());
        assert!(library.move_media(&music, &text(&media.join("Music").join("sub"))).is_err());
        assert!(library.move_media(&music, &music).is_err());
        assert!(library.rename_media(&music, "..").is_err());
        assert_eq!(library.rename_media(&one, "../../x").unwrap().to, text(&media.join("Music").join("_.._x.mp3")));
        let up = format!("{music}{0}..{0}Jingles", std::path::MAIN_SEPARATOR);
        for bad in [text(&media), text(&root), text(&root.join("out.mp3")), text(&media.join("notes.txt")), up] {
            assert!(library.rename_media(&bad, "x").is_err(), "{bad}");
        }
        // A folder that holds a library folder stays: take that one out first.
        library.add_folder(&text(&media.join("Music").join("sub"))).unwrap();
        assert!(library.rename_media(&music, "x").is_err());
        // Without remote limits (the desktop app), nothing can be changed this way.
        assert!(MediaLibrary::open(":memory:").unwrap().rename_media(&music, "x").is_err());
        assert!(media.join("Music").join("sub").join("two.mp3").is_file());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn links_are_not_followed() {
        let (root, media, library) = setup("links");
        std::fs::create_dir(root.join("outside")).unwrap();
        std::fs::write(root.join("outside/keep.mp3"), b"x").unwrap();
        std::os::unix::fs::symlink(root.join("outside"), media.join("Music/link")).unwrap();
        std::os::unix::fs::symlink(media.join("Music"), media.join("alias")).unwrap();
        let library = Mutex::new(library);
        assert!(delete_media(&library, &text(&media.join("Music/link"))).is_err());
        assert!(delete_media(&library, &text(&media.join("alias"))).is_err());
        delete_media(&library, &text(&media.join("Music"))).unwrap();
        assert!(root.join("outside/keep.mp3").is_file());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn deleting_takes_the_tracks_too() {
        let (root, media, library) = setup("delete");
        let library = Mutex::new(library);
        let music = text(&media.join("Music"));
        assert_eq!(count_media(&library, &music), Ok(2));
        delete_media(&library, &text(&media.join("Music").join("one.mp3"))).unwrap();
        assert_eq!(library.lock().unwrap().track_count(), Ok(1));
        delete_media(&library, &music).unwrap();
        assert_eq!(library.lock().unwrap().track_count(), Ok(0));
        assert!(!Path::new(&music).exists() && media.is_dir());
        assert!(delete_media(&library, &text(&media)).is_err());
        assert!(delete_media(&library, &music).is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
