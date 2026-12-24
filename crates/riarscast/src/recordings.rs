//! The recorded shows of the DJs (docs/riarscast-3b.md). They are in the station's folder,
//! which belongs to the station's user, so everything here that touches the disk runs in a
//! separate process (`riarscast recordings`) as that user, like an upload's check.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::dj::relay::Kind;
use crate::paths::DataDir;
use crate::upload::{plain_folder, station_usage, DISK_RESERVE};
use crate::users::StationUsers;

/// The folder inside the station's, next to `media`: the automation never plays from it.
pub const FOLDER: &str = "recordings";
/// The longest a show may be kept, in days.
pub const MAX_KEEP_DAYS: u16 = 365;
/// Most files in the list, the newest.
const MAX_LISTED: usize = 1000;
/// How often the free space of the disk is looked at while recording, in bytes written.
const LOOK_EVERY: u64 = 8 * 1024 * 1024;
#[cfg(target_os = "linux")]
const MEMORY: u64 = 256 << 20;
/// A show of a whole day takes far less.
#[cfg(target_os = "linux")]
const CPU_SECONDS: u64 = 3600;

/// `2027-01-15 20-00-03 ana.mp3`: when it began, by the station's clock, and who.
pub fn file_name(at: i64, zone: Option<&str>, username: &str, kind: Kind) -> String {
    use chrono::TimeZone;
    let zone: chrono_tz::Tz = zone.and_then(|z| z.parse().ok()).unwrap_or(chrono_tz::UTC);
    let when = zone.timestamp_opt(at, 0).single().map(|t| t.format("%Y-%m-%d %H-%M-%S").to_string()).unwrap_or_default();
    let ext = match kind {
        Kind::Mp3 => "mp3",
        Kind::Ogg => "ogg",
    };
    format!("{when} {username}.{ext}")
}

/// Exactly the names `file_name` makes: never a path, never anything else in the folder.
pub fn valid_name(name: &str) -> bool {
    let shape = b"0000-00-00 00-00-00 ";
    let Some((date, rest)) = name.as_bytes().split_at_checked(shape.len()) else { return false };
    let date_ok = date.iter().zip(shape).all(|(c, s)| if *s == b'0' { c.is_ascii_digit() } else { c == s });
    let Some((user, ext)) = std::str::from_utf8(rest).ok().and_then(|rest| rest.rsplit_once('.')) else { return false };
    date_ok && crate::accounts::users::validate_username(user).is_ok() && matches!(ext, "mp3" | "ogg")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recording {
    pub name: String,
    pub size: u64,
}

/// What the process does; what `riarscast recordings` gets on its command line.
#[derive(Debug, Clone, clap::Subcommand)]
pub enum Task {
    /// Write what comes on standard input to a new file, until it ends or there is no room
    Record {
        #[arg(long)]
        name: String,
        #[arg(long)]
        quota: u64,
        #[arg(long)]
        keep_days: u16,
    },
    List {
        #[arg(long)]
        keep_days: u16,
    },
    /// The size in a line of JSON, then the file
    Read {
        #[arg(long)]
        name: String,
    },
    Remove {
        #[arg(long)]
        name: String,
    },
}

/// Starts the process for a station.
#[derive(Clone)]
pub struct Tool {
    /// The riarscast binary.
    pub helper: PathBuf,
    pub data: DataDir,
    pub station_users: Option<StationUsers>,
    /// `--station-quota-gb`, in bytes: the music and the recordings together.
    pub quota: u64,
}

impl Tool {
    /// The process for `task` in the station `slug`, whose user has this offset. Spawn it
    /// from a thread that lives as long as it does: its death ends the process.
    pub fn command(&self, slug: &str, offset: u32, task: &Task) -> Result<Command, String> {
        let args = match task {
            Task::Record { name, quota, keep_days } => {
                vec!["record".into(), format!("--name={name}"), format!("--quota={quota}"), format!("--keep-days={keep_days}")]
            }
            Task::List { keep_days } => vec!["list".into(), format!("--keep-days={keep_days}")],
            Task::Read { name } => vec!["read".into(), format!("--name={name}")],
            Task::Remove { name } => vec!["remove".into(), format!("--name={name}")],
        };
        #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
        let mut command = self.helper("recordings", slug, &args)?;
        #[cfg(target_os = "linux")]
        crate::users::limit(&mut command, MEMORY, CPU_SECONDS, self.quota, 64);
        self.confine(&mut command, slug, offset)?;
        Ok(command)
    }

    /// `riarscast <what> <the station's folder> <args>`. It still needs its limits, and
    /// then `confine`.
    pub(crate) fn helper(&self, what: &str, slug: &str, args: &[String]) -> Result<Command, String> {
        let mut command = Command::new(&self.helper);
        command.arg(what).arg(self.data.station(slug)?.path()).args(args);
        command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        #[cfg(unix)]
        command.env_clear();
        Ok(command)
    }

    pub(crate) fn confine(&self, command: &mut Command, slug: &str, offset: u32) -> Result<(), String> {
        let user = self.station_users.map(|users| users.id(offset)).transpose()?;
        crate::users::confine(command, user.map(|id| (id, id)), self.data.station(slug)?.path())
    }
}

fn text(e: std::io::Error) -> String {
    e.to_string()
}

/// Make a folder that only the station's user may enter.
pub(crate) fn private_folder(folder: &Path) -> std::io::Result<()> {
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(folder)
}

/// The folder of the recordings, if there is one; a link is refused.
fn folder(station: &Path) -> Result<Option<PathBuf>, String> {
    let folder = station.join(FOLDER);
    match std::fs::symlink_metadata(&folder) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(text(e)),
        Ok(meta) if meta.is_dir() => Ok(Some(folder)),
        Ok(_) => Err("the recordings are not in a plain folder".to_string()),
    }
}

