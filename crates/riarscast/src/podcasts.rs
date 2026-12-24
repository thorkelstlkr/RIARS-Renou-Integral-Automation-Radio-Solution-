//! The audio of the podcasts (docs/riarscast-podcasts.md), in the station's folder. As with
//! the recordings, everything here that touches the disk runs in a separate process
//! (`riarscast podcasts`) as the station's user.

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use crate::recordings::{self, Tool};
use crate::upload::{self, Job, Refusal};

/// The folder inside the station's, next to `media`: the automation never plays from it.
pub const FOLDER: &str = "podcasts";
/// What every podcast application plays.
pub const EXTENSIONS: [&str; 2] = ["mp3", "m4a"];
/// A recording that changed this short a while ago may still be going on.
const SETTLED: Duration = Duration::from_secs(10);
#[cfg(target_os = "linux")]
const MEMORY: u64 = 1 << 30;

/// `<guid>.mp3` or `<guid>.m4a`: never a path, never a name somebody chose.
pub fn valid_name(name: &str) -> bool {
    let Some((guid, ext)) = name.split_once('.') else { return false };
    guid.len() == 32 && guid.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) && EXTENSIONS.contains(&ext)
}

/// What the process does; what `riarscast podcasts` gets on its command line.
#[derive(Debug, Clone, clap::Subcommand)]
pub enum Task {
    /// Keep what comes on standard input if it is audio
    Add {
        #[arg(long)]
        name: String,
        #[arg(long)]
        size: u64,
        #[arg(long)]
        quota: u64,
    },
    /// Keep a copy of a recorded show
    Copy {
        #[arg(long)]
        recording: String,
        #[arg(long)]
        name: String,
        #[arg(long)]
        quota: u64,
    },
    /// The size in a line of JSON, then a part of the file
    Read {
        #[arg(long)]
        name: String,
        #[arg(long)]
        from: u64,
        #[arg(long)]
        length: u64,
    },
    Remove {
        #[arg(long)]
        name: String,
    },
}

/// The process for `task` in the station `slug`; as `Tool::command`.
pub fn command(tool: &Tool, slug: &str, offset: u32, task: &Task) -> Result<Command, String> {
    let args = match task {
        Task::Add { name, size, quota } => vec!["add".into(), format!("--name={name}"), format!("--size={size}"), format!("--quota={quota}")],
        Task::Copy { recording, name, quota } => {
            vec!["copy".into(), format!("--recording={recording}"), format!("--name={name}"), format!("--quota={quota}")]
        }
        Task::Read { name, from, length } => {
            vec!["read".into(), format!("--name={name}"), format!("--from={from}"), format!("--length={length}")]
        }
        Task::Remove { name } => vec!["remove".into(), format!("--name={name}")],
    };
    #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
    let mut command = tool.helper("podcasts", slug, &args)?;
    #[cfg(target_os = "linux")]
    crate::users::limit(&mut command, MEMORY, upload::CHECK.as_secs(), tool.quota, 64);
    tool.confine(&mut command, slug, offset)?;
    Ok(command)
}

/// The folder of the podcasts, if there is one; a link is refused.
fn folder(station: &Path) -> Result<Option<PathBuf>, Refusal> {
    let folder = station.join(FOLDER);
    match std::fs::symlink_metadata(&folder) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        _ => upload::plain_folder(&folder).map(Some),
    }
}

fn io(e: std::io::Error) -> Refusal {
    Refusal::Io(e.to_string())
}

/// Keep `size` bytes of `input` as `name`; how long it plays, in milliseconds.
fn add(input: &mut impl Read, station: &Path, name: &str, size: u64, quota: u64) -> Result<u64, Refusal> {
    let folder = match folder(station)? {
        Some(folder) => folder,
        None => {
            recordings::private_folder(&station.join(FOLDER)).map_err(io)?;
            station.join(FOLDER)
        }
    };
    let job = Job { media: folder.clone(), name: name.to_string(), folders: Vec::new(), size, quota, import: false };
    let kept = upload::receive(input, &job)?;
    let path = folder.join(&kept);
    let result = if kept == name {
        let ext = name.rsplit_once('.').map_or("", |(_, ext)| ext);
        upload::duration_ms(&path, ext).map_err(|_| Refusal::NotAudio)
    } else {
        Err(Refusal::Exists)
    };
    if result.is_err() {
        let _ = std::fs::remove_file(&path);
    }
    result
}

fn run(station: &Path, task: &Task) -> Result<serde_json::Value, Refusal> {
    let missing = || serde_json::json!({ "error": "missing" });
    let (Task::Add { name, .. } | Task::Copy { name, .. } | Task::Read { name, .. } | Task::Remove { name }) = task;
    if !valid_name(name) {
        return Err(Refusal::Io("bad name".to_string()));
    }
    match task {
        Task::Add { name, size, quota } => {
            let duration = add(&mut std::io::stdin().lock(), station, name, *size, *quota)?;
            Ok(serde_json::json!({ "size": size, "duration_ms": duration }))
        }
        Task::Copy { recording, name, quota } => {
            if !recordings::valid_name(recording) {
                return Err(Refusal::Io("bad name".to_string()));
            }
            let Some((file, size)) = recordings::open(station, recording).map_err(Refusal::Io)? else { return Ok(missing()) };
            let changed = file.metadata().and_then(|m| m.modified()).map_err(io)?;
            if SystemTime::now().duration_since(changed).unwrap_or_default() < SETTLED {
                return Ok(serde_json::json!({ "error": "recording" }));
            }
            let duration = add(&mut file.take(size), station, name, size, *quota)?;
            Ok(serde_json::json!({ "size": size, "duration_ms": duration }))
        }
        Task::Read { name, from, length } => {
            let Some(folder) = folder(station)? else { return Ok(missing()) };
            let Some((mut file, size)) = recordings::open_file(&folder.join(name)).map_err(Refusal::Io)? else { return Ok(missing()) };
            file.seek(SeekFrom::Start(*from)).map_err(io)?;
            let mut out = std::io::stdout().lock();
            writeln!(out, "{}", serde_json::json!({ "size": size })).map_err(io)?;
            std::io::copy(&mut file.take(*length), &mut out).and_then(|_| out.flush()).map_err(io)?;
            Ok(serde_json::Value::Null)
        }
        Task::Remove { name } => {
            let Some(folder) = folder(station)? else { return Ok(missing()) };
            match std::fs::remove_file(folder.join(name)) {
                Ok(()) => Ok(serde_json::json!({})),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(missing()),
                Err(e) => Err(io(e)),
            }
        }
    }
}

