//! Encrypted backups (docs/riarscast-2e.md): one file, in the age format with a
//! passphrase, with `riarscast.db` and the files of every station, without the music
//! and without the infrastructure's secrets.

mod frames;
pub mod station;

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use age::secrecy::SecretString;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::accounts::password;
use crate::paths::DataDir;
use crate::store::{now_secs, Store, PORT_MAX, PORT_MIN, SCHEMA_VERSION};
use frames::{Reader, Writer};
use station::{remove_database, remove_database_extras, send, snapshot_database};

const FORMAT: u32 = 1;
const MANIFEST: &str = "manifest.json";
const DATABASE: &str = "riarscast.db";
const MAX_MANIFEST: u64 = 4096;
const MAX_DATABASE: u64 = 16 * 1024 * 1024 * 1024;
/// scrypt with N = 2^18: about a second and 256 MiB.
const WORK_FACTOR: u8 = 18;
/// The most work a file may ask for when it is opened.
const MAX_WORK_FACTOR: u8 = 20;

/// The error while another backup is made or restored; the panel answers 409.
pub const BUSY: &str = "Another backup is in progress";

#[derive(Debug, Serialize, Deserialize)]
struct Manifest {
    format: u32,
    riarscast: String,
    created_at: i64,
}

/// What a backup holds, or what was restored.
#[derive(Debug, PartialEq, Eq)]
pub struct Summary {
    pub stations: usize,
    /// Where the state before a restore was kept.
    pub previous: Option<PathBuf>,
}

/// The passphrase as it is used, if it is good enough for a new backup.
pub fn check_passphrase(passphrase: &str) -> Result<String, String> {
    let passphrase = password::normalize(passphrase);
    password::check_policy("", &passphrase).map_err(|e| e.replace("password", "passphrase"))?;
    Ok(passphrase)
}

/// Write an encrypted backup to `out` while the stations run. `helper` is the riarscast
/// binary. Returns `out`, with everything in it.
pub fn create<W: Write>(data: &DataDir, helper: &Path, passphrase: &str, out: W) -> Result<(W, Summary), String> {
    let _lock = lock(&data.backup_lock())?.ok_or(BUSY)?;
    create_locked(data, helper, passphrase, out, &[])
}

/// `removed`: stations that only have their folder left, packed too and listed disabled.
fn create_locked<W: Write>(data: &DataDir, helper: &Path, passphrase: &str, out: W, removed: &[String]) -> Result<(W, Summary), String> {
    let snapshot = data.root().join(".backup.db");
    let result = write_backup(data, helper, passphrase, out, &snapshot, removed);
    let cleaned = remove_database(&snapshot);
    let made = result?;
    cleaned?;
    Ok(made)
}

fn write_backup<W: Write>(
    data: &DataDir,
    helper: &Path,
    passphrase: &str,
    out: W,
    snapshot: &Path,
    removed: &[String],
) -> Result<(W, Summary), String> {
    // Opening it brings an older schema up to date.
    drop(Store::open(&data.database().to_string_lossy())?);
    snapshot_database(&data.database(), snapshot)?;
    let slugs = {
        let conn = Connection::open(snapshot).map_err(|e| format!("Cannot open the copy of {DATABASE}: {e}"))?;
        forget_visitors(&conn)?;
        list_removed(&conn, removed)?;
        slugs(&conn)?
    };

    let mut recipient = age::scrypt::Recipient::new(SecretString::from(passphrase.to_string()));
    recipient.set_work_factor(WORK_FACTOR);
    let encryptor = age::Encryptor::with_recipients(std::iter::once(&recipient as &dyn age::Recipient))
        .map_err(|e| format!("Cannot encrypt: {e}"))?;
    let encrypted = encryptor.wrap_output(out).map_err(|e| format!("Cannot write: {e}"))?;
    let mut writer = Writer::new(BufWriter::with_capacity(64 * 1024, encrypted));

    let manifest = Manifest { format: FORMAT, riarscast: env!("CARGO_PKG_VERSION").to_string(), created_at: now_secs()? };
    let manifest = serde_json::to_vec(&manifest).map_err(|e| format!("Cannot write the manifest: {e}"))?;
    writer.entry(None, MANIFEST, manifest.len() as u64, &mut manifest.as_slice())?;
    send(&mut writer, DATABASE, snapshot)?;
    for slug in &slugs {
        let dir = data.station(slug)?;
        // One added but never started may have no folder yet.
        if std::fs::symlink_metadata(dir.path()).is_ok() {
            station::packed(helper, &dir, slug, &mut writer).map_err(|e| format!("Station {slug}: {e}"))?;
        }
    }
    let out = writer
        .finish()?
        .into_inner()
        .map_err(|e| format!("Cannot write: {e}"))?
        .finish()
        .map_err(|e| format!("Cannot write: {e}"))?;
    Ok((out, Summary { stations: slugs.len(), previous: None }))
}

