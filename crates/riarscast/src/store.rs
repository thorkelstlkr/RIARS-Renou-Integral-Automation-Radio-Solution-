//! The list of stations, in RIARSCast's own SQLite database (`riarscast.db`).

pub mod dashboard;
pub mod listeners;
pub mod plays;
pub mod rds;
pub mod relays;
pub mod stats;
pub mod streams;
pub mod pages;
pub mod podcasts;
pub mod webhooks;

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};

use crate::station::{NewStation, Station};

/// The first and last port RIARSCast hands out to a station.
pub const PORT_MIN: u16 = 31100;
pub const PORT_MAX: u16 = 31999;

/// The schema this build knows; `open` brings older databases up to it.
pub const SCHEMA_VERSION: i64 = 24;

/// Accounts (docs/riarscast-1c.md). `is_admin` is the global administrator; roles per
/// station come in schema 3.
const SCHEMA_2: &str = "\
CREATE TABLE users (
  id INTEGER PRIMARY KEY,
  username TEXT NOT NULL UNIQUE,
  password_hash TEXT NOT NULL,
  is_admin INTEGER NOT NULL DEFAULT 0,
  totp_secret TEXT,
  totp_last_step INTEGER NOT NULL DEFAULT 0,
  failed_logins INTEGER NOT NULL DEFAULT 0,
  next_login_at INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL,
  CHECK (is_admin = 0 OR totp_secret IS NOT NULL)
);
CREATE TABLE recovery_codes (
  user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  code_hash TEXT NOT NULL,
  PRIMARY KEY (user_id, code_hash)
);
CREATE TABLE sessions (
  id_hash TEXT PRIMARY KEY,
  user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  pending_totp INTEGER NOT NULL,
  csrf_token TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  last_seen INTEGER NOT NULL
);";

/// Roles per station, and TOTP for every user (docs/riarscast-1d.md). SQLite cannot
/// add a CHECK to an existing table: the triggers do the same.
const SCHEMA_3: &str = "\
CREATE TABLE station_roles (
  user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  station_id INTEGER NOT NULL REFERENCES stations(id) ON DELETE CASCADE,
  role TEXT NOT NULL CHECK (role IN ('manager', 'viewer')),
  PRIMARY KEY (user_id, station_id)
);
CREATE INDEX station_roles_station ON station_roles(station_id);
CREATE TRIGGER users_need_totp_insert BEFORE INSERT ON users
  WHEN NEW.totp_secret IS NULL BEGIN SELECT RAISE(ABORT, 'every user needs TOTP'); END;
CREATE TRIGGER users_need_totp_update BEFORE UPDATE OF totp_secret ON users
  WHEN NEW.totp_secret IS NULL BEGIN SELECT RAISE(ABORT, 'every user needs TOTP'); END;";

/// Sessions, known devices and the sign-in delays (docs/riarscast-1e.md).
const SCHEMA_4: &str = "\
ALTER TABLE sessions ADD COLUMN totp_failures INTEGER NOT NULL DEFAULT 0;
ALTER TABLE sessions ADD COLUMN bucket TEXT NOT NULL DEFAULT '';
ALTER TABLE sessions ADD COLUMN by_device INTEGER NOT NULL DEFAULT 0;
CREATE INDEX sessions_user ON sessions(user_id);
CREATE TABLE devices (
  id_hash TEXT PRIMARY KEY,
  user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  created_at INTEGER NOT NULL,
  last_used INTEGER NOT NULL
);
CREATE INDEX devices_user ON devices(user_id);
CREATE TABLE login_delays (
  key TEXT PRIMARY KEY,
  name_key TEXT,
  failed INTEGER NOT NULL DEFAULT 0,
  next_at INTEGER NOT NULL DEFAULT 0,
  updated_at INTEGER NOT NULL
);
CREATE INDEX login_delays_name ON login_delays(name_key);
CREATE INDEX login_delays_updated ON login_delays(updated_at);";

/// Invitations to make an account (docs/riarscast-1e.md, "Fase 1e-c"). Only the SHA-256
/// of the token is kept.
const SCHEMA_5: &str = "\
CREATE TABLE invitations (
  id_hash TEXT PRIMARY KEY,
  username TEXT NOT NULL UNIQUE,
  created_by INTEGER REFERENCES users(id) ON DELETE SET NULL,
  created_at INTEGER NOT NULL,
  expires_at INTEGER NOT NULL
);";

