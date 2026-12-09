//! Where RIARSCast keeps its files:
//!
//! ```text
//! <data>/riarscast.db                  the list of stations
//! <data>/stations/<slug>/              one folder per station
//!     riars_library.db, riars_*.json   riars-server's own files
//!     media/                           the station's music (its --media-root)
//!     riarscast_token                  the station's API token (owner only)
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

    /// Create the folder and its media folder.
    pub fn create(&self) -> Result<(), String> {
        std::fs::create_dir_all(self.media()).map_err(|e| format!("Cannot create {}: {e}", self.0.display()))?;
        restrict_to_owner(&self.0)?;
        restrict_to_owner(&self.media())
    }

    /// The station's API token, generated (owner-only file) the first time. It never
    /// leaves the server: RIARSCast passes it to riars-server in its environment.
    pub fn token(&self) -> Result<String, String> {
        let path = self.token_path();
        if let Ok(token) = std::fs::read_to_string(&path) {
            let token = token.trim();
            if token.len() >= 32 {
                return Ok(token.to_string());
            }
        }
        // Two v4 UUIDs: 244 random bits.
        let token = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
        write_private(&path, token.as_bytes())?;
        Ok(token)
    }
}

/// Write a file only its owner can read, replacing any old one.
fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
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
    fn the_token_is_made_once_and_kept() {
        let root = temp_root("token");
        let data = DataDir::open(&root).unwrap();
        let station = data.station("radio-1").unwrap();
        station.create().unwrap();
        let token = station.token().unwrap();
        assert_eq!(token.len(), 64);
        assert_eq!(station.token().unwrap(), token);
        assert_ne!(data.station("radio-2").map(|s| { s.create().unwrap(); s.token().unwrap() }).unwrap(), token);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(station.token_path()).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(root);
    }
}
