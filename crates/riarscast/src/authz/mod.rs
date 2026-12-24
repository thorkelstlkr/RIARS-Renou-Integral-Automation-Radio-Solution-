//! Who may call which route of a station's API (docs/riarscast-1d.md). `allows` is the
//! one decision, pure so it is tested alone; `routes` gives every route of riars-api
//! its rule and `tools` every tool of its MCP; `roles` keeps the custom roles and each user's role per station in
//! `riarscast.db` (docs/riarscast-2b.md).

pub mod roles;
pub mod routes;
pub mod tools;

/// Station permissions, stored by name (`as_str`) in `role_permissions`. `Upload` is
/// for the own API's upload route (1g) and for making folders in the station; `Dj` for
/// going live on the station's mount (2c) and `Podcasts` for its podcasts: no route of the
/// station's API needs them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Permission {
    View,
    Playback,
    Playlists,
    Library,
    Automation,
    Schedule,
    Ads,
    Rds,
    Upload,
    Users,
    Dj,
    Podcasts,
}

/// Every permission, in the order the panel shows them. At most 16 (`Perms` is a `u16`).
pub const ALL: &[Permission] = &[
    Permission::View,
    Permission::Playback,
    Permission::Playlists,
    Permission::Library,
    Permission::Automation,
    Permission::Schedule,
    Permission::Ads,
    Permission::Rds,
    Permission::Upload,
    Permission::Users,
    Permission::Dj,
    Permission::Podcasts,
];

impl Permission {
    pub fn as_str(self) -> &'static str {
        match self {
            Permission::View => "view",
            Permission::Playback => "playback",
            Permission::Playlists => "playlists",
            Permission::Library => "library",
            Permission::Automation => "automation",
            Permission::Schedule => "schedule",
            Permission::Ads => "ads",
            Permission::Rds => "rds",
            Permission::Upload => "upload",
            Permission::Users => "users",
            Permission::Dj => "dj",
            Permission::Podcasts => "podcasts",
        }
    }

    pub fn parse(s: &str) -> Option<Permission> {
        ALL.iter().copied().find(|p| p.as_str() == s)
    }

    fn bit(self) -> u16 {
        1 << ALL.iter().position(|&p| p == self).expect("every permission is in ALL")
    }
}

/// The permissions of a role: one bit per permission of `ALL`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Perms(u16);

impl Perms {
    pub fn all() -> Perms {
        Perms::from_slice(ALL)
    }

    pub fn from_slice(list: &[Permission]) -> Perms {
        Perms(list.iter().fold(0, |bits, p| bits | p.bit()))
    }

    /// From names; `Err` names the first one that is not a permission.
    pub fn from_names<S: AsRef<str>>(names: &[S]) -> Result<Perms, String> {
        let mut perms = Perms::default();
        for name in names {
            let name = name.as_ref();
            let p = Permission::parse(name).ok_or_else(|| format!("Unknown permission \"{name}\""))?;
            perms.0 |= p.bit();
        }
        Ok(perms)
    }

    pub fn with(self, p: Permission) -> Perms {
        Perms(self.0 | p.bit())
    }

    pub fn contains(self, p: Permission) -> bool {
        self.0 & p.bit() != 0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn is_subset_of(self, other: Perms) -> bool {
        self.0 & !other.0 == 0
    }

    /// The permissions, in the order of `ALL`.
    pub fn list(self) -> Vec<Permission> {
        ALL.iter().copied().filter(|&p| self.contains(p)).collect()
    }

    pub fn names(self) -> Vec<&'static str> {
        self.list().into_iter().map(Permission::as_str).collect()
    }
}

/// The built-in roles, the same on every server. Their permissions live here and not in
/// the database, so `manager` gets the permissions added later without a migration.
/// Custom roles (2b, `roles.rs`) are made by an administrator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Manager,
    Viewer,
    Dj,
}

pub const BUILTIN: &[Role] = &[Role::Manager, Role::Viewer, Role::Dj];

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Manager => "manager",
            Role::Viewer => "viewer",
            Role::Dj => "dj",
        }
    }

    pub fn parse(s: &str) -> Option<Role> {
        BUILTIN.iter().copied().find(|r| r.as_str() == s)
    }

    pub fn perms(self) -> Perms {
        match self {
            Role::Manager => Perms::all(),
            Role::Viewer => Perms::from_slice(&[Permission::View]),
            Role::Dj => Perms::from_slice(&[Permission::View, Permission::Dj]),
        }
    }
}

/// What a user has in one station: everything (a global administrator) or the
/// permissions of their role there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Admin,
    Role(Perms),
}

impl Access {
    pub fn perms(self) -> Perms {
        match self {
            Access::Admin => Perms::all(),
            Access::Role(perms) => perms,
        }
    }
}

/// What a route needs. `Hidden` routes do not exist through RIARSCast, not even for an
/// administrator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    Perm(Permission),
    Hidden,
}

pub fn allows(access: Access, rule: Rule) -> bool {
    match (access, rule) {
        (_, Rule::Hidden) => false,
        (Access::Admin, Rule::Perm(_)) => true,
        (Access::Role(perms), Rule::Perm(p)) => perms.contains(p),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_every_combination() {
        let manager = Access::Role(Role::Manager.perms());
        let viewer = Access::Role(Role::Viewer.perms());
        let dj = Access::Role(Role::Dj.perms());
        let custom = Access::Role(Perms::from_slice(&[Permission::View, Permission::Playback]));
        for &p in ALL {
            assert!(allows(Access::Admin, Rule::Perm(p)));
            assert!(allows(manager, Rule::Perm(p)));
            assert_eq!(allows(viewer, Rule::Perm(p)), p == Permission::View);
            assert_eq!(allows(dj, Rule::Perm(p)), p == Permission::View || p == Permission::Dj);
            assert_eq!(allows(custom, Rule::Perm(p)), p == Permission::View || p == Permission::Playback);
        }
        for access in [Access::Admin, manager, viewer, dj, custom] {
            assert!(!allows(access, Rule::Hidden));
        }
    }

    #[test]
    fn roles_and_permissions_round_trip() {
        for &role in BUILTIN {
            assert_eq!(Role::parse(role.as_str()), Some(role));
        }
        assert_eq!(Role::parse("admin"), None);
        assert_eq!(Role::parse("Manager"), None);
        assert!(ALL.len() <= 16);
        for &p in ALL {
            assert_eq!(Permission::parse(p.as_str()), Some(p));
        }
        assert_eq!(Permission::parse("View"), None);
    }

    #[test]
    fn perms_are_sets() {
        let some = Perms::from_names(&["dj", "view"]).unwrap();
        assert_eq!(some.names(), vec!["view", "dj"], "in the order of ALL");
        assert_eq!(Perms::from_names(&["view", "root"]).unwrap_err(), "Unknown permission \"root\"");
        assert!(Perms::from_names::<&str>(&[]).unwrap().is_empty());
        assert!(some.is_subset_of(Perms::all()));
        assert!(Role::Viewer.perms().is_subset_of(some));
        assert!(!some.is_subset_of(Role::Viewer.perms()));
        assert_eq!(Perms::from_names(&Perms::all().names()).unwrap(), Perms::all());
        assert_eq!(Access::Admin.perms(), Perms::all());
    }
}
