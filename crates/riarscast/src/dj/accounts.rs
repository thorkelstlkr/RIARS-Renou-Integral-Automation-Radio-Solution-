//! The DJ credentials of the panel's users (docs/riarscast-2c2.md): one per user, for
//! every station where their role has `Dj`. The password is 160 random bits made here and
//! shown once, so its SHA-256 is enough: nobody can guess it, with or without Argon2.

use data_encoding::BASE32_NOPAD;
use rusqlite::{params, OptionalExtension};

use crate::accounts::sessions::hash_id;
use crate::auth::same;
use crate::authz::{allows, Permission, Rule};
use crate::store::Store;

/// The user name a DJ types is this and the panel's user name.
pub const LOGIN_PREFIX: &str = "dj-";

/// Who connected, and the hash they connected with: a new password cuts the old one off.
#[derive(Clone)]
pub struct DjUser {
    pub id: i64,
    pub username: String,
    secret_hash: String,
}

/// What `dj_allowed` says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Allowed {
    Yes,
    No,
    /// They are a DJ there, at other times.
    NotNow,
}

fn db(e: rusqlite::Error) -> String {
    format!("Cannot use the DJ credentials: {e}")
}

/// Remove the DJ password of a user whose password or authenticator app changes: whoever
/// made it from a stolen session must not stay. Whoever is live with it is cut.
pub(crate) fn revoke(conn: &rusqlite::Connection, user_id: i64) -> Result<(), String> {
    conn.execute("DELETE FROM dj_credentials WHERE user_id = ?1", [user_id]).map(drop).map_err(db)
}

impl Store {
    /// A new DJ password for `user_id`; the earlier one stops working.
    pub fn new_dj_password(&self, user_id: i64, now: i64) -> Result<String, String> {
        let mut bytes = [0u8; 20];
        getrandom::getrandom(&mut bytes).map_err(|e| format!("No random numbers from the system: {e}"))?;
        let password = BASE32_NOPAD.encode(&bytes).to_ascii_lowercase();
        self.conn
            .execute(
                "INSERT INTO dj_credentials (user_id, secret_hash, created_at) VALUES (?1, ?2, ?3) \
                 ON CONFLICT (user_id) DO UPDATE SET secret_hash = excluded.secret_hash, created_at = excluded.created_at",
                params![user_id, hash_id(&password), now],
            )
            .map_err(db)?;
        Ok(password)
    }

    /// When the DJ password of `user_id` was made, if there is one.
    pub fn dj_credential(&self, user_id: i64) -> Result<Option<i64>, String> {
        self.conn
            .query_row("SELECT created_at FROM dj_credentials WHERE user_id = ?1", [user_id], |r| r.get(0))
            .optional()
            .map_err(db)
    }

    /// `false` when there was none.
    pub fn remove_dj_password(&self, user_id: i64) -> Result<bool, String> {
        Ok(self.conn.execute("DELETE FROM dj_credentials WHERE user_id = ?1", [user_id]).map_err(db)? == 1)
    }

    /// The user of these credentials, or `None` when they are wrong.
    pub fn dj_login(&self, login: &str, password: &str) -> Result<Option<DjUser>, String> {
        let Some(username) = login.strip_prefix(LOGIN_PREFIX) else { return Ok(None) };
        let found = self
            .conn
            .query_row(
                "SELECT u.id, u.username, c.secret_hash FROM dj_credentials c JOIN users u ON u.id = c.user_id WHERE u.username = ?1",
                [username],
                |r| Ok(DjUser { id: r.get(0)?, username: r.get(1)?, secret_hash: r.get(2)? }),
            )
            .optional()
            .map_err(db)?;
        Ok(found.filter(|user| same(&hash_id(password), &user.secret_hash)))
    }

    /// Whether `user` may be live in the station at `at`: the password has not changed, the
    /// role there has `Dj`, the station is enabled and it is their time (`times`).
    pub fn dj_allowed(&self, user: &DjUser, slug: &str, at: i64) -> Result<Allowed, String> {
        let hash: Option<String> = self
            .conn
            .query_row("SELECT secret_hash FROM dj_credentials WHERE user_id = ?1", [user.id], |r| r.get(0))
            .optional()
            .map_err(db)?;
        if !hash.is_some_and(|hash| same(&hash, &user.secret_hash)) {
            return Ok(Allowed::No);
        }
        self.dj_turn(user.id, slug, at)
    }

    /// The same for who is live from the panel, with their session instead of a password.
    /// `at` is for the times; the session must be open `now`.
    pub fn dj_session_allowed(&self, user_id: i64, session: &str, slug: &str, at: i64, now: i64) -> Result<Allowed, String> {
        if !self.session_alive(session, now)? {
            return Ok(Allowed::No);
        }
        self.dj_turn(user_id, slug, at)
    }