/// Put back the backup in `input`. Nothing changes until all of it has been read and
/// checked. A data folder with users or stations is replaced only when `replace` is
/// set, and its state is first kept in a backup with the same passphrase.
pub fn restore(data: &DataDir, helper: &Path, passphrase: &str, input: impl Read, replace: bool) -> Result<Summary, String> {
    let _run = lock(&data.lock_file())?.ok_or("riarscast is running on this data folder: stop it first")?;
    let _backup = lock(&data.backup_lock())?.ok_or(BUSY)?;
    let in_use = in_use(data)?;
    if in_use && !replace {
        return Err("There are already users or stations here: add --replace to replace them".to_string());
    }
    let staging = data.root().join(".restore");
    remove_folder(&staging)?;
    create_private_dir(&staging)?;
    let result = restore_from(data, helper, &password::normalize(passphrase), input, in_use, replace, &staging);
    let cleaned = remove_folder(&staging);
    let summary = result?;
    cleaned?;
    Ok(summary)
}

fn restore_from(
    data: &DataDir,
    helper: &Path,
    passphrase: &str,
    input: impl Read,
    in_use: bool,
    replace: bool,
    staging: &Path,
) -> Result<Summary, String> {
    let database = staging.join(DATABASE);
    let slugs = read_backup(data, passphrase, input, staging, &database)?;
    let removed = only_on_disk(data, &slugs)?;
    if !removed.is_empty() && !replace {
        return Err(format!(
            "There are already files here of the stations {}: add --replace to replace them",
            removed.join(", ")
        ));
    }
    keep_station_users(data, &database)?;

    let keep = in_use || !removed.is_empty();
    let previous = keep.then(|| keep_current(data, helper, passphrase, &removed)).transpose()?;
    let half = |e: String| match &previous {
        Some(path) => format!("{e}. The restore is half done: run it again. The state before it is in {}", path.display()),
        None => format!("{e}. The restore is half done: run it again"),
    };
    for slug in &slugs {
        let place = || {
            let dir = data.station(slug)?;
            dir.create()?;
            dir.new_source_password()?;
            station::unpacked(helper, &dir, &staging.join("stations").join(slug))
        };
        place().map_err(|e| half(format!("Station {slug}: {e}")))?;
    }
    replace_database(&data.database(), &database).map_err(half)?;
    Ok(Summary { stations: slugs.len(), previous })
}

/// The stations of `slugs` whose folder is here although `riarscast.db` does not list
/// them: `station remove` keeps it, and the database may have been lost.
fn only_on_disk(data: &DataDir, slugs: &[String]) -> Result<Vec<String>, String> {
    let listed: HashSet<String> = if data.database().exists() {
        self::slugs(&Store::open(&data.database().to_string_lossy())?.conn)?.into_iter().collect()
    } else {
        HashSet::new()
    };
    let mut found = Vec::new();
    for slug in slugs.iter().filter(|slug| !listed.contains(*slug)) {
        if std::fs::symlink_metadata(data.station(slug)?.path()).is_ok() {
            found.push(slug.clone());
        }
    }
    Ok(found)
}

