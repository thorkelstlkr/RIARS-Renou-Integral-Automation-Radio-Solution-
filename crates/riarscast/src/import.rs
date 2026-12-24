//! `riarscast station import` (docs/riarscast-2f.md): the music and the playlists of an
//! AzuraCast station, from a folder of this server where the operator put them. Every
//! file goes in through `check-upload`, as the station's user, like an upload; the
//! playlists become saved playlists of the station. Nothing is read from the network.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::paths::{DataDir, StationDir};
use crate::station::Station;
use crate::stream;
use crate::upload::{self, Job};

/// How far down the music folder is walked; `upload` takes fewer levels.
const MAX_DEPTH: usize = 16;
/// The largest playlist file read, and how many of them.
const MAX_LIST: u64 = 16 * 1024 * 1024;
const MAX_LISTS: usize = 1000;
const MAX_LIST_NAME: usize = 100;
/// The library takes the new files every so many, so no scan is very long.
const SCAN_EVERY: usize = 200;
/// Songs added to a list in one request.
const CHUNK: usize = 1000;
/// Reading a large file from a slow disk also counts.
const FILE_LIMIT: Duration = Duration::from_secs(600);

pub struct Options {
    /// The riarscast binary, which has the `check-upload` command.
    pub helper: PathBuf,
    pub max_file: u64,
    pub quota: u64,
    pub dry_run: bool,
}

/// What an import did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Done {
    pub imported: usize,
    /// Already in the station from an earlier import.
    pub there: usize,
    pub refused: usize,
    pub lists: usize,
}

impl Done {
    pub fn any(&self) -> bool {
        self.imported + self.lists > 0
    }
}

/// One music file of the source.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Source {
    path: PathBuf,
    /// Its path inside `media`, with `/`: what the playlists use.
    relative: String,
    size: u64,
}

/// One exported playlist: its name and its entries as written.
#[derive(Debug, Clone, PartialEq, Eq)]
struct List {
    name: String,
    entries: Vec<String>,
}

/// Bring in `folder`. What was done is returned also when it stops halfway.
pub fn run(data: &DataDir, station: &Station, folder: &Path, options: &Options) -> (Done, Result<(), String>) {
    let mut done = Done::default();
    let result = import(data, station, folder, options, &mut done);
    (done, result)
}

fn import(data: &DataDir, station: &Station, folder: &Path, options: &Options, done: &mut Done) -> Result<(), String> {
    let media = folder.join("media");
    if !media.is_dir() {
        return Err(format!("{} has no media folder: put the music of the AzuraCast station there", folder.display()));
    }
    let mut sources = Vec::new();
    walk(&media, "", 0, &mut sources)?;
    let lists = read_lists(folder)?;
    let total: u64 = sources.iter().map(|s| s.size).sum();
    println!("{} music files ({} MB) and {} playlists", sources.len(), total.div_ceil(1024 * 1024), lists.len());
    if options.dry_run {
        let known: HashSet<&str> = sources.iter().map(|s| s.relative.as_str()).collect();
        for list in &lists {
            let missing = list.entries.iter().filter(|e| find(e, |path| known.contains(path).then_some(())).is_none()).count();
            println!("  {}: {} songs, {missing} not in the music folder", list.name, list.entries.len());
        }
        println!("Nothing was changed");
        return Ok(());
    }

    let _lock = crate::backup::lock(&data.import_lock())?.ok_or("Another import is running")?;
    let dir = data.station(&station.slug)?;
    let token = dir.read_token().unwrap_or_default();
    stream::probe(station.port, &token)
        .map_err(|e| format!("The station {} is not running, and it has to add the music to its library ({e})", station.slug))?;

    let user = crate::backup::station::owner(dir.path())?;
    let mut places = HashMap::new();
    let mut full = None;
    let mut unscanned = 0;
    for (n, source) in sources.iter().enumerate() {
        match take(&dir, user, source, options)? {
            Taken::New(path) => {
                done.imported += 1;
                unscanned += 1;
                places.insert(source.relative.as_str(), path);
            }
            Taken::There(path) => {
                done.there += 1;
                places.insert(source.relative.as_str(), path);
            }
            Taken::Refused(why) => {
                done.refused += 1;
                eprintln!("  Left out {}: {why}", source.relative.escape_debug());
            }
            Taken::Full(why) => {
                full = Some(why);
                break;
            }
        }
        if unscanned >= SCAN_EVERY {
            println!("  {} of {}", n + 1, sources.len());
            stream::scan_media(station.port, &token, &dir.media()).map_err(|e| again(&e))?;
            unscanned = 0;
        }
    }
    println!("Music: {} new, {} already there, {} left out", done.imported, done.there, done.refused);
    stream::scan_media(station.port, &token, &dir.media()).map_err(|e| again(&e))?;
    if let Some(why) = full {
        return Err(format!("{why}. The playlists were not brought in; make room and run it again"));
    }
    save_lists(station.port, &token, &lists, &places, done)
}