/// The system user of each station (docs/riarscast-1f.md): `--station-users` plus this
/// offset. Kept when the station is removed, so a slug's folder only ever has one owner.
const SCHEMA_6: &str = "\
CREATE TABLE station_uids (
  slug TEXT PRIMARY KEY,
  uid_offset INTEGER NOT NULL UNIQUE CHECK (uid_offset BETWEEN 0 AND 65535)
);";

/// The audit log (docs/riarscast-2a.md). `actor` and `station` are plain text, so a line
/// still says who and where after the user or the station is removed.
const SCHEMA_7: &str = "\
CREATE TABLE audit (
  id INTEGER PRIMARY KEY,
  at INTEGER NOT NULL,
  actor_id INTEGER REFERENCES users(id) ON DELETE SET NULL,
  actor TEXT NOT NULL CHECK (length(actor) <= 64),
  ip TEXT CHECK (ip IS NULL OR length(ip) <= 45),
  station TEXT CHECK (station IS NULL OR length(station) <= 64),
  action TEXT NOT NULL CHECK (length(action) <= 40),
  outcome TEXT NOT NULL CHECK (outcome IN ('ok', 'denied', 'failed')),
  detail TEXT NOT NULL DEFAULT '{}' CHECK (length(detail) <= 1024)
);
CREATE INDEX audit_at ON audit(at);
CREATE INDEX audit_station ON audit(station, id);
CREATE INDEX audit_actor ON audit(actor, id);";

/// Custom roles (docs/riarscast-2b.md). The built-in ones have a row, so `station_roles`
/// can point at every role, but their permissions are in the code (`authz::Role`).
/// `station_roles` is rebuilt because SQLite cannot change its CHECK into a foreign key.
const SCHEMA_8: &str = "\
CREATE TABLE roles (
  name TEXT NOT NULL PRIMARY KEY CHECK (
    length(name) BETWEEN 2 AND 32 AND name GLOB '[a-z]*'
    AND name NOT GLOB '*[^a-z0-9-]*' AND name <> 'admin'),
  builtin INTEGER NOT NULL DEFAULT 0 CHECK (builtin IN (0, 1)),
  created_at INTEGER NOT NULL
);
CREATE TABLE role_permissions (
  role TEXT NOT NULL REFERENCES roles(name) ON DELETE CASCADE,
  permission TEXT NOT NULL CHECK (permission IN ('view', 'playback', 'playlists', 'library',
    'automation', 'schedule', 'ads', 'carts', 'rds', 'upload', 'users', 'dj')),
  PRIMARY KEY (role, permission)
);
INSERT INTO roles (name, builtin, created_at) VALUES ('manager', 1, 0), ('viewer', 1, 0), ('dj', 1, 0);
CREATE TRIGGER roles_builtin_insert BEFORE INSERT ON roles WHEN NEW.builtin <> 0
  BEGIN SELECT RAISE(ABORT, 'built-in role'); END;
CREATE TRIGGER roles_builtin_update BEFORE UPDATE ON roles WHEN OLD.builtin = 1 OR NEW.builtin <> 0
  BEGIN SELECT RAISE(ABORT, 'built-in role'); END;
CREATE TRIGGER roles_builtin_delete BEFORE DELETE ON roles WHEN OLD.builtin = 1
  BEGIN SELECT RAISE(ABORT, 'built-in role'); END;
CREATE TRIGGER role_permissions_builtin BEFORE INSERT ON role_permissions
  WHEN (SELECT builtin FROM roles WHERE name = NEW.role) = 1
  BEGIN SELECT RAISE(ABORT, 'built-in role'); END;
CREATE TRIGGER role_permissions_builtin_update BEFORE UPDATE ON role_permissions
  WHEN (SELECT builtin FROM roles WHERE name = NEW.role) = 1
  BEGIN SELECT RAISE(ABORT, 'built-in role'); END;
CREATE TABLE station_roles_new (
  user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  station_id INTEGER NOT NULL REFERENCES stations(id) ON DELETE CASCADE,
  role TEXT NOT NULL REFERENCES roles(name) ON DELETE RESTRICT,
  PRIMARY KEY (user_id, station_id)
);
INSERT INTO station_roles_new (user_id, station_id, role) SELECT user_id, station_id, role FROM station_roles;
DROP TABLE station_roles;
ALTER TABLE station_roles_new RENAME TO station_roles;
CREATE INDEX station_roles_station ON station_roles(station_id);
CREATE INDEX station_roles_role ON station_roles(role);";

/// The DJ password of each user (docs/riarscast-2c2.md): only its SHA-256.
const SCHEMA_9: &str = "\
CREATE TABLE dj_credentials (
  user_id INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
  secret_hash TEXT NOT NULL,
  created_at INTEGER NOT NULL
);";

