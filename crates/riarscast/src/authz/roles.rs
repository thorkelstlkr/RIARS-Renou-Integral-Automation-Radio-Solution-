//! Each user's role per station, in `riarscast.db` (schema 3, docs/riarscast-1d.md).
//! Giving or taking a role closes the user's sessions; a global administrator has no
//! role, because they can already do everything.

use rusqlite::{params, OptionalExtension};

use super::{Access, Role};
use crate::accounts::users::close_sessions;
use crate::station::Station;
use crate::store::{row_to_station, Store};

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
        let station = match self
            .conn
            .query_row(
                "SELECT id, slug, name, lang, port, enabled, created_at, start_request FROM stations WHERE slug = ?1",
                [slug],
                row_to_station,
            )
            .optional()
            .map_err(|e| format!("Cannot read station \"{slug}\": {e}"))?
        {
            Some(s) => s,
            None => return Ok(None),
        };
        let row: Option<(i64, Option<String>)> = self
            .conn
            .query_row(
                "SELECT u.is_admin, r.role FROM users u \
                 LEFT JOIN station_roles r ON r.user_id = u.id AND r.station_id = ?2 WHERE u.id = ?1",
                params![user_id, station.id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|e| format!("Cannot read the access of user id {user_id}: {e}"))?;
        let access = match row {
            Some((admin, _)) if admin != 0 => Access::Admin,
            Some((_, Some(role))) => match Role::parse(&role) {
                Some(role) => Access::Role(role),
                None => return Err(format!("Unknown role \"{role}\" in the database")),
            },
            _ => return Ok(None),
        };
        Ok(Some((station, access)))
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
