//! Recording what goes on air (the logger): the settings, the names of the files and the
//! rules every host shares. The recorder itself, which encodes MP3, is in riars-stream
//! (`record.rs`). One MP3 file per hour of local time, in a folder next to the library
//! database unless the desktop app chose another one.

use std::path::{Path, PathBuf};

use chrono::{Duration, NaiveDateTime, Timelike};
use serde::{Deserialize, Serialize};

use crate::MediaLibrary;

/// Next to the library database.
pub const SETTINGS_FILE: &str = "riars_recording.json";
/// The folder used when none was chosen, next to the library database.
pub const DEFAULT_FOLDER: &str = "recordings";
/// The bitrates the MP3 encoder takes, in kbps.
pub const BITRATES: &[u32] = &[64, 96, 128, 160, 192, 256, 320];
/// Ten years.
pub const MAX_KEEP_DAYS: u32 = 3650;
/// Recording stops while less than this is free on the disk.
pub const DISK_RESERVE: u64 = 512 * 1024 * 1024;
/// Added to a file while it is being written; taken away when the hour is closed.
pub const PART_SUFFIX: &str = ".part";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecordingConfig {
    /// Recording; kept across restarts, as a logger should.
    pub enabled: bool,
    /// MP3 bitrate in kbps, one of `BITRATES`.
    pub bitrate: u32,
    /// Files older than this many days are deleted; 0 keeps them all.
    pub keep_days: u32,
    /// Absolute folder chosen in the desktop app; `None` is `DEFAULT_FOLDER`. Only the
    /// desktop app sets it: the API and MCP never take a path for it.
    pub folder: Option<String>,
}

impl Default for RecordingConfig {
    fn default() -> Self {
        Self { enabled: false, bitrate: 128, keep_days: 30, folder: None }
    }
}

impl RecordingConfig {
    /// Checks everything but the folder, which needs the library (`check_folder`).
    pub fn validate(&self) -> Result<(), String> {
        if !BITRATES.contains(&self.bitrate) {
            return Err(format!("Unsupported bitrate {}; use 64, 96, 128, 160, 192, 256 or 320", self.bitrate));
        }
        if self.keep_days > MAX_KEEP_DAYS {
            return Err(format!("Days to keep must be 0 to {MAX_KEEP_DAYS}"));
        }
        if let Some(folder) = &self.folder {
            if folder.trim().is_empty() || !Path::new(folder).is_absolute() {
                return Err("The recordings folder must be an absolute path".to_string());
            }
        }
        Ok(())
    }

    /// Where the files go: the chosen folder, or `default` (`DEFAULT_FOLDER` next to the
    /// library database).
    pub fn folder_or(&self, default: &Path) -> PathBuf {
        self.folder.as_deref().map(PathBuf::from).unwrap_or_else(|| default.to_path_buf())
    }
}