/// API keys (docs/riarscast-2d.md): only their SHA-256, and the stations each one names.
const SCHEMA_10: &str = "\
CREATE TABLE api_keys (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 64),
  secret_hash TEXT NOT NULL UNIQUE,
  created_at INTEGER NOT NULL,
  expires_at INTEGER NOT NULL,
  last_used INTEGER,
  UNIQUE (user_id, name)
);
CREATE TABLE api_key_stations (
  key_id INTEGER NOT NULL REFERENCES api_keys(id) ON DELETE CASCADE,
  station_id INTEGER NOT NULL REFERENCES stations(id) ON DELETE CASCADE,
  PRIMARY KEY (key_id, station_id)
);
CREATE INDEX api_key_stations_station ON api_key_stations(station_id);";

/// The permission for the sound bank is gone: custom roles lose it. The CHECK of
/// `role_permissions` still names it, which does no harm: `Permission` does not.
const SCHEMA_11: &str = "DELETE FROM role_permissions WHERE permission = 'carts';";

/// The stations' pages for listeners (docs/riarscast-listen.md).
const SCHEMA_12: &str = "\
CREATE TABLE station_pages (
  station_id INTEGER PRIMARY KEY REFERENCES stations(id) ON DELETE CASCADE,
  theme TEXT NOT NULL,
  accent TEXT NOT NULL,
  text TEXT NOT NULL,
  logo BLOB,
  logo_at INTEGER
);";

/// The panel's front page (docs/riarscast-dashboard.md). `listeners` is the sum of what
/// each minute on air had.
const SCHEMA_13: &str = "\
CREATE TABLE station_hours (
  station_id INTEGER NOT NULL REFERENCES stations(id) ON DELETE CASCADE,
  hour INTEGER NOT NULL,
  minutes INTEGER NOT NULL,
  listeners INTEGER NOT NULL,
  peak INTEGER NOT NULL,
  PRIMARY KEY (station_id, hour)
) WITHOUT ROWID;
CREATE TABLE dashboards (
  user_id INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
  layout TEXT NOT NULL
);";

/// One row per listen that ended (docs/riarscast-stats-1.md). No address: `visitor` is a
/// keyed hash whose key lives one day, in memory only.
const SCHEMA_14: &str = "\
CREATE TABLE listener_sessions (
  id INTEGER PRIMARY KEY,
  station_id INTEGER NOT NULL REFERENCES stations(id) ON DELETE CASCADE,
  started INTEGER NOT NULL,
  ended INTEGER NOT NULL CHECK (ended >= started),
  client TEXT NOT NULL CHECK (client IN ('browser', 'player', 'bot', 'other')),
  country TEXT,
  visitor BLOB NOT NULL CHECK (length(visitor) = 16)
);
CREATE INDEX listener_sessions_by_station ON listener_sessions (station_id, started);
CREATE INDEX listener_sessions_by_end ON listener_sessions (ended);";

/// One row per piece that went on air, with the listeners it found and left
/// (docs/riarscast-stats-2.md).
const SCHEMA_15: &str = "\
CREATE TABLE song_plays (
  id INTEGER PRIMARY KEY,
  station_id INTEGER NOT NULL REFERENCES stations(id) ON DELETE CASCADE,
  started INTEGER NOT NULL,
  ended INTEGER NOT NULL CHECK (ended >= started),
  kind TEXT NOT NULL,
  artist TEXT NOT NULL,
  title TEXT NOT NULL,
  listeners_start INTEGER NOT NULL CHECK (listeners_start >= 0),
  listeners_end INTEGER NOT NULL CHECK (listeners_end >= 0),
  listeners_peak INTEGER NOT NULL CHECK (listeners_peak >= 0)
);
CREATE INDEX song_plays_by_station ON song_plays (station_id, started);
CREATE INDEX song_plays_by_end ON song_plays (ended);";

/// Where each station may send RDS, as `host:port` (docs/riarscast-2g.md).
const SCHEMA_16: &str = "\
CREATE TABLE station_rds_hosts (
  station_id INTEGER NOT NULL REFERENCES stations(id) ON DELETE CASCADE,
  host TEXT NOT NULL CHECK (length(host) BETWEEN 3 AND 262),
  PRIMARY KEY (station_id, host)
) WITHOUT ROWID;";

/// The servers of others each station also streams to (docs/riarscast-5b.md).
const SCHEMA_21: &str = "\
CREATE TABLE relays (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  station_id INTEGER NOT NULL REFERENCES stations(id) ON DELETE CASCADE,
  host TEXT NOT NULL,
  tls INTEGER NOT NULL CHECK (tls IN (0, 1)),
  mount TEXT NOT NULL,
  username TEXT NOT NULL,
  password TEXT NOT NULL,
  bitrate INTEGER NOT NULL,
  enabled INTEGER NOT NULL CHECK (enabled IN (0, 1)),
  UNIQUE (station_id, host, mount)
);";

