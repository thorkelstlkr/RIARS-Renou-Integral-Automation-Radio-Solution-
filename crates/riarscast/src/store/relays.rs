//! The servers of others each station also streams to (docs/riarscast-5b.md). Only an
//! administrator sets them: they decide where this server connects.

use riars_source::hosts::AllowedHost;
use rusqlite::{params, OptionalExtension, Row, TransactionBehavior};
use serde::Deserialize;

use super::streams::BITRATES;
use super::Store;

/// The most of one station.
pub const MAX_RELAYS: usize = 5;

#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct Relay {
    #[serde(skip)]
    pub id: i64,
    /// `host:port`; an IPv6 address in brackets.
    pub host: String,
    pub tls: bool,
    pub mount: String,
    pub username: String,
    /// Never sent back; empty in a change keeps the one saved.
    #[serde(default)]
    pub password: String,
    pub bitrate: u32,
    pub enabled: bool,
}

impl std::fmt::Debug for Relay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Relay({} {}{})", self.id, self.host, self.mount)
    }
}

/// The host as a connection wants it, without brackets, and the port.
pub fn split(host: &str) -> Option<(&str, u16)> {
    let (host, port) = host.rsplit_once(':')?;
    Some((host.trim_start_matches('[').trim_end_matches(']'), port.parse().ok()?))
}