/// The recordings, newest first, after deleting those older than `keep_days` (0: none).
fn list(folder: &Path, keep_days: u16) -> Result<Vec<Recording>, String> {
    let oldest = (keep_days > 0)
        .then(|| SystemTime::now().checked_sub(Duration::from_secs(u64::from(keep_days) * 86_400)))
        .flatten();
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder).map_err(text)? {
        let entry = entry.map_err(text)?;
        let Ok(name) = entry.file_name().into_string() else { continue };
        let Ok(meta) = entry.path().symlink_metadata() else { continue };
        if !valid_name(&name) || !meta.is_file() {
            continue;
        }
        // One being written now has just changed.
        if oldest.is_some_and(|oldest| meta.modified().is_ok_and(|at| at < oldest)) {
            // One that cannot be deleted, or that another process just did, must not keep a
            // new show from being recorded.
            let _ = std::fs::remove_file(entry.path());
            continue;
        }
        found.push(Recording { name, size: meta.len() });
    }
    found.sort_by(|a, b| b.name.cmp(&a.name));
    found.truncate(MAX_LISTED);
    Ok(found)
}

/// Keep what `input` brings under `name`; the size, and why it stopped before the end.
/// The file is good at every moment, so a crash loses nothing that was written.
fn record(input: &mut impl Read, station: &Path, name: &str, quota: u64, keep_days: u16) -> Result<(u64, Option<&'static str>), String> {
    let folder = match folder(station)? {
        Some(folder) => folder,
        None => {
            let folder = station.join(FOLDER);
            private_folder(&folder).map_err(text)?;
            folder
        }
    };
    list(&folder, keep_days)?;
    let io = |refusal| format!("{refusal:?}");
    let media = plain_folder(&station.join("media")).map_err(io)?;
    let used = station_usage(&media).map_err(io)?;
    let room = quota.saturating_sub(used);

    let path = folder.join(name);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&path).map_err(text)?;
    let mut piece = vec![0u8; 64 * 1024];
    let (mut size, mut look) = (0u64, 0u64);
    let why = loop {
        let n = match input.read(&mut piece) {
            Ok(0) => break None,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break None,
        };
        if size + n as u64 > room {
            break Some("quota");
        }
        if size >= look {
            look = size + LOOK_EVERY;
            if fs4::available_space(&folder).is_ok_and(|free| free < DISK_RESERVE) {
                break Some("disk");
            }
        }
        if file.write_all(&piece[..n]).is_err() {
            break Some("disk");
        }
        size += n as u64;
    };
    let _ = file.sync_all();
    drop(file);
    if size == 0 {
        std::fs::remove_file(&path).map_err(text)?;
    }
    Ok((size, why))
}