/// The podcasts (docs/riarscast-podcasts.md). An episode without `published_at` is a
/// draft. `day` counts from 1970.
const SCHEMA_24: &str = "\
CREATE TABLE podcasts (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  station_id INTEGER NOT NULL REFERENCES stations(id) ON DELETE CASCADE,
  slug TEXT NOT NULL,
  title TEXT NOT NULL,
  description TEXT NOT NULL,
  author TEXT NOT NULL,
  email TEXT NOT NULL,
  lang TEXT NOT NULL,
  category TEXT NOT NULL,
  explicit INTEGER NOT NULL CHECK (explicit IN (0, 1)),
  cover BLOB,
  cover_at INTEGER,
  created_at INTEGER NOT NULL,
  UNIQUE (station_id, slug)
);
CREATE TABLE episodes (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  podcast_id INTEGER NOT NULL REFERENCES podcasts(id) ON DELETE CASCADE,
  guid TEXT NOT NULL UNIQUE,
  ext TEXT NOT NULL,
  size INTEGER NOT NULL,
  duration_ms INTEGER NOT NULL,
  title TEXT NOT NULL,
  description TEXT NOT NULL,
  published_at INTEGER,
  created_at INTEGER NOT NULL
);
CREATE INDEX episodes_podcast ON episodes (podcast_id, published_at);
CREATE TABLE episode_downloads (
  episode_id INTEGER NOT NULL REFERENCES episodes(id) ON DELETE CASCADE,
  day INTEGER NOT NULL,
  count INTEGER NOT NULL,
  PRIMARY KEY (episode_id, day)
) WITHOUT ROWID;";

/// Whether it is also served by HLS (docs/riarscast-5c.md).
const SCHEMA_23: &str = "ALTER TABLE station_bitrates ADD COLUMN hls INTEGER NOT NULL DEFAULT 0;";

/// The look of each page as JSON (docs/riarscast-templates.md); without one, the `theme`
/// and `accent` it had.
const SCHEMA_22: &str = "ALTER TABLE station_pages ADD COLUMN style TEXT;";

/// What each station streams at, when it is not the usual (docs/riarscast-5a.md): `more`
/// holds bitrates apart from each other by a space.
const SCHEMA_20: &str = "\
CREATE TABLE station_bitrates (
  station_id INTEGER PRIMARY KEY REFERENCES stations(id) ON DELETE CASCADE,
  main INTEGER NOT NULL,
  more TEXT NOT NULL
);";

/// What each station tells other services (docs/riarscast-4b.md). `url` and `secret` may
/// hold a password.
const SCHEMA_19: &str = "\
CREATE TABLE webhooks (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  station_id INTEGER NOT NULL REFERENCES stations(id) ON DELETE CASCADE,
  service TEXT NOT NULL CHECK (service IN ('discord', 'telegram', 'mastodon', 'generic')),
  name TEXT NOT NULL,
  url TEXT NOT NULL,
  secret TEXT NOT NULL,
  chat TEXT NOT NULL,
  texts TEXT NOT NULL,
  gap_minutes INTEGER NOT NULL CHECK (gap_minutes BETWEEN 0 AND 1440),
  enabled INTEGER NOT NULL CHECK (enabled IN (0, 1)),
  last_at INTEGER,
  last_error TEXT NOT NULL DEFAULT '',
  failures INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX webhooks_station ON webhooks (station_id);";

/// The stations that record their DJs, and for how many days they keep each show; 0 is
/// until somebody deletes it (docs/riarscast-3b.md).
const SCHEMA_18: &str = "\
CREATE TABLE dj_recording (
  station_id INTEGER PRIMARY KEY REFERENCES stations(id) ON DELETE CASCADE,
  keep_days INTEGER NOT NULL CHECK (keep_days BETWEEN 0 AND 365)
);";

