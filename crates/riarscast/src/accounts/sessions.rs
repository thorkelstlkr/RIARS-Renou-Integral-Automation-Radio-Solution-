//! Sessions, known devices and the sign-in delays, in `riarscast.db` (schema 4,
//! docs/riarscast-1e.md). Times are Unix seconds, passed in so tests can move the clock.

use data_encoding::{BASE64URL_NOPAD, HEXLOWER};
use hmac::{Hmac, Mac};
use rusqlite::{params, OptionalExtension, TransactionBehavior};
use sha2::{Digest, Sha256};

use crate::store::Store;

/// A full session ends after this long unused...
pub const SESSION_IDLE: i64 = 30 * 60;
/// ...or this long after it began.
pub const SESSION_MAX: i64 = 12 * 60 * 60;
/// A session waiting for its TOTP code lasts this long.
pub const PENDING_MAX: i64 = 5 * 60;
/// Wrong codes a waiting session may send.
pub const PENDING_TRIES: i64 = 3;
/// A device cookie nobody used for this long is forgotten.
pub const DEVICE_MAX_IDLE: i64 = 365 * 24 * 60 * 60;
/// How long a reservation holds a bucket while Argon2 runs.
const HOLD: i64 = 5;
/// Rows of `login_delays` kept at most.
const MAX_DELAY_ROWS: i64 = 1_000_000;
/// Longest wait of a client or device bucket, and of the account's TOTP counter.
pub const CLIENT_CAP: i64 = 60;
pub const TOTP_CAP: i64 = 3600;

/// The seconds to wait after `failed` failures: none for the first three, then doubling
/// up to `cap`.
pub fn delay_after(failed: i64, cap: i64) -> i64 {
    if failed < 3 {
        0
    } else {
        (1i64 << (failed.min(16) - 3)).min(cap)
    }
}

/// HMAC-SHA256 of `parts`, each preceded by its length, so two different lists never
/// give the same input. Hex.
pub fn login_mac(key: &[u8; 32], parts: &[&[u8]]) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts any key length");
    for part in parts {
        mac.update(&(part.len() as u32).to_be_bytes());
        mac.update(part);
    }
    HEXLOWER.encode(&mac.finalize().into_bytes())
}

/// The bucket of a name signing in from a client (`client_key` of its IP), and the key
/// `unlock` finds it by. The same for names that exist and names that do not.
pub fn client_bucket(key: &[u8; 32], name: &str, client: &str) -> (String, String) {
    (format!("c:{}", login_mac(key, &[b"c", name.as_bytes(), client.as_bytes()])), name_key(key, name))
}

fn name_key(key: &[u8; 32], name: &str) -> String {
    format!("n:{}", login_mac(key, &[b"n", name.as_bytes()]))
}

pub fn device_bucket(device_hash: &str) -> String {
    format!("d:{device_hash}")
}

pub fn totp_bucket(user_id: i64) -> String {
    format!("t:{user_id}")
}

/// 32 random bytes: (Base64 URL for the cookie, hex SHA-256 to store).
pub fn new_id() -> Result<(String, String), String> {
    let mut bytes = [0u8; 32];
    getrandom::getrandom(&mut bytes).map_err(|e| format!("No random numbers: {e}"))?;
    let id = BASE64URL_NOPAD.encode(&bytes);
    let hash = hash_id(&id);
    Ok((id, hash))
}

/// The stored form of a cookie value.
pub fn hash_id(id: &str) -> String {
    HEXLOWER.encode(&Sha256::digest(id.as_bytes()))
}

/// `Debug` hides the CSRF token.
#[derive(Clone, PartialEq, Eq)]
pub struct Session {
    pub id_hash: String,
    pub user_id: i64,
    pub username: String,
    pub is_admin: bool,
    pub pending_totp: bool,
    pub csrf_token: String,
    pub bucket: String,
    pub by_device: bool,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("user_id", &self.user_id)
            .field("username", &self.username)
            .field("pending_totp", &self.pending_totp)
            .field("by_device", &self.by_device)
            .finish_non_exhaustive()
    }
}

/// What a reservation of a delay bucket gave.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delay {
    /// Reserved; `previous` is the `next_at` to put back if the attempt does not count.
    Taken { previous: i64 },
    /// Not yet: try again in this many seconds.
    Wait { seconds: i64 },
}