fn again(e: &str) -> String {
    format!("The station did not add the music to its library ({e}). Run it again: the files already there are not copied twice")
}

enum Taken {
    /// Where the station has it now.
    New(PathBuf),
    There(PathBuf),
    Refused(String),
    /// No file fits any more.
    Full(String),
}

/// One file through `check-upload`. `Err` only when no file could go in.
fn take(dir: &StationDir, user: Option<(u32, u32)>, source: &Source, options: &Options) -> Result<Taken, String> {
    let refused = |why: &str| Ok(Taken::Refused(why.to_string()));
    if source.size == 0 {
        return refused("it is empty");
    }
    if source.size > options.max_file {
        return refused("it is larger than --max-mb");
    }
    let (folders, name) = match station_path(&source.relative) {
        Ok(clean) => clean,
        Err(e) => return Ok(Taken::Refused(e)),
    };
    let input = match std::fs::File::open(&source.path) {
        Ok(input) => input,
        Err(e) => return Ok(Taken::Refused(format!("it cannot be read: {e}"))),
    };
    let job = Job { media: dir.media(), name, folders, size: source.size, quota: options.quota, import: true };
    let mut command = upload::check_command(&options.helper, &job);
    command.stdin(Stdio::from(input));
    crate::users::confine(&mut command, user, dir.path())?;
    let mut child = command
        .spawn()
        .map_err(|e| format!("Cannot start the check of the files (with station users it needs CAP_SETUID and CAP_SETGID): {e}"))?;
    let deadline = Instant::now() + FILE_LIMIT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return refused("its check took too long");
            }
            Err(e) => return Err(format!("Cannot wait for the check of a file: {e}")),
        }
    };
    let mut out = String::new();
    if let Some(stdout) = child.stdout.take() {
        let _ = stdout.take(4096).read_to_string(&mut out);
    }
    // The check runs as the station's user: what it says is checked like any input.
    let answer: Value = out.lines().next().and_then(|line| serde_json::from_str(line).ok()).unwrap_or_default();
    let name = answer["name"].as_str().filter(|n| status.success() && upload::sanitize(n).as_deref() == Ok(*n));
    if let Some(name) = name {
        let path = job.folders.iter().fold(dir.media(), |path, folder| path.join(folder)).join(name);
        return Ok(if answer["existing"] == true { Taken::There(path) } else { Taken::New(path) });
    }
    match answer["error"].as_str().unwrap_or("") {
        "quota" => Ok(Taken::Full("The station's music space is full (--quota-gb)".to_string())),
        "disk" => Ok(Taken::Full("The server's disk is full".to_string())),
        "short" => refused("it changed while it was read"),
        "exists" => refused("too many files with that name"),
        "io" => Err(format!("Cannot write in the station: {}", answer["detail"].as_str().unwrap_or("").escape_debug())),
        _ => refused("it is not audio the station can play"),
    }
}

/// The clean folders and name in the station for a path inside `media`.
fn station_path(relative: &str) -> Result<(Vec<String>, String), String> {
    let mut folders: Vec<&str> = relative.split('/').collect();
    let name = upload::sanitize(folders.pop().unwrap_or(""))?;
    let folders: Vec<String> = folders.into_iter().map(upload::sanitize_folder).collect::<Result<_, _>>()?;
    if folders.len() > upload::MAX_FOLDERS {
        return Err(format!("it is more than {} folders deep", upload::MAX_FOLDERS));
    }
    Ok((folders, name))
}

/// The audio files under `dir`, in order. Hidden ones and links are left out.
fn walk(dir: &Path, prefix: &str, depth: usize, out: &mut Vec<Source>) -> Result<(), String> {
    let why = |e: std::io::Error| format!("Cannot read {}: {e}", dir.display());
    let mut entries = std::fs::read_dir(dir).map_err(why)?.collect::<Result<Vec<_>, _>>().map_err(why)?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        // Does not follow links.
        let meta = entry.metadata().map_err(why)?;
        let relative = format!("{prefix}{name}");
        if meta.is_dir() && depth < MAX_DEPTH {
            walk(&entry.path(), &format!("{relative}/"), depth + 1, out)?;
        } else if meta.is_file() && has_extension(&name, &upload::AUDIO_EXTENSIONS) {
            out.push(Source { path: entry.path(), relative, size: meta.len() });
        }
    }
    Ok(())
}

