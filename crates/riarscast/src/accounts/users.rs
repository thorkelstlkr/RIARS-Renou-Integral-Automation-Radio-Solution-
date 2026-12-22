//! Users in `riarscast.db` (schema 2, docs/riarscast-1c.md). The store keeps PHC
//! strings, TOTP secrets and recovery-code hashes; it never sees a password. Changing a
//! password or the TOTP closes all of the user's sessions.

use rusqlite::{params, OptionalExtension, TransactionBehavior};

use crate::store::Store;

/// `Debug` hides the password hash and the TOTP secret.
#[derive(Clone, PartialEq, Eq)]
pub struct User {
    pub id: i64,
    pub username: String,
    pub password_hash: String,
    pub is_admin: bool,
    pub totp_secret: Option<String>,
    pub totp_last_step: i64,
    pub created_at: i64,
}

impl std::fmt::Debug for User {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("User")
            .field("id", &self.id)
            .field("username", &self.username)
            .field("is_admin", &self.is_admin)
            .field("has_totp", &self.totp_secret.is_some())
            .field("totp_last_step", &self.totp_last_step)
            .field("created_at", &self.created_at)
            .finish_non_exhaustive()
    }
}

/// What `create_user` stores. Administrators need a TOTP secret.
pub struct NewUser {
    pub username: String,
    pub password_hash: String,
    pub is_admin: bool,
    pub totp_secret: Option<String>,
    /// The step of the code that confirmed the secret, so it cannot be used again.
    pub totp_step: i64,
    pub recovery_hashes: Vec<String>,
}

/// 3 to 32 characters of a-z, 0-9, '.', '_' and '-', starting with a letter.
pub fn validate_username(username: &str) -> Result<(), String> {
    let ok = (3..=32).contains(&username.len())
        && username.starts_with(|c: char| c.is_ascii_lowercase())
        && username.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b));
    if ok {
        Ok(())
    } else {
        Err(format!(
            "Bad user name \"{}\": 3 to 32 characters of a-z, 0-9, '.', '_' and '-', starting with a letter",
            username.escape_debug()
        ))
    }
}

fn row_to_user(row: &rusqlite::Row<'_>) -> rusqlite::Result<User> {
    Ok(User {
        id: row.get(0)?,
        username: row.get(1)?,
        password_hash: row.get(2)?,
        is_admin: row.get::<_, i64>(3)? != 0,
        totp_secret: row.get(4)?,
        totp_last_step: row.get(5)?,
        created_at: row.get(6)?,
    })
}

const USER_COLUMNS: &str = "id, username, password_hash, is_admin, totp_secret, totp_last_step, created_at";

/// Insert `new` and its recovery codes; returns the id. The caller checked the name.
pub(crate) fn insert_user(tx: &rusqlite::Transaction<'_>, new: &NewUser, now: i64) -> Result<i64, String> {
    tx.execute(
        "INSERT INTO users (username, password_hash, is_admin, totp_secret, totp_last_step, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![new.username, new.password_hash, i64::from(new.is_admin), new.totp_secret, new.totp_step, now],
    )
    .map_err(|e| format!("Cannot save user \"{}\": {e}", new.username))?;
    let id = tx.last_insert_rowid();
    for hash in &new.recovery_hashes {
        tx.execute("INSERT INTO recovery_codes (user_id, code_hash) VALUES (?1, ?2)", params![id, hash])
            .map_err(|e| format!("Cannot save the recovery codes: {e}"))?;
    }
    Ok(id)
}

pub(crate) fn user_from(new: &NewUser, id: i64, now: i64) -> User {
    User {
        id,
        username: new.username.clone(),
        password_hash: new.password_hash.clone(),
        is_admin: new.is_admin,
        totp_secret: new.totp_secret.clone(),
        totp_last_step: new.totp_step,
        created_at: now,
    }
}

/// What `set_admin_by` did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdminChange {
    Done,
    /// The actor is no longer an administrator, or is the target.
    Forbidden,
    NotFound,
    /// It would leave no administrator.
    LastAdmin,
}

