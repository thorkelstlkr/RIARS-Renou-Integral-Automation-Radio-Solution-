//! Custom roles and each user's role per station, in `riarscast.db` (schema 3,
//! docs/riarscast-1d.md; custom roles schema 8, docs/riarscast-2b.md). Giving or taking a
//! role closes the user's sessions when they lose permissions; a global administrator has
//! no role, because they can already do everything.

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::Serialize;

use super::{Access, Perms, Permission, Role, BUILTIN};
use crate::accounts::users::close_sessions;
use crate::station::Station;
use crate::store::{row_to_station, Store};

/// What a role change by a user of the panel did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoleChange {
    Done,
    /// The actor may not do it: no `Users` there any more, their own role, or a role
    /// (new or old) with a permission the actor does not have.
    Forbidden,
    /// No such station for the actor, no such user, an administrator, or no role to take.
    NotFound,
    /// The role to give does not exist.
    UnknownRole,
}

/// A role as `GET /api/roles` shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RoleInfo {
    pub name: String,
    pub builtin: bool,
    pub permissions: Vec<&'static str>,
    /// How many station roles use it, on every station.
    pub users: i64,
}

/// What creating, changing or removing a custom role did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoleEdit {
    /// Done; for a change, how many users' sessions were closed.
    Done(RoleInfo, usize),
    Invalid(String),
    Exists,
    NotFound,
    Builtin,
    InUse,
}

/// A role name: the rules of a station slug, and not `admin`, which the panel uses for
/// a global administrator.
pub fn validate_role_name(name: &str) -> Result<(), String> {
    crate::station::validate_slug(name).map_err(|e| e.replace("A slug", "A role name"))?;
    if name == "admin" {
        return Err("\"admin\" is reserved".to_string());
    }
    Ok(())
}

/// The permissions of a custom role: at least one, and always `view`.
fn custom_perms(perms: Perms) -> Result<Perms, String> {
    if perms.is_empty() {
        return Err("A role needs at least one permission".to_string());
    }
    Ok(perms.with(Permission::View))
}

/// The permissions of `name`: from the code for a built-in role, from the database for
/// a custom one. `None` when there is no such role.
fn role_perms(conn: &Connection, name: &str) -> Result<Option<Perms>, String> {
    if let Some(role) = Role::parse(name) {
        return Ok(Some(role.perms()));
    }
    let exists = conn
        .query_row("SELECT 1 FROM roles WHERE name = ?1", [name], |_| Ok(()))
        .optional()
        .map_err(|e| format!("Cannot read role \"{name}\": {e}"))?
        .is_some();
    if !exists {
        return Ok(None);
    }
    let mut stmt = conn
        .prepare("SELECT permission FROM role_permissions WHERE role = ?1")
        .map_err(|e| format!("Cannot read the permissions of \"{name}\": {e}"))?;
    let names = stmt
        .query_map([name], |r| r.get::<_, String>(0))
        .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
        .map_err(|e| format!("Cannot read the permissions of \"{name}\": {e}"))?;
    Perms::from_names(&names).map(Some)
}

fn role_info(conn: &Connection, name: &str, builtin: bool, perms: Perms) -> Result<RoleInfo, String> {
    let users = conn
        .query_row("SELECT COUNT(*) FROM station_roles WHERE role = ?1", [name], |r| r.get(0))
        .map_err(|e| format!("Cannot count the users of \"{name}\": {e}"))?;
    Ok(RoleInfo { name: name.to_string(), builtin, permissions: perms.names(), users })
}

/// The station, the target of a role change, the target's current role and what the
/// actor may do there; or why it is refused.
struct Target {
    station_id: i64,
    user_id: i64,
    old: Option<Perms>,
    actor: Access,
}