fn has_extension(name: &str, extensions: &[&str]) -> bool {
    name.rsplit_once('.').is_some_and(|(_, ext)| extensions.iter().any(|e| ext.eq_ignore_ascii_case(e)))
}

/// The playlists exported to `folder` and to `folder/playlists`, by name.
fn read_lists(folder: &Path) -> Result<Vec<List>, String> {
    let mut lists = Vec::new();
    for dir in [folder.to_path_buf(), folder.join("playlists")] {
        if !dir.is_dir() {
            continue;
        }
        let why = |e: std::io::Error| format!("Cannot read {}: {e}", dir.display());
        let mut entries = std::fs::read_dir(&dir).map_err(why)?.collect::<Result<Vec<_>, _>>().map_err(why)?;
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for entry in entries {
            let file = entry.file_name().to_string_lossy().into_owned();
            if !has_extension(&file, &["m3u", "m3u8", "pls"]) || !entry.metadata().map_err(why)?.is_file() {
                continue;
            }
            if lists.len() == MAX_LISTS {
                return Err(format!("There are more than {MAX_LISTS} playlists"));
            }
            let mut bytes = Vec::new();
            std::fs::File::open(entry.path())
                .and_then(|f| f.take(MAX_LIST + 1).read_to_end(&mut bytes))
                .map_err(|e| format!("Cannot read {file}: {e}"))?;
            if bytes.len() as u64 > MAX_LIST {
                return Err(format!("The playlist {file} is too large"));
            }
            let stem = file.rsplit_once('.').map_or(file.as_str(), |(stem, _)| stem);
            let name: String = stem.chars().filter(|c| !c.is_control()).take(MAX_LIST_NAME).collect();
            let text = String::from_utf8_lossy(&bytes);
            let entries = entries_of(&text, has_extension(&file, &["pls"]));
            lists.push(List { name: name.trim().to_string(), entries });
        }
    }
    Ok(lists)
}

/// The files an M3U or PLS names, in order.
fn entries_of(text: &str, pls: bool) -> Vec<String> {
    let lines = text.trim_start_matches('\u{feff}').lines().map(str::trim).filter(|l| !l.is_empty());
    if !pls {
        return lines.filter(|l| !l.starts_with('#')).map(str::to_string).collect();
    }
    let mut numbered: Vec<(u32, String)> = lines
        .filter_map(|line| {
            let (key, value) = line.split_once('=')?;
            let number = key.trim().to_ascii_lowercase().strip_prefix("file")?.parse().ok()?;
            Some((number, value.trim().to_string()))
        })
        .collect();
    numbered.sort_by_key(|(number, _)| *number);
    numbered.into_iter().map(|(_, value)| value).collect()
}

/// Look up a playlist's entry: a path inside `media`, or a whole path of the old server
/// that goes through a folder called `media`.
fn find<T>(entry: &str, get: impl Fn(&str) -> Option<T>) -> Option<T> {
    let entry = entry.replace('\\', "/");
    let entry = entry.trim_start_matches("./");
    get(entry.trim_start_matches('/')).or_else(|| entry.split_once("/media/").and_then(|(_, inside)| get(inside)))
}

