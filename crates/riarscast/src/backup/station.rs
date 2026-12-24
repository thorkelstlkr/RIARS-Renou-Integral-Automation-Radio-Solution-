//! One station's part of a backup (docs/riarscast-2e.md). `pack` and `unpack` run in
//! the processes `riarscast pack-station` and `unpack-station`, as the user who owns the
//! station's folder; `packed` and `unpacked` start them and do not trust what they say.

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rusqlite::{Connection, OpenFlags};

use super::frames::{Header, Reader, Writer};
use super::{check_database, create_private, remove_if_there};
use crate::paths::StationDir;

pub const LIBRARY: &str = "riars_library.db";
const SESSION: &str = "riars_session.json";
/// The files of a station that a backup holds: what riars-server keeps next to its
/// library database, without the token and the DJ input, which RIARSCast sets.
pub const FILES: [&str; 4] = [LIBRARY, SESSION, "riars_schedule.json", "riars_rds.json"];
const MAX_JSON: u64 = 64 * 1024 * 1024;
const MAX_LIBRARY: u64 = 16 * 1024 * 1024 * 1024;
/// How long one station may take.
const LIMIT: Duration = Duration::from_secs(600);
/// The memory one helper may use.
#[cfg(target_os = "linux")]
const MEMORY: u64 = 1024 * 1024 * 1024;
const SNAPSHOT: &str = ".riarscast-backup.db";

/// The most bytes `name` may have, or `None` when no backup has such a file.
pub fn max_size(name: &str) -> Option<u64> {
    FILES.contains(&name).then_some(if name == LIBRARY { MAX_LIBRARY } else { MAX_JSON })
}

/// Write the station's files in `dir` to `out`.
pub fn pack(dir: &Path, out: impl Write) -> Result<(), String> {
    let mut writer = Writer::new(out);
    for name in FILES {
        let path = dir.join(name);
        if !is_plain_file(&path)? {
            continue;
        }
        if name == LIBRARY {
            let snapshot = dir.join(SNAPSHOT);
            let result = snapshot_database(&path, &snapshot).and_then(|()| send(&mut writer, name, &snapshot));
            remove_database(&snapshot)?;
            result?;
        } else if let Some(bytes) = read_json(&path, name)? {
            writer.entry(None, name, bytes.len() as u64, &mut bytes.as_slice())?;
        }
    }
    writer.finish().map(drop)
}

