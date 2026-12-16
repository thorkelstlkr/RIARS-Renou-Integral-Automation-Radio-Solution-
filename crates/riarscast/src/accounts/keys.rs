//! API keys (docs/riarscast-2d.md): a user's key for the stations it names. Only its
//! SHA-256 is kept. `caller_access` decides on every request what a caller may do.

use rusqlite::{params, OptionalExtension, TransactionBehavior};
use serde::Serialize;

use crate::accounts::sessions::{hash_id, new_id};
use crate::authz::Access;
use crate::proxy::{CurrentUser, Via};
use crate::station::Station;
use crate::store::Store;

pub const PREFIX: &str = "rcst_";
/// The prefix and 32 bytes in Base64 URL.
const LENGTH: usize = PREFIX.len() + 43;
pub const MAX_KEYS: i64 = 20;
pub const MAX_DAYS: i64 = 365;
const MAX_NAME: usize = 64;
const DAY: i64 = 86_400;
/// How long a ran-out key stays in its owner's list.
pub const KEEP_EXPIRED: i64 = 30 * DAY;
/// `last_used` is written at most this often.
const USED_EVERY: i64 = 60;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ApiKey {
    pub id: i64,
    pub name: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub last_used: Option<i64>,
    /// The short names of its stations.
    pub stations: Vec<String>,
}

/// What `new_api_key` did.
#[derive(Debug, PartialEq, Eq)]
pub enum NewKey {
    /// The key itself, which is not kept, and what is.
    Done { secret: String, key: ApiKey },
    Invalid(&'static str),
    /// A station the owner does not see, or that does not exist.
    UnknownStation,
    Exists,
    TooMany,
    /// The session ended meanwhile, for example because the password changed.
    SessionGone,
}

fn db(e: rusqlite::Error) -> String {
    format!("Cannot use the API keys: {e}")
}

/// Revoke every key of `user_id`; how many there were.
pub(crate) fn revoke_all(conn: &rusqlite::Connection, user_id: i64) -> Result<usize, String> {
    conn.execute("DELETE FROM api_keys WHERE user_id = ?1", [user_id]).map_err(db)
}

impl Store {
    /// A key of `user_id` for `stations` during `days`. `session` is the `id_hash` of the
    /// session that asks: it must still be there in the same transaction, so a password
    /// change at the same time never leaves a key made with the old one.
    pub fn new_api_key(&self, user_id: i64, session: &str, name: &str, days: i64, stations: &[String], now: i64) -> Result<NewKey, String> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
            return Ok(NewKey::Invalid("The name must have 1 to 64 characters"));
        }
        if !(1..=MAX_DAYS).contains(&days) {
            return Ok(NewKey::Invalid("The key must last 1 to 365 days"));
        }
        let mut stations = stations.to_vec();
        stations.sort();
        stations.dedup();
        if stations.is_empty() {
            return Ok(NewKey::Invalid("Choose at least one station"));
        }
        let (id, _) = new_id()?;
        let secret = format!("{PREFIX}{id}");
        let expires_at = now + days * DAY;

