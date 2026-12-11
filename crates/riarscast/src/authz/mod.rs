//! Who may call which route of a station's API (docs/riarscast-1d.md). `allows` is the
//! one decision, pure so it is tested alone; `routes` gives every route of riars-api
//! its rule; `roles` keeps each user's role per station in `riarscast.db`.

pub mod roles;
pub mod routes;

/// Station permissions. `Upload` is for the own API's upload route (1g); `dj` comes in phase 2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Permission {
    View,
    Playback,
    Playlists,
    Library,
    Automation,
    Schedule,
    Ads,
    Carts,
    Rds,
    Upload,
    Users,
}

const ALL: &[Permission] = &[
    Permission::View,
    Permission::Playback,
    Permission::Playlists,
    Permission::Library,
    Permission::Automation,
    Permission::Schedule,
    Permission::Ads,
    Permission::Carts,
    Permission::Rds,
    Permission::Upload,
    Permission::Users,
];

/// The built-in roles of phase 1; custom roles come in phase 2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Manager,
    Viewer,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Manager => "manager",
            Role::Viewer => "viewer",
        }
    }

    pub fn parse(s: &str) -> Option<Role> {
        match s {
            "manager" => Some(Role::Manager),
            "viewer" => Some(Role::Viewer),
            _ => None,
        }
    }

    pub fn permissions(self) -> &'static [Permission] {
        match self {
            Role::Manager => ALL,
            Role::Viewer => &[Permission::View],
        }
    }
}

/// What a user has in one station: everything (a global administrator) or a role.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Admin,
    Role(Role),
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
        (Access::Role(role), Rule::Perm(p)) => role.permissions().contains(&p),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_every_combination() {
        for &p in ALL {
            assert!(allows(Access::Admin, Rule::Perm(p)));
            assert!(allows(Access::Role(Role::Manager), Rule::Perm(p)));
            assert_eq!(allows(Access::Role(Role::Viewer), Rule::Perm(p)), p == Permission::View);
        }
        for access in [Access::Admin, Access::Role(Role::Manager), Access::Role(Role::Viewer)] {
            assert!(!allows(access, Rule::Hidden));
        }
    }

    #[test]
    fn roles_round_trip() {
        for role in [Role::Manager, Role::Viewer] {
            assert_eq!(Role::parse(role.as_str()), Some(role));
        }
        assert_eq!(Role::parse("admin"), None);
        assert_eq!(Role::parse("Manager"), None);
    }
}