/// Settings saved by `save`; defaults when there is no file yet.
pub fn load(path: &Path) -> Result<RecordingConfig, String> {
    match std::fs::read_to_string(path) {
        Ok(json) => {
            let config: RecordingConfig =
                serde_json::from_str(&json).map_err(|e| format!("Invalid recording settings {}: {e}", path.display()))?;
            config.validate()?;
            Ok(config)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(RecordingConfig::default()),
        Err(e) => Err(format!("Cannot read {}: {e}", path.display())),
    }
}

pub fn save(config: &RecordingConfig, path: &Path) -> Result<(), String> {
    let json = serde_json::to_string_pretty(config).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json).map_err(|e| format!("Cannot write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("Cannot write {}: {e}", path.display()))
}

/// Makes the folder if needed and refuses one inside a library folder: the scan would add
/// the recordings to the library, and the automation would put them on air.
pub fn check_folder(folder: &Path, library: &MediaLibrary) -> Result<(), String> {
    if !folder.is_absolute() {
        return Err("The recordings folder must be an absolute path".to_string());
    }
    let inside = || Err("The recordings folder cannot be inside a library folder".to_string());
    // Refused before anything is made: the nearest folder that exists already tells.
    if let Some(existing) = folder.ancestors().find(|p| p.is_dir()) {
        if library.holds_resolved(&existing.to_string_lossy())? {
            return inside();
        }
    }
    std::fs::create_dir_all(folder).map_err(|e| format!("Cannot make {}: {e}", folder.display()))?;
    // Again once it exists, for a link inside it.
    if library.holds_resolved(&folder.to_string_lossy())? {
        return inside();
    }
    Ok(())
}

/// The file of a recording started at `start` (local time): `2027-01-15 20-00.mp3`, or
/// `2027-01-15 20-00 2.mp3` for the second one started in that minute.
pub fn file_name(start: NaiveDateTime, n: u32) -> String {
    let base = start.format("%Y-%m-%d %H-%M").to_string();
    if n <= 1 {
        format!("{base}.mp3")
    } else {
        format!("{base} {n}.mp3")
    }
}

/// When the recording `name` started, if it is a name `file_name` makes. Nothing else in
/// the folder is ever renamed or deleted.
pub fn parse_file_name(name: &str) -> Option<NaiveDateTime> {
    let stem = name.strip_suffix(".mp3")?;
    let (stamp, n) = match stem.len() {
        16 => (stem, None),
        _ => {
            let (stamp, n) = stem.split_at_checked(16)?;
            (stamp, Some(n.strip_prefix(' ')?))
        }
    };
    if let Some(n) = n {
        if n.is_empty() || n.len() > 4 || !n.bytes().all(|b| b.is_ascii_digit()) || n.starts_with('0') {
            return None;
        }
    }
    if !stamp.bytes().all(|b| b.is_ascii_digit() || b == b'-' || b == b' ') {
        return None;
    }
    NaiveDateTime::parse_from_str(stamp, "%Y-%m-%d %H-%M").ok()
}

/// A free name in `folder` for a recording started at `start`, as the finished file
/// (`.part` is added while it is written). Neither the name nor its `.part` exists.
pub fn free_name(folder: &Path, start: NaiveDateTime) -> String {
    (1..)
        .map(|n| file_name(start, n))
        .find(|name| !folder.join(name).exists() && !folder.join(format!("{name}{PART_SUFFIX}")).exists())
        .unwrap_or_else(|| file_name(start, 1))
}

/// The start of the hour `at` is in.
pub fn hour_of(at: NaiveDateTime) -> NaiveDateTime {
    at.with_minute(0).and_then(|t| t.with_second(0)).and_then(|t| t.with_nanosecond(0)).unwrap_or(at)
}

/// Whether there is room to go on recording in `folder`. A disk that cannot be asked
/// counts as having room: writing will fail by itself if it does not.
pub fn has_room(folder: &Path) -> bool {
    fs4::available_space(folder).map_or(true, |free| free >= DISK_RESERVE)
}

/// Finishes the files a crash left half written (`… .mp3.part`): they play up to where they
/// stopped. Returns how many were renamed.
pub fn finish_parts(folder: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(folder) else { return 0 };
    let mut done = 0;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(finished) = name.strip_suffix(PART_SUFFIX) else { continue };
        if parse_file_name(finished).is_none() || !entry.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        let target = folder.join(finished);
        if target.exists() {
            continue;
        }
        match std::fs::rename(entry.path(), &target) {
            Ok(()) => done += 1,
            Err(e) => log::warn!("Cannot finish the recording {name}: {e}"),
        }
    }
    done
}

/// Deletes the recordings started more than `keep_days` days before `now` (0 keeps them
/// all). Only finished files with a name `file_name` makes. Returns how many went.
pub fn prune(folder: &Path, keep_days: u32, now: NaiveDateTime) -> usize {
    if keep_days == 0 {
        return 0;
    }
    let Some(limit) = now.checked_sub_signed(Duration::days(i64::from(keep_days))) else { return 0 };
    let Ok(entries) = std::fs::read_dir(folder) else { return 0 };
    let mut gone = 0;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(start) = parse_file_name(&name) else { continue };
        if start >= limit || !entry.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        match std::fs::remove_file(entry.path()) {
            Ok(()) => gone += 1,
            Err(e) => log::warn!("Cannot delete the old recording {name}: {e}"),
        }
    }
    gone
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").unwrap()
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("riars-recording-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn settings_are_checked() {
        assert!(RecordingConfig::default().validate().is_ok());
        assert!(RecordingConfig { bitrate: 127, ..Default::default() }.validate().is_err());
        assert!(RecordingConfig { keep_days: MAX_KEEP_DAYS + 1, ..Default::default() }.validate().is_err());
        assert!(RecordingConfig { folder: Some("relative/dir".into()), ..Default::default() }.validate().is_err());
        assert!(RecordingConfig { folder: Some(" ".into()), ..Default::default() }.validate().is_err());
        let absolute = std::env::temp_dir().to_string_lossy().into_owned();
        assert!(RecordingConfig { folder: Some(absolute), ..Default::default() }.validate().is_ok());
    }

    #[test]
    fn settings_are_saved_and_a_bad_file_is_refused() {
        let dir = temp_dir("settings");
        let path = dir.join(SETTINGS_FILE);
        assert_eq!(load(&path).unwrap(), RecordingConfig::default());
        let config = RecordingConfig { enabled: true, bitrate: 192, keep_days: 7, folder: None };
        save(&config, &path).unwrap();
        assert_eq!(load(&path).unwrap(), config);
        std::fs::write(&path, r#"{"bitrate": 1000}"#).unwrap();
        assert!(load(&path).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn only_our_names_are_recognised() {
        let start = at("2027-01-15 20:00:00");
        assert_eq!(file_name(start, 1), "2027-01-15 20-00.mp3");
        assert_eq!(file_name(start, 3), "2027-01-15 20-00 3.mp3");
        assert_eq!(parse_file_name("2027-01-15 20-00.mp3"), Some(start));
        assert_eq!(parse_file_name("2027-01-15 20-00 3.mp3"), Some(start));
        for other in [
            "song.mp3",
            "2027-01-15 20-00.mp3.part",
            "2027-01-15 20-00.wav",
            "2027-01-15 20-00 .mp3",
            "2027-01-15 20-00 03.mp3",
            "2027-01-15 20-00 x.mp3",
            "2027-01-15 25-00.mp3",
            "2027-13-15 20-00.mp3",
            "2027-01-15 20-00 12345.mp3",
            "../2027-01-15 20-00.mp3",
        ] {
            assert_eq!(parse_file_name(other), None, "{other}");
        }
    }

    #[test]
    fn a_free_name_skips_finished_and_unfinished_files() {
        let dir = temp_dir("free");
        let start = at("2027-01-15 20:00:00");
        assert_eq!(free_name(&dir, start), "2027-01-15 20-00.mp3");
        std::fs::write(dir.join("2027-01-15 20-00.mp3"), b"x").unwrap();
        std::fs::write(dir.join("2027-01-15 20-00 2.mp3.part"), b"x").unwrap();
        assert_eq!(free_name(&dir, start), "2027-01-15 20-00 3.mp3");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn crashed_files_are_finished_and_old_ones_deleted_and_nothing_else() {
        let dir = temp_dir("prune");
        for name in ["2027-01-01 10-00.mp3", "2027-01-14 10-00.mp3", "2027-01-15 09-00.mp3.part", "notes.txt", "song.mp3"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        std::fs::create_dir_all(dir.join("2027-01-02 10-00.mp3")).unwrap();
        assert_eq!(finish_parts(&dir), 1);
        assert!(dir.join("2027-01-15 09-00.mp3").is_file());
        let now = at("2027-01-15 10:00:00");
        assert_eq!(prune(&dir, 0, now), 0);
        assert_eq!(prune(&dir, 7, now), 1);
        assert!(!dir.join("2027-01-01 10-00.mp3").exists());
        for kept in ["2027-01-14 10-00.mp3", "2027-01-15 09-00.mp3", "notes.txt", "song.mp3", "2027-01-02 10-00.mp3"] {
            assert!(dir.join(kept).exists(), "{kept}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn hours_start_on_the_hour() {
        assert_eq!(hour_of(at("2027-01-15 20:59:59")), at("2027-01-15 20:00:00"));
    }

    #[test]
    fn a_folder_inside_the_library_is_refused() {
        let dir = temp_dir("library");
        let music = dir.join("music");
        std::fs::create_dir_all(&music).unwrap();
        let mut library = MediaLibrary::open(":memory:").unwrap();
        library.add_folder(&music.to_string_lossy()).unwrap();
        assert!(check_folder(&music.join("logger"), &library).is_err());
        assert!(!music.join("logger").exists(), "nothing is made in the library");
        assert!(check_folder(&music, &library).is_err());
        // Through `..` too.
        assert!(check_folder(&dir.join("other").join("..").join("music").join("x"), &library).is_err());
        assert!(check_folder(&dir.join("recordings"), &library).is_ok());
        assert!(dir.join("recordings").is_dir());
        assert!(check_folder(Path::new("relative"), &library).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }
}