/// List `removed` in the copy of the database, disabled, so that a restore takes their files.
fn list_removed(conn: &Connection, removed: &[String]) -> Result<(), String> {
    for slug in removed {
        let added = conn
            .execute(
                "WITH RECURSIVE ports(p) AS (SELECT ?1 UNION ALL SELECT p + 1 FROM ports WHERE p < ?2) \
                 INSERT INTO stations (slug, name, lang, port, enabled, created_at) \
                 SELECT ?3, ?3, 'en', p, 0, ?4 FROM ports WHERE p NOT IN (SELECT port FROM stations) ORDER BY p LIMIT 1",
                params![PORT_MIN, PORT_MAX, slug, now_secs()?],
            )
            .map_err(|e| format!("Cannot list the station {slug} in the copy: {e}"))?;
        if added != 1 {
            return Err(format!("No free port for the station {slug}"));
        }
    }
    Ok(())
}

/// The state before a restore, in a backup of its own.
fn keep_current(data: &DataDir, helper: &Path, passphrase: &str, removed: &[String]) -> Result<PathBuf, String> {
    let path = data.root().join(format!("before-restore-{}.age", now_secs()?));
    let file = create_private(&path)?;
    let kept = create_locked(data, helper, passphrase, file, removed)
        .and_then(|(file, _)| file.sync_all().map_err(|e| format!("Cannot write {}: {e}", path.display())));
    match kept {
        Ok(()) => Ok(path),
        Err(e) => {
            let _ = std::fs::remove_file(&path);
            Err(format!(
                "Nothing was changed, because the current state cannot be kept: {e}. \
                 To restore without keeping it, use an empty --data-dir"
            ))
        }
    }
}

/// Decrypt and check the whole backup into `staging`; returns its stations.
fn read_backup(
    data: &DataDir,
    passphrase: &str,
    input: impl Read,
    staging: &Path,
    database: &Path,
) -> Result<Vec<String>, String> {
    let mut identity = age::scrypt::Identity::new(SecretString::from(passphrase.to_string()));
    identity.set_max_work_factor(MAX_WORK_FACTOR);
    let decryptor = age::Decryptor::new_buffered(BufReader::new(input)).map_err(|e| format!("This is not a backup: {e}"))?;
    let plain = decryptor.decrypt(std::iter::once(&identity as &dyn age::Identity)).map_err(|e| match e {
        age::DecryptError::DecryptionFailed | age::DecryptError::NoMatchingKeys | age::DecryptError::KeyDecryptionFailed => {
            "Wrong passphrase".to_string()
        }
        e => format!("Cannot open the backup: {e}"),
    })?;
    let mut reader = Reader::new(plain);
    let damaged = |e: String| format!("The backup is damaged: {e}");

    let header = reader.next_entry().map_err(damaged)?;
    if !header.is_some_and(|h| h.station.is_none() && h.name == MANIFEST && h.size <= MAX_MANIFEST) {
        return Err("This is not a RIARSCast backup".to_string());
    }
    let mut manifest = Vec::new();
    reader.content().read_to_end(&mut manifest).map_err(|e| damaged(e.to_string()))?;
    let manifest: Manifest = serde_json::from_slice(&manifest).map_err(|_| "This is not a RIARSCast backup".to_string())?;
    let newer = match (version(&manifest.riarscast), version(env!("CARGO_PKG_VERSION"))) {
        (Some(theirs), Some(ours)) => theirs > ours,
        _ => true,
    };
    if manifest.format != FORMAT || newer {
        return Err(format!(
            "The backup was made by RIARSCast {}, newer than this one ({})",
            manifest.riarscast.escape_debug(),
            env!("CARGO_PKG_VERSION")
        ));
    }

    let header = reader.next_entry().map_err(damaged)?;
    if !header.is_some_and(|h| h.station.is_none() && h.name == DATABASE && h.size <= MAX_DATABASE) {
        return Err(damaged(format!("{DATABASE} is missing")));
    }
    write_entry(&mut reader, database, DATABASE).map_err(damaged)?;
    let slugs = prepare_database(data, database)?;

    let mut seen: HashSet<(String, String)> = HashSet::new();
    while let Some(header) = reader.next_entry().map_err(damaged)? {
        // Only a slug of the list and a name of the closed list become a path.
        let slug = header
            .station
            .as_ref()
            .filter(|slug| slugs.contains(slug) && station::max_size(&header.name).is_some())
            .filter(|slug| seen.insert((slug.to_string(), header.name.clone())))
            .ok_or_else(|| damaged(format!("unexpected entry {}", header.name.escape_debug())))?;
        let folder = staging.join("stations").join(slug);
        create_private_dir(&folder)?;
        station::receive_file(&mut reader, &header, &folder.join(&header.name))
            .map_err(|e| damaged(format!("station {slug}: {e}")))?;
    }
    Ok(slugs)
}