/// A JSON file as it goes into the backup. The session goes without its stream, which
/// holds the password of the station's mount (RIARSCast starts the stream itself).
fn read_json(path: &Path, name: &str) -> Result<Option<Vec<u8>>, String> {
    // riars-server rewrites these in place: a half-written one is whole a moment later.
    for _ in 0..10 {
        let mut bytes = Vec::new();
        File::open(path)
            .and_then(|file| file.take(MAX_JSON + 1).read_to_end(&mut bytes))
            .map_err(|e| format!("Cannot read {name}: {e}"))?;
        if bytes.len() as u64 > MAX_JSON {
            return Err(format!("{name} is too large"));
        }
        if let Ok(mut value) = serde_json::from_slice::<serde_json::Value>(&bytes) {
            if name != SESSION {
                return Ok(Some(bytes));
            }
            if let Some(fields) = value.as_object_mut() {
                fields.remove("stream");
                return serde_json::to_vec(&value).map(Some).map_err(|e| format!("Cannot write {name}: {e}"));
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    if name == SESSION {
        // Only where the station was; riars-server also starts without it.
        return Ok(None);
    }
    Err(format!("{name} is not valid JSON"))
}

/// Replace the station's files in `dir` with those in `input`, once all of them are
/// there and are sound. A file the backup does not have is removed; the rest of the
/// folder, music included, is left alone.
pub fn unpack(dir: &Path, input: impl Read) -> Result<(), String> {
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("riars.lock"))
        .map_err(|e| format!("Cannot open riars.lock: {e}"))?;
    if lock.try_lock().is_err() {
        return Err("its riars-server is still running".to_string());
    }
    let staged = |name: &str| dir.join(format!(".{name}.restore"));
    let clean = || FILES.iter().try_for_each(|name| remove_database(&staged(name)));
    clean()?;
    let result = receive(input, staged).and_then(|got| {
        remove_database_extras(&dir.join(LIBRARY))?;
        for name in FILES {
            let path = dir.join(name);
            if got.iter().any(|g| g == name) {
                std::fs::rename(staged(name), &path).map_err(|e| format!("Cannot write {name}: {e}"))?;
            } else {
                remove_if_there(&path)?;
            }
        }
        Ok(())
    });
    let cleaned = clean();
    result.and(cleaned)
}

/// Write each entry of `input` where `place` says and check it. Returns their names.
fn receive(input: impl Read, place: impl Fn(&str) -> PathBuf) -> Result<Vec<String>, String> {
    let mut reader = Reader::new(input);
    let mut got: Vec<String> = Vec::new();
    while let Some(header) = reader.next_entry()? {
        if header.station.is_some() || got.contains(&header.name) || max_size(&header.name).is_none() {
            return Err(format!("Unexpected entry {}", header.name.escape_debug()));
        }
        receive_file(&mut reader, &header, &place(&header.name))?;
        got.push(header.name);
    }
    Ok(got)
}

/// Write the current entry of `reader`, a station's file, to the new file `path` and
/// check it.
pub fn receive_file<R: Read>(reader: &mut Reader<R>, header: &Header, path: &Path) -> Result<(), String> {
    let name = header.name.as_str();
    let max = max_size(name).ok_or_else(|| format!("Unexpected entry {}", name.escape_debug()))?;
    if header.size > max {
        return Err(format!("{name} is too large"));
    }
    super::write_entry(reader, path, name)?;
    if name == LIBRARY {
        check_database(path).map_err(|e| format!("{name}: {e}"))
    } else {
        let bytes = std::fs::read(path).map_err(|e| format!("Cannot read {name}: {e}"))?;
        serde_json::from_slice::<serde::de::IgnoredAny>(&bytes).map(drop).map_err(|_| format!("{name} is not valid JSON"))
    }
}

/// Pack the station's folder in a process of its own and give each entry to `writer`.
pub fn packed<W: Write>(helper: &Path, dir: &StationDir, slug: &str, writer: &mut Writer<W>) -> Result<(), String> {
    let mut child = Helper::start(helper, "pack-station", dir)?;
    let mut reader = Reader::new(child.stdout.take().ok_or("pack-station has no output")?);
    let mut seen: Vec<String> = Vec::new();
    let result = (|| {
        while let Some(header) = reader.next_entry()? {
            let max = max_size(&header.name).filter(|_| header.station.is_none() && !seen.contains(&header.name));
            if max.is_none_or(|max| header.size > max) {
                return Err(format!("Unexpected entry {}", header.name.escape_debug()));
            }
            writer.entry(Some(slug), &header.name, header.size, &mut reader.content())?;
            seen.push(header.name);
        }
        Ok(())
    })();
    drop(reader);
    child.finish(result)
}

/// Give the files staged in `from` (those there are) to the station's folder, in a
/// process of its own.
pub fn unpacked(helper: &Path, dir: &StationDir, from: &Path) -> Result<(), String> {
    let mut child = Helper::start(helper, "unpack-station", dir)?;
    let mut writer = Writer::new(child.stdin.take().ok_or("unpack-station has no input")?);
    let result = (|| {
        for name in FILES {
            let path = from.join(name);
            if is_plain_file(&path)? {
                send(&mut writer, name, &path)?;
            }
        }
        // Dropping the pipe ends the input.
        writer.finish().map(drop)
    })();
    child.finish(result)
}

/// The user who owns the station's folder, when it is not RIARSCast's own: with
/// `--station-users` only that user can read it.
#[cfg(unix)]
pub(crate) fn owner(dir: &Path) -> Result<Option<(u32, u32)>, String> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::symlink_metadata(dir).map_err(|e| format!("Cannot read {}: {e}", dir.display()))?;
    if !meta.is_dir() {
        return Err(format!("{} is not a plain folder", dir.display()));
    }
    let (uid, gid) = (meta.uid(), meta.gid());
    if uid == crate::users::own_ids().0 {
        return Ok(None);
    }
    if uid < crate::users::MIN_FIRST_UID || gid != uid {
        return Err(format!("{} belongs to uid {uid}, which is not a station's", dir.display()));
    }
    Ok(Some((uid, gid)))
}

#[cfg(not(unix))]
pub(crate) fn owner(_dir: &Path) -> Result<Option<(u32, u32)>, String> {
    Ok(None)
}

/// A `pack-station` or `unpack-station` process, killed when it takes too long.
struct Helper {
    child: Arc<Mutex<Child>>,
    stdin: Option<std::process::ChildStdin>,
    stdout: Option<std::process::ChildStdout>,
    /// Dropped when the process is done: the watchdog ends.
    _done: mpsc::Sender<()>,
    deadline: Instant,
}

impl Helper {
    fn start(helper: &Path, what: &str, dir: &StationDir) -> Result<Self, String> {
        let user = owner(dir.path())?;
        let mut command = Command::new(helper);
        command.arg(what).arg(dir.path()).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(unix)]
        command.env_clear();
        #[cfg(target_os = "linux")]
        crate::users::limit(&mut command, MEMORY, LIMIT.as_secs(), MAX_LIBRARY, 64);
        crate::users::confine(&mut command, user, dir.path())?;
        let mut child = command.spawn().map_err(|e| match user {
            Some((uid, _)) => format!("Cannot start {what} as uid {uid} (it needs CAP_SETUID and CAP_SETGID): {e}"),
            None => format!("Cannot start {what}: {e}"),
        })?;
        let (stdin, stdout) = (child.stdin.take(), child.stdout.take());
        let child = Arc::new(Mutex::new(child));
        let (done, wait) = mpsc::channel::<()>();
        let watched = Arc::clone(&child);
        std::thread::spawn(move || {
            if wait.recv_timeout(LIMIT) == Err(mpsc::RecvTimeoutError::Timeout) {
                let _ = watched.lock().unwrap_or_else(|e| e.into_inner()).kill();
            }
        });
        Ok(Self { child, stdin, stdout, _done: done, deadline: Instant::now() + LIMIT })
    }

    /// Wait for the process. What it wrote to its standard error explains a failure
    /// better than the broken pipe it leaves in `result`.
    fn finish(mut self, result: Result<(), String>) -> Result<(), String> {
        drop((self.stdin.take(), self.stdout.take()));
        let status = loop {
            let mut child = self.child.lock().unwrap_or_else(|e| e.into_inner());
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < self.deadline => {}
                Ok(None) => {
                    if child.kill().is_ok() {
                        let _ = child.wait();
                    }
                    return Err("it took too long".to_string());
                }
                Err(e) => return Err(format!("Cannot wait for it: {e}")),
            }
            drop(child);
            std::thread::sleep(Duration::from_millis(20));
        };
        if status.success() {
            return result;
        }
        let stderr = self.child.lock().unwrap_or_else(|e| e.into_inner()).stderr.take();
        let mut said = Vec::new();
        if let Some(stderr) = stderr {
            let _ = stderr.take(1024).read_to_end(&mut said);
        }
        let said = String::from_utf8_lossy(&said).trim().escape_debug().to_string();
        Err(if said.is_empty() { result.err().unwrap_or_else(|| format!("it failed ({status})")) } else { said })
    }
}

