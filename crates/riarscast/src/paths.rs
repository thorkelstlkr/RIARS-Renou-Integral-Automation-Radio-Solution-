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
        restrict_to_owner(root)?;
        let stations = root.join("stations");
        std::fs::create_dir_all(&stations).map_err(|e| format!("Cannot create {}: {e}", stations.display()))?;
        restrict_to_owner(&stations)?;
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

    /// The shared Icecast's admin password, relay password and auth secret.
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

    pub fn icecast_secrets(&self) -> PathBuf {
        self.root.join("icecast_secrets")
    }

    /// The station's folder. The slug is checked again here, so no path built from a
    /// slug can leave `<data>/stations`.
    pub fn station(&self, slug: &str) -> Result<StationDir, String> {
        validate_slug(slug)?;
        Ok(StationDir(self.root.join("stations").join(slug)))
    }
}

#[derive(Debug, Clone)]
pub struct StationDir(PathBuf);

impl StationDir {
    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn library_db(&self) -> PathBuf {
        self.0.join("riars_library.db")
    }

    pub fn media(&self) -> PathBuf {
        self.0.join("media")
    }

    pub fn log(&self) -> PathBuf {
        self.0.join("riars-server.log")
    }

    fn token_path(&self) -> PathBuf {
        self.0.join("riarscast_token")
    }

    fn source_password_path(&self) -> PathBuf {
        self.0.join("icecast_source_password")
    }

    /// Create the folder and its media folder.
    pub fn create(&self) -> Result<(), String> {
        std::fs::create_dir_all(self.media()).map_err(|e| format!("Cannot create {}: {e}", self.0.display()))?;
        restrict_to_owner(&self.0)?;
        restrict_to_owner(&self.media())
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