/// Make each playlist a saved one of the station. One already there with the same name
/// is left as it is: somebody may have changed it.
fn save_lists(
    port: u16,
    token: &str,
    lists: &[List],
    places: &HashMap<&str, PathBuf>,
    done: &mut Done,
) -> Result<(), String> {
    if lists.is_empty() {
        return Ok(());
    }
    let ask = |method: &str, path: &str, body: Value| {
        stream::ask(port, token, method, path, &body).map_err(|e| format!("The station did not take the playlists ({e}); run it again"))
    };
    let saved = ask("GET", "/api/v1/playlists", Value::Null)?;
    let mut names: HashSet<String> =
        saved.as_array().into_iter().flatten().filter_map(|p| p["name"].as_str()).map(str::to_lowercase).collect();
    for list in lists {
        let paths: Vec<String> = list
            .entries
            .iter()
            .filter_map(|entry| find(entry, |path| places.get(path)))
            .map(|path| path.to_string_lossy().into_owned())
            .collect();
        if paths.is_empty() {
            println!("Playlist {}: left out, none of its songs is here", list.name);
            continue;
        }
        if !names.insert(list.name.to_lowercase()) {
            println!("Playlist {}: there is one with that name, left as it is", list.name);
            continue;
        }
        let tab = ask("POST", "/api/v1/playlist/tabs", json!({ "name": "Import" }))?;
        let id = tab["id"].as_str().filter(|id| id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
        let id = id.ok_or("The station gave a tab without an id")?;
        let filled = chunks(&paths)
            .into_iter()
            .try_for_each(|paths| ask("POST", "/api/v1/playlist/drop", json!({ "paths": paths, "tab": id })).map(drop))
            .and_then(|()| ask("POST", "/api/v1/playlists/save", json!({ "name": list.name, "tab": id })).map(drop));
        let closed = ask("DELETE", &format!("/api/v1/playlist/tabs/{id}"), Value::Null);
        filled?;
        closed?;
        done.lists += 1;
        println!("Playlist {}: {} of {} songs", list.name, paths.len(), list.entries.len());
    }
    Ok(())
}

/// `paths` in requests of up to `CHUNK`. The station drops repeated files within one
/// request, so a song that comes back starts another.
fn chunks(paths: &[String]) -> Vec<Vec<&str>> {
    let mut out: Vec<Vec<&str>> = Vec::new();
    let mut seen = HashSet::new();
    for path in paths {
        if out.last().is_none_or(|last| last.len() == CHUNK) || seen.contains(path) {
            out.push(Vec::new());
            seen.clear();
        }
        seen.insert(path);
        if let Some(last) = out.last_mut() {
            last.push(path);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn source(name: &str, files: &[(&str, &str)]) -> Dir {
        let dir = Dir(std::env::temp_dir().join(format!("riarscast-import-{name}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&dir.0);
        for (path, text) in files {
            let path = dir.0.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        dir
    }

    #[test]
    fn the_music_is_found_in_order_without_hidden_files() {
        let dir = source("walk", &[("media/b/2.MP3", "22"), ("media/a.flac", "1"), ("media/.x/3.mp3", "3"), ("media/cover.jpg", "4")]);
        let mut found = Vec::new();
        walk(&dir.0.join("media"), "", 0, &mut found).unwrap();
        let found: Vec<(&str, u64)> = found.iter().map(|s| (s.relative.as_str(), s.size)).collect();
        assert_eq!(found, [("a.flac", 1), ("b/2.MP3", 2)]);
    }

    #[test]
    fn lists_are_read_in_both_formats() {
        let m3u = "\u{feff}#EXTM3U\r\n#EXTINF:3,A - B\r\nPop/a.mp3\r\n\r\nb.mp3\r\n";
        let pls = "[playlist]\nFile2=b.mp3\nTitle2=x\nfile1 = Pop/a=1.mp3\nNumberOfEntries=2\nFile=z\n";
        let dir = source("lists", &[("Night.m3u", m3u), ("playlists/Day.PLS", pls), ("media/no.m3u", "x"), ("notes.txt", "x")]);
        let lists = read_lists(&dir.0).unwrap();
        assert_eq!(lists.len(), 2);
        assert_eq!(lists[0], List { name: "Night".into(), entries: vec!["Pop/a.mp3".into(), "b.mp3".into()] });
        assert_eq!(lists[1], List { name: "Day".into(), entries: vec!["Pop/a=1.mp3".into(), "b.mp3".into()] });
    }

    #[test]
    fn entries_match_the_music_by_its_path_in_media() {
        let known = HashMap::from([("Pop/a.mp3", 1), ("a.mp3", 2)]);
        let look = |entry: &str| find(entry, |path| known.get(path).copied());
        assert_eq!(look("Pop/a.mp3"), Some(1));
        assert_eq!(look("./Pop\\a.mp3"), Some(1));
        assert_eq!(look("/var/azuracast/stations/radio/media/Pop/a.mp3"), Some(1));
        // Never by the name alone: it could be another song.
        assert_eq!(look("Rock/a.mp3"), None);
        assert_eq!(look("/srv/a.mp3"), None);
    }

    #[test]
    fn paths_are_cleaned_like_an_upload() {
        assert_eq!(station_path("Pop: hits/What?.MP3").unwrap(), (vec!["Pop_ hits".to_string()], "What_.mp3".to_string()));
        assert!(station_path("a/b/c/d/e/f/g/h/i/x.mp3").is_err());
    }

    #[test]
    fn a_repeated_song_goes_in_another_request() {
        let paths: Vec<String> = ["a", "b", "a", "c"].map(String::from).to_vec();
        assert_eq!(chunks(&paths), [vec!["a", "b"], vec!["a", "c"]]);
        let many: Vec<String> = (0..CHUNK + 1).map(|n| n.to_string()).collect();
        assert_eq!(chunks(&many).iter().map(Vec::len).collect::<Vec<_>>(), [CHUNK, 1]);
        assert!(chunks(&[]).is_empty());
    }
}