fn db(e: rusqlite::Error) -> String {
    format!("Database error: {e}")
}

impl Store {
    /// A new session. A waiting one (`pending_totp`) that did not come in by a device
    /// replaces the user's other waiting one without a device. Returns (cookie value,
    /// session).
    pub fn create_session(
        &self,
        user_id: i64,
        pending_totp: bool,
        bucket: &str,
        by_device: bool,
        now: i64,
    ) -> Result<(String, Session), String> {
        let (id, id_hash) = new_id()?;
        let (csrf, _) = new_id()?;
        let tx = self.conn.unchecked_transaction().map_err(db)?;
        let (username, is_admin): (String, i64) = tx
            .query_row("SELECT username, is_admin FROM users WHERE id = ?1", [user_id], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(db)?;
        if pending_totp && !by_device {
            tx.execute(
                "DELETE FROM sessions WHERE user_id = ?1 AND pending_totp = 1 AND by_device = 0",
                [user_id],
            )
            .map_err(db)?;
        }
        tx.execute(
            "INSERT INTO sessions (id_hash, user_id, pending_totp, csrf_token, created_at, last_seen, bucket, by_device) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?5, ?6, ?7)",
            params![id_hash, user_id, i64::from(pending_totp), csrf, now, bucket, i64::from(by_device)],
        )
        .map_err(db)?;
        tx.commit().map_err(db)?;
        let session = Session {
            id_hash,
            user_id,
            username,
            is_admin: is_admin != 0,
            pending_totp,
            csrf_token: csrf,
            bucket: bucket.to_string(),
            by_device,
        };
        Ok((id, session))
    }

    /// The session of a cookie value, or `None` when there is none or it ran out (then
    /// it is deleted). Renews `last_seen` of a full one.
    pub fn session(&self, id: &str, now: i64) -> Result<Option<Session>, String> {
        let id_hash = hash_id(id);
        let row = self
            .conn
            .query_row(
                "SELECT s.user_id, u.username, u.is_admin, s.pending_totp, s.csrf_token, s.bucket, s.by_device, \
                 s.created_at, s.last_seen FROM sessions s JOIN users u ON u.id = s.user_id WHERE s.id_hash = ?1",
                [&id_hash],
                |r| {
                    Ok((
                        Session {
                            id_hash: id_hash.clone(),
                            user_id: r.get(0)?,
                            username: r.get(1)?,
                            is_admin: r.get::<_, i64>(2)? != 0,
                            pending_totp: r.get::<_, i64>(3)? != 0,
                            csrf_token: r.get(4)?,
                            bucket: r.get(5)?,
                            by_device: r.get::<_, i64>(6)? != 0,
                        },
                        r.get::<_, i64>(7)?,
                        r.get::<_, i64>(8)?,
                    ))
                },
            )
            .optional()
            .map_err(db)?;
        let Some((session, created_at, last_seen)) = row else {
            return Ok(None);
        };
        if !alive(session.pending_totp, created_at, last_seen, now) {
            self.delete_session(&id_hash)?;
            return Ok(None);
        }
        if !session.pending_totp {
            self.conn
                .execute("UPDATE sessions SET last_seen = ?1 WHERE id_hash = ?2", params![now, id_hash])
                .map_err(db)?;
        }
        Ok(Some(session))
    }

    /// Whether the session, waiting for its code or full, has not been closed.
    pub fn session_exists(&self, id_hash: &str) -> Result<bool, String> {
        self.conn
            .query_row("SELECT EXISTS (SELECT 1 FROM sessions WHERE id_hash = ?1)", [id_hash], |r| r.get(0))
            .map_err(db)
    }

    /// A full session that has not run out, for the open WebSockets. Does not renew it.
    pub fn session_alive(&self, id_hash: &str, now: i64) -> Result<bool, String> {
        let row: Option<(i64, i64, i64)> = self
            .conn
            .query_row(
                "SELECT pending_totp, created_at, last_seen FROM sessions WHERE id_hash = ?1",
                [id_hash],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(db)?;
        Ok(matches!(row, Some((0, created_at, last_seen)) if alive(false, created_at, last_seen, now)))
    }

    /// One more wrong code for a waiting session; the third deletes it. `true` when it
    /// was deleted (or was already gone).
    pub fn totp_failed(&self, id_hash: &str) -> Result<bool, String> {
        let failures: Option<i64> = self
            .conn
            .query_row(
                "UPDATE sessions SET totp_failures = totp_failures + 1 WHERE id_hash = ?1 RETURNING totp_failures",
                [id_hash],
                |r| r.get(0),
            )
            .optional()
            .map_err(db)?;
        match failures {
            Some(n) if n < PENDING_TRIES => Ok(false),
            Some(_) => {
                self.delete_session(id_hash)?;
                Ok(true)
            }
            None => Ok(true),
        }
    }

    /// `false` when it was gone already.
    pub fn delete_session(&self, id_hash: &str) -> Result<bool, String> {
        self.conn.execute("DELETE FROM sessions WHERE id_hash = ?1", [id_hash]).map(|deleted| deleted == 1).map_err(db)
    }

    /// Ran-out sessions, devices unused for a year, API keys long expired, delay rows that delay nothing, and the
    /// oldest delay rows above the limit. The rules never look at whether a name exists.
    pub fn delete_expired(&self, now: i64) -> Result<usize, String> {
        let mut deleted = 0;
        deleted += self
            .conn
            .execute(
                "DELETE FROM sessions WHERE (pending_totp = 1 AND created_at <= ?1) \
                 OR (pending_totp = 0 AND (last_seen <= ?2 OR created_at <= ?3))",
                params![now - PENDING_MAX, now - SESSION_IDLE, now - SESSION_MAX],
            )
            .map_err(db)?;
        deleted += self
            .conn
            .execute("DELETE FROM devices WHERE last_used <= ?1", [now - DEVICE_MAX_IDLE])
            .map_err(db)?;
        deleted += self
            .conn
            .execute("DELETE FROM invitations WHERE expires_at <= ?1", [now])
            .map_err(db)?;
        deleted += self
            .conn
            .execute("DELETE FROM api_keys WHERE expires_at <= ?1", [now - crate::accounts::keys::KEEP_EXPIRED])
            .map_err(db)?;
        deleted += self
            .conn
            .execute(
                "DELETE FROM login_delays WHERE next_at <= ?1 AND (failed < 3 OR updated_at <= ?2)",
                params![now, now - 24 * 60 * 60],
            )
            .map_err(db)?;
        deleted += self
            .conn
            .execute(
                "DELETE FROM login_delays WHERE key IN (SELECT key FROM login_delays ORDER BY updated_at DESC \
                 LIMIT -1 OFFSET ?1)",
                [MAX_DELAY_ROWS],
            )
            .map_err(db)?;
        Ok(deleted)
    }

    /// Reserve an attempt in a delay bucket before any password work, so attempts at
    /// the same time cannot skip the delay.
    pub fn reserve_login(&self, key: &str, name_key: Option<&str>, now: i64) -> Result<Delay, String> {
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate).map_err(db)?;
        let next_at: Option<i64> = tx
            .query_row("SELECT next_at FROM login_delays WHERE key = ?1", [key], |r| r.get(0))
            .optional()
            .map_err(db)?;
        if let Some(next_at) = next_at {
            if next_at > now {
                return Ok(Delay::Wait { seconds: (next_at - now).max(1) });
            }
        }
        tx.execute(
            "INSERT INTO login_delays (key, name_key, failed, next_at, updated_at) VALUES (?1, ?2, 0, ?3, ?4) \
             ON CONFLICT(key) DO UPDATE SET next_at = ?3, updated_at = ?4",
            params![key, name_key, now + HOLD, now],
        )
        .map_err(db)?;
        tx.commit().map_err(db)?;
        Ok(Delay::Taken { previous: next_at.unwrap_or(0) })
    }

    /// Give back the reservation made at `now`: the attempt does not count. Only that
    /// hold is undone; a delay another attempt set meanwhile stays.
    pub fn release_login(&self, key: &str, previous: i64, now: i64) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE login_delays SET next_at = ?1 WHERE key = ?2 AND next_at = ?3",
                params![previous, key, now + HOLD],
            )
            .map(|_| ())
            .map_err(db)
    }

    /// One more failure of the attempt reserved at `now`: the bucket waits
    /// `delay_after(failed, cap)`. A slow attempt replaces its own hold but never
    /// shortens a later delay. Returns `failed`.
    pub fn login_failed(&self, key: &str, cap: i64, now: i64) -> Result<i64, String> {
        let failed: i64 = self
            .conn
            .query_row(
                "INSERT INTO login_delays (key, failed, next_at, updated_at) VALUES (?1, 1, ?2, ?2) \
                 ON CONFLICT(key) DO UPDATE SET failed = failed + 1, updated_at = ?2 RETURNING failed",
                params![key, now],
                |r| r.get(0),
            )
            .map_err(db)?;
        self.conn
            .execute(
                "UPDATE login_delays SET next_at = CASE WHEN next_at = ?3 THEN ?1 ELSE MAX(next_at, ?1) END \
                 WHERE key = ?2",
                params![now + delay_after(failed, cap), key, now + HOLD],
            )
            .map(|_| failed)
            .map_err(db)
    }

    /// Back to zero: the right TOTP code.
    pub fn login_cleared(&self, key: &str) -> Result<(), String> {
        self.conn.execute("DELETE FROM login_delays WHERE key = ?1", [key]).map(|_| ()).map_err(db)
    }

    /// Only reads: the seconds still to wait, if any.
    pub fn login_wait(&self, key: &str, now: i64) -> Result<Option<i64>, String> {
        let next_at: Option<i64> = self
            .conn
            .query_row("SELECT next_at FROM login_delays WHERE key = ?1", [key], |r| r.get(0))
            .optional()
            .map_err(db)?;
        Ok(next_at.filter(|&at| at > now).map(|at| at - now))
    }

    /// Whether `device_hash` is a known device of `user_id`; renews its `last_used`.
    pub fn device_for(&self, device_hash: &str, user_id: i64, now: i64) -> Result<bool, String> {
        self.conn
            .execute(
                "UPDATE devices SET last_used = ?1 WHERE id_hash = ?2 AND user_id = ?3",
                params![now, device_hash, user_id],
            )
            .map(|changed| changed == 1)
            .map_err(db)
    }

    /// A new known device of `user_id`; returns the cookie value.
    pub fn create_device(&self, user_id: i64, now: i64) -> Result<String, String> {
        let (id, id_hash) = new_id()?;
        self.conn
            .execute(
                "INSERT INTO devices (id_hash, user_id, created_at, last_used) VALUES (?1, ?2, ?3, ?3)",
                params![id_hash, user_id, now],
            )
            .map_err(db)?;
        Ok(id)
    }

    /// Clear every delay of `username`: its client buckets from any IP, its devices' and
    /// its TOTP counter. Works for a name that does not exist too.
    pub fn unlock(&self, login_key: &[u8; 32], username: &str) -> Result<(), String> {
        let tx = self.conn.unchecked_transaction().map_err(db)?;
        tx.execute("DELETE FROM login_delays WHERE name_key = ?1", [name_key(login_key, username)])
            .map_err(db)?;
        let user_id: Option<i64> = tx
            .query_row("SELECT id FROM users WHERE username = ?1", [username], |r| r.get(0))
            .optional()
            .map_err(db)?;
        if let Some(user_id) = user_id {
            clear_user_delays(&tx, user_id, false)?;
        }
        tx.commit().map_err(db)?;
        log::info!("Sign-in delays of {} cleared", username.escape_debug());
        Ok(())
    }
}

/// Inside a transaction: the TOTP counter and the device buckets of `user_id`, and the
/// devices themselves when `forget_devices`.
pub(crate) fn clear_user_delays(tx: &rusqlite::Transaction<'_>, user_id: i64, forget_devices: bool) -> Result<(), String> {
    tx.execute("DELETE FROM login_delays WHERE key = ?1", [totp_bucket(user_id)]).map_err(db)?;
    tx.execute(
        "DELETE FROM login_delays WHERE key IN (SELECT 'd:' || id_hash FROM devices WHERE user_id = ?1)",
        [user_id],
    )
    .map_err(db)?;
    if forget_devices {
        tx.execute("DELETE FROM devices WHERE user_id = ?1", [user_id]).map_err(db)?;
    }
    Ok(())
}

fn alive(pending: bool, created_at: i64, last_seen: i64, now: i64) -> bool {
    if pending {
        now - created_at < PENDING_MAX
    } else {
        now - last_seen < SESSION_IDLE && now - created_at < SESSION_MAX
    }
}

#[cfg(test)]
mod tests;
