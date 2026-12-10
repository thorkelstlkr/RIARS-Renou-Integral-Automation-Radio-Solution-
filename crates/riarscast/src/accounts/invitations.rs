//! Invitations to make an account (docs/riarscast-1e.md, "Fase 1e-c"). An administrator
//! gets a token once; whoever holds it chooses the password and the TOTP of the new
//! user. The store keeps only the SHA-256 of the token.

use rusqlite::{params, OptionalExtension, TransactionBehavior};

use super::sessions::{hash_id, new_id};
use super::users::{insert_user, user_from, validate_username, NewUser, User};
use crate::store::Store;

/// Seconds an invitation stays valid: 72 hours.
pub const INVITE_MAX: i64 = 72 * 60 * 60;
/// Most invitations waiting at once.
pub const MAX_PENDING: i64 = 100;

/// Why `create_invitation` made none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InviteRefused {
    UserExists,
    TooMany,
}

/// What `accept_invitation` did.
#[derive(Debug)]
pub enum Accepted {
    Created(User),
    /// No such token, or it expired.
    NotFound,
    /// The name was taken in the meantime; the invitation is gone.
    UserExists,
}

/// A waiting invitation, without its token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invitation {
    pub username: String,
    pub created_at: i64,
    pub expires_at: i64,
}

fn db(e: rusqlite::Error) -> String {
    format!("Cannot use the invitations: {e}")
}

impl Store {
    /// A new invitation for `username` from `actor_id`: (token, expires_at). Replaces a
    /// waiting invitation for the same name, so its token stops working.
    pub fn create_invitation(
        &mut self,
        actor_id: i64,
        username: &str,
        now: i64,
    ) -> Result<Result<(String, i64), InviteRefused>, String> {
        validate_username(username)?;
        let (token, id_hash) = new_id()?;
        let expires_at = now + INVITE_MAX;
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(db)?;
        let user: Option<i64> = tx
            .query_row("SELECT id FROM users WHERE username = ?1", [username], |r| r.get(0))
            .optional()
            .map_err(db)?;
        if user.is_some() {
            return Ok(Err(InviteRefused::UserExists));
        }
        tx.execute("DELETE FROM invitations WHERE expires_at <= ?1", [now]).map_err(db)?;
        let replaced = tx.execute("DELETE FROM invitations WHERE username = ?1", [username]).map_err(db)? == 1;
        let pending: i64 = tx.query_row("SELECT COUNT(*) FROM invitations", [], |r| r.get(0)).map_err(db)?;
        if pending >= MAX_PENDING {
            return Ok(Err(InviteRefused::TooMany));
        }
        tx.execute(
            "INSERT INTO invitations (id_hash, username, created_by, created_at, expires_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id_hash, username, actor_id, now, expires_at],
        )
        .map_err(db)?;
        tx.commit().map_err(db)?;
        log::info!(
            "User id {actor_id}: invited {username}{}",
            if replaced { "; the earlier invitation no longer works" } else { "" }
        );
        Ok(Ok((token, expires_at)))
    }