/// Open one to read, and its size now: one being recorded goes on growing.
pub(crate) fn open(station: &Path, name: &str) -> Result<Option<(std::fs::File, u64)>, String> {
    let Some(folder) = folder(station)? else { return Ok(None) };
    open_file(&folder.join(name))
}

/// Open a plain file, never through a link, and its size.
pub(crate) fn open_file(path: &Path) -> Result<Option<(std::fs::File, u64)>, String> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NOFOLLOW | libc::O_NONBLOCK);
    let file = match options.open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(text(e)),
    };
    let meta = file.metadata().map_err(text)?;
    Ok(meta.is_file().then_some((file, meta.len())))
}

fn run(station: &Path, task: &Task) -> Result<serde_json::Value, String> {
    let missing = || serde_json::json!({ "error": "missing" });
    if let Task::Record { name, .. } | Task::Read { name } | Task::Remove { name } = task {
        if !valid_name(name) {
            return Err("bad name".to_string());
        }
    }
    match task {
        Task::Record { name, quota, keep_days } => {
            let (size, stopped) = record(&mut std::io::stdin().lock(), station, name, *quota, *keep_days)?;
            Ok(serde_json::json!({ "size": size, "stopped": stopped }))
        }
        Task::List { keep_days } => {
            let files = folder(station)?.map(|folder| list(&folder, *keep_days)).transpose()?.unwrap_or_default();
            Ok(serde_json::json!({ "files": files }))
        }
        Task::Read { name } => {
            let Some((file, size)) = open(station, name)? else { return Ok(missing()) };
            let mut out = std::io::stdout().lock();
            writeln!(out, "{}", serde_json::json!({ "size": size })).map_err(text)?;
            std::io::copy(&mut file.take(size), &mut out).and_then(|_| out.flush()).map_err(text)?;
            Ok(serde_json::Value::Null)
        }
        Task::Remove { name } => {
            let Some(folder) = folder(station)? else { return Ok(missing()) };
            match std::fs::remove_file(folder.join(name)) {
                Ok(()) => Ok(serde_json::json!({})),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(missing()),
                Err(e) => Err(text(e)),
            }
        }
    }
}