/// Check the restored `riarscast.db`, bring it up to this schema and empty what must not
/// come back; returns its stations.
fn prepare_database(data: &DataDir, path: &Path) -> Result<Vec<String>, String> {
    check_database(path).map_err(|e| format!("The backup is damaged: {DATABASE}: {e}"))?;
    let version: i64 = Connection::open(path)
        .and_then(|conn| conn.query_row("PRAGMA user_version", [], |row| row.get(0)))
        .map_err(|e| format!("Cannot read the restored {DATABASE}: {e}"))?;
    if !(1..=SCHEMA_VERSION).contains(&version) {
        return Err(format!("The backup has schema version {version}; this riarscast knows 1 to {SCHEMA_VERSION}"));
    }
    let store = Store::open(&path.to_string_lossy())?;
    forget_visitors(&store.conn)?;
    let slugs = slugs(&store.conn)?;
    // `station` checks each slug.
    slugs.iter().try_for_each(|slug| data.station(slug).map(drop))?;
    Ok(slugs)
}

/// Sessions, known devices, sign-in delays, open invitations and API keys: neither kept in a
/// backup nor brought back by one.
fn forget_visitors(conn: &Connection) -> Result<(), String> {
    conn.execute_batch("DELETE FROM sessions; DELETE FROM devices; DELETE FROM login_delays; DELETE FROM invitations; \
         DELETE FROM api_key_stations; DELETE FROM api_keys; VACUUM;")
        .map_err(|e| format!("Cannot empty the sessions of the copy: {e}"))
}

fn slugs(conn: &Connection) -> Result<Vec<String>, String> {
    let mut stmt = conn.prepare("SELECT slug FROM stations ORDER BY id").map_err(|e| format!("Cannot read the stations: {e}"))?;
    let rows = stmt.query_map([], |row| row.get(0)).map_err(|e| format!("Cannot read the stations: {e}"))?;
    rows.collect::<Result<_, _>>().map_err(|e| format!("Cannot read a station: {e}"))
}

/// The system users in the restored database: a station known here keeps its own, as it
/// owns its folder; the others get the backup's when it is free, or a new one when they
/// start.
fn keep_station_users(data: &DataDir, restored: &Path) -> Result<(), String> {
    let why = |e: rusqlite::Error| format!("Cannot merge the station users: {e}");
    if !data.database().exists() {
        return Ok(());
    }
    let here = station_users(&Store::open(&data.database().to_string_lossy())?.conn).map_err(why)?;
    let mut store = Store::open(&restored.to_string_lossy())?;
    let theirs = station_users(&store.conn).map_err(why)?;
    let used: HashSet<i64> = here.values().copied().collect();
    let tx = store.conn.transaction().map_err(why)?;
    tx.execute("DELETE FROM station_uids", []).map_err(why)?;
    let free = theirs.iter().filter(|(slug, offset)| !here.contains_key(*slug) && !used.contains(offset));
    for (slug, offset) in here.iter().chain(free) {
        tx.execute("INSERT INTO station_uids (slug, uid_offset) VALUES (?1, ?2)", params![slug, offset]).map_err(why)?;
    }
    tx.commit().map_err(why)
}

