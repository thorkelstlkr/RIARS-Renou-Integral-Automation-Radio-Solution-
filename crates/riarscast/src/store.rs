//! The list of stations, in RIARSCast's own SQLite database (`riarscast.db`).

use rusqlite::{params, Connection, OptionalExtension};

use crate::station::{NewStation, Station};

/// The first and last port RIARSCast hands out to a station.
pub const PORT_MIN: u16 = 31100;
pub const PORT_MAX: u16 = 31999;

const SCHEMA: &str = "\
CREATE TABLE stations (
  id INTEGER PRIMARY KEY,
  slug TEXT NOT NULL UNIQUE,
  name TEXT NOT NULL,
  lang TEXT NOT NULL,
  port INTEGER NOT NULL UNIQUE CHECK (port BETWEEN 31100 AND 31999),
  enabled INTEGER NOT NULL DEFAULT 1,
  created_at INTEGER NOT NULL,
  start_request INTEGER NOT NULL DEFAULT 0
);";

pub struct Store {
    conn: Connection,
}

impl Store {
    /// Open or create the database at `path` (":memory:" in tests). Sets
    /// `PRAGMA foreign_keys=ON`, `journal_mode=WAL` (ignore failure on :memory:),
    /// creates the schema when `PRAGMA user_version` is 0 and sets it to 1.
    pub fn open(path: &str) -> Result<Self, String> {
        let conn = Connection::open(path).map_err(|e| format!("Cannot open {path}: {e}"))?;
        // The supervisor and the command line use the database at the same time.
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(|e| format!("Cannot configure {path}: {e}"))?;
        conn.execute_batch("PRAGMA foreign_keys=ON;")
            .map_err(|e| format!("Cannot configure {path}: {e}"))?;
        // WAL is meaningless (and may fail) on :memory:, so the result is ignored.
        let _ = conn.execute_batch("PRAGMA journal_mode=WAL;");

        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(|e| format!("Cannot read the schema version of {path}: {e}"))?;
        if version == 0 {
            conn.execute_batch(SCHEMA)
                .map_err(|e| format!("Cannot create the schema in {path}: {e}"))?;
            conn.execute_batch("PRAGMA user_version = 1;")
                .map_err(|e| format!("Cannot set the schema version of {path}: {e}"))?;
        }

        Ok(Self { conn })
    }

    /// Check `new` (NewStation::validate), then in ONE transaction: refuse when
    /// `max_stations` stations exist ("At most N stations"), refuse a duplicate slug
    /// ("Station \"x\" already exists"), take the lowest free port in PORT_MIN..=PORT_MAX
    /// ("No free port for a new station" when none), insert with enabled = true and
    /// created_at = now. Returns the new station.
    pub fn add(&mut self, new: &NewStation, max_stations: usize) -> Result<Station, String> {
        new.validate()?;

        let tx = self
            .conn
            .transaction()
            .map_err(|e| format!("Cannot start a transaction: {e}"))?;

        let count: i64 = tx
            .query_row("SELECT COUNT(*) FROM stations", [], |row| row.get(0))
            .map_err(|e| format!("Cannot count the stations: {e}"))?;
        if count as usize >= max_stations {
            return Err(format!("At most {max_stations} stations"));
        }

        let exists: Option<i64> = tx
            .query_row("SELECT id FROM stations WHERE slug = ?1", [&new.slug], |row| {
                row.get(0)
            })
            .optional()
            .map_err(|e| format!("Cannot look up station \"{}\": {e}", new.slug))?;
        if exists.is_some() {
            return Err(format!("Station \"{}\" already exists", new.slug));
        }

        let port = take_free_port(&tx)?;

        let created_at = now_secs()?;
        let name = new.name.trim();

        tx.execute(
            "INSERT INTO stations (slug, name, lang, port, enabled, created_at) \
             VALUES (?1, ?2, ?3, ?4, 1, ?5)",
            params![new.slug, name, new.lang, i64::from(port), created_at],
        )
        .map_err(|e| format!("Cannot insert station \"{}\": {e}", new.slug))?;
        let id = tx.last_insert_rowid();

        tx.commit().map_err(|e| format!("Cannot save the new station: {e}"))?;

        Ok(Station {
            id,
            slug: new.slug.clone(),
            name: name.to_string(),
            lang: new.lang.clone(),
            port,
            enabled: true,
            created_at,
            start_request: 0,
        })
    }