/// When each DJ may be live (docs/riarscast-3a.md). The times go with the DJ's role in
/// the station.
const SCHEMA_17: &str = "\
CREATE TABLE dj_zones (
  station_id INTEGER PRIMARY KEY REFERENCES stations(id) ON DELETE CASCADE,
  zone TEXT NOT NULL CHECK (length(zone) BETWEEN 1 AND 64)
);
CREATE TABLE dj_slots (
  user_id INTEGER NOT NULL,
  station_id INTEGER NOT NULL,
  day INTEGER NOT NULL CHECK (day BETWEEN 0 AND 6),
  start INTEGER NOT NULL CHECK (start BETWEEN 0 AND 1439),
  end INTEGER NOT NULL CHECK (end BETWEEN 0 AND 1439 AND end <> start),
  PRIMARY KEY (user_id, station_id, day, start, end),
  FOREIGN KEY (user_id, station_id) REFERENCES station_roles(user_id, station_id) ON DELETE CASCADE
) WITHOUT ROWID;";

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

/// Why `add_checked` did not add a station.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddRefused {
    Exists,
    /// There are already this many.
    Full(usize),
}

pub struct Store {
    pub(crate) conn: Connection,
}

impl Store {
    /// Another connection to the same database, only to read. `None` in memory (tests).
    pub fn reader(&self) -> Result<Option<Store>, String> {
        let Some(path) = self.conn.path().filter(|p| !p.is_empty()) else { return Ok(None) };
        let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = Connection::open_with_flags(path, flags).map_err(|e| format!("Cannot open {path}: {e}"))?;
        conn.busy_timeout(std::time::Duration::from_secs(5)).map_err(|e| format!("Cannot configure {path}: {e}"))?;
        // One read transaction, so every query of a report sees the same data.
        conn.execute_batch("BEGIN").map_err(|e| format!("Cannot read {path}: {e}"))?;
        Ok(Some(Store { conn }))
    }