/// Log the user out everywhere: after a new password, TOTP or role.
pub(crate) fn close_sessions(tx: &rusqlite::Transaction<'_>, user_id: i64) -> Result<(), String> {
    tx.execute("DELETE FROM sessions WHERE user_id = ?1", [user_id])
        .map(|_| ())
        .map_err(|e| format!("Cannot close the sessions of user id {user_id}: {e}"))
}

impl Store {
    /// The user, its TOTP step and its recovery codes, in one transaction.
    pub fn create_user(&mut self, new: &NewUser, now: i64) -> Result<User, String> {
        validate_username(&new.username)?;
        if new.totp_secret.is_none() {
            return Err("Every user needs TOTP".to_string());
        }
        let tx = self.conn.transaction().map_err(|e| format!("Cannot start a transaction: {e}"))?;
        let exists: Option<i64> = tx
            .query_row("SELECT id FROM users WHERE username = ?1", [&new.username], |r| r.get(0))
            .optional()
            .map_err(|e| format!("Cannot look up user \"{}\": {e}", new.username))?;
        if exists.is_some() {
            return Err(format!("User \"{}\" already exists", new.username));
        }
        let id = insert_user(&tx, new, now)?;
        tx.commit().map_err(|e| format!("Cannot save user \"{}\": {e}", new.username))?;
        log::info!("User {}: created{}", new.username, if new.is_admin { " (administrator)" } else { "" });
        Ok(user_from(new, id, now))
    }

    pub fn get_user(&self, username: &str) -> Result<Option<User>, String> {
        self.conn
            .query_row(&format!("SELECT {USER_COLUMNS} FROM users WHERE username = ?1"), [username], row_to_user)
            .optional()
            .map_err(|e| format!("Cannot read user \"{username}\": {e}"))
    }

    /// Every user, by name.
    pub fn users(&self) -> Result<Vec<User>, String> {
        let mut stmt = self
            .conn
            .prepare(&format!("SELECT {USER_COLUMNS} FROM users ORDER BY username"))
            .map_err(|e| format!("Cannot read the users: {e}"))?;
        let rows = stmt.query_map([], row_to_user).map_err(|e| format!("Cannot read the users: {e}"))?;
        rows.collect::<Result<_, _>>().map_err(|e| format!("Cannot read the users: {e}"))
    }