    /// The invitations still valid at `now`, by name.
    pub fn invitations(&self, now: i64) -> Result<Vec<Invitation>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT username, created_at, expires_at FROM invitations WHERE expires_at > ?1 ORDER BY username")
            .map_err(db)?;
        let rows = stmt
            .query_map([now], |r| Ok(Invitation { username: r.get(0)?, created_at: r.get(1)?, expires_at: r.get(2)? }))
            .map_err(db)?;
        rows.collect::<Result<_, _>>().map_err(db)
    }

    /// Cancel the invitation for `username`. `false` when there was none.
    pub fn revoke_invitation(&self, username: &str) -> Result<bool, String> {
        let removed = self.conn.execute("DELETE FROM invitations WHERE username = ?1", [username]).map_err(db)? == 1;
        if removed {
            log::info!("Invitation for {username} cancelled");
        }
        Ok(removed)
    }

    /// The name and expiry of the invitation `token` opens, while it is valid.
    pub fn invitation(&self, token: &str, now: i64) -> Result<Option<(String, i64)>, String> {
        self.conn
            .query_row(
                "SELECT username, expires_at FROM invitations WHERE id_hash = ?1 AND expires_at > ?2",
                params![hash_id(token), now],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(db)
    }

    /// Create the user of invitation `token` from `new` (its name is taken from the
    /// invitation, never from `new`; never an administrator) and delete the invitation,
    /// in one transaction.
    pub fn accept_invitation(&mut self, token: &str, new: &NewUser, now: i64) -> Result<Accepted, String> {
        if new.totp_secret.is_none() {
            return Err("Every user needs TOTP".to_string());
        }
        let id_hash = hash_id(token);
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(db)?;
        let username: Option<String> = tx
            .query_row(
                "SELECT username FROM invitations WHERE id_hash = ?1 AND expires_at > ?2",
                params![id_hash, now],
                |r| r.get(0),
            )
            .optional()
            .map_err(db)?;
        let Some(username) = username else {
            return Ok(Accepted::NotFound);
        };
        tx.execute("DELETE FROM invitations WHERE id_hash = ?1", [&id_hash]).map_err(db)?;
        let taken: Option<i64> = tx
            .query_row("SELECT id FROM users WHERE username = ?1", [&username], |r| r.get(0))
            .optional()
            .map_err(db)?;
        if taken.is_some() {
            tx.commit().map_err(db)?;
            log::info!("Invitation for {username} dropped: the user already exists");
            return Ok(Accepted::UserExists);
        }
        let new = NewUser {
            username: username.clone(),
            password_hash: new.password_hash.clone(),
            is_admin: false,
            totp_secret: new.totp_secret.clone(),
            totp_step: new.totp_step,
            recovery_hashes: new.recovery_hashes.clone(),
        };
        let id = insert_user(&tx, &new, now)?;
        tx.commit().map_err(db)?;
        log::info!("User {username}: created from an invitation");
        Ok(Accepted::Created(user_from(&new, id, now)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A store whose user id 1 is an administrator, who sends the invitations.
    fn store() -> Store {
        let mut store = Store::open(":memory:").unwrap();
        let mut admin = new_user();
        admin.username = "admin".into();
        assert_eq!(store.create_user(&admin, 0).unwrap().id, 1);
        store
    }

    fn new_user() -> NewUser {
        NewUser {
            username: "ignored".into(),
            password_hash: "$argon2id$fake".into(),
            is_admin: true,
            totp_secret: Some("GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ".into()),
            totp_step: 7,
            recovery_hashes: vec!["h1".into()],
        }
    }

    #[test]
    fn accept_creates_a_plain_user_once() {
        let mut store = store();
        let (token, expires) = store.create_invitation(1, "ana", 1000).unwrap().unwrap();
        assert_eq!(expires, 1000 + INVITE_MAX);
        assert_eq!(store.invitation(&token, 1001).unwrap(), Some(("ana".to_string(), expires)));
        let Accepted::Created(user) = store.accept_invitation(&token, &new_user(), 1002).unwrap() else {
            panic!("not created");
        };
        assert_eq!(user.username, "ana");
        assert!(!user.is_admin);
        assert_eq!(user.totp_last_step, 7);
        assert!(matches!(store.accept_invitation(&token, &new_user(), 1003).unwrap(), Accepted::NotFound));
        assert!(store.invitation(&token, 1003).unwrap().is_none());
    }

    #[test]
    fn only_the_hash_is_stored() {
        let mut store = store();
        let (token, _) = store.create_invitation(1, "ana", 0).unwrap().unwrap();
        let stored: String = store.conn.query_row("SELECT id_hash FROM invitations", [], |r| r.get(0)).unwrap();
        assert_ne!(stored, token);
        assert_eq!(stored, hash_id(&token));
    }

    #[test]
    fn expired_replaced_and_revoked_tokens_do_not_open() {
        let mut store = store();
        let (old, _) = store.create_invitation(1, "ana", 0).unwrap().unwrap();
        assert!(store.invitation(&old, INVITE_MAX).unwrap().is_none());
        let (first, _) = store.create_invitation(1, "bea", 0).unwrap().unwrap();
        let (second, _) = store.create_invitation(1, "bea", 10).unwrap().unwrap();
        assert!(store.invitation(&first, 11).unwrap().is_none());
        assert!(store.invitation(&second, 11).unwrap().is_some());
        assert!(store.revoke_invitation("bea").unwrap());
        assert!(!store.revoke_invitation("bea").unwrap());
        assert!(store.invitation(&second, 12).unwrap().is_none());
        assert!(matches!(store.accept_invitation("made-up", &new_user(), 12).unwrap(), Accepted::NotFound));
    }

    #[test]
    fn refusals() {
        let mut store = store();
        let mut existing = new_user();
        existing.username = "carla".into();
        store.create_user(&existing, 0).unwrap();
        assert_eq!(store.create_invitation(1, "carla", 0).unwrap(), Err(InviteRefused::UserExists));
        assert!(store.create_invitation(1, "Bad Name", 0).is_err());
        for n in 0..MAX_PENDING {
            store.create_invitation(1, &format!("user{n}"), 0).unwrap().unwrap();
        }
        assert_eq!(store.create_invitation(1, "onemore", 0).unwrap(), Err(InviteRefused::TooMany));
        // Re-inviting a waiting name replaces it, so it is not refused.
        assert!(store.create_invitation(1, "user0", 0).unwrap().is_ok());
        assert_eq!(store.invitations(1).unwrap().len(), MAX_PENDING as usize);
    }

    #[test]
    fn a_name_taken_meanwhile_drops_the_invitation() {
        let mut store = store();
        let (token, _) = store.create_invitation(1, "dani", 0).unwrap().unwrap();
        let mut existing = new_user();
        existing.username = "dani".into();
        store.create_user(&existing, 0).unwrap();
        assert!(matches!(store.accept_invitation(&token, &new_user(), 1).unwrap(), Accepted::UserExists));
        assert!(store.invitations(1).unwrap().is_empty());
    }
}