    /// Open or create the database at `path` (":memory:" in tests). Sets
    /// `PRAGMA foreign_keys=ON` and `journal_mode=WAL` (ignore failure on :memory:),
    /// makes the file owner-only on Unix and brings the schema up to `SCHEMA_VERSION`
    /// in one `BEGIN IMMEDIATE` transaction. A newer schema is refused untouched.
    pub fn open(path: &str) -> Result<Self, String> {
        let mut conn = Connection::open(path).map_err(|e| format!("Cannot open {path}: {e}"))?;
        // The supervisor and the command line use the database at the same time.
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(|e| format!("Cannot configure {path}: {e}"))?;
        conn.execute_batch("PRAGMA foreign_keys=ON;")
            .map_err(|e| format!("Cannot configure {path}: {e}"))?;
        // WAL is meaningless (and may fail) on :memory:, so the result is ignored.
        let _ = conn.execute_batch("PRAGMA journal_mode=WAL;");

        if schema_version(&conn, path)? != SCHEMA_VERSION {
            // Read again inside the transaction: another process may have just done it.
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|e| format!("Cannot lock {path}: {e}"))?;
            let mut version = schema_version(&tx, path)?;
            if version > SCHEMA_VERSION {
                return Err(format!(
                    "{path} has schema version {version}; this riarscast knows up to {SCHEMA_VERSION}"
                ));
            }
            if version == 0 {
                tx.execute_batch(SCHEMA).map_err(|e| format!("Cannot create the schema in {path}: {e}"))?;
                version = 1;
            }
            if version == 1 {
                tx.execute_batch(SCHEMA_2).map_err(|e| format!("Cannot add the accounts to {path}: {e}"))?;
                version = 2;
            }
            if version == 2 {
                tx.execute_batch(SCHEMA_3).map_err(|e| format!("Cannot add the station roles to {path}: {e}"))?;
                version = 3;
            }
            if version == 3 {
                tx.execute_batch(SCHEMA_4).map_err(|e| format!("Cannot add the sessions to {path}: {e}"))?;
                version = 4;
            }
            if version == 4 {
                tx.execute_batch(SCHEMA_5).map_err(|e| format!("Cannot add the invitations to {path}: {e}"))?;
                version = 5;
            }
            if version == 5 {
                tx.execute_batch(SCHEMA_6).map_err(|e| format!("Cannot add the station users to {path}: {e}"))?;
                version = 6;
            }
            if version == 6 {
                tx.execute_batch(SCHEMA_7).map_err(|e| format!("Cannot add the audit log to {path}: {e}"))?;
                version = 7;
            }
            if version == 7 {
                tx.execute_batch(SCHEMA_8).map_err(|e| format!("Cannot add the custom roles to {path}: {e}"))?;
                version = 8;
            }
            if version == 8 {
                tx.execute_batch(SCHEMA_9).map_err(|e| format!("Cannot add the DJ credentials to {path}: {e}"))?;
                version = 9;
            }
            if version == 9 {
                tx.execute_batch(SCHEMA_10).map_err(|e| format!("Cannot add the API keys to {path}: {e}"))?;
                version = 10;
            }
            if version == 10 {
                tx.execute_batch(SCHEMA_11).map_err(|e| format!("Cannot drop an old permission from {path}: {e}"))?;
                version = 11;
            }
            if version == 11 {
                tx.execute_batch(SCHEMA_12).map_err(|e| format!("Cannot add the listeners' pages to {path}: {e}"))?;
                version = 12;
            }
            if version == 12 {
                tx.execute_batch(SCHEMA_13).map_err(|e| format!("Cannot add the dashboards to {path}: {e}"))?;
                version = 13;
            }
            if version == 13 {
                tx.execute_batch(SCHEMA_14).map_err(|e| format!("Cannot add the listening history to {path}: {e}"))?;
                version = 14;
            }
            if version == 14 {
                tx.execute_batch(SCHEMA_15).map_err(|e| format!("Cannot add the history of what played to {path}: {e}"))?;
                version = 15;
            }
            if version == 15 {
                tx.execute_batch(SCHEMA_16).map_err(|e| format!("Cannot add the RDS destinations to {path}: {e}"))?;
                version = 16;
            }
            if version == 16 {
                tx.execute_batch(SCHEMA_17).map_err(|e| format!("Cannot add the DJ schedule to {path}: {e}"))?;
                version = 17;
            }
            if version == 17 {
                tx.execute_batch(SCHEMA_18).map_err(|e| format!("Cannot add the DJ recordings to {path}: {e}"))?;
                version = 18;
            }
            if version == 18 {
                tx.execute_batch(SCHEMA_19).map_err(|e| format!("Cannot add the webhooks to {path}: {e}"))?;
                version = 19;
            }
            if version == 19 {
                tx.execute_batch(SCHEMA_20).map_err(|e| format!("Cannot add the bitrates to {path}: {e}"))?;
                version = 20;
            }
            if version == 20 {
                tx.execute_batch(SCHEMA_21).map_err(|e| format!("Cannot add the relays to {path}: {e}"))?;
                version = 21;
            }
            if version == 21 {
                tx.execute_batch(SCHEMA_22).map_err(|e| format!("Cannot add the templates to {path}: {e}"))?;
                version = 22;
            }
            if version == 22 {
                tx.execute_batch(SCHEMA_23).map_err(|e| format!("Cannot add HLS to {path}: {e}"))?;
                version = 23;
            }
            if version == 23 {
                tx.execute_batch(SCHEMA_24).map_err(|e| format!("Cannot add the podcasts to {path}: {e}"))?;
                version = 24;
            }
            debug_assert_eq!(version, SCHEMA_VERSION);
            tx.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION};"))
                .map_err(|e| format!("Cannot set the schema version of {path}: {e}"))?;
            tx.commit().map_err(|e| format!("Cannot update the schema of {path}: {e}"))?;
        }
        // Only once the schema is known: a database this build refuses is left as it was.
        restrict_file(path)?;

        Ok(Self { conn })
    }

    /// Check `new` (NewStation::validate), then in ONE transaction: refuse when
    /// `max_stations` stations exist ("At most N stations"), refuse a duplicate slug
    /// ("Station \"x\" already exists"), take the lowest free port in PORT_MIN..=PORT_MAX
    /// ("No free port for a new station" when none), insert with enabled = true and
    /// created_at = now. Returns the new station.
    pub fn add(&mut self, new: &NewStation, max_stations: usize) -> Result<Station, String> {
        match self.add_checked(new, max_stations)? {
            Ok(station) => Ok(station),
            Err(AddRefused::Full(max)) => Err(format!("At most {max} stations")),
            Err(AddRefused::Exists) => Err(format!("Station \"{}\" already exists", new.slug)),
        }
    }

    /// `add`, with the two refusals a client can cause apart from other errors.
    pub fn add_checked(&mut self, new: &NewStation, max_stations: usize) -> Result<Result<Station, AddRefused>, String> {
        new.validate()?;

        let tx = self
            .conn
            .transaction()
            .map_err(|e| format!("Cannot start a transaction: {e}"))?;

        let count: i64 = tx
            .query_row("SELECT COUNT(*) FROM stations", [], |row| row.get(0))
            .map_err(|e| format!("Cannot count the stations: {e}"))?;
        if count as usize >= max_stations {
            return Ok(Err(AddRefused::Full(max_stations)));
        }

        let exists: Option<i64> = tx
            .query_row("SELECT id FROM stations WHERE slug = ?1", [&new.slug], |row| {
                row.get(0)
            })
            .optional()
            .map_err(|e| format!("Cannot look up station \"{}\": {e}", new.slug))?;
        if exists.is_some() {
            return Ok(Err(AddRefused::Exists));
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

        Ok(Ok(Station {
            id,
            slug: new.slug.clone(),
            name: name.to_string(),
            lang: new.lang.clone(),
            port,
            enabled: true,
            created_at,
            start_request: 0,
        }))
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

    /// The slug's offset in the station users' range: the one it had, or the lowest free
    /// one, recorded for good (docs/riarscast-1f.md). One IMMEDIATE transaction, so two
    /// processes never hand out the same offset.
    pub fn station_uid_offset(&mut self, slug: &str) -> Result<u32, String> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| format!("Cannot lock the station users: {e}"))?;
        let known: Option<i64> = tx
            .query_row("SELECT uid_offset FROM station_uids WHERE slug = ?1", [slug], |row| row.get(0))
            .optional()
            .map_err(|e| format!("Cannot read the user of station \"{slug}\": {e}"))?;
        if let Some(offset) = known {
            return u32::try_from(offset).map_err(|_| format!("Bad user offset for station \"{slug}\""));
        }
        let mut stmt = tx
            .prepare("SELECT uid_offset FROM station_uids ORDER BY uid_offset")
            .map_err(|e| format!("Cannot read the station users: {e}"))?;
        let used = stmt
            .query_map([], |row| row.get::<_, i64>(0))
            .map_err(|e| format!("Cannot read the station users: {e}"))?
            .collect::<Result<Vec<i64>, _>>()
            .map_err(|e| format!("Cannot read a station user: {e}"))?;
        drop(stmt);
        // `used` is sorted: the first gap is the lowest free offset.
        let mut offset: i64 = 0;
        for taken in used {
            if taken != offset {
                break;
            }
            offset += 1;
        }
        if offset > 65535 {
            return Err("No free system user for a new station".to_string());
        }
        tx.execute("INSERT INTO station_uids (slug, uid_offset) VALUES (?1, ?2)", params![slug, offset])
            .map_err(|e| format!("Cannot record the user of station \"{slug}\": {e}"))?;
        tx.commit().map_err(|e| format!("Cannot record the user of station \"{slug}\": {e}"))?;
        Ok(offset as u32)
    }
}