        let tx = rusqlite::Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate).map_err(db)?;
        let alive: Option<i64> = tx
            .query_row("SELECT 1 FROM sessions WHERE id_hash = ?1 AND user_id = ?2 AND pending_totp = 0", params![session, user_id], |r| r.get(0))
            .optional()
            .map_err(db)?;
        if alive.is_none() {
            return Ok(NewKey::SessionGone);
        }
        let mut ids = Vec::with_capacity(stations.len());
        for slug in &stations {
            match self.station_access(user_id, slug)? {
                Some((station, _)) => ids.push(station.id),
                None => return Ok(NewKey::UnknownStation),
            }
        }
        let (count, same_name): (i64, i64) = tx
            .query_row("SELECT COUNT(*), COUNT(CASE WHEN name = ?2 THEN 1 END) FROM api_keys WHERE user_id = ?1", params![user_id, name], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .map_err(db)?;
        if same_name > 0 {
            return Ok(NewKey::Exists);
        }
        if count >= MAX_KEYS {
            return Ok(NewKey::TooMany);
        }
        tx.execute(
            "INSERT INTO api_keys (user_id, name, secret_hash, created_at, expires_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![user_id, name, hash_id(&secret), now, expires_at],
        )
        .map_err(db)?;
        let id = tx.last_insert_rowid();
        for station in ids {
            tx.execute("INSERT INTO api_key_stations (key_id, station_id) VALUES (?1, ?2)", [id, station]).map_err(db)?;
        }
        tx.commit().map_err(db)?;
        let key = ApiKey { id, name: name.to_string(), created_at: now, expires_at, last_used: None, stations };
        Ok(NewKey::Done { secret, key })
    }

    /// The keys of `user_id`, the newest first, ran-out ones included.
    pub fn api_keys(&self, user_id: i64) -> Result<Vec<ApiKey>, String> {
        let mut statement = self
            .conn
            .prepare("SELECT id, name, created_at, expires_at, last_used FROM api_keys WHERE user_id = ?1 ORDER BY id DESC")
            .map_err(db)?;
        let mut keys = statement
            .query_map([user_id], |r| {
                Ok(ApiKey { id: r.get(0)?, name: r.get(1)?, created_at: r.get(2)?, expires_at: r.get(3)?, last_used: r.get(4)?, stations: vec![] })
            })
            .map_err(db)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db)?;
        let mut statement = self
            .conn
            .prepare("SELECT s.slug FROM api_key_stations k JOIN stations s ON s.id = k.station_id WHERE k.key_id = ?1 ORDER BY s.slug")
            .map_err(db)?;
        for key in &mut keys {
            key.stations = statement.query_map([key.id], |r| r.get(0)).map_err(db)?.collect::<Result<_, _>>().map_err(db)?;
        }
        Ok(keys)
    }

    /// Revoke key `id` of `user_id`: its name, or `None` when that user has no such key.
    pub fn revoke_api_key(&self, user_id: i64, id: i64) -> Result<Option<String>, String> {
        self.conn
            .query_row("DELETE FROM api_keys WHERE id = ?1 AND user_id = ?2 RETURNING name", [id, user_id], |r| r.get(0))
            .optional()
            .map_err(db)
    }

    /// Revoke every key of `user_id`; how many there were.
    pub fn revoke_api_keys(&self, user_id: i64) -> Result<usize, String> {
        revoke_all(&self.conn, user_id)
    }

    /// The owner of a key that is good now, and whether this is its first use.
    pub fn api_key_user(&self, secret: &str, now: i64) -> Result<Option<(CurrentUser, bool)>, String> {
        if secret.len() != LENGTH || !secret.starts_with(PREFIX) {
            return Ok(None);
        }
        let found: Option<(CurrentUser, i64, Option<i64>)> = self
            .conn
            .query_row(
                "SELECT k.id, k.name, u.id, u.username, k.last_used FROM api_keys k JOIN users u ON u.id = k.user_id \
                 WHERE k.secret_hash = ?1 AND k.expires_at > ?2",
                params![hash_id(secret), now],
                |r| {
                    let id: i64 = r.get(0)?;
                    let user = CurrentUser { id: r.get(2)?, username: r.get(3)?, via: Via::Key { id, name: r.get(1)? } };
                    Ok((user, id, r.get(4)?))
                },
            )
            .optional()
            .map_err(db)?;
        let Some((user, id, last_used)) = found else {
            return Ok(None);
        };
        if last_used.is_none_or(|at| now - at >= USED_EVERY) {
            self.conn.execute("UPDATE api_keys SET last_used = ?1 WHERE id = ?2", [now, id]).map_err(db)?;
        }
        Ok(Some((user, last_used.is_none())))
    }

    /// What `caller` may do in `slug` now: what its user may and, for an API key, only
    /// while the key is good and names the station.
    pub fn caller_access(&self, caller: &CurrentUser, slug: &str, now: i64) -> Result<Option<(Station, Access)>, String> {
        if let Via::Key { id, .. } = &caller.via {
            let named: Option<i64> = self
                .conn
                .query_row(
                    "SELECT 1 FROM api_keys k JOIN api_key_stations ks ON ks.key_id = k.id JOIN stations s ON s.id = ks.station_id \
                     WHERE k.id = ?1 AND k.user_id = ?2 AND k.expires_at > ?3 AND s.slug = ?4",
                    params![id, caller.id, now, slug],
                    |r| r.get(0),
                )
                .optional()
                .map_err(db)?;
            if named.is_none() {
                return Ok(None);
            }
        }
        self.station_access(caller.id, slug)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::authz::Permission;
    use crate::dj::accounts::tests::{id, store};

    const NOW: i64 = 1_000_000;

    fn make(store: &mut Store, user: &str, name: &str, days: i64, stations: &[&str]) -> NewKey {
        let user = id(store, user);
        let (_, session) = store.create_session(user, false, "", false, NOW).unwrap();
        let stations: Vec<String> = stations.iter().map(|s| s.to_string()).collect();
        store.new_api_key(user, &session.id_hash, name, days, &stations, NOW).unwrap()
    }

    fn done(new: NewKey) -> (String, ApiKey) {
        match new {
            NewKey::Done { secret, key } => (secret, key),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn only_the_hash_is_kept_and_the_key_runs_out() {
        let mut store = store();
        let (secret, key) = done(make(&mut store, "ana", " Web ", 2, &["uno", "uno"]));
        assert_eq!(secret.len(), LENGTH);
        assert_eq!((key.name.as_str(), key.stations.as_slice()), ("Web", &["uno".to_string()][..]));
        let kept: String = store.conn.query_row("SELECT secret_hash FROM api_keys", [], |r| r.get(0)).unwrap();
        assert_eq!(kept, hash_id(&secret));
        let (user, first) = store.api_key_user(&secret, NOW).unwrap().unwrap();
        assert!(first && user.username == "ana" && user.key() == Some("Web"));
        assert!(!store.api_key_user(&secret, NOW + 5).unwrap().unwrap().1);
        assert_eq!(store.api_keys(user.id).unwrap()[0].last_used, Some(NOW), "not written on every use");
        store.api_key_user(&secret, NOW + 60).unwrap().unwrap();
        assert_eq!(store.api_keys(user.id).unwrap()[0].last_used, Some(NOW + 60));

        let end = NOW + 2 * DAY;
        assert!(store.caller_access(&user, "uno", end - 1).unwrap().is_some());
        assert!(store.caller_access(&user, "uno", end).unwrap().is_none(), "an open socket ends too");
        assert!(store.api_key_user(&secret, end).unwrap().is_none());
        store.delete_expired(end + KEEP_EXPIRED - 1).unwrap();
        assert_eq!(store.api_keys(user.id).unwrap().len(), 1);
        store.delete_expired(end + KEEP_EXPIRED).unwrap();
        assert!(store.api_keys(user.id).unwrap().is_empty());
    }

    #[test]
    fn wrong_keys_are_nobody() {
        let mut store = store();
        let (secret, _) = done(make(&mut store, "ana", "k", 1, &["uno"]));
        let other = format!("{PREFIX}{}", "A".repeat(43));
        for wrong in ["", PREFIX, &secret[..LENGTH - 1], &format!("{secret}A"), &secret[PREFIX.len()..], &secret.to_uppercase(), &other] {
            assert!(store.api_key_user(wrong, NOW).unwrap().is_none(), "{wrong:?}");
        }
    }

    #[test]
    fn a_key_follows_its_owner_in_the_stations_it_names() {
        let mut store = store();
        let (secret, _) = done(make(&mut store, "ana", "k", 1, &["uno"]));
        let user = store.api_key_user(&secret, NOW).unwrap().unwrap().0;
        let perms = |store: &Store, slug: &str| store.caller_access(&user, slug, NOW).unwrap().map(|(_, a)| a.perms());
        assert!(perms(&store, "uno").unwrap().contains(Permission::Dj));
        // A role given later in another station is not the key's.
        store.set_station_role("ana", "dos", "manager").unwrap();
        assert!(perms(&store, "dos").is_none());
        store.set_station_role("ana", "uno", "viewer").unwrap();
        assert!(!perms(&store, "uno").unwrap().contains(Permission::Dj));
        store.remove_station_role("ana", "uno").unwrap();
        assert!(perms(&store, "uno").is_none());
        // Nor does a new station with the same short name get it.
        store.set_station_role("ana", "uno", "manager").unwrap();
        assert!(perms(&store, "uno").is_some());
        store.remove("uno").unwrap();
        store.add(&crate::station::NewStation { slug: "uno".into(), name: "Otra".into(), lang: "es".into() }, 10).unwrap();
        store.set_station_role("ana", "uno", "manager").unwrap();
        assert!(perms(&store, "uno").is_none());
    }

    #[test]
    fn what_a_key_needs() {
        let mut store = store();
        for (name, days, stations) in [("", 1, vec!["uno"]), ("a\nb", 1, vec!["uno"]), ("k", 0, vec!["uno"]), ("k", 366, vec!["uno"]), ("k", 1, vec![])] {
            assert!(matches!(make(&mut store, "ana", name, days, &stations), NewKey::Invalid(_)), "{name:?} {days} {stations:?}");
        }
        assert!(matches!(make(&mut store, "ana", &"x".repeat(65), 1, &["uno"]), NewKey::Invalid(_)));
        for station in ["dos", "nada"] {
            assert_eq!(make(&mut store, "ana", "k", 1, &["uno", station]), NewKey::UnknownStation);
        }
        done(make(&mut store, "ana", "k", 1, &["uno"]));
        assert_eq!(make(&mut store, "ana", "k", 1, &["uno"]), NewKey::Exists);
        done(make(&mut store, "bob", "k", 1, &["uno"]));
        for n in 1..MAX_KEYS {
            done(make(&mut store, "ana", &format!("k{n}"), 365, &["uno"]));
        }
        assert_eq!(make(&mut store, "ana", "one more", 1, &["uno"]), NewKey::TooMany);
        let ana = id(&store, "ana");
        assert_eq!(store.new_api_key(ana, "gone", "x", 1, &["uno".into()], NOW).unwrap(), NewKey::SessionGone);
    }

    #[test]
    fn revoking_and_changing_the_password_or_totp() {
        let mut store = store();
        let (ana, bob) = (id(&store, "ana"), id(&store, "bob"));
        let (bobs, _) = done(make(&mut store, "bob", "k", 1, &["uno"]));
        let (one, key) = done(make(&mut store, "ana", "one", 1, &["uno"]));
        assert_eq!(store.revoke_api_key(bob, key.id).unwrap(), None, "not bob's");
        assert_eq!(store.revoke_api_key(ana, key.id).unwrap().as_deref(), Some("one"));
        assert!(store.api_key_user(&one, NOW).unwrap().is_none());
        let (two, _) = done(make(&mut store, "ana", "two", 1, &["uno"]));
        store.set_password("ana", "y").unwrap();
        assert!(store.api_key_user(&two, NOW).unwrap().is_none());
        let (three, _) = done(make(&mut store, "ana", "three", 1, &["uno"]));
        store.set_totp("ana", "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ", 0, &[]).unwrap();
        assert!(store.api_key_user(&three, NOW).unwrap().is_none());
        assert!(store.api_key_user(&bobs, NOW).unwrap().is_some(), "only ana's");
        assert_eq!((store.revoke_api_keys(bob).unwrap(), store.revoke_api_keys(bob).unwrap()), (1, 0));
    }
}