    /// All stations, by slug.
    pub fn list(&self) -> Result<Vec<Station>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, slug, name, lang, port, enabled, created_at, start_request \
                 FROM stations ORDER BY slug",
            )
            .map_err(|e| format!("Cannot list the stations: {e}"))?;
        let rows = stmt
            .query_map([], row_to_station)
            .map_err(|e| format!("Cannot list the stations: {e}"))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Cannot read a station: {e}"))
    }

    /// None when there is no such station.
    pub fn get(&self, slug: &str) -> Result<Option<Station>, String> {
        self.conn
            .query_row(
                "SELECT id, slug, name, lang, port, enabled, created_at, start_request \
                 FROM stations WHERE slug = ?1",
                [slug],
                row_to_station,
            )
            .optional()
            .map_err(|e| format!("Cannot read station \"{slug}\": {e}"))
    }

    /// Error "No station \"x\"" when it does not exist. Enabling also bumps
    /// `start_request`, so a station the supervisor gave up on starts again.
    pub fn set_enabled(&self, slug: &str, enabled: bool) -> Result<(), String> {
        let changed = self
            .conn
            .execute(
                "UPDATE stations SET enabled = ?1, start_request = start_request + ?1 WHERE slug = ?2",
                params![i64::from(enabled), slug],
            )
            .map_err(|e| format!("Cannot update station \"{slug}\": {e}"))?;
        if changed == 0 {
            return Err(format!("No station \"{slug}\""));
        }
        Ok(())
    }

    /// Ask the supervisor to restart a running station (after its source password
    /// changed), without enabling a disabled one. Error "No station \"x\"" when it does not exist.
    pub fn request_restart(&self, slug: &str) -> Result<(), String> {
        let changed = self
            .conn
            .execute("UPDATE stations SET start_request = start_request + 1 WHERE slug = ?1", [slug])
            .map_err(|e| format!("Cannot update station \"{slug}\": {e}"))?;
        if changed == 0 {
            return Err(format!("No station \"{slug}\""));
        }
        Ok(())
    }

    /// Error "No station \"x\"" when it does not exist. Only the row: files are not touched.
    pub fn remove(&self, slug: &str) -> Result<(), String> {
        let changed = self
            .conn
            .execute("DELETE FROM stations WHERE slug = ?1", [slug])
            .map_err(|e| format!("Cannot remove station \"{slug}\": {e}"))?;
        if changed == 0 {
            return Err(format!("No station \"{slug}\""));
        }
        Ok(())
    }
}

/// The lowest port in PORT_MIN..=PORT_MAX no station uses.
fn take_free_port(tx: &rusqlite::Transaction<'_>) -> Result<u16, String> {
    let mut stmt = tx
        .prepare("SELECT port FROM stations")
        .map_err(|e| format!("Cannot read the used ports: {e}"))?;
    let used = stmt
        .query_map([], |row| row.get::<_, i64>(0))
        .map_err(|e| format!("Cannot read the used ports: {e}"))?
        .collect::<Result<Vec<i64>, _>>()
        .map_err(|e| format!("Cannot read a used port: {e}"))?;
    drop(stmt);

    (PORT_MIN..=PORT_MAX)
        .find(|port| !used.contains(&i64::from(*port)))
        .ok_or_else(|| "No free port for a new station".to_string())
}

fn row_to_station(row: &rusqlite::Row<'_>) -> rusqlite::Result<Station> {
    Ok(Station {
        id: row.get(0)?,
        slug: row.get(1)?,
        name: row.get(2)?,
        lang: row.get(3)?,
        port: row.get::<_, i64>(4)? as u16,
        enabled: row.get::<_, i64>(5)? != 0,
        created_at: row.get(6)?,
        start_request: row.get(7)?,
    })
}