fn station_users(conn: &Connection) -> rusqlite::Result<HashMap<String, i64>> {
    let mut stmt = conn.prepare("SELECT slug, uid_offset FROM station_uids")?;
    let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    rows.collect()
}

/// Whether this data folder has users or stations.
fn in_use(data: &DataDir) -> Result<bool, String> {
    if !data.database().exists() {
        return Ok(false);
    }
    Store::open(&data.database().to_string_lossy())?
        .conn
        .query_row("SELECT 1 FROM users UNION ALL SELECT 1 FROM stations LIMIT 1", [], |_| Ok(()))
        .optional()
        .map(|found| found.is_some())
        .map_err(|e| format!("Cannot read {DATABASE}: {e}"))
}

/// Put `new` in the place of `current`. The write-ahead logs are emptied first: one must
/// never be left next to another database.
fn replace_database(current: &Path, new: &Path) -> Result<(), String> {
    let empty_log = |path: &Path| -> Result<(), String> {
        let busy: i64 = Store::open(&path.to_string_lossy())?
            .conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))
            .map_err(|e| format!("Cannot close {}: {e}", path.display()))?;
        if busy == 0 {
            Ok(())
        } else {
            Err(format!("{} is in use", path.display()))
        }
    };
    empty_log(new)?;
    remove_database_extras(new)?;
    if current.exists() {
        empty_log(current)?;
    }
    remove_database_extras(current)?;
    std::fs::rename(new, current).map_err(|e| format!("Cannot replace {}: {e}", current.display()))
}

/// Write the current entry of `reader` to the new owner-only file `path`.
fn write_entry<R: Read>(reader: &mut Reader<R>, path: &Path, name: &str) -> Result<(), String> {
    let mut file = create_private(path)?;
    std::io::copy(&mut reader.content(), &mut file)
        .and_then(|_| file.sync_all())
        .map_err(|e| format!("Cannot write {name}: {e}"))
}

/// Whether SQLite finds the database sound. A station's may have been made to do harm:
/// this is what SQLite advises to do first with such a file.
fn check_database(path: &Path) -> Result<(), String> {
    let found: String = Connection::open(path)
        .and_then(|conn| {
            conn.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA cell_size_check=ON;")?;
            conn.query_row("PRAGMA quick_check(1)", [], |row| row.get(0))
        })
        .map_err(|e| e.to_string())?;
    if found == "ok" {
        Ok(())
    } else {
        Err(found)
    }
}

/// `major.minor.patch`, without what may follow a `-` or `+`.
fn version(text: &str) -> Option<(u64, u64, u64)> {
    let mut parts = text.split(['-', '+']).next()?.split('.').map(|part| part.parse().ok());
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

/// Lock the file at `path`, or `None` when another process holds it. It is owner-only: a
/// station's process that could open it could also lock it, and stop every backup.
pub(crate) fn lock(path: &Path) -> Result<Option<File>, String> {
    let mut options = std::fs::OpenOptions::new();
    options.create(true).truncate(false).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options
        .open(path)
        .map_err(|e| format!("Cannot open {}: {e}", path.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => Err(format!("Cannot lock {}: {e}", path.display())),
    }
}

/// A new file only its owner can read; never one that exists.
pub fn create_private(path: &Path) -> Result<File, String> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path).map_err(|e| format!("Cannot create {}: {e}", path.display()))
}

fn create_private_dir(path: &Path) -> Result<(), String> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path).map_err(|e| format!("Cannot create {}: {e}", path.display()))
}

fn remove_if_there(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("Cannot remove {}: {e}", path.display())),
        _ => Ok(()),
    }
}

fn remove_folder(path: &Path) -> Result<(), String> {
    match std::fs::remove_dir_all(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("Cannot remove {}: {e}", path.display())),
        _ => Ok(()),
    }
}