    /// The role, the station and the times.
    fn dj_turn(&self, user_id: i64, slug: &str, at: i64) -> Result<Allowed, String> {
        match self.station_access(user_id, slug)? {
            Some((station, access)) if station.enabled && allows(access, Rule::Perm(Permission::Dj)) => {
                Ok(if self.dj_time(user_id, station.id, at)? { Allowed::Yes } else { Allowed::NotNow })
            }
            _ => Ok(Allowed::No),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::accounts::users::NewUser;
    use crate::station::NewStation;

    /// Stations `uno` and `dos`; `ana` is DJ of `uno`, `bob` only looks at it.
    pub(crate) fn store() -> Store {
        let mut store = Store::open(":memory:").unwrap();
        for name in ["ana", "bob"] {
            let new = NewUser {
                username: name.into(),
                password_hash: "x".into(),
                is_admin: false,
                totp_secret: Some("GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ".into()),
                totp_step: 0,
                recovery_hashes: vec![],
            };
            store.create_user(&new, 0).unwrap();
        }
        for slug in ["uno", "dos"] {
            store.add(&NewStation { slug: slug.into(), name: slug.into(), lang: "es".into() }, 10).unwrap();
        }
        store.set_station_role("ana", "uno", "dj").unwrap();
        store.set_station_role("bob", "uno", "viewer").unwrap();
        store
    }

    pub(crate) fn id(store: &Store, name: &str) -> i64 {
        store.get_user(name).unwrap().unwrap().id
    }

    #[test]
    fn a_new_password_or_authenticator_ends_the_dj_password() {
        let mut store = store();
        let (ana, bob) = (id(&store, "ana"), id(&store, "bob"));
        store.new_dj_password(bob, 5).unwrap();
        store.new_dj_password(ana, 5).unwrap();
        store.set_password("ana", "$argon2id$new").unwrap();
        assert_eq!(store.dj_credential(ana).unwrap(), None);
        store.new_dj_password(ana, 6).unwrap();
        store.set_totp("ana", "SECRET", 1, &[]).unwrap();
        assert_eq!(store.dj_credential(ana).unwrap(), None);
        assert_eq!(store.dj_credential(bob).unwrap(), Some(5), "only theirs");
    }

    #[test]
    fn only_the_hash_is_kept_and_a_new_password_replaces_the_old_one() {
        let store = store();
        let ana = id(&store, "ana");
        assert_eq!(store.dj_credential(ana).unwrap(), None);
        let first = store.new_dj_password(ana, 5).unwrap();
        assert_eq!(first.len(), 32);
        assert_eq!(store.dj_credential(ana).unwrap(), Some(5));
        let kept: String = store.conn.query_row("SELECT secret_hash FROM dj_credentials", [], |r| r.get(0)).unwrap();
        assert!(!kept.contains(&first));
        let user = store.dj_login("dj-ana", &first).unwrap().unwrap();
        assert_eq!((user.id, user.username.as_str()), (ana, "ana"));
        assert_eq!(store.dj_allowed(&user, "uno", 0).unwrap(), Allowed::Yes);

        let second = store.new_dj_password(ana, 6).unwrap();
        assert!(store.dj_login("dj-ana", &first).unwrap().is_none());
        assert_eq!(store.dj_allowed(&user, "uno", 0).unwrap(), Allowed::No, "who is live with the old password is cut");
        assert!(store.dj_login("dj-ana", &second).unwrap().is_some());
        assert!(store.remove_dj_password(ana).unwrap());
        assert!(!store.remove_dj_password(ana).unwrap());
        assert!(store.dj_login("dj-ana", &second).unwrap().is_none());
    }

    #[test]
    fn wrong_names_and_passwords_are_refused() {
        let store = store();
        let password = store.new_dj_password(id(&store, "ana"), 0).unwrap();
        for (login, pass) in [("ana", password.as_str()), ("dj-bob", &password), ("dj-", &password), ("dj-ana", ""), ("dj-ana", "x"), ("", "")] {
            assert!(store.dj_login(login, pass).unwrap().is_none(), "{login:?}");
        }
    }

    #[test]
    fn live_needs_the_permission_in_that_station_and_the_station_on() {
        let mut store = store();
        let of = |name: &str| {
            let password = store.new_dj_password(id(&store, name), 0).unwrap();
            store.dj_login(&format!("dj-{name}"), &password).unwrap().unwrap()
        };
        let (ana, bob) = (of("ana"), of("bob"));
        assert_eq!(store.dj_allowed(&ana, "uno", 0).unwrap(), Allowed::Yes);
        assert_eq!(store.dj_allowed(&ana, "dos", 0).unwrap(), Allowed::No);
        assert_eq!(store.dj_allowed(&ana, "nada", 0).unwrap(), Allowed::No);
        assert_eq!(store.dj_allowed(&bob, "uno", 0).unwrap(), Allowed::No);
        store.set_enabled("uno", false).unwrap();
        assert_eq!(store.dj_allowed(&ana, "uno", 0).unwrap(), Allowed::No);
        store.set_enabled("uno", true).unwrap();
        store.set_station_role("ana", "uno", "viewer").unwrap();
        assert_eq!(store.dj_allowed(&ana, "uno", 0).unwrap(), Allowed::No);
    }
}
