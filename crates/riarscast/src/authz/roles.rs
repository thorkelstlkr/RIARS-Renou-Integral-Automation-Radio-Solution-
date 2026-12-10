//! Each user's role per station, in `riarscast.db` (schema 3, docs/riarscast-1d.md).
//! Giving or taking a role closes the user's sessions; a global administrator has no
//! role, because they can already do everything.

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};

use super::{Access, Role};
use crate::accounts::users::close_sessions;
use crate::station::Station;
use crate::store::{row_to_station, Store};

/// What a role change by a user of the panel did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoleChange {
    Done,
    /// The actor may not do it: no `Users` there any more, or their own role.
    Forbidden,
    /// No such station for the actor, no such user, an administrator, or no role to take.
    NotFound,
}

/// The station and the target of a role change, or why it is refused.
fn role_target(
    tx: &rusqlite::Transaction<'_>,
    actor_id: i64,
    username: &str,
    slug: &str,
) -> Result<Result<(i64, i64), RoleChange>, String> {
    let Some((station, access)) = access_on(tx, actor_id, slug)? else {
        return Ok(Err(RoleChange::NotFound));
    };
    if !super::allows(access, super::Rule::Perm(super::Permission::Users)) {
        return Ok(Err(RoleChange::Forbidden));
    }
    let target: Option<(i64, i64)> = tx
        .query_row("SELECT id, is_admin FROM users WHERE username = ?1", [username], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()
        .map_err(|e| format!("Cannot read user \"{username}\": {e}"))?;
    match target {
        Some((id, _)) if id == actor_id => Ok(Err(RoleChange::Forbidden)),
        Some((id, 0)) => Ok(Ok((station.id, id))),
        _ => Ok(Err(RoleChange::NotFound)),
    }
}

/// `station_access` on any connection or transaction.
fn access_on(conn: &Connection, user_id: i64, slug: &str) -> Result<Option<(Station, Access)>, String> {
    // One query for every case, so a missing station costs the same as no role.
    let row = conn
        .query_row(
            "SELECT s.id, s.slug, s.name, s.lang, s.port, s.enabled, s.created_at, s.start_request, \
             u.is_admin, r.role FROM stations s \
             LEFT JOIN users u ON u.id = ?1 \
             LEFT JOIN station_roles r ON r.user_id = u.id AND r.station_id = s.id \
             WHERE s.slug = ?2",
            params![user_id, slug],
            |r| Ok((row_to_station(r)?, r.get::<_, Option<i64>>(8)?, r.get::<_, Option<String>>(9)?)),
        )
        .optional()
        .map_err(|e| format!("Cannot read the access of user id {user_id} to \"{slug}\": {e}"))?;
    let Some((station, is_admin, role)) = row else {
        return Ok(None);
    };
    Ok(to_access(is_admin, role)?.map(|access| (station, access)))
}

fn to_access(is_admin: Option<i64>, role: Option<String>) -> Result<Option<Access>, String> {
    match (is_admin, role) {
        (Some(admin), _) if admin != 0 => Ok(Some(Access::Admin)),
        (Some(_), Some(role)) => match Role::parse(&role) {
            Some(role) => Ok(Some(Access::Role(role))),
            None => Err(format!("Unknown role \"{role}\" in the database")),
        },
        _ => Ok(None),
    }
}

fn station_id(tx: &rusqlite::Transaction<'_>, slug: &str) -> Result<i64, String> {
    tx.query_row("SELECT id FROM stations WHERE slug = ?1", [slug], |r| r.get(0))
        .optional()
        .map_err(|e| format!("Cannot read station \"{slug}\": {e}"))?
        .ok_or_else(|| format!("No station \"{slug}\""))
}

impl Store {
    /// Give `username` `role` in `slug` (or change it), and close their sessions, even
    /// when the role was the same.
    pub fn set_station_role(&mut self, username: &str, slug: &str, role: Role) -> Result<(), String> {
        let tx = self.conn.transaction().map_err(|e| format!("Cannot start a transaction: {e}"))?;
        let user_id = Self::user_id(&tx, username)?;
        let is_admin: bool = tx
            .query_row("SELECT is_admin FROM users WHERE id = ?1", [user_id], |r| r.get::<_, i64>(0))
            .map_err(|e| format!("Cannot read user \"{username}\": {e}"))?
            != 0;
        if is_admin {
            return Err(format!("\"{username}\" is an administrator and can already do everything"));
        }
        let station_id = station_id(&tx, slug)?;
        tx.execute(
            "INSERT INTO station_roles (user_id, station_id, role) VALUES (?1, ?2, ?3) \
             ON CONFLICT (user_id, station_id) DO UPDATE SET role = excluded.role",
            params![user_id, station_id, role.as_str()],
        )
        .map_err(|e| format!("Cannot save the role: {e}"))?;
        close_sessions(&tx, user_id)?;
        tx.commit().map_err(|e| format!("Cannot save the role: {e}"))?;
        log::info!("User {username}: {} of {slug}; sessions closed", role.as_str());
        Ok(())
    }

    /// Take `username`'s role in `slug`. `false` (and nothing changes) when there was none.
    pub fn remove_station_role(&mut self, username: &str, slug: &str) -> Result<bool, String> {
        let tx = self.conn.transaction().map_err(|e| format!("Cannot start a transaction: {e}"))?;
        let user_id = Self::user_id(&tx, username)?;
        let station_id = station_id(&tx, slug)?;
        let removed = tx
            .execute("DELETE FROM station_roles WHERE user_id = ?1 AND station_id = ?2", params![user_id, station_id])
            .map_err(|e| format!("Cannot remove the role: {e}"))?
            == 1;
        if removed {
            close_sessions(&tx, user_id)?;
        }
        tx.commit().map_err(|e| format!("Cannot remove the role: {e}"))?;
        if removed {
            log::info!("User {username}: role in {slug} removed; sessions closed");
        }
        Ok(removed)
    }

    /// The station and what `user_id` may do there, read now from the database. `None`
    /// when the station or the user does not exist, or the user has no role there: the
    /// three look the same, so nobody learns which stations exist.
    pub fn station_access(&self, user_id: i64, slug: &str) -> Result<Option<(Station, Access)>, String> {
        access_on(&self.conn, user_id, slug)
    }

    /// The stations `user_id` can see, with what they may do there, by slug. One query.
    pub fn stations_for(&self, user_id: i64) -> Result<Vec<(Station, Access)>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT s.id, s.slug, s.name, s.lang, s.port, s.enabled, s.created_at, s.start_request, \
                 u.is_admin, r.role FROM stations s JOIN users u ON u.id = ?1 \
                 LEFT JOIN station_roles r ON r.user_id = u.id AND r.station_id = s.id \
                 WHERE u.is_admin = 1 OR r.role IS NOT NULL ORDER BY s.slug",
            )
            .map_err(|e| format!("Cannot list the stations of user id {user_id}: {e}"))?;
        let rows = stmt
            .query_map([user_id], |r| Ok((row_to_station(r)?, r.get::<_, i64>(8)?, r.get::<_, Option<String>>(9)?)))
            .map_err(|e| format!("Cannot list the stations of user id {user_id}: {e}"))?;
        let mut out = Vec::new();
        for row in rows {
            let (station, is_admin, role) = row.map_err(|e| format!("Cannot list the stations: {e}"))?;
            out.push((station, to_access(Some(is_admin), role)?.ok_or("A station without access")?));
        }
        Ok(out)
    }

    /// `actor_id` gives `username` `role` in `slug`. Everything is checked in the same
    /// transaction that writes: the actor still has `Users` there, is not changing their
    /// own role, and the target exists and is not an administrator. The target's
    /// sessions close only when they lose permissions (manager to viewer).
    pub fn set_station_role_by(&mut self, actor_id: i64, username: &str, slug: &str, role: Role) -> Result<RoleChange, String> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| format!("Cannot start a transaction: {e}"))?;
        let (station_id, target) = match role_target(&tx, actor_id, username, slug)? {
            Ok(found) => found,
            Err(refused) => return Ok(refused),
        };
        let old: Option<String> = tx
            .query_row(
                "SELECT role FROM station_roles WHERE user_id = ?1 AND station_id = ?2",
                params![target, station_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| format!("Cannot read the role: {e}"))?;
        tx.execute(
            "INSERT INTO station_roles (user_id, station_id, role) VALUES (?1, ?2, ?3) \
             ON CONFLICT (user_id, station_id) DO UPDATE SET role = excluded.role",
            params![target, station_id, role.as_str()],
        )
        .map_err(|e| format!("Cannot save the role: {e}"))?;
        let loses = old.as_deref() == Some(Role::Manager.as_str()) && role == Role::Viewer;
        if loses {
            close_sessions(&tx, target)?;
        }
        tx.commit().map_err(|e| format!("Cannot save the role: {e}"))?;
        log::info!(
            "User id {actor_id}: made {username} {} of {slug}{}",
            role.as_str(),
            if loses { "; their sessions were closed" } else { "" }
        );
        Ok(RoleChange::Done)
    }

    /// `actor_id` takes `username`'s role in `slug`, with the same checks as
    /// `set_station_role_by`, and closes their sessions. `NotFound` when there was none.
    pub fn remove_station_role_by(&mut self, actor_id: i64, username: &str, slug: &str) -> Result<RoleChange, String> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| format!("Cannot start a transaction: {e}"))?;
        let (station_id, target) = match role_target(&tx, actor_id, username, slug)? {
            Ok(found) => found,
            Err(refused) => return Ok(refused),
        };
        let removed = tx
            .execute("DELETE FROM station_roles WHERE user_id = ?1 AND station_id = ?2", params![target, station_id])
            .map_err(|e| format!("Cannot remove the role: {e}"))?
            == 1;
        if !removed {
            return Ok(RoleChange::NotFound);
        }
        close_sessions(&tx, target)?;
        tx.commit().map_err(|e| format!("Cannot remove the role: {e}"))?;
        log::info!("User id {actor_id}: removed the role of {username} in {slug}; their sessions were closed");
        Ok(RoleChange::Done)
    }

    /// (user, station, role), sorted by user and station; only `slug`'s when given.
    pub fn station_roles(&self, slug: Option<&str>) -> Result<Vec<(String, String, Role)>, String> {
        if let Some(slug) = slug {
            if self.get(slug)?.is_none() {
                return Err(format!("No station \"{slug}\""));
            }
        }
        let mut stmt = self
            .conn
            .prepare(
                "SELECT u.username, s.slug, r.role FROM station_roles r \
                 JOIN users u ON u.id = r.user_id JOIN stations s ON s.id = r.station_id \
                 WHERE ?1 IS NULL OR s.slug = ?1 ORDER BY u.username, s.slug",
            )
            .map_err(|e| format!("Cannot list the roles: {e}"))?;
        let rows = stmt
            .query_map([slug], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))
            .map_err(|e| format!("Cannot list the roles: {e}"))?;
        let mut out = Vec::new();
        for row in rows {
            let (user, station, role) = row.map_err(|e| format!("Cannot list the roles: {e}"))?;
            let role = Role::parse(&role).ok_or_else(|| format!("Unknown role \"{role}\" in the database"))?;
            out.push((user, station, role));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::users::NewUser;
    use crate::station::NewStation;

    fn user(store: &mut Store, name: &str, admin: bool) -> i64 {
        let new = NewUser {
            username: name.into(),
            password_hash: "$argon2id$fake".into(),
            is_admin: admin,
            totp_secret: Some("GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ".into()),
            totp_step: 1,
            recovery_hashes: vec![],
        };
        store.create_user(&new, 0).unwrap().id
    }

    fn station(store: &mut Store, slug: &str) {
        let new = NewStation { slug: slug.into(), name: slug.into(), lang: "es".into() };
        store.add(&new, 10).unwrap();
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
    fn roles_give_access_and_close_sessions() {
        let mut store = Store::open(":memory:").unwrap();
        let ana = user(&mut store, "ana", false);
        let root = user(&mut store, "root", true);
        station(&mut store, "uno");
        station(&mut store, "dos");

        assert!(store.station_access(ana, "uno").unwrap().is_none());
        assert!(store.station_access(ana, "nope").unwrap().is_none());
        assert!(store.station_access(999, "uno").unwrap().is_none());
        assert_eq!(store.station_access(root, "uno").unwrap().unwrap().1, Access::Admin);

        add_session(&store, ana, "s1");
        store.set_station_role("ana", "uno", Role::Viewer).unwrap();
        assert_eq!(sessions(&store, ana), 0);
        assert_eq!(store.station_access(ana, "uno").unwrap().unwrap().1, Access::Role(Role::Viewer));
        assert!(store.station_access(ana, "dos").unwrap().is_none());

        add_session(&store, ana, "s2");
        store.set_station_role("ana", "uno", Role::Viewer).unwrap();
        assert_eq!(sessions(&store, ana), 0, "the same role again still closes the sessions");
        store.set_station_role("ana", "uno", Role::Manager).unwrap();
        store.set_station_role("ana", "dos", Role::Viewer).unwrap();
        assert_eq!(
            store.station_roles(None).unwrap(),
            vec![("ana".into(), "dos".into(), Role::Viewer), ("ana".into(), "uno".into(), Role::Manager)]
        );
        assert_eq!(store.station_roles(Some("dos")).unwrap().len(), 1);
        assert_eq!(store.station_roles(Some("tres")).unwrap_err(), "No station \"tres\"");

        add_session(&store, ana, "s3");
        assert!(store.remove_station_role("ana", "uno").unwrap());
        assert_eq!(sessions(&store, ana), 0);
        add_session(&store, ana, "s4");
        assert!(!store.remove_station_role("ana", "uno").unwrap());
        assert_eq!(sessions(&store, ana), 1, "nothing removed, sessions kept");
        assert!(store.station_access(ana, "uno").unwrap().is_none());

        assert_eq!(
            store.set_station_role("root", "uno", Role::Viewer).unwrap_err(),
            "\"root\" is an administrator and can already do everything"
        );
        assert_eq!(store.set_station_role("ghost", "uno", Role::Viewer).unwrap_err(), "No user \"ghost\"");
        assert_eq!(store.set_station_role("ana", "tres", Role::Viewer).unwrap_err(), "No station \"tres\"");
    }

    #[test]
    fn removing_a_station_or_user_removes_its_roles() {
        let mut store = Store::open(":memory:").unwrap();
        user(&mut store, "ana", false);
        station(&mut store, "uno");
        station(&mut store, "dos");
        store.set_station_role("ana", "uno", Role::Viewer).unwrap();
        store.set_station_role("ana", "dos", Role::Viewer).unwrap();
        store.remove("uno").unwrap();
        assert_eq!(store.station_roles(None).unwrap().len(), 1);
        store.conn.execute("DELETE FROM users WHERE username = 'ana'", []).unwrap();
        assert!(store.station_roles(None).unwrap().is_empty());
    }

    #[test]
    fn no_user_can_lose_totp() {
        let mut store = Store::open(":memory:").unwrap();
        user(&mut store, "ana", false);
        let raw = store.conn.execute(
            "INSERT INTO users (username, password_hash, totp_secret, created_at) VALUES ('x', 'h', NULL, 0)",
            [],
        );
        assert!(raw.is_err());
        let raw = store.conn.execute("UPDATE users SET totp_secret = NULL WHERE username = 'ana'", []);
        assert!(raw.is_err());
    }
}
