//! Backups and restores with the real binary (docs/riarscast-2e.md), which packs and
//! unpacks each station in a process of its own.

use std::io::Read;
use std::path::{Path, PathBuf};

use age::secrecy::SecretString;
use riarscast::accounts::users::NewUser;
use riarscast::backup::{self, check_passphrase, create, Summary};
use riarscast::paths::DataDir;
use riarscast::station::NewStation;
use riarscast::store::Store;
use rusqlite::Connection;

const PASSPHRASE: &str = "quiet harbour violet trumpet";
const SECRET: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn folder(name: &str) -> (Folder, DataDir) {
    let root = std::env::temp_dir().join(format!("riarscast-backup-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let data = DataDir::open(&root).unwrap();
    (Folder(root), data)
}

fn helper() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_riarscast"))
}

/// The tests run side by side and start processes: on Unix one that is just starting holds
/// for an instant the locks another test had open. A lock really held stays held.
fn restore(data: &DataDir, helper: &Path, passphrase: &str, input: &[u8], replace: bool) -> Result<Summary, String> {
    let mut tries = 0;
    loop {
        let result = backup::restore(data, helper, passphrase, input, replace);
        match &result {
            Err(e) if tries < 20 && (e.contains("is running") || e.contains("Another backup")) => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            _ => return result,
        }
    }
}

fn open(data: &DataDir) -> Store {
    Store::open(&data.database().to_string_lossy()).unwrap()
}

fn query<T: rusqlite::types::FromSql>(db: &Path, sql: &str) -> T {
    Connection::open(db).unwrap().query_row(sql, [], |row| row.get(0)).unwrap()
}

fn add_station(data: &DataDir, slug: &str) {
    open(data).add(&NewStation { slug: slug.into(), name: slug.into(), lang: "en".into() }, 20).unwrap();
    data.station(slug).unwrap().create().unwrap();
}

/// A user, the station `uno` with everything riars-server keeps, and `dos`, never started.
fn fill(data: &DataDir) {
    let user = NewUser {
        username: "ana".into(),
        password_hash: "hash-of-ana".into(),
        is_admin: true,
        totp_secret: Some(SECRET.into()),
        totp_step: 0,
        recovery_hashes: vec![],
    };
    open(data).create_user(&user, 0).unwrap();
    add_station(data, "uno");
    add_station(data, "dos");
    Connection::open(data.database())
        .unwrap()
        .execute_batch("INSERT INTO sessions (id_hash, user_id, pending_totp, csrf_token, created_at, last_seen) VALUES ('session-of-ana', 1, 0, 'c', 0, 0); \
             INSERT INTO api_keys (user_id, name, secret_hash, created_at, expires_at) VALUES (1, 'k', 'key-of-ana', 0, 9000000000); \
             INSERT INTO api_key_stations (key_id, station_id) VALUES (1, 1)")
        .unwrap();
    let dir = data.station("uno").unwrap().path().to_path_buf();
    library(&dir.join("riars_library.db"), "song");
    std::fs::write(dir.join("riars_session.json"), r#"{"position_ms":7,"stream":{"password":"mount-password"}}"#).unwrap();
    std::fs::write(dir.join("riars_schedule.json"), "[1]").unwrap();
    std::fs::write(dir.join("riars_api_token"), "token-of-uno").unwrap();
    std::fs::write(dir.join("media").join("song.mp3"), "music-of-uno").unwrap();
}

fn library(path: &Path, title: &str) {
    let conn = Connection::open(path).unwrap();
    conn.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE IF NOT EXISTS tracks (title TEXT); DELETE FROM tracks;").unwrap();
    conn.execute("INSERT INTO tracks VALUES (?1)", [title]).unwrap();
}

fn backup(data: &DataDir) -> Vec<u8> {
    create(data, helper(), PASSPHRASE, Vec::new()).unwrap().0
}

fn open_age(bytes: &[u8]) -> Vec<u8> {
    let identity = age::scrypt::Identity::new(SecretString::from(PASSPHRASE.to_string()));
    let mut plain = Vec::new();
    let decryptor = age::Decryptor::new(bytes).unwrap();
    decryptor.decrypt(std::iter::once(&identity as &dyn age::Identity)).unwrap().read_to_end(&mut plain).unwrap();
    plain
}

fn seal(plain: &[u8]) -> Vec<u8> {
    let mut recipient = age::scrypt::Recipient::new(SecretString::from(PASSPHRASE.to_string()));
    recipient.set_work_factor(4);
    let encryptor = age::Encryptor::with_recipients(std::iter::once(&recipient as &dyn age::Recipient)).unwrap();
    let mut out = encryptor.wrap_output(Vec::new()).unwrap();
    std::io::Write::write_all(&mut out, plain).unwrap();
    out.finish().unwrap()
}

fn has(bytes: &[u8], text: &str) -> bool {
    bytes.windows(text.len()).any(|w| w == text.as_bytes())
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

#[test]
fn a_backup_made_while_in_use_restores_in_an_empty_folder() {
    let (_a, from) = folder("from");
    fill(&from);
    let dir = from.station("uno").unwrap().path().to_path_buf();
    // riars-server has it open, with a song only in its write-ahead log.
    let live = Connection::open(dir.join("riars_library.db")).unwrap();
    live.execute_batch("PRAGMA wal_autocheckpoint=0; INSERT INTO tracks VALUES ('second'); DELETE FROM tracks WHERE title = 'song';").unwrap();
    let bytes = backup(&from);
    drop(live);

    // Nothing readable without the passphrase, and inside none of the secrets.
    for text in ["hash-of-ana", "riars_library.db", "second"] {
        assert!(!has(&bytes, text), "{text}");
    }
    let plain = open_age(&bytes);
    for text in ["hash-of-ana", SECRET, "second", "riars_schedule.json"] {
        assert!(has(&plain, text), "{text}");
    }
    for text in ["mount-password", "session-of-ana", "token-of-uno", "music-of-uno"] {
        assert!(!has(&plain, text), "{text}");
    }
    assert!(!names(from.root()).iter().any(|n| n.starts_with(".backup")), "{:?}", names(from.root()));
    assert!(!names(&dir).iter().any(|n| n.starts_with('.')), "{:?}", names(&dir));

    let (_b, to) = folder("to");
    let done = restore(&to, helper(), PASSPHRASE, bytes.as_slice(), false).unwrap();
    assert_eq!((done.stations, done.previous), (2, None));
    assert_eq!(open(&to).get_user("ana").unwrap().unwrap().password_hash, "hash-of-ana");
    for table in ["sessions", "api_keys", "api_key_stations"] {
        assert_eq!(query::<i64>(&to.database(), &format!("SELECT COUNT(*) FROM {table}")), 0, "{table}");
    }
    let uno = to.station("uno").unwrap();
    assert_eq!(query::<String>(&uno.library_db(), "SELECT group_concat(title) FROM tracks"), "second");
    let session = std::fs::read_to_string(uno.path().join("riars_session.json")).unwrap();
    assert_eq!(session, r#"{"position_ms":7}"#);
    assert_eq!(std::fs::read_to_string(uno.path().join("riars_schedule.json")).unwrap(), "[1]");
    assert!(uno.read_source_password().is_some());
    assert!(to.station("dos").unwrap().media().is_dir());
    assert!(!to.root().join(".restore").exists());
}

#[test]
fn a_restore_over_other_data_needs_replace_keeps_the_music_and_the_old_state() {
    let (_a, data) = folder("replace");
    fill(&data);
    let dir = data.station("uno").unwrap();
    assert_eq!(open(&data).station_uid_offset("uno").unwrap(), 0);
    let bytes = backup(&data);

    let old_password = dir.source_password().unwrap();
    library(&dir.library_db(), "later");
    std::fs::write(dir.path().join("riars_rds.json"), "{}").unwrap();
    add_station(&data, "tres");
    Connection::open(data.database()).unwrap().execute_batch("UPDATE station_uids SET uid_offset = 5; INSERT INTO station_uids VALUES ('tres', 0)").unwrap();

    let err = restore(&data, helper(), PASSPHRASE, bytes.as_slice(), false).unwrap_err();
    assert!(err.contains("--replace"), "{err}");
    assert_eq!(query::<String>(&dir.library_db(), "SELECT title FROM tracks"), "later");

    let done = restore(&data, helper(), PASSPHRASE, bytes.as_slice(), true).unwrap();
    assert_eq!(query::<String>(&dir.library_db(), "SELECT title FROM tracks"), "song");
    assert!(!dir.path().join("riars_rds.json").exists(), "the backup had no RDS settings");
    assert_eq!(std::fs::read_to_string(dir.media().join("song.mp3")).unwrap(), "music-of-uno");
    assert_ne!(dir.source_password().unwrap(), old_password);
    let mut store = open(&data);
    assert!(store.get("tres").unwrap().is_none());
    assert!(data.station("tres").unwrap().path().is_dir());
    // Who owns a folder here goes on owning it.
    assert_eq!(store.station_uid_offset("uno").unwrap(), 5);
    assert_eq!(store.station_uid_offset("tres").unwrap(), 0);
    drop(store);

    let previous = std::fs::read(done.previous.unwrap()).unwrap();
    restore(&data, helper(), PASSPHRASE, previous.as_slice(), true).unwrap();
    assert!(open(&data).get("tres").unwrap().is_some());
    assert_eq!(query::<String>(&dir.library_db(), "SELECT title FROM tracks"), "later");
}

#[test]
fn a_station_that_only_has_its_folder_left_is_kept_before_a_restore() {
    let (_a, data) = folder("removed");
    fill(&data);
    let bytes = backup(&data);
    let dir = data.station("uno").unwrap();
    library(&dir.library_db(), "later");
    // The database is lost and the folders are not.
    std::fs::remove_file(data.database()).unwrap();
    for extra in ["riarscast.db-wal", "riarscast.db-shm"] {
        let _ = std::fs::remove_file(data.root().join(extra));
    }

    let err = restore(&data, helper(), PASSPHRASE, bytes.as_slice(), false).unwrap_err();
    assert!(err.contains("uno") && err.contains("--replace"), "{err}");
    assert_eq!(query::<String>(&dir.library_db(), "SELECT title FROM tracks"), "later");

    let done = restore(&data, helper(), PASSPHRASE, bytes.as_slice(), true).unwrap();
    assert_eq!(query::<String>(&dir.library_db(), "SELECT title FROM tracks"), "song");
    let previous = std::fs::read(done.previous.unwrap()).unwrap();
    restore(&data, helper(), PASSPHRASE, previous.as_slice(), true).unwrap();
    assert_eq!(query::<String>(&dir.library_db(), "SELECT title FROM tracks"), "later");
    let uno = open(&data).get("uno").unwrap().unwrap();
    assert!(!uno.enabled);
}

#[test]
fn a_bad_backup_changes_nothing() {
    let (_a, from) = folder("good");
    fill(&from);
    let bytes = backup(&from);
    let plain = open_age(&bytes);

    let (_b, to) = folder("bad");
    let refused = |bytes: &[u8], passphrase: &str, why: &str| {
        let err = restore(&to, helper(), passphrase, bytes, false).unwrap_err();
        assert!(err.contains(why), "{err:?} has no {why:?}");
        assert!(!to.database().exists());
        assert!(names(&to.root().join("stations")).is_empty());
        assert!(!to.root().join(".restore").exists());
    };
    refused(&bytes, "another passphrase altogether", "Wrong passphrase");
    refused(b"not a backup at all", PASSPHRASE, "This is not a backup");
    refused(&bytes[..bytes.len() - 1], PASSPHRASE, "damaged");
    let mut flipped = bytes.clone();
    let middle = flipped.len() / 2;
    flipped[middle] ^= 1;
    refused(&flipped, PASSPHRASE, "damaged");
    refused(&seal(b"hello"), PASSPHRASE, "damaged");
    refused(&seal(&plain[..plain.len() - 3]), PASSPHRASE, "damaged");

    // Entries no backup has, in place of the last one that is right.
    let swap = |from: &str, to: &str| {
        assert_eq!(from.len(), to.len());
        let at = plain.windows(from.len()).rposition(|w| w == from.as_bytes()).unwrap();
        let mut changed = plain.clone();
        changed[at..at + to.len()].copy_from_slice(to.as_bytes());
        seal(&changed)
    };
    refused(&swap("riars_schedule.json", "../riars_sched.json"), PASSPHRASE, "unexpected entry");
    refused(&swap(r#""uno","name":"riars_schedule"#, r#""dxs","name":"riars_schedule"#), PASSPHRASE, "unexpected entry");
    refused(&swap(r#""uno","name":"riars_schedule"#, r#""...","name":"riars_schedule"#), PASSPHRASE, "unexpected entry");
    refused(&swap("[1]", "[1}"), PASSPHRASE, "not valid JSON");
    let own = format!(r#""riarscast":"{}""#, env!("CARGO_PKG_VERSION"));
    let newer = format!(r#""riarscast":"9{}""#, &env!("CARGO_PKG_VERSION")[1..]);
    refused(&swap(&own, &newer), PASSPHRASE, "newer than this one");
}

#[test]
fn nothing_is_restored_under_a_running_riarscast_or_station() {
    let (_a, data) = folder("running");
    fill(&data);
    let bytes = backup(&data);
    let lock = std::fs::File::create(data.lock_file()).unwrap();
    lock.try_lock().unwrap();
    let err = restore(&data, helper(), PASSPHRASE, bytes.as_slice(), true).unwrap_err();
    assert!(err.contains("stop it first"), "{err}");
    drop(lock);

    let lock = std::fs::File::create(data.backup_lock()).unwrap();
    lock.try_lock().unwrap();
    assert_eq!(create(&data, helper(), PASSPHRASE, Vec::new()).unwrap_err(), riarscast::backup::BUSY);
    drop(lock);

    let lock = std::fs::File::create(data.station("uno").unwrap().path().join("riars.lock")).unwrap();
    lock.try_lock().unwrap();
    let err = restore(&data, helper(), PASSPHRASE, bytes.as_slice(), true).unwrap_err();
    assert!(err.contains("Station uno: its riars-server is still running"), "{err}");
    drop(lock);
    restore(&data, helper(), PASSPHRASE, bytes.as_slice(), true).unwrap();
}

#[test]
fn a_broken_library_fails_the_backup_and_says_which() {
    let (_a, data) = folder("broken");
    fill(&data);
    std::fs::write(data.station("dos").unwrap().library_db(), "not a database, but long enough to look at".repeat(50)).unwrap();
    let err = create(&data, helper(), PASSPHRASE, Vec::new()).unwrap_err();
    assert!(err.starts_with("Station dos: Cannot copy riars_library.db"), "{err}");
    assert!(!data.station("dos").unwrap().path().join(".riarscast-backup.db").exists());
}

#[test]
fn weak_passphrases_are_refused() {
    for weak in ["", "short", "password1234", "aaaaaaaaaaaaaaaa"] {
        assert!(check_passphrase(weak).is_err(), "{weak}");
    }
    assert_eq!(check_passphrase(PASSPHRASE).unwrap(), PASSPHRASE);
}