fn schema_version(conn: &Connection, path: &str) -> Result<i64, String> {
    conn.query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(|e| format!("Cannot read the schema version of {path}: {e}"))
}

/// The database holds password hashes and TOTP secrets: owner only on Unix, with its
/// -wal, -shm and -journal files (made by older runs under another umask, maybe).
#[cfg(unix)]
fn restrict_file(path: &str) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    if path == ":memory:" || path.starts_with("file:") {
        return Ok(());
    }
    for file in [path.to_string(), format!("{path}-wal"), format!("{path}-shm"), format!("{path}-journal")] {
        if std::path::Path::new(&file).exists() {
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600))
                .map_err(|e| format!("Cannot set the permissions of {file}: {e}"))?;
        }
    }
    Ok(())
}

#[cfg(not(unix))]
fn restrict_file(_path: &str) -> Result<(), String> {
    Ok(())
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

pub(crate) fn row_to_station(row: &rusqlite::Row<'_>) -> rusqlite::Result<Station> {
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

/// Seconds since 1970.
pub fn now_secs() -> Result<i64, String> {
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

    fn temp_db(name: &str) -> (std::path::PathBuf, String) {
        let dir = std::env::temp_dir().join(format!("riarscast-store-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("riarscast.db").to_str().unwrap().to_string();
        (dir, path)
    }

    #[test]
    fn a_schema_1_database_is_migrated_with_its_stations() {
        let (dir, path) = temp_db("migrate");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(SCHEMA).unwrap();
            conn.execute_batch("PRAGMA user_version = 1;").unwrap();
            conn.execute(
                "INSERT INTO stations (slug, name, lang, port, enabled, created_at) VALUES ('aa', 'A', 'en', 31100, 1, 0)",
                [],
            )
            .unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(schema_version(&store.conn, &path).unwrap(), SCHEMA_VERSION);
        assert_eq!(store.get("aa").unwrap().unwrap().port, 31100);
        let users: i64 = store.conn.query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0)).unwrap();
        assert_eq!(users, 0);
        let lines: i64 = store.conn.query_row("SELECT COUNT(*) FROM audit", [], |r| r.get(0)).unwrap();
        assert_eq!(lines, 0);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        drop(store);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_schema_7_database_keeps_its_roles() {
        let (dir, path) = temp_db("migrate7");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
            for batch in [SCHEMA, SCHEMA_2, SCHEMA_3, SCHEMA_4, SCHEMA_5, SCHEMA_6, SCHEMA_7] {
                conn.execute_batch(batch).unwrap();
            }
            conn.execute_batch(
                "PRAGMA user_version = 7;
                 INSERT INTO stations (slug, name, lang, port, enabled, created_at) VALUES ('aa', 'A', 'en', 31100, 1, 0);
                 INSERT INTO users (username, password_hash, totp_secret, created_at) VALUES ('ana', 'h', 'S', 0), ('bea', 'h', 'S', 0);
                 INSERT INTO station_roles (user_id, station_id, role) VALUES (1, 1, 'manager'), (2, 1, 'viewer');",
            )
            .unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(schema_version(&store.conn, &path).unwrap(), SCHEMA_VERSION);
        let roles: Vec<(String, String)> = store
            .conn
            .prepare("SELECT u.username, r.role FROM station_roles r JOIN users u ON u.id = r.user_id ORDER BY 1")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(roles, vec![("ana".into(), "manager".into()), ("bea".into(), "viewer".into())]);
        // The new foreign key holds: no unknown role, no removing a role in use.
        assert!(store.conn.execute("UPDATE station_roles SET role = 'nope' WHERE user_id = 1", []).is_err());
        assert!(store.conn.execute("DELETE FROM roles WHERE name = 'viewer'", []).is_err());
        let fk: i64 = store.conn.query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |r| r.get(0)).unwrap();
        assert_eq!(fk, 0);
        drop(store);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn custom_roles_lose_the_permission_that_no_longer_exists() {
        let (dir, path) = temp_db("migrate10");
        {
            let conn = Connection::open(&path).unwrap();
            for batch in [SCHEMA, SCHEMA_2, SCHEMA_3, SCHEMA_4, SCHEMA_5, SCHEMA_6, SCHEMA_7, SCHEMA_8, SCHEMA_9, SCHEMA_10] {
                conn.execute_batch(batch).unwrap();
            }
            conn.execute_batch(
                "PRAGMA user_version = 10;
                 INSERT INTO roles (name, created_at) VALUES ('mixer', 1), ('only-carts', 1);
                 INSERT INTO role_permissions (role, permission)
                   VALUES ('mixer', 'view'), ('mixer', 'carts'), ('mixer', 'ads'), ('only-carts', 'carts');",
            )
            .unwrap();
        }
        let store = Store::open(&path).unwrap();
        let perms = |name: &str| store.roles().unwrap().into_iter().find(|r| r.name == name).unwrap().permissions;
        assert_eq!(perms("mixer"), ["view", "ads"]);
        assert!(perms("only-carts").is_empty());
        drop(store);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn station_users_take_the_lowest_free_offset_and_keep_it() {
        let mut store = Store::open(":memory:").unwrap();
        assert_eq!(store.station_uid_offset("radio-a").unwrap(), 0);
        assert_eq!(store.station_uid_offset("radio-b").unwrap(), 1);
        assert_eq!(store.station_uid_offset("radio-a").unwrap(), 0);
        // A removed station keeps its user: the same slug gets it back, nobody else does.
        store.add(&new_station("radio-c"), 20).unwrap();
        assert_eq!(store.station_uid_offset("radio-c").unwrap(), 2);
        store.remove("radio-c").unwrap();
        assert_eq!(store.station_uid_offset("radio-d").unwrap(), 3);
        assert_eq!(store.station_uid_offset("radio-c").unwrap(), 2);
        // A gap is filled first.
        store.conn.execute("DELETE FROM station_uids WHERE slug = 'radio-b'", []).unwrap();
        assert_eq!(store.station_uid_offset("radio-e").unwrap(), 1);
    }

    #[test]
    fn a_newer_schema_is_refused_untouched() {
        let (dir, path) = temp_db("newer");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(&format!("PRAGMA user_version = {};", SCHEMA_VERSION + 1)).unwrap();
        }
        let err = Store::open(&path).err().unwrap();
        let newer = SCHEMA_VERSION + 1;
        assert_eq!(err, format!("{path} has schema version {newer}; this riarscast knows up to {SCHEMA_VERSION}"));
        let conn = Connection::open(&path).unwrap();
        assert_eq!(schema_version(&conn, &path).unwrap(), newer);
        drop(conn);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn two_opens_of_a_new_database_at_once_both_work() {
        let (dir, path) = temp_db("race");
        let threads: Vec<_> = (0..4)
            .map(|_| {
                let path = path.clone();
                std::thread::spawn(move || Store::open(&path).map(|_| ()))
            })
            .collect();
        for t in threads {
            t.join().unwrap().unwrap();
        }
        let _ = std::fs::remove_dir_all(dir);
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