fn now_secs() -> Result<i64, String> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .map_err(|e| format!("The system clock is before 1970: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new_station(slug: &str) -> NewStation {
        NewStation {
            slug: slug.to_string(),
            name: format!("Station {slug}"),
            lang: "en".to_string(),
        }
    }

    #[test]
    fn adding_two_stations_takes_the_lowest_ports() {
        let mut store = Store::open(":memory:").unwrap();
        let first = store.add(&new_station("aa"), 10).unwrap();
        let second = store.add(&new_station("bb"), 10).unwrap();
        assert_eq!(first.port, PORT_MIN);
        assert_eq!(second.port, PORT_MIN + 1);
        assert!(first.enabled);
        assert!(second.enabled);
        assert_eq!(first.id, 1);
        assert_eq!(second.id, 2);
    }

    #[test]
    fn a_duplicate_slug_is_refused() {
        let mut store = Store::open(":memory:").unwrap();
        store.add(&new_station("aa"), 10).unwrap();
        let err = store.add(&new_station("aa"), 10).unwrap_err();
        assert_eq!(err, "Station \"aa\" already exists");
    }

    #[test]
    fn an_invalid_slug_is_refused() {
        let mut store = Store::open(":memory:").unwrap();
        let bad = NewStation {
            slug: "Bad".to_string(),
            name: "Renou".to_string(),
            lang: "en".to_string(),
        };
        assert!(store.add(&bad, 10).is_err());
    }

    #[test]
    fn the_maximum_is_enforced() {
        let mut store = Store::open(":memory:").unwrap();
        store.add(&new_station("aa"), 2).unwrap();
        store.add(&new_station("bb"), 2).unwrap();
        let err = store.add(&new_station("cc"), 2).unwrap_err();
        assert_eq!(err, "At most 2 stations");
    }

    #[test]
    fn a_removed_port_is_reused() {
        let mut store = Store::open(":memory:").unwrap();
        store.add(&new_station("aa"), 10).unwrap();
        store.add(&new_station("bb"), 10).unwrap();
        store.remove("aa").unwrap();
        let third = store.add(&new_station("cc"), 10).unwrap();
        assert_eq!(third.port, PORT_MIN);
    }

    #[test]
    fn enabled_round_trips() {
        let mut store = Store::open(":memory:").unwrap();
        store.add(&new_station("aa"), 10).unwrap();
        store.set_enabled("aa", false).unwrap();
        assert!(!store.get("aa").unwrap().unwrap().enabled);
        store.set_enabled("aa", true).unwrap();
        assert!(store.get("aa").unwrap().unwrap().enabled);
    }

    #[test]
    fn every_enable_asks_for_a_fresh_start() {
        let mut store = Store::open(":memory:").unwrap();
        assert_eq!(store.add(&new_station("aa"), 10).unwrap().start_request, 0);
        store.set_enabled("aa", false).unwrap();
        assert_eq!(store.get("aa").unwrap().unwrap().start_request, 0);
        // Also when it already was enabled: that is how a failed station is restarted.
        store.set_enabled("aa", true).unwrap();
        store.set_enabled("aa", true).unwrap();
        assert_eq!(store.get("aa").unwrap().unwrap().start_request, 2);
    }

    #[test]
    fn a_restart_request_keeps_the_station_disabled() {
        let mut store = Store::open(":memory:").unwrap();
        store.add(&new_station("aa"), 10).unwrap();
        store.set_enabled("aa", false).unwrap();
        store.request_restart("aa").unwrap();
        let station = store.get("aa").unwrap().unwrap();
        assert!(!station.enabled);
        assert_eq!(station.start_request, 1);
        assert_eq!(store.request_restart("bb").unwrap_err(), "No station \"bb\"");
    }

    #[test]
    fn a_missing_station_errors() {
        let store = Store::open(":memory:").unwrap();
        assert!(store.get("aa").unwrap().is_none());
        assert_eq!(store.set_enabled("aa", false).unwrap_err(), "No station \"aa\"");
        assert_eq!(store.remove("aa").unwrap_err(), "No station \"aa\"");
    }

    #[test]
    fn the_list_is_sorted_by_slug() {
        let mut store = Store::open(":memory:").unwrap();
        store.add(&new_station("bb"), 10).unwrap();
        store.add(&new_station("aa"), 10).unwrap();
        let slugs: Vec<String> = store.list().unwrap().into_iter().map(|s| s.slug).collect();
        assert_eq!(slugs, vec!["aa", "bb"]);
    }

    #[test]
    fn the_name_is_stored_trimmed() {
        let mut store = Store::open(":memory:").unwrap();
        let new = NewStation {
            slug: "aa".to_string(),
            name: "  Ràdio Renou  ".to_string(),
            lang: "ca".to_string(),
        };
        let added = store.add(&new, 10).unwrap();
        assert_eq!(added.name, "Ràdio Renou");
        assert_eq!(store.get("aa").unwrap().unwrap().name, "Ràdio Renou");
    }

    #[test]
    fn reopening_a_file_database_keeps_the_rows() {
        use std::time::{SystemTime, UNIX_EPOCH};

        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "riarscast-store-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("riarscast.db");
        let path = path.to_str().unwrap().to_string();

        {
            let mut store = Store::open(&path).unwrap();
            store.add(&new_station("aa"), 10).unwrap();
            store.add(&new_station("bb"), 10).unwrap();
        }

        {
            let store = Store::open(&path).unwrap();
            let slugs: Vec<String> = store.list().unwrap().into_iter().map(|s| s.slug).collect();
            assert_eq!(slugs, vec!["aa", "bb"]);
            assert_eq!(store.get("aa").unwrap().unwrap().port, PORT_MIN);
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