fn role_target(
    tx: &rusqlite::Transaction<'_>,
    actor_id: i64,
    username: &str,
    slug: &str,
) -> Result<Result<Target, RoleChange>, String> {
    let Some((station, _, access)) = access_on(tx, actor_id, slug)? else {
        return Ok(Err(RoleChange::NotFound));
    };
    if !super::allows(access, super::Rule::Perm(Permission::Users)) {
        return Ok(Err(RoleChange::Forbidden));
    }
    let target: Option<(i64, i64)> = tx
        .query_row("SELECT id, is_admin FROM users WHERE username = ?1", [username], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()
        .map_err(|e| format!("Cannot read user \"{username}\": {e}"))?;
    let user_id = match target {
        Some((id, _)) if id == actor_id => return Ok(Err(RoleChange::Forbidden)),
        Some((id, 0)) => id,
        _ => return Ok(Err(RoleChange::NotFound)),
    };
    let old: Option<String> = tx
        .query_row(
            "SELECT role FROM station_roles WHERE user_id = ?1 AND station_id = ?2",
            params![user_id, station.id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| format!("Cannot read the role: {e}"))?;
    let old = match old {
        Some(name) => Some(role_perms(tx, &name)?.ok_or_else(|| format!("Unknown role \"{name}\" in the database"))?),
        None => None,
    };
    // Nobody takes away, or changes, a role with more than they have themselves.
    if old.is_some_and(|old| !old.is_subset_of(access.perms())) {
        return Ok(Err(RoleChange::Forbidden));
    }
    Ok(Ok(Target { station_id: station.id, user_id, old, actor: access }))
}

/// `station_access` on any connection or transaction, with the role's name (`admin`
/// for a global administrator).
fn access_on(conn: &Connection, user_id: i64, slug: &str) -> Result<Option<(Station, String, Access)>, String> {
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
    Ok(to_access(conn, is_admin, role)?.map(|(name, access)| (station, name, access)))
}

fn to_access(conn: &Connection, is_admin: Option<i64>, role: Option<String>) -> Result<Option<(String, Access)>, String> {
    match (is_admin, role) {
        (Some(admin), _) if admin != 0 => Ok(Some(("admin".to_string(), Access::Admin))),
        (Some(_), Some(role)) => match role_perms(conn, &role)? {
            Some(perms) => Ok(Some((role, Access::Role(perms)))),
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

/// The names of every role, for an error message.
fn role_names(conn: &Connection) -> Result<String, String> {
    let mut stmt = conn
        .prepare("SELECT name FROM roles WHERE builtin = 0 ORDER BY name")
        .map_err(|e| format!("Cannot list the roles: {e}"))?;
    let custom = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
        .map_err(|e| format!("Cannot list the roles: {e}"))?;
    let all: Vec<&str> = BUILTIN.iter().map(|r| r.as_str()).chain(custom.iter().map(String::as_str)).collect();
    Ok(all.join(", "))
}

impl Store {
    /// Give `username` `role` in `slug` (or change it), and close their sessions, even
    /// when the role was the same. For the console.
    pub fn set_station_role(&mut self, username: &str, slug: &str, role: &str) -> Result<(), String> {
        let tx = self.conn.transaction().map_err(|e| format!("Cannot start a transaction: {e}"))?;
        let user_id = Self::user_id(&tx, username)?;
        let is_admin: bool = tx
            .query_row("SELECT is_admin FROM users WHERE id = ?1", [user_id], |r| r.get::<_, i64>(0))
            .map_err(|e| format!("Cannot read user \"{username}\": {e}"))?
            != 0;
        if is_admin {
            return Err(format!("\"{username}\" is an administrator and can already do everything"));
        }
        if role_perms(&tx, role)?.is_none() {
            return Err(format!("Unknown role \"{role}\": {}", role_names(&tx)?));
        }
        let station_id = station_id(&tx, slug)?;
        tx.execute(
            "INSERT INTO station_roles (user_id, station_id, role) VALUES (?1, ?2, ?3) \
             ON CONFLICT (user_id, station_id) DO UPDATE SET role = excluded.role",
            params![user_id, station_id, role],
        )
        .map_err(|e| format!("Cannot save the role: {e}"))?;
        close_sessions(&tx, user_id)?;
        tx.commit().map_err(|e| format!("Cannot save the role: {e}"))?;
        log::info!("User {username}: {role} of {slug}; sessions closed");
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
        Ok(access_on(&self.conn, user_id, slug)?.map(|(station, _, access)| (station, access)))
    }

    /// The stations `user_id` can see, with the name of their role there (`admin` for a
    /// global administrator) and what they may do, by slug.
    pub fn stations_for(&self, user_id: i64) -> Result<Vec<(Station, String, Access)>, String> {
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
            let (name, access) = to_access(&self.conn, Some(is_admin), role)?.ok_or("A station without access")?;
            out.push((station, name, access));
        }
        Ok(out)
    }

    /// `actor_id` gives `username` `role` in `slug`. Everything is checked in the same
    /// transaction that writes: the actor still has `Users` there, is not changing their
    /// own role, the target exists and is not an administrator, and neither the new role
    /// nor the target's current one has a permission the actor lacks. The target's
    /// sessions close when the new role lacks a permission of the old one.
    pub fn set_station_role_by(&mut self, actor_id: i64, username: &str, slug: &str, role: &str) -> Result<RoleChange, String> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| format!("Cannot start a transaction: {e}"))?;
        let target = match role_target(&tx, actor_id, username, slug)? {
            Ok(found) => found,
            Err(refused) => return Ok(refused),
        };
        let Some(new) = role_perms(&tx, role)? else {
            return Ok(RoleChange::UnknownRole);
        };
        if !new.is_subset_of(target.actor.perms()) {
            return Ok(RoleChange::Forbidden);
        }
        tx.execute(
            "INSERT INTO station_roles (user_id, station_id, role) VALUES (?1, ?2, ?3) \
             ON CONFLICT (user_id, station_id) DO UPDATE SET role = excluded.role",
            params![target.user_id, target.station_id, role],
        )
        .map_err(|e| format!("Cannot save the role: {e}"))?;
        let loses = target.old.is_some_and(|old| !old.is_subset_of(new));
        if loses {
            close_sessions(&tx, target.user_id)?;
        }
        tx.commit().map_err(|e| format!("Cannot save the role: {e}"))?;
        log::info!(
            "User id {actor_id}: made {username} {role} of {slug}{}",
            if loses { "; their sessions were closed" } else { "" }
        );
        Ok(RoleChange::Done)
    }

    /// `actor_id` takes `username`'s role in `slug`, with the same checks as
    /// `set_station_role_by`, and closes their sessions. `NotFound` when there was none.
    pub fn remove_station_role_by(&mut self, actor_id: i64, username: &str, slug: &str) -> Result<RoleChange, String> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| format!("Cannot start a transaction: {e}"))?;
        let target = match role_target(&tx, actor_id, username, slug)? {
            Ok(found) => found,
            Err(refused) => return Ok(refused),
        };
        if target.old.is_none() {
            return Ok(RoleChange::NotFound);
        }
        tx.execute("DELETE FROM station_roles WHERE user_id = ?1 AND station_id = ?2", params![target.user_id, target.station_id])
            .map_err(|e| format!("Cannot remove the role: {e}"))?;
        close_sessions(&tx, target.user_id)?;
        tx.commit().map_err(|e| format!("Cannot remove the role: {e}"))?;
        log::info!("User id {actor_id}: removed the role of {username} in {slug}; their sessions were closed");
        Ok(RoleChange::Done)
    }

    /// (user, station, role), sorted by user and station; only `slug`'s when given.
    pub fn station_roles(&self, slug: Option<&str>) -> Result<Vec<(String, String, String)>, String> {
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
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| format!("Cannot list the roles: {e}"))
    }

    /// Every role: the built-in ones first, then the custom ones by name.
    pub fn roles(&self) -> Result<Vec<RoleInfo>, String> {
        let mut out = Vec::new();
        for &role in BUILTIN {
            out.push(role_info(&self.conn, role.as_str(), true, role.perms())?);
        }
        let mut stmt = self
            .conn
            .prepare("SELECT name FROM roles WHERE builtin = 0 ORDER BY name")
            .map_err(|e| format!("Cannot list the roles: {e}"))?;
        let names = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
            .map_err(|e| format!("Cannot list the roles: {e}"))?;
        for name in names {
            let perms = role_perms(&self.conn, &name)?.unwrap_or_default();
            out.push(role_info(&self.conn, &name, false, perms)?);
        }
        Ok(out)
    }

    /// A new custom role.
    pub fn create_role(&mut self, name: &str, perms: Perms, now: i64) -> Result<RoleEdit, String> {
        if let Err(why) = validate_role_name(name).and_then(|()| custom_perms(perms).map(|_| ())) {
            return Ok(RoleEdit::Invalid(why));
        }
        let perms = custom_perms(perms)?;
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| format!("Cannot start a transaction: {e}"))?;
        if role_perms(&tx, name)?.is_some() {
            return Ok(RoleEdit::Exists);
        }
        tx.execute("INSERT INTO roles (name, builtin, created_at) VALUES (?1, 0, ?2)", params![name, now])
            .map_err(|e| format!("Cannot create role \"{name}\": {e}"))?;
        write_perms(&tx, name, perms)?;
        let info = role_info(&tx, name, false, perms)?;
        tx.commit().map_err(|e| format!("Cannot create role \"{name}\": {e}"))?;
        log::info!("Role {name} created: {}", perms.names().join(", "));
        Ok(RoleEdit::Done(info, 0))
    }

    /// New permissions for a custom role. Closes the sessions of everyone who has it on
    /// some station, in the same transaction.
    pub fn update_role(&mut self, name: &str, perms: Perms) -> Result<RoleEdit, String> {
        let perms = match custom_perms(perms) {
            Ok(perms) => perms,
            Err(why) => return Ok(RoleEdit::Invalid(why)),
        };
        if Role::parse(name).is_some() {
            return Ok(RoleEdit::Builtin);
        }
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| format!("Cannot start a transaction: {e}"))?;
        if role_perms(&tx, name)?.is_none() {
            return Ok(RoleEdit::NotFound);
        }
        tx.execute("DELETE FROM role_permissions WHERE role = ?1", [name])
            .map_err(|e| format!("Cannot change role \"{name}\": {e}"))?;
        write_perms(&tx, name, perms)?;
        let closed = tx
            .execute(
                "DELETE FROM sessions WHERE user_id IN (SELECT user_id FROM station_roles WHERE role = ?1)",
                [name],
            )
            .map_err(|e| format!("Cannot close the sessions of role \"{name}\": {e}"))?;
        let info = role_info(&tx, name, false, perms)?;
        tx.commit().map_err(|e| format!("Cannot change role \"{name}\": {e}"))?;
        log::info!("Role {name} changed: {}; {closed} sessions closed", perms.names().join(", "));
        Ok(RoleEdit::Done(info, closed))
    }

    /// Remove a custom role that nobody has.
    pub fn delete_role(&mut self, name: &str) -> Result<RoleEdit, String> {
        if Role::parse(name).is_some() {
            return Ok(RoleEdit::Builtin);
        }
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| format!("Cannot start a transaction: {e}"))?;
        let Some(perms) = role_perms(&tx, name)? else {
            return Ok(RoleEdit::NotFound);
        };
        let info = role_info(&tx, name, false, perms)?;
        if info.users > 0 {
            return Ok(RoleEdit::InUse);
        }
        tx.execute("DELETE FROM roles WHERE name = ?1", [name]).map_err(|e| format!("Cannot remove role \"{name}\": {e}"))?;
        tx.commit().map_err(|e| format!("Cannot remove role \"{name}\": {e}"))?;
        log::info!("Role {name} removed");
        Ok(RoleEdit::Done(info, 0))
    }
}