/// `riarscast pack-station` and `unpack-station`: exit code 0, or 1 with the reason on
/// standard error.
pub fn run_helper(dir: &Path, unpacking: bool) -> i32 {
    let result = crate::users::seal()
        .and_then(|()| if unpacking { unpack(dir, std::io::stdin().lock()) } else { pack(dir, std::io::stdout().lock()) });
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

/// One file as an entry without a station.
pub fn send<W: Write>(writer: &mut Writer<W>, name: &str, path: &Path) -> Result<(), String> {
    let mut file = File::open(path).map_err(|e| format!("Cannot read {name}: {e}"))?;
    let size = file.metadata().map_err(|e| format!("Cannot read {name}: {e}"))?.len();
    writer.entry(None, name, size, &mut file)
}

/// A copy of the database `from` as it is at one moment, while others write to it, in
/// the new owner-only file `to`. Deleted rows do not go with it.
pub fn snapshot_database(from: &Path, to: &Path) -> Result<(), String> {
    remove_database(to)?;
    // VACUUM INTO takes an empty file, which lets us choose its permissions.
    drop(create_private(to)?);
    let why = |e: rusqlite::Error| format!("Cannot copy {}: {e}", from.file_name().unwrap_or_default().to_string_lossy());
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(from, flags).map_err(why)?;
    conn.busy_timeout(Duration::from_secs(30)).map_err(why)?;
    conn.execute("VACUUM INTO ?1", [to.to_string_lossy()]).map_err(why)?;
    Ok(())
}

/// Remove a database with its `-wal`, `-shm` and `-journal`, those there are.
pub fn remove_database(path: &Path) -> Result<(), String> {
    remove_if_there(path)?;
    remove_database_extras(path)
}

pub fn remove_database_extras(path: &Path) -> Result<(), String> {
    for extra in ["-wal", "-shm", "-journal"] {
        let mut name = path.as_os_str().to_os_string();
        name.push(extra);
        remove_if_there(Path::new(&name))?;
    }
    Ok(())
}

/// Whether `path` is a file, not a link. Nothing there is not an error.
fn is_plain_file(path: &Path) -> Result<bool, String> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => Ok(meta.is_file()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("Cannot read {}: {e}", path.display())),
    }
}