/// `riarscast podcasts`: a line of JSON on standard output, as `riarscast recordings`.
pub fn run_helper(station: &Path, task: &Task) -> i32 {
    // Closed to the station's own processes, which run as the same user.
    let (line, code) = match crate::users::seal().map_err(Refusal::Io).and_then(|()| run(station, task)) {
        Ok(line) => (line, 0),
        Err(Refusal::Io(detail)) => (serde_json::json!({ "error": "io", "detail": detail }), 1),
        Err(refusal) => (serde_json::json!({ "error": refusal.code() }), 1),
    };
    // After a file there is nothing more to say.
    if !line.is_null() {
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
        let dir = std::env::temp_dir().join(format!("riarscast-pod-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("media")).unwrap();
        Dir(dir)
    }

    /// Silent MPEG-1 Layer III frames of 128 kbps at 44.1 kHz: 417 bytes and 1152 samples.
    fn mp3(frames: usize) -> Vec<u8> {
        let mut frame = vec![0u8; 417];
        frame[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0xc4]);
        frame.repeat(frames)
    }

    const NAME: &str = "0123456789abcdef0123456789abcdef.mp3";
    const OTHER: &str = "f123456789abcdef0123456789abcdef.mp3";

    #[test]
    fn only_the_names_it_makes_are_good() {
        assert!(valid_name(NAME) && valid_name("0123456789abcdef0123456789abcdef.m4a"));
        for bad in ["", "a.mp3", "0123456789ABCDEF0123456789abcdef.mp3", "0123456789abcdef0123456789abcdef.ogg", "../3456789abcdef0123456789abcdef.mp3",
            "0123456789abcdef0123456789abcdef", "0123456789abcdef0123456789abcdef.mp3/x", "0123456789abcdef0123456789abcdef.mp3.mp3"] {
            assert!(!valid_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn an_episode_is_kept_with_its_length_and_removed() {
        let dir = station("keep");
        let body = mp3(383);
        let size = body.len() as u64;
        let duration = add(&mut body.as_slice(), &dir.0, NAME, size, 1 << 20).unwrap();
        assert!((9_900..=10_100).contains(&duration), "{duration}");
        assert_eq!(std::fs::read(dir.0.join(FOLDER).join(NAME)).unwrap(), body);
        assert_eq!(add(&mut body.as_slice(), &dir.0, NAME, size, 1 << 20), Err(Refusal::Exists), "never over another");
        assert_eq!(std::fs::read_dir(dir.0.join(FOLDER)).unwrap().count(), 1, "nor beside it");
        assert_eq!(add(&mut &[7u8; 5000][..], &dir.0, OTHER, 5000, 1 << 20), Err(Refusal::NotAudio));

        // Music, recordings and podcasts share the space.
        std::fs::write(dir.0.join("media").join("song.mp3"), vec![0; 1000]).unwrap();
        assert_eq!(add(&mut body.as_slice(), &dir.0, OTHER, size, 2 * size + 999), Err(Refusal::Quota));
        assert!(add(&mut body.as_slice(), &dir.0, OTHER, size, 2 * size + 1000).is_ok());

        let remove = |name: &str| run(&dir.0, &Task::Remove { name: name.into() });
        assert_eq!(remove(NAME), Ok(serde_json::json!({})));
        assert_eq!(remove(NAME).unwrap()["error"], "missing");
        assert!(remove("../media/song.mp3").is_err());
    }

    #[test]
    fn a_recorded_show_becomes_an_episode_once_it_is_over() {
        let dir = station("copy");
        let show = "2027-01-15 20-00-03 ana.mp3";
        let path = dir.0.join(recordings::FOLDER).join(show);
        std::fs::create_dir(path.parent().unwrap()).unwrap();
        std::fs::write(&path, mp3(100)).unwrap();
        let copy = |recording: &str| run(&dir.0, &Task::Copy { recording: recording.into(), name: NAME.into(), quota: 1 << 20 });
        assert_eq!(copy(show).unwrap()["error"], "recording");
        let old = SystemTime::now() - Duration::from_secs(60);
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(old).unwrap();
        assert_eq!(copy(show).unwrap()["size"], 41_700);
        assert!(path.is_file() && dir.0.join(FOLDER).join(NAME).is_file());
        assert_eq!(copy("2027-01-16 20-00-03 ana.mp3").unwrap()["error"], "missing");
        assert!(copy("../media/x.mp3").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn links_are_not_followed() {
        let dir = station("links");
        std::os::unix::fs::symlink("/tmp", dir.0.join(FOLDER)).unwrap();
        let body = mp3(50);
        assert!(add(&mut body.as_slice(), &dir.0, NAME, body.len() as u64, 1 << 20).is_err());
        assert!(run(&dir.0, &Task::Remove { name: NAME.into() }).is_err());
    }
}