fn write_perms(tx: &rusqlite::Transaction<'_>, name: &str, perms: Perms) -> Result<(), String> {
    for p in perms.names() {
        tx.execute("INSERT INTO role_permissions (role, permission) VALUES (?1, ?2)", params![name, p])
            .map_err(|e| format!("Cannot save the permissions of \"{name}\": {e}"))?;
    }
    Ok(())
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
        store.set_station_role("ana", "uno", "viewer").unwrap();
        assert_eq!(sessions(&store, ana), 0);
        assert_eq!(store.station_access(ana, "uno").unwrap().unwrap().1, Access::Role(Role::Viewer.perms()));
        assert!(store.station_access(ana, "dos").unwrap().is_none());

        add_session(&store, ana, "s2");
        store.set_station_role("ana", "uno", "viewer").unwrap();
        assert_eq!(sessions(&store, ana), 0, "the same role again still closes the sessions");
        store.set_station_role("ana", "uno", "manager").unwrap();
        store.set_station_role("ana", "dos", "viewer").unwrap();
        assert_eq!(
            store.station_roles(None).unwrap(),
            vec![("ana".into(), "dos".into(), "viewer".into()), ("ana".into(), "uno".into(), "manager".into())]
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
            store.set_station_role("root", "uno", "viewer").unwrap_err(),
            "\"root\" is an administrator and can already do everything"
        );
        assert_eq!(store.set_station_role("ghost", "uno", "viewer").unwrap_err(), "No user \"ghost\"");
        assert_eq!(store.set_station_role("ana", "tres", "viewer").unwrap_err(), "No station \"tres\"");
    }

    #[test]
    fn removing_a_station_or_user_removes_its_roles() {
        let mut store = Store::open(":memory:").unwrap();
        user(&mut store, "ana", false);
        station(&mut store, "uno");
        station(&mut store, "dos");
        store.set_station_role("ana", "uno", "viewer").unwrap();
        store.set_station_role("ana", "dos", "viewer").unwrap();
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

    fn perms(names: &[&str]) -> Perms {
        Perms::from_names(names).unwrap()
    }

    #[test]
    fn custom_roles_are_made_changed_and_removed() {
        let mut store = Store::open(":memory:").unwrap();
        let ana = user(&mut store, "ana", false);
        let bea = user(&mut store, "bea", false);
        station(&mut store, "uno");

        let names: Vec<_> = store.roles().unwrap().into_iter().map(|r| r.name).collect();
        assert_eq!(names, ["manager", "viewer", "dj"]);
        match store.create_role("presenter", perms(&["playback"]), 5).unwrap() {
            RoleEdit::Done(info, 0) => assert_eq!(info.permissions, ["view", "playback"], "view is always added"),
            other => panic!("{other:?}"),
        }
        assert_eq!(store.create_role("presenter", perms(&["view"]), 5).unwrap(), RoleEdit::Exists);
        assert_eq!(store.create_role("manager", perms(&["view"]), 5).unwrap(), RoleEdit::Exists);
        assert!(matches!(store.create_role("admin", perms(&["view"]), 5).unwrap(), RoleEdit::Invalid(_)));
        assert!(matches!(store.create_role("Bad Name", perms(&["view"]), 5).unwrap(), RoleEdit::Invalid(_)));
        assert!(matches!(store.create_role("empty", Perms::default(), 5).unwrap(), RoleEdit::Invalid(_)));

        store.set_station_role("ana", "uno", "presenter").unwrap();
        store.set_station_role("bea", "uno", "viewer").unwrap();
        let access = store.station_access(ana, "uno").unwrap().unwrap().1;
        assert_eq!(access, Access::Role(perms(&["view", "playback"])));
        assert_eq!(store.stations_for(ana).unwrap()[0].1, "presenter");

        // Changing the permissions closes the sessions of who has the role, nobody else's.
        add_session(&store, ana, "a1");
        add_session(&store, bea, "b1");
        match store.update_role("presenter", perms(&["playback", "playlists"])).unwrap() {
            RoleEdit::Done(info, closed) => {
                assert_eq!(info.permissions, ["view", "playback", "playlists"]);
                assert_eq!(info.users, 1);
                assert_eq!(closed, 1);
            }
            other => panic!("{other:?}"),
        }
        assert_eq!((sessions(&store, ana), sessions(&store, bea)), (0, 1));
        assert_eq!(store.update_role("viewer", perms(&["view"])).unwrap(), RoleEdit::Builtin);
        assert_eq!(store.update_role("ghost", perms(&["view"])).unwrap(), RoleEdit::NotFound);

        assert_eq!(store.delete_role("presenter").unwrap(), RoleEdit::InUse);
        assert_eq!(store.delete_role("dj").unwrap(), RoleEdit::Builtin);
        assert_eq!(store.delete_role("ghost").unwrap(), RoleEdit::NotFound);
        store.remove_station_role("ana", "uno").unwrap();
        assert!(matches!(store.delete_role("presenter").unwrap(), RoleEdit::Done(_, 0)));
        assert!(store.conn.query_row("SELECT 1 FROM role_permissions", [], |_| Ok(())).optional().unwrap().is_none());
        assert!(store.set_station_role("ana", "uno", "presenter").unwrap_err().starts_with("Unknown role \"presenter\": manager, viewer, dj"));
    }

    #[test]
    fn built_in_roles_cannot_be_touched_even_in_sql() {
        let store = Store::open(":memory:").unwrap();
        assert!(store.conn.execute("DELETE FROM roles WHERE name = 'manager'", []).is_err());
        assert!(store.conn.execute("UPDATE roles SET name = 'boss' WHERE name = 'viewer'", []).is_err());
        assert!(store.conn.execute("INSERT INTO role_permissions (role, permission) VALUES ('viewer', 'users')", []).is_err());
        assert!(store.conn.execute("INSERT INTO roles (name, created_at) VALUES ('admin', 0)", []).is_err());
        assert!(store.conn.execute("INSERT INTO roles (name, builtin, created_at) VALUES ('fake', 1, 0)", []).is_err());
        assert!(store.conn.execute("INSERT INTO roles (name, created_at) VALUES (NULL, 0)", []).is_err());
        store.conn.execute("INSERT INTO roles (name, created_at) VALUES ('mine', 0)", []).unwrap();
        assert!(store.conn.execute("UPDATE roles SET builtin = 1 WHERE name = 'mine'", []).is_err());
        store.conn.execute("INSERT INTO role_permissions (role, permission) VALUES ('mine', 'view')", []).unwrap();
        assert!(store.conn.execute("UPDATE role_permissions SET role = 'dj' WHERE role = 'mine'", []).is_err());
    }

    #[test]
    fn nobody_gives_or_takes_more_than_they_have() {
        let mut store = Store::open(":memory:").unwrap();
        let ana = user(&mut store, "ana", false);
        let bea = user(&mut store, "bea", false);
        user(&mut store, "cris", false);
        station(&mut store, "uno");
        store.create_role("helper", perms(&["users", "playback"]), 0).unwrap();
        store.create_role("player", perms(&["playback"]), 0).unwrap();
        store.set_station_role("ana", "uno", "helper").unwrap();

        // A helper may give player and viewer, which they have all of, but not manager or dj.
        assert_eq!(store.set_station_role_by(ana, "bea", "uno", "player").unwrap(), RoleChange::Done);
        assert_eq!(store.set_station_role_by(ana, "bea", "uno", "viewer").unwrap(), RoleChange::Done);
        assert_eq!(store.set_station_role_by(ana, "bea", "uno", "manager").unwrap(), RoleChange::Forbidden);
        assert_eq!(store.set_station_role_by(ana, "bea", "uno", "dj").unwrap(), RoleChange::Forbidden);
        assert_eq!(store.set_station_role_by(ana, "bea", "uno", "ghost").unwrap(), RoleChange::UnknownRole);
        assert_eq!(store.set_station_role_by(ana, "ana", "uno", "viewer").unwrap(), RoleChange::Forbidden);
        // Nor change or take the role of someone with more than they have.
        store.set_station_role("cris", "uno", "manager").unwrap();
        assert_eq!(store.set_station_role_by(ana, "cris", "uno", "viewer").unwrap(), RoleChange::Forbidden);
        assert_eq!(store.remove_station_role_by(ana, "cris", "uno").unwrap(), RoleChange::Forbidden);
        assert_eq!(store.station_roles(Some("uno")).unwrap()[2], ("cris".into(), "uno".into(), "manager".into()));
        assert_eq!(store.remove_station_role_by(ana, "bea", "uno").unwrap(), RoleChange::Done);
        assert!(store.station_access(bea, "uno").unwrap().is_none());
    }

    #[test]
    fn sessions_close_when_permissions_are_lost_not_gained() {
        let mut store = Store::open(":memory:").unwrap();
        let root = user(&mut store, "root", true);
        let ana = user(&mut store, "ana", false);
        station(&mut store, "uno");
        store.create_role("player", perms(&["playback"]), 0).unwrap();
        store.set_station_role("ana", "uno", "viewer").unwrap();

        add_session(&store, ana, "a1");
        assert_eq!(store.set_station_role_by(root, "ana", "uno", "player").unwrap(), RoleChange::Done);
        assert_eq!(sessions(&store, ana), 1, "viewer to player gains only");
        assert_eq!(store.set_station_role_by(root, "ana", "uno", "dj").unwrap(), RoleChange::Done);
        assert_eq!(sessions(&store, ana), 0, "player to dj loses playback");
        add_session(&store, ana, "a2");
        assert_eq!(store.set_station_role_by(root, "ana", "uno", "manager").unwrap(), RoleChange::Done);
        assert_eq!(sessions(&store, ana), 1);
    }
}