impl Relay {
    /// As sent, checked and in one form. `old` is the one it changes: its password is kept
    /// when none is typed, but only for the same server and user, and never to send in the
    /// clear what was sent encrypted.
    pub fn checked(mut self, old: Option<&Relay>) -> Result<Relay, String> {
        let host: AllowedHost = self.host.parse()?;
        if host.port().is_none() {
            return Err(format!("\"{}\" needs a port, as host:port", self.host.trim()));
        }
        self.host = host.to_string();
        let plain = |text: &str, max| (1..=max).contains(&text.len()) && !text.chars().any(char::is_control);
        if !plain(&self.mount, 200) || !self.mount.starts_with('/') || !self.mount.bytes().all(|b| b.is_ascii_graphic() && !b"?#%".contains(&b)) {
            return Err("The mount must look like /live".to_string());
        }
        if !plain(&self.username, 64) || self.username.contains(':') {
            return Err("Bad user".to_string());
        }
        if !BITRATES.contains(&self.bitrate) {
            return Err(format!("There is no {} kbps; only {BITRATES:?}", self.bitrate));
        }
        if let (Some(old), true) = (old, self.password.is_empty()) {
            if old.host == self.host && old.username == self.username && (self.tls || !old.tls) {
                self.password.clone_from(&old.password);
            }
        }
        if !plain(&self.password, 200) {
            return Err("Type the password of that server".to_string());
        }
        Ok(self)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum SavedRelay {
    Id(i64),
    /// No such station, or it has no such relay.
    Missing,
    TooMany,
    /// It already streams to that mount of that server.
    Repeated,
}

const COLUMNS: &str = "r.id, r.host, r.tls, r.mount, r.username, r.password, r.bitrate, r.enabled";

fn relay(row: &Row) -> rusqlite::Result<Relay> {
    Ok(Relay {
        id: row.get(0)?,
        host: row.get(1)?,
        tls: row.get(2)?,
        mount: row.get(3)?,
        username: row.get(4)?,
        password: row.get(5)?,
        bitrate: row.get(6)?,
        enabled: row.get(7)?,
    })
}

impl Store {
    /// Those of the station, in the order they were made.
    pub fn relays(&self, slug: &str) -> Result<Vec<Relay>, String> {
        let failed = |e| format!("Cannot read the relays of station \"{slug}\": {e}");
        let mut stmt = self
            .conn
            .prepare(&format!("SELECT {COLUMNS} FROM relays r JOIN stations s ON s.id = r.station_id WHERE s.slug = ?1 ORDER BY r.id"))
            .map_err(failed)?;
        let rows = stmt.query_map([slug], relay).map_err(failed)?;
        rows.collect::<Result<_, _>>().map_err(failed)
    }

    /// Save one already checked: a new one when its `id` is 0.
    pub fn save_relay(&mut self, slug: &str, relay: &Relay) -> Result<SavedRelay, String> {
        let failed = |e| format!("Cannot save a relay of station \"{slug}\": {e}");
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(failed)?;
        let station: Option<i64> =
            tx.query_row("SELECT id FROM stations WHERE slug = ?1", [slug], |r| r.get(0)).optional().map_err(failed)?;
        let Some(station) = station else { return Ok(SavedRelay::Missing) };
        let (others, same): (usize, usize) = tx
            .query_row(
                "SELECT COUNT(*), COUNT(CASE WHEN host = ?3 AND mount = ?4 THEN 1 END) FROM relays WHERE station_id = ?1 AND id <> ?2",
                params![station, relay.id, relay.host, relay.mount],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(failed)?;
        if same > 0 {
            return Ok(SavedRelay::Repeated);
        }
        let values = params![relay.id, station, relay.host, relay.tls, relay.mount, relay.username, relay.password, relay.bitrate, relay.enabled];
        let id = if relay.id == 0 {
            if others >= MAX_RELAYS {
                return Ok(SavedRelay::TooMany);
            }
            tx.execute(
                "INSERT INTO relays (id, station_id, host, tls, mount, username, password, bitrate, enabled) \
                 VALUES (NULLIF(?1, 0), ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                values,
            )
            .map_err(failed)?;
            tx.last_insert_rowid()
        } else {
            let changed = tx
                .execute(
                    "UPDATE relays SET host = ?3, tls = ?4, mount = ?5, username = ?6, password = ?7, bitrate = ?8, enabled = ?9 \
                     WHERE id = ?1 AND station_id = ?2",
                    values,
                )
                .map_err(failed)?;
            if changed == 0 {
                return Ok(SavedRelay::Missing);
            }
            relay.id
        };
        tx.commit().map_err(failed)?;
        Ok(SavedRelay::Id(id))
    }

    /// Returns where it streamed to; `None` when the station has no such relay.
    pub fn delete_relay(&self, slug: &str, id: i64) -> Result<Option<String>, String> {
        self.conn
            .query_row(
                "DELETE FROM relays WHERE id = ?2 AND station_id = (SELECT id FROM stations WHERE slug = ?1) RETURNING host || mount",
                params![slug, id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| format!("Cannot delete a relay of station \"{slug}\": {e}"))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::station::NewStation;

    pub(crate) fn sample() -> Relay {
        Relay {
            id: 0,
            host: "Ice.example.com:8000".into(),
            tls: false,
            mount: "/live".into(),
            username: "source".into(),
            password: "s3cret".into(),
            bitrate: 128,
            enabled: true,
        }
    }

    #[test]
    fn relays_are_checked() {
        let good = sample().checked(None).unwrap();
        assert_eq!(good.host, "ice.example.com:8000");
        assert!(!format!("{good:?}").contains("s3cret"));
        let bad = |change: fn(&mut Relay)| {
            let mut relay = sample();
            change(&mut relay);
            assert!(relay.clone().checked(None).is_err(), "{relay:?}");
        };
        bad(|r| r.host = "ice.example.com".into());
        bad(|r| r.host = "127.0.0.1:8000".into());
        bad(|r| r.host = "169.254.169.254:80".into());
        for mount in ["", "live", "/li ve", "/a?b", "/a\r\nX: 1", "/ñ"] {
            assert!(Relay { mount: mount.into(), ..sample() }.checked(None).is_err(), "{mount:?}");
        }
        bad(|r| r.username = "a:b".into());
        bad(|r| r.username = String::new());
        bad(|r| r.password = String::new());
        bad(|r| r.password = "a\nb".into());
        bad(|r| r.bitrate = 100);
    }

    #[test]
    fn a_saved_password_never_goes_to_another_server_nor_in_the_clear() {
        let old = Relay { tls: true, ..sample() }.checked(None).unwrap();
        let change = Relay { password: String::new(), ..old.clone() };
        assert_eq!(Relay { mount: "/other".into(), bitrate: 64, ..change.clone() }.checked(Some(&old)).unwrap().password, "s3cret");
        assert!(Relay { host: "evil.example.com:8000".into(), ..change.clone() }.checked(Some(&old)).is_err());
        assert!(Relay { host: "ice.example.com:8001".into(), ..change.clone() }.checked(Some(&old)).is_err());
        assert!(Relay { username: "admin".into(), ..change.clone() }.checked(Some(&old)).is_err());
        assert!(Relay { tls: false, ..change }.checked(Some(&old)).is_err());
    }

    #[test]
    fn a_host_is_split_for_the_connection() {
        assert_eq!(split("ice.example.com:8000"), Some(("ice.example.com", 8000)));
        assert_eq!(split("[2001:db8::1]:8000"), Some(("2001:db8::1", 8000)));
    }

    #[test]
    fn relays_are_kept_per_station_and_go_with_it() {
        let mut store = Store::open(":memory:").unwrap();
        for slug in ["aa", "bb"] {
            store.add(&NewStation { slug: slug.into(), name: slug.into(), lang: "en".into() }, 5).unwrap();
        }
        let mut one = sample();
        let SavedRelay::Id(id) = store.save_relay("aa", &one).unwrap() else { panic!() };
        assert_eq!(store.save_relay("aa", &one).unwrap(), SavedRelay::Repeated);
        one.id = id;
        one.enabled = false;
        assert_eq!(store.save_relay("aa", &one).unwrap(), SavedRelay::Id(id));
        assert_eq!(store.relays("aa").unwrap(), [one.clone()]);
        assert_eq!(store.save_relay("bb", &one).unwrap(), SavedRelay::Missing, "not another station's");
        assert_eq!(store.delete_relay("bb", id).unwrap(), None);
        assert!(store.relays("bb").unwrap().is_empty());
        for n in 1..MAX_RELAYS {
            assert!(matches!(store.save_relay("aa", &Relay { mount: format!("/{n}"), ..sample() }).unwrap(), SavedRelay::Id(_)));
        }
        assert_eq!(store.save_relay("aa", &Relay { mount: "/more".into(), ..sample() }).unwrap(), SavedRelay::TooMany);
        assert_eq!(store.delete_relay("aa", id).unwrap().unwrap(), format!("{}{}", one.host, one.mount));
        store.remove("aa").unwrap();
        let left: i64 = store.conn.query_row("SELECT COUNT(*) FROM relays", [], |r| r.get(0)).unwrap();
        assert_eq!(left, 0);
    }
}
