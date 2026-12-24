//! Where RIARSCast keeps its files:
//!
//! ```text
//! <data>/riarscast.db                  the list of stations
//! <data>/icecast_secrets               Icecast's admin password and the auth secret (owner only)
//! <data>/stations/<slug>/              one folder per station
//!     riars_library.db, riars_*.json   riars-server's own files
//!     media/                           the station's music (its --media-root)
//!     riarscast_token                  the station's API token (owner only)
//!     icecast_source_password          the station's Icecast source password (owner only)
//!     riars-server.log                 the process output
//! ```

use std::io::Write;
use std::path::{Path, PathBuf};

use crate::station::validate_slug;

#[derive(Debug, Clone)]
pub struct DataDir {
    root: PathBuf,
}

impl DataDir {
    /// Create the folder if needed. On Unix it is made readable by its owner only.
    pub fn open(root: &Path) -> Result<Self, String> {
        std::fs::create_dir_all(root).map_err(|e| format!("Cannot create {}: {e}", root.display()))?;
        restrict_root(root)?;
        let stations = root.join("stations");
        std::fs::create_dir_all(&stations).map_err(|e| format!("Cannot create {}: {e}", stations.display()))?;
        restrict_root(&stations)?;
        let root = root.canonicalize().map_err(|e| format!("{}: {e}", root.display()))?;
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn database(&self) -> PathBuf {
        self.root.join("riarscast.db")
    }

    /// Held by `riarscast run`: one supervisor per data folder.
    pub fn lock_file(&self) -> PathBuf {
        self.root.join("riarscast.lock")
    }

    /// Held by `station import`: one at a time (docs/riarscast-2f.md).
    pub fn import_lock(&self) -> PathBuf {
        self.root.join("import.lock")
    }

    /// Held while a backup is made or restored: one at a time (docs/riarscast-2e.md).
    pub fn backup_lock(&self) -> PathBuf {
        self.root.join("backup.lock")
    }

    /// The key of the sign-in delays (docs/riarscast-1e.md): 32 random bytes, owner-only,
    /// made once. Made with `create_new`, so the console and the server never make two.
    pub fn login_key(&self) -> Result<[u8; 32], String> {
        let path = self.root.join("login.key");
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&path) {
            Ok(mut file) => {
                let mut key = [0u8; 32];
                getrandom::getrandom(&mut key).map_err(|e| format!("No random numbers: {e}"))?;
                file.write_all(&key)
                    .and_then(|_| file.sync_all())
                    .map_err(|e| format!("Cannot write {}: {e}", path.display()))?;
                Ok(key)
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                // Another process may be writing it right now.
                for _ in 0..20 {
                    let bytes = std::fs::read(&path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
                    if let Ok(key) = <[u8; 32]>::try_from(bytes.as_slice()) {
                        return Ok(key);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                Err(format!("{} is not 32 bytes long; delete it to make a new one", path.display()))
            }
            Err(e) => Err(format!("Cannot create {}: {e}", path.display())),
        }
    }

    /// The shared Icecast's admin password, relay password and auth secret.
    pub fn icecast_secrets(&self) -> PathBuf {
        self.root.join("icecast_secrets")
    }

    /// The station's folder. The slug is checked again here, so no path built from a
    /// slug can leave `<data>/stations`.
    ///
    /// What RIARSCast writes for a station (its token, its source password, the log of
    /// its riars-server) lives outside the station's folder, in `secrets/<slug>/` and
    /// `logs/`: a station that owns its folder could put links there (docs/riarscast-1f.md).
    pub fn station(&self, slug: &str) -> Result<StationDir, String> {
        validate_slug(slug)?;
        Ok(StationDir {
            dir: self.root.join("stations").join(slug),
            secrets: self.root.join("secrets").join(slug),
            log: self.root.join("logs").join(format!("{slug}.log")),
        })
    }
}

#[derive(Debug, Clone)]
pub struct StationDir {
    dir: PathBuf,
    secrets: PathBuf,
    log: PathBuf,
}

/// The files RIARSCast used to keep in the station's folder, before phase 1f.
const MOVED_SECRETS: [&str; 2] = ["riarscast_token", "icecast_source_password"];

impl StationDir {
    pub fn path(&self) -> &Path {
        &self.dir
    }

    pub fn library_db(&self) -> PathBuf {
        self.dir.join("riars_library.db")
    }

    pub fn media(&self) -> PathBuf {
        self.dir.join("media")
    }

    pub fn log(&self) -> PathBuf {
        self.log.clone()
    }

    fn token_path(&self) -> PathBuf {
        self.secrets.join("riarscast_token")
    }

    pub(crate) fn source_password_path(&self) -> PathBuf {
        self.secrets.join("icecast_source_password")
    }

    /// Create the folder, its media folder and RIARSCast's own folders for it, and move
    /// the secrets an older RIARSCast left in the station's folder.
    ///
    /// A folder already handed over to the station is not looked into: RIARSCast cannot.
    pub fn create(&self) -> Result<(), String> {
        if std::fs::symlink_metadata(&self.dir).is_err() {
            std::fs::create_dir_all(&self.dir).map_err(|e| format!("Cannot create {}: {e}", self.dir.display()))?;
        }
        if is_ours(&self.dir)? {
            restrict_to_owner(&self.dir)?;
            std::fs::create_dir_all(self.media())
                .map_err(|e| format!("Cannot create {}: {e}", self.media().display()))?;
            restrict_to_owner(&self.media())?;
            self.move_old_secrets()?;
        }
        self.private_dirs()
    }

    /// `secrets/<slug>/` and `logs/`, owner-only.
    fn private_dirs(&self) -> Result<(), String> {
        for dir in [&self.secrets, self.log.parent().unwrap_or(&self.secrets)] {
            std::fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
            restrict_to_owner(dir)?;
        }
        if let Some(secrets) = self.secrets.parent() {
            restrict_to_owner(secrets)?;
        }
        Ok(())
    }

    /// Move each old secret into `secrets/<slug>/`: only a plain file (never a link),
    /// only if the new one is missing, and only while RIARSCast owns the station's folder.
    fn move_old_secrets(&self) -> Result<(), String> {
        if !is_ours(&self.dir)? {
            return Ok(());
        }
        self.private_dirs()?;
        for name in MOVED_SECRETS {
            let old = self.dir.join(name);
            let new = self.secrets.join(name);
            let plain_file = std::fs::symlink_metadata(&old).is_ok_and(|m| m.file_type().is_file());
            if plain_file && std::fs::symlink_metadata(&new).is_err() {
                std::fs::rename(&old, &new)
                    .map_err(|e| format!("Cannot move {} to {}: {e}", old.display(), new.display()))?;
            }
        }
        Ok(())
    }

    /// Get the folder ready for a station that runs as `uid`:`gid` (docs/riarscast-1f.md):
    /// a folder RIARSCast owns is handed over, whole; one the station owns is left alone;
    /// one owned by anybody else is refused.
    #[cfg(unix)]
    pub fn hand_over(&self, uid: u32, gid: u32) -> Result<(), String> {
        use std::os::unix::fs::MetadataExt;
        self.create()?;
        let owner = std::fs::symlink_metadata(&self.dir)
            .map_err(|e| format!("Cannot read {}: {e}", self.dir.display()))?
            .uid();
        if owner == uid {
            return Ok(());
        }
        if owner != own_uid() {
            return Err(format!("{} belongs to uid {owner}, not to the station's uid {uid}", self.dir.display()));
        }
        chown_tree(&self.dir, uid, gid)
    }

    /// A new API token for the station, written owner-only. The supervisor makes one at
    /// every start: a token seen by whatever held the port while the station was down
    /// is worth nothing once it is back. It never leaves the server: RIARSCast passes it
    /// to riars-server in its environment.
    pub fn new_token(&self) -> Result<String, String> {
        let token = new_secret();
        write_private(&self.token_path(), token.as_bytes())?;
        Ok(token)
    }

    /// The token of the running station, without making one.
    pub fn read_token(&self) -> Option<String> {
        let token = std::fs::read_to_string(self.token_path()).ok()?;
        let token = token.trim();
        (token.len() >= 32).then(|| token.to_string())
    }

    /// The station's Icecast source password, generated (owner-only file) the first time.
    pub fn source_password(&self) -> Result<String, String> {
        read_or_create_secret(&self.source_password_path())
    }

    /// The source password if it was already made, without creating anything.
    pub fn read_source_password(&self) -> Option<String> {
        let password = std::fs::read_to_string(self.source_password_path()).ok()?;
        let password = password.trim();
        (password.len() >= 32).then(|| password.to_string())
    }

    /// Replace the source password with a fresh one, written owner-only.
    pub fn new_source_password(&self) -> Result<String, String> {
        let password = new_secret();
        write_private(&self.source_password_path(), password.as_bytes())?;
        Ok(password)
    }
}

/// Two v4 UUIDs: 244 random bits, 64 hex characters.
fn new_secret() -> String {
    format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple())
}

/// Read a secret file, or make one (owner-only) if it is missing or too short.
fn read_or_create_secret(path: &Path) -> Result<String, String> {
    if let Ok(secret) = std::fs::read_to_string(path) {
        let secret = secret.trim();
        if secret.len() >= 32 {
            return Ok(secret.to_string());
        }
    }
    let secret = new_secret();
    write_private(path, secret.as_bytes())?;
    Ok(secret)
}

/// Write a file only its owner can read, replacing any old one.
pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
    }
    let tmp = path.with_extension("tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&tmp).map_err(|e| format!("Cannot write {}: {e}", tmp.display()))?;
    file.write_all(bytes).and_then(|_| file.sync_all()).map_err(|e| format!("Cannot write {}: {e}", tmp.display()))?;
    drop(file);
    std::fs::rename(&tmp, path).map_err(|e| format!("Cannot write {}: {e}", path.display()))
}

#[cfg(unix)]
fn restrict_to_owner(dir: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
        .map_err(|e| format!("Cannot set the permissions of {}: {e}", dir.display()))
}

#[cfg(not(unix))]
fn restrict_to_owner(_dir: &Path) -> Result<(), String> {
    Ok(())
}

/// The data folder and `stations/`: owner-only, except that the 0711 of
/// `run --station-users` (cross, but not list or write) is kept.
#[cfg(unix)]
fn restrict_root(dir: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(dir).map_err(|e| format!("Cannot read {}: {e}", dir.display()))?.permissions().mode();
    if mode & 0o066 != 0 || mode & 0o700 != 0o700 {
        restrict_to_owner(dir)?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn restrict_root(_dir: &Path) -> Result<(), String> {
    Ok(())
}

#[cfg(unix)]
fn own_uid() -> u32 {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

/// Whether this process owns the path (always on systems without owners).
#[cfg(unix)]
fn is_ours(path: &Path) -> Result<bool, String> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::symlink_metadata(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    Ok(meta.uid() == own_uid())
}

#[cfg(not(unix))]
fn is_ours(_path: &Path) -> Result<bool, String> {
    Ok(true)
}

/// Give the whole tree to `uid`:`gid` without following links (`lchown`). Children go
/// first: once a folder is the station's (0700), RIARSCast can no longer read it.
#[cfg(unix)]
fn chown_tree(path: &Path, uid: u32, gid: u32) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    if meta.file_type().is_dir() {
        let entries = std::fs::read_dir(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
        for entry in entries {
            let entry = entry.map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
            chown_tree(&entry.path(), uid, gid)?;
        }
    }
    std::os::unix::fs::lchown(path, Some(uid), Some(gid))
        .map_err(|e| format!("Cannot give {} to uid {uid}: {e}", path.display()))
}

/// For `run --station-users` (docs/riarscast-1f.md): the stations may cross the data
/// folder and `stations/` to reach their own folder, but not list them; everything else
/// at the top of the data folder becomes owner-only. Links are left alone.
#[cfg(unix)]
pub fn open_to_station_users(root: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let set = |path: &Path, mode: u32| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
            .map_err(|e| format!("Cannot set the permissions of {}: {e}", path.display()))
    };
    let entries = std::fs::read_dir(root).map_err(|e| format!("Cannot read {}: {e}", root.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("Cannot read {}: {e}", root.display()))?;
        let path = entry.path();
        if entry.file_name() == "stations" {
            continue;
        }
        let kind = std::fs::symlink_metadata(&path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
        if kind.file_type().is_dir() {
            set(&path, 0o700)?;
        } else if kind.file_type().is_file() {
            set(&path, 0o600)?;
        }
    }
    set(&root.join("stations"), 0o711)?;
    set(root, 0o711)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("riarscast-paths-{name}-{}", std::process::id()))
    }

    #[test]
    fn station_folders_stay_inside_the_data_folder() {
        let root = temp_root("inside");
        let data = DataDir::open(&root).unwrap();
        for bad in ["..", "../x", "a/b", "a\\b", "", "Radio"] {
            assert!(data.station(bad).is_err(), "{bad}");
        }
        let station = data.station("radio-1").unwrap();
        assert!(station.path().starts_with(data.root().join("stations")));
        station.create().unwrap();
        assert!(station.media().is_dir());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn secrets_and_log_live_outside_the_station_folder() {
        let root = temp_root("outside");
        let data = DataDir::open(&root).unwrap();
        let station = data.station("radio-1").unwrap();
        station.create().unwrap();
        station.new_token().unwrap();
        station.source_password().unwrap();
        for path in [station.token_path(), station.source_password_path(), station.log()] {
            assert!(!path.starts_with(station.path()), "{}", path.display());
            assert!(path.starts_with(data.root()), "{}", path.display());
        }
        assert!(station.token_path().starts_with(data.root().join("secrets").join("radio-1")));
        assert_eq!(station.log(), data.root().join("logs").join("radio-1.log"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn old_secrets_are_moved_once() {
        let root = temp_root("move");
        let data = DataDir::open(&root).unwrap();
        let station = data.station("radio-1").unwrap();
        std::fs::create_dir_all(station.path()).unwrap();
        std::fs::write(station.path().join("riarscast_token"), "t".repeat(64)).unwrap();
        std::fs::write(station.path().join("icecast_source_password"), "p".repeat(64)).unwrap();
        station.create().unwrap();
        assert_eq!(station.read_token(), Some("t".repeat(64)));
        assert_eq!(station.read_source_password(), Some("p".repeat(64)));
        assert!(!station.path().join("riarscast_token").exists());
        // An old file that comes back later does not replace the moved one.
        std::fs::write(station.path().join("icecast_source_password"), "x".repeat(64)).unwrap();
        station.create().unwrap();
        assert_eq!(station.read_source_password(), Some("p".repeat(64)));
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_with_an_old_name_is_not_followed() {
        let root = temp_root("link");
        let data = DataDir::open(&root).unwrap();
        std::fs::write(data.root().join("icecast_secrets"), "admin=secret").unwrap();
        let station = data.station("radio-1").unwrap();
        std::fs::create_dir_all(station.path()).unwrap();
        std::os::unix::fs::symlink("../../icecast_secrets", station.path().join("riarscast_token")).unwrap();
        station.create().unwrap();
        assert_eq!(station.read_token(), None);
        assert!(std::fs::symlink_metadata(station.path().join("riarscast_token")).unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read_to_string(data.root().join("icecast_secrets")).unwrap(), "admin=secret");
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn station_users_can_cross_the_data_folder_and_nothing_more() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| std::fs::symlink_metadata(p).unwrap().permissions().mode() & 0o777;
        let root = temp_root("open");
        let data = DataDir::open(&root).unwrap();
        let station = data.station("radio-1").unwrap();
        station.create().unwrap();
        station.new_token().unwrap();
        let db = data.database();
        std::fs::write(&db, "").unwrap();
        std::fs::set_permissions(&db, std::fs::Permissions::from_mode(0o644)).unwrap();
        std::os::unix::fs::symlink("/etc/hostname", data.root().join("a-link")).unwrap();
        open_to_station_users(data.root()).unwrap();
        assert_eq!(mode(data.root()), 0o711);
        assert_eq!(mode(&data.root().join("stations")), 0o711);
        assert_eq!(mode(&db), 0o600);
        assert_eq!(mode(&data.root().join("secrets")), 0o700);
        assert_eq!(mode(&data.root().join("logs")), 0o700);
        assert_eq!(mode(station.path()), 0o700);
        // Opening the folder again (any command) keeps 0711; a looser mode is closed.
        DataDir::open(data.root()).unwrap();
        assert_eq!(mode(data.root()), 0o711);
        std::fs::set_permissions(data.root(), std::fs::Permissions::from_mode(0o755)).unwrap();
        DataDir::open(data.root()).unwrap();
        assert_eq!(mode(data.root()), 0o700);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn each_start_gets_a_new_token() {
        let root = temp_root("token");
        let data = DataDir::open(&root).unwrap();
        let station = data.station("radio-1").unwrap();
        station.create().unwrap();
        assert_eq!(station.read_token(), None, "reading never makes one");
        let token = station.new_token().unwrap();
        assert_eq!(token.len(), 64);
        assert_eq!(station.read_token().as_deref(), Some(token.as_str()));
        let next = station.new_token().unwrap();
        assert_ne!(next, token);
        assert_eq!(station.read_token(), Some(next));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(station.token_path()).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_source_password_is_made_once_and_kept() {
        let root = temp_root("source-password");
        let data = DataDir::open(&root).unwrap();
        let station = data.station("radio-1").unwrap();
        station.create().unwrap();
        let password = station.source_password().unwrap();
        assert_eq!(password.len(), 64);
        assert_eq!(station.source_password().unwrap(), password);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn read_source_password_never_creates() {
        let root = temp_root("read-source-password");
        let data = DataDir::open(&root).unwrap();
        let station = data.station("radio-1").unwrap();
        station.create().unwrap();
        assert!(station.read_source_password().is_none());
        assert!(!station.source_password_path().exists());
        let password = station.source_password().unwrap();
        assert_eq!(station.read_source_password(), Some(password));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn new_source_password_replaces_it() {
        let root = temp_root("new-source-password");
        let data = DataDir::open(&root).unwrap();
        let station = data.station("radio-1").unwrap();
        station.create().unwrap();
        let old = station.source_password().unwrap();
        let new = station.new_source_password().unwrap();
        assert_eq!(new.len(), 64);
        assert_ne!(new, old);
        assert_eq!(station.read_source_password(), Some(new));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_source_password_file_is_owner_only() {
        let root = temp_root("source-password-mode");
        let data = DataDir::open(&root).unwrap();
        let station = data.station("radio-1").unwrap();
        station.create().unwrap();
        station.source_password().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(station.source_password_path()).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(root);
    }
}