    /// `actor_id` makes `username` an administrator (`admin`) or takes it away. All in one
    /// transaction that writes: the actor is still an administrator and is not the
    /// target, the target exists, and taking it away leaves another administrator; the
    /// target's sessions close in the same transaction. A change to what already is,
    /// is `Done` and writes nothing.
    pub fn set_admin_by(&mut self, actor_id: i64, username: &str, admin: bool) -> Result<AdminChange, String> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| format!("Cannot start a transaction: {e}"))?;
        let actor_admin: Option<i64> = tx
            .query_row("SELECT is_admin FROM users WHERE id = ?1", [actor_id], |r| r.get(0))
            .optional()
            .map_err(|e| format!("Cannot read user id {actor_id}: {e}"))?;
        if actor_admin != Some(1) {
            return Ok(AdminChange::Forbidden);
        }
        let target: Option<(i64, i64)> = tx
            .query_row("SELECT id, is_admin FROM users WHERE username = ?1", [username], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()
            .map_err(|e| format!("Cannot read user \"{username}\": {e}"))?;
        let Some((target, was_admin)) = target else {
            return Ok(AdminChange::NotFound);
        };
        if target == actor_id {
            return Ok(AdminChange::Forbidden);
        }
        if (was_admin != 0) == admin {
            return Ok(AdminChange::Done);
        }
        if !admin {
            let others: i64 = tx
                .query_row("SELECT COUNT(*) FROM users WHERE is_admin = 1 AND id <> ?1", [target], |r| r.get(0))
                .map_err(|e| format!("Cannot count the administrators: {e}"))?;
            if others == 0 {
                return Ok(AdminChange::LastAdmin);
            }
        }
        tx.execute("UPDATE users SET is_admin = ?1 WHERE id = ?2", params![i64::from(admin), target])
            .map_err(|e| format!("Cannot save user \"{username}\": {e}"))?;
        if !admin {
            close_sessions(&tx, target)?;
        }
        tx.commit().map_err(|e| format!("Cannot save user \"{username}\": {e}"))?;
        if admin {
            log::info!("User id {actor_id}: made {username} an administrator");
        } else {
            log::info!("User id {actor_id}: {username} is no longer an administrator; their sessions were closed");
        }
        Ok(AdminChange::Done)
    }

    pub(crate) fn user_id(tx: &rusqlite::Transaction<'_>, username: &str) -> Result<i64, String> {
        tx.query_row("SELECT id FROM users WHERE username = ?1", [username], |r| r.get(0))
            .optional()
            .map_err(|e| format!("Cannot read user \"{username}\": {e}"))?
            .ok_or_else(|| format!("No user \"{username}\""))
    }

    /// New password hash; clears the failed-login delay and the TOTP counter, forgets the
    /// user's known devices and closes the user's sessions.
    pub fn set_password(&mut self, username: &str, phc: &str) -> Result<(), String> {
        let tx = self.conn.transaction().map_err(|e| format!("Cannot start a transaction: {e}"))?;
        let id = Self::user_id(&tx, username)?;
        tx.execute(
            "UPDATE users SET password_hash = ?1, failed_logins = 0, next_login_at = 0 WHERE id = ?2",
            params![phc, id],
        )
        .map_err(|e| format!("Cannot save the password of \"{username}\": {e}"))?;
        crate::accounts::sessions::clear_user_delays(&tx, id, true)?;
        close_sessions(&tx, id)?;
        crate::accounts::keys::revoke_all(&tx, id)?;
        crate::dj::accounts::revoke(&tx, id)?;
        tx.commit().map_err(|e| format!("Cannot save the password of \"{username}\": {e}"))?;
        log::info!("User {username}: password changed; sessions closed, API keys and DJ password revoked");
        Ok(())
    }

    /// New TOTP secret, confirmed at `step`, and new recovery codes (the old ones go);
    /// clears the TOTP counter and closes the user's sessions.
    pub fn set_totp(&mut self, username: &str, secret: &str, step: i64, recovery_hashes: &[String]) -> Result<(), String> {
        let tx = self.conn.transaction().map_err(|e| format!("Cannot start a transaction: {e}"))?;
        let id = Self::user_id(&tx, username)?;
        tx.execute("UPDATE users SET totp_secret = ?1, totp_last_step = ?2 WHERE id = ?3", params![secret, step, id])
            .map_err(|e| format!("Cannot save the TOTP of \"{username}\": {e}"))?;
        tx.execute("DELETE FROM recovery_codes WHERE user_id = ?1", [id])
            .map_err(|e| format!("Cannot replace the recovery codes: {e}"))?;
        for hash in recovery_hashes {
            tx.execute("INSERT INTO recovery_codes (user_id, code_hash) VALUES (?1, ?2)", params![id, hash])
                .map_err(|e| format!("Cannot save the recovery codes: {e}"))?;
        }
        crate::accounts::sessions::clear_user_delays(&tx, id, false)?;
        close_sessions(&tx, id)?;
        crate::accounts::keys::revoke_all(&tx, id)?;
        crate::dj::accounts::revoke(&tx, id)?;
        tx.commit().map_err(|e| format!("Cannot save the TOTP of \"{username}\": {e}"))?;
        log::info!("User {username}: TOTP and recovery codes replaced; sessions closed, API keys and DJ password revoked");
        Ok(())
    }

    /// Take `step` as used. `false` when it (or a later one) already was, also when two
    /// requests race for it.
    pub fn record_totp_step(&self, user_id: i64, step: i64) -> Result<bool, String> {
        self.conn
            .execute(
                "UPDATE users SET totp_last_step = ?1 WHERE id = ?2 AND totp_last_step < ?1",
                params![step, user_id],
            )
            .map(|changed| changed == 1)
            .map_err(|e| format!("Cannot record the TOTP step: {e}"))
    }

    /// Use up a recovery code. `false` when the user has no such code (or it was used).
    pub fn use_recovery_code(&self, user_id: i64, code_hash: &str) -> Result<bool, String> {
        let used = self
            .conn
            .execute("DELETE FROM recovery_codes WHERE user_id = ?1 AND code_hash = ?2", params![user_id, code_hash])
            .map(|changed| changed == 1)
            .map_err(|e| format!("Cannot use the recovery code: {e}"))?;
        if used {
            let left: i64 = self
                .conn
                .query_row("SELECT COUNT(*) FROM recovery_codes WHERE user_id = ?1", [user_id], |r| r.get(0))
                .map_err(|e| format!("Cannot count the recovery codes: {e}"))?;
            if left <= 2 {
                log::warn!("User id {user_id}: recovery code used; {left} left");
            } else {
                log::info!("User id {user_id}: recovery code used");
            }
        }
        Ok(used)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn admin(name: &str) -> NewUser {
        NewUser {
            username: name.into(),
            password_hash: "$argon2id$fake".into(),
            is_admin: true,
            totp_secret: Some("GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ".into()),
            totp_step: 100,
            recovery_hashes: vec!["h1".into(), "h2".into()],
        }
    }

    fn sessions(store: &Store, user_id: i64) -> i64 {
        store.conn.query_row("SELECT COUNT(*) FROM sessions WHERE user_id = ?1", [user_id], |r| r.get(0)).unwrap()
    }

    fn add_session(store: &Store, user_id: i64, id: &str) {
        store
            .conn
            .execute(
                "INSERT INTO sessions (id_hash, user_id, pending_totp, csrf_token, created_at, last_seen) VALUES (?1, ?2, 0, 'c', 0, 0)",
                params![id, user_id],
            )
            .unwrap();
    }

    #[test]
    fn debug_hides_the_secrets() {
        let mut store = Store::open(":memory:").unwrap();
        let user = store.create_user(&admin("admin"), 0).unwrap();
        let shown = format!("{user:?}");
        assert!(shown.contains("admin") && !shown.contains("GEZDGNBV") && !shown.contains("argon2"), "{shown}");
    }

    #[test]
    fn usernames_are_checked() {
        for good in ["admin", "kike.r", "a_1-b"] {
            assert!(validate_username(good).is_ok(), "{good}");
        }
        for bad in ["ab", "Admin", "1admin", "ad min", "admin/x", "ádmin", &"a".repeat(33)] {
            assert!(validate_username(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_user_is_created_once_with_its_step() {
        let mut store = Store::open(":memory:").unwrap();
        let user = store.create_user(&admin("admin"), 5).unwrap();
        assert_eq!(store.get_user("admin").unwrap().unwrap(), user);
        assert_eq!(user.totp_last_step, 100);
        assert_eq!(store.create_user(&admin("admin"), 6).unwrap_err(), "User \"admin\" already exists");
        assert!(store.get_user("other").unwrap().is_none());
    }

    #[test]
    fn an_admin_without_totp_cannot_be_stored() {
        let mut store = Store::open(":memory:").unwrap();
        let mut new = admin("admin");
        new.totp_secret = None;
        assert!(store.create_user(&new, 0).is_err());
        // Not even past the check, straight into the table.
        let raw = store.conn.execute(
            "INSERT INTO users (username, password_hash, is_admin, totp_secret, created_at) VALUES ('x', 'h', 1, NULL, 0)",
            [],
        );
        assert!(raw.is_err());
    }

    #[test]
    fn steps_and_recovery_codes_are_used_once() {
        let mut store = Store::open(":memory:").unwrap();
        let user = store.create_user(&admin("admin"), 0).unwrap();
        assert!(!store.record_totp_step(user.id, 100).unwrap());
        assert!(store.record_totp_step(user.id, 101).unwrap());
        assert!(!store.record_totp_step(user.id, 101).unwrap());
        assert!(store.use_recovery_code(user.id, "h1").unwrap());
        assert!(!store.use_recovery_code(user.id, "h1").unwrap());
        assert!(!store.use_recovery_code(user.id, "nope").unwrap());
    }

    #[test]
    fn password_and_totp_changes_close_the_sessions() {
        let mut store = Store::open(":memory:").unwrap();
        let user = store.create_user(&admin("admin"), 0).unwrap();
        add_session(&store, user.id, "s1");
        store.set_password("admin", "$argon2id$new").unwrap();
        assert_eq!(sessions(&store, user.id), 0);
        assert_eq!(store.get_user("admin").unwrap().unwrap().password_hash, "$argon2id$new");

        add_session(&store, user.id, "s2");
        store.set_totp("admin", "NEWSECRET", 200, &["h9".to_string()]).unwrap();
        assert_eq!(sessions(&store, user.id), 0);
        let user = store.get_user("admin").unwrap().unwrap();
        assert_eq!(user.totp_secret.as_deref(), Some("NEWSECRET"));
        assert_eq!(user.totp_last_step, 200);
        assert!(!store.use_recovery_code(user.id, "h1").unwrap());
        assert!(store.use_recovery_code(user.id, "h9").unwrap());
        assert_eq!(store.set_password("ghost", "x").unwrap_err(), "No user \"ghost\"");
    }

    #[test]
    fn set_admin_by_checks_everything_in_its_transaction() {
        let mut store = Store::open(":memory:").unwrap();
        let ana = store.create_user(&admin("ana"), 0).unwrap();
        let mut plain = admin("bea");
        plain.is_admin = false;
        let bea = store.create_user(&plain, 0).unwrap();

        // Nobody changes themself; a missing user is NotFound; a plain user cannot act.
        assert_eq!(store.set_admin_by(ana.id, "ana", false).unwrap(), AdminChange::Forbidden);
        assert_eq!(store.set_admin_by(ana.id, "ana", true).unwrap(), AdminChange::Forbidden);
        assert_eq!(store.set_admin_by(ana.id, "ghost", true).unwrap(), AdminChange::NotFound);
        assert_eq!(store.set_admin_by(bea.id, "ana", false).unwrap(), AdminChange::Forbidden);

        add_session(&store, bea.id, "s-bea");
        assert_eq!(store.set_admin_by(ana.id, "bea", true).unwrap(), AdminChange::Done);
        assert!(store.get_user("bea").unwrap().unwrap().is_admin);
        assert_eq!(sessions(&store, bea.id), 1, "being made administrator keeps the sessions");
        assert_eq!(store.set_admin_by(ana.id, "bea", true).unwrap(), AdminChange::Done);

        add_session(&store, ana.id, "s-ana");
        assert_eq!(store.set_admin_by(bea.id, "ana", false).unwrap(), AdminChange::Done);
        assert!(!store.get_user("ana").unwrap().unwrap().is_admin);
        assert_eq!(sessions(&store, ana.id), 0, "losing it closes them");
        // Ana is no longer an administrator, so she cannot act any more.
        assert_eq!(store.set_admin_by(ana.id, "bea", false).unwrap(), AdminChange::Forbidden);
    }

    #[test]
    fn two_administrators_removing_each_other_leave_one() {
        let dir = std::env::temp_dir().join(format!("riarscast-admins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("riarscast.db").to_str().unwrap().to_string();
        let (ana, bea) = {
            let mut store = Store::open(&path).unwrap();
            (store.create_user(&admin("ana"), 0).unwrap().id, store.create_user(&admin("bea"), 0).unwrap().id)
        };
        for _ in 0..20 {
            let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
            let threads: Vec<_> = [(ana, "bea"), (bea, "ana")]
                .into_iter()
                .map(|(actor, target)| {
                    let (path, barrier) = (path.clone(), std::sync::Arc::clone(&barrier));
                    std::thread::spawn(move || {
                        let mut store = Store::open(&path).unwrap();
                        barrier.wait();
                        store.set_admin_by(actor, target, false).unwrap()
                    })
                })
                .collect();
            let results: Vec<AdminChange> = threads.into_iter().map(|t| t.join().unwrap()).collect();
            let store = Store::open(&path).unwrap();
            let admins: i64 = store.conn.query_row("SELECT COUNT(*) FROM users WHERE is_admin = 1", [], |r| r.get(0)).unwrap();
            assert_eq!(admins, 1, "{results:?}");
            assert_eq!(results.iter().filter(|r| **r == AdminChange::Done).count(), 1, "{results:?}");
            // Put both back for the next round.
            store.conn.execute("UPDATE users SET is_admin = 1", []).unwrap();
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