/// `riarscast recordings`: a line of JSON on standard output. Its standard error goes
/// nowhere.
pub fn run_helper(station: &Path, task: &Task) -> i32 {
    // Closed to the station's own processes, which run as the same user.
    let (line, code) = match crate::users::seal().and_then(|()| run(station, task)) {
        Ok(line) => (line, 0),
        Err(detail) => (serde_json::json!({ "error": "io", "detail": detail }), 1),
    };
    // After a file there is nothing more to say.
    if !matches!(task, Task::Read { .. }) || line.get("error").is_some() {
        println!("{line}");
    }
    code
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

    fn station(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("riarscast-rec-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("media")).unwrap();
        Dir(dir)
    }

    const NAME: &str = "2027-01-15 20-00-03 ana.mp3";

    #[test]
    fn names_say_when_by_the_stations_clock_and_who() {
        // 2027-01-15 19:00:03 UTC.
        assert_eq!(file_name(1_800_039_603, Some("Europe/Madrid"), "ana", Kind::Mp3), NAME);
        assert_eq!(file_name(1_800_039_603, None, "ana.b-c_1", Kind::Ogg), "2027-01-15 19-00-03 ana.b-c_1.ogg");
        assert!(valid_name(NAME) && valid_name("2027-01-15 19-00-03 ana.b-c_1.ogg"));
        for bad in [
            "", "ana.mp3", "../2027-01-15 20-00-03 ana.mp3", "2027-01-15 20-00-03 ../ana.mp3", "2027-01-15 20-00-03 ana.wav",
            "2027-01-15 20-00-03 .mp3", "2027-01-15 20:00:03 ana.mp3", "2027-01-15 20-00-03 ana.mp3\n", "2027-01-15 20-00-0é ana.mp3",
            "2027-01-15 20-00-03 Ana.mp3", "2027-01-15 20-00-03 ana.mp3/x",
        ] {
            assert!(!valid_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_show_is_kept_listed_read_and_removed() {
        let dir = station("keep");
        assert_eq!(record(&mut &b"some audio"[..], &dir.0, NAME, 1000, 0), Ok((10, None)));
        assert!(record(&mut &b"other"[..], &dir.0, NAME, 1000, 0).is_err(), "never over another");
        let second = "2027-01-16 20-00-03 bob.ogg";
        record(&mut &b"x"[..], &dir.0, second, 1000, 0).unwrap();
        std::fs::write(dir.0.join(FOLDER).join("notes.txt"), "mine").unwrap();
        let folder = dir.0.join(FOLDER);
        let names = |files: Vec<Recording>| files.into_iter().map(|f| (f.name, f.size)).collect::<Vec<_>>();
        assert_eq!(names(list(&folder, 30).unwrap()), [(second.to_string(), 1), (NAME.to_string(), 10)]);
        let (mut file, size) = open(&dir.0, NAME).unwrap().unwrap();
        let mut heard = String::new();
        file.read_to_string(&mut heard).unwrap();
        assert_eq!((heard.as_str(), size), ("some audio", 10));
        drop(file);
        let remove = |name: &str| run(&dir.0, &Task::Remove { name: name.into() });
        assert_eq!(remove(second).unwrap(), serde_json::json!({}));
        assert_eq!(remove(second).unwrap()["error"], "missing");
        assert!(remove("notes.txt").is_err() && remove("../media").is_err());
        assert!(folder.join("notes.txt").is_file());

        // Older than it is kept.
        let old = SystemTime::now() - Duration::from_secs(3 * 86_400);
        std::fs::File::options().write(true).open(folder.join(NAME)).unwrap().set_modified(old).unwrap();
        assert_eq!(list(&folder, 4).unwrap().len(), 1);
        assert!(list(&folder, 2).unwrap().is_empty());
        assert!(!folder.join(NAME).exists() && folder.join("notes.txt").is_file());
    }

    #[test]
    fn it_stops_when_the_station_is_full_and_keeps_what_fits() {
        let dir = station("full");
        std::fs::write(dir.0.join("media").join("song.mp3"), [0u8; 100]).unwrap();
        struct Pieces(u8);
        impl Read for Pieces {
            fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
                self.0 += 1;
                out[..40].fill(self.0);
                Ok(40)
            }
        }
        assert_eq!(record(&mut Pieces(0), &dir.0, NAME, 200, 0), Ok((80, Some("quota"))));
        let later = "2027-01-16 20-00-03 ana.mp3";
        assert_eq!(record(&mut Pieces(0), &dir.0, later, 200, 0), Ok((0, Some("quota"))));
        assert_eq!(list(&dir.0.join(FOLDER), 0).unwrap().len(), 1, "an empty one is not kept");
    }

    #[test]
    #[cfg(unix)]
    fn links_are_not_followed() {
        let dir = station("links");
        std::os::unix::fs::symlink("/etc", dir.0.join(FOLDER)).unwrap();
        assert!(record(&mut &b"x"[..], &dir.0, NAME, 1000, 0).is_err());
        assert!(folder(&dir.0).is_err());
        std::fs::remove_file(dir.0.join(FOLDER)).unwrap();
        std::fs::create_dir(dir.0.join(FOLDER)).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", dir.0.join(FOLDER).join(NAME)).unwrap();
        assert!(open(&dir.0, NAME).is_err());
        assert!(list(&dir.0.join(FOLDER), 0).unwrap().is_empty());
    }
}
