//! The audit log (docs/riarscast-2a.md): who did what, when and from where, kept in
//! `riarscast.db` next to the process log. The list of actions is closed, and each
//! call site puts only the fields the specification names in `detail`: never a
//! password, code, token, secret or request body.

use std::net::IpAddr;
use std::sync::{Arc, Mutex};

use rusqlite::params_from_iter;
use rusqlite::types::Value as Sql;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::store::Store;

/// Longest `detail`, in bytes of JSON; a longer one is replaced by `{"truncated": true}`.
pub const MAX_DETAIL: usize = 1024;
/// Longest text value in `detail`, in characters.
pub const MAX_TEXT: usize = 200;
/// Most lines in one page.
pub const MAX_PAGE: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Ok,
    Denied,
    Failed,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Outcome::Ok => "ok",
            Outcome::Denied => "denied",
            Outcome::Failed => "failed",
        }
    }
}

macro_rules! actions {
    ($($name:ident => $text:literal,)*) => {
        /// Everything that is written to the audit log.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Action { $($name,)* }

        impl Action {
            pub const ALL: &'static [Action] = &[$(Action::$name,)*];

            pub fn as_str(self) -> &'static str {
                match self { $(Action::$name => $text,)* }
            }

            pub fn parse(text: &str) -> Option<Action> {
                match text { $($text => Some(Action::$name),)* _ => None }
            }
        }
    };
}

actions! {
    LoginPassword => "login.password",
    LoginCode => "login.code",
    Logout => "logout",
    AccountPassword => "account.password",
    AccountTotp => "account.totp",
    InvitationCreate => "invitation.create",
    InvitationRevoke => "invitation.revoke",
    InvitationAccept => "invitation.accept",
    UserAdmin => "user.admin",
    RoleSet => "role.set",
    RoleRemove => "role.remove",
    RoleCreate => "role.create",
    RoleUpdate => "role.update",
    RoleDelete => "role.delete",
    StationCreate => "station.create",
    StationEnable => "station.enable",
    StationDisable => "station.disable",
    StationRestart => "station.restart",
    StationPage => "station.page",
    StationBitrates => "station.bitrates",
    StationRdsHosts => "station.rds_hosts",
    Upload => "upload",
    ProxyChange => "proxy.change",
    ProxyDenied => "proxy.denied",
    IcecastSource => "icecast.source",
    IcecastSecret => "icecast.secret",
    KeyCreate => "key.create",
    KeyFirstUse => "key.first_use",
    KeyRevoke => "key.revoke",
    DjSchedule => "dj.schedule",
    DjRecording => "dj.recording",
    DjRecordingSet => "dj.recording_set",
    DjRecordingDelete => "dj.recording_delete",
    PodcastSet => "podcast.set",
    PodcastDelete => "podcast.delete",
    PodcastEpisode => "podcast.episode",
    PodcastEpisodeDelete => "podcast.episode_delete",
    WebhookSet => "webhook.set",
    WebhookDelete => "webhook.delete",
    RelaySet => "relay.set",
    RelayDelete => "relay.delete",
    DjCredential => "dj.credential",
    DjConnect => "dj.connect",
    DjDisconnect => "dj.disconnect",
    BackupDownload => "backup.download",
    ConsoleBackup => "console.backup",
    ConsoleRestore => "console.restore",
    ConsoleUserAdd => "console.user_add",
    ConsoleCreateAdmin => "console.create_admin",
    ConsoleResetPassword => "console.reset_password",
    ConsoleResetTotp => "console.reset_totp",
    ConsoleUnlock => "console.unlock",
    ConsoleRoleGrant => "console.role_grant",
    ConsoleRoleRevoke => "console.role_revoke",
    ConsoleStationAdd => "console.station_add",
    ConsoleStationRemove => "console.station_remove",
    ConsoleStationEnable => "console.station_enable",
    ConsoleStationDisable => "console.station_disable",
    ConsoleRdsHosts => "console.rds_hosts",
    ConsoleStationImport => "console.station_import",
    ConsoleSourcePassword => "console.source_password",
}

/// Who did it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Actor {
    User { id: i64, name: String },
    Console,
    Icecast,
    /// No session, such as a failed sign-in.
    Anonymous,
}

impl Actor {
    fn columns(&self) -> (Option<i64>, String) {
        match self {
            Actor::User { id, name } => (Some(*id), clean_text(name, 64)),
            Actor::Console => (None, "console".to_string()),
            Actor::Icecast => (None, "icecast".to_string()),
            Actor::Anonymous => (None, "-".to_string()),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub actor: Actor,
    pub ip: Option<IpAddr>,
    pub station: Option<String>,
    pub action: Action,
    pub outcome: Outcome,
    pub detail: Value,
}

impl Entry {
    pub fn new(actor: Actor, action: Action, outcome: Outcome) -> Self {
        Self { actor, ip: None, station: None, action, outcome, detail: Value::Object(Map::new()) }
    }

    pub fn ip(mut self, ip: IpAddr) -> Self {
        self.ip = Some(ip);
        self
    }

    pub fn station(mut self, slug: &str) -> Self {
        self.station = Some(slug.to_string());
        self
    }

    pub fn detail(mut self, detail: Value) -> Self {
        self.detail = detail;
        self
    }
}

/// What to show: every field is optional. `action` is an action or a prefix ending in
/// a dot (`login.`), checked by `action_filter`.
#[derive(Debug, Clone, Default)]
pub struct AuditFilter {
    pub station: Option<String>,
    pub actor: Option<String>,
    pub action: Option<String>,
    pub from: Option<i64>,
    pub to: Option<i64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct AuditLine {
    pub id: i64,
    pub at: i64,
    pub actor: String,
    pub ip: Option<String>,
    pub station: Option<String>,
    pub action: String,
    pub outcome: String,
    pub detail: Value,
}

/// `text` as a filter on actions: a known action, or the part before the dot of one,
/// dot included (`console.`). Anything else is refused.
pub fn action_filter(text: &str) -> Option<String> {
    if Action::parse(text).is_some() {
        return Some(text.to_string());
    }
    let known_prefix = text.ends_with('.') && Action::ALL.iter().any(|a| a.as_str().starts_with(text));
    known_prefix.then(|| text.to_string())
}

/// `text` without control characters, cut to `max` characters.
fn clean_text(text: &str, max: usize) -> String {
    text.chars().filter(|c| !c.is_control()).take(max).collect()
}

/// Only an object of texts, numbers and booleans; texts cleaned and cut; the whole at
/// most `MAX_DETAIL` bytes.
pub fn clean_detail(detail: &Value) -> String {
    let mut clean = Map::new();
    if let Value::Object(fields) = detail {
        for (key, value) in fields {
            let value = match value {
                Value::String(text) => Value::String(clean_text(text, MAX_TEXT)),
                Value::Number(_) | Value::Bool(_) => value.clone(),
                _ => continue,
            };
            clean.insert(clean_text(key, 40), value);
        }
    }
    let text = Value::Object(clean).to_string();
    if text.len() > MAX_DETAIL {
        r#"{"truncated":true}"#.to_string()
    } else {
        text
    }
}

/// The refusals of one actor and action written in one minute.
const MAX_REFUSALS: i64 = 30;

impl Store {
    /// Write one line. A user removed in the meantime leaves `actor_id` empty, not an error.
    /// Refusals are written up to `MAX_REFUSALS` a minute for each actor and action:
    /// whoever repeats them must not fill the disk or bury the rest.
    pub fn audit(&self, entry: &Entry, now: i64) -> Result<(), String> {
        let (actor_id, actor) = entry.actor.columns();
        if entry.outcome == Outcome::Denied {
            let recent: i64 = self
                .conn
                .query_row(
                    "SELECT COUNT(*) FROM audit WHERE at > ?1 AND at <= ?2 AND +actor = ?3 AND action = ?4 AND outcome = 'denied'",
                    rusqlite::params![now - 60, now, actor, entry.action.as_str()],
                    |row| row.get(0),
                )
                .map_err(|e| format!("Cannot read the audit log: {e}"))?;
            if recent >= MAX_REFUSALS {
                return Ok(());
            }
        }
        let station = entry.station.as_deref().map(|s| clean_text(s, 64));
        self.conn
            .execute(
                "INSERT INTO audit (at, actor_id, actor, ip, station, action, outcome, detail) VALUES (?1, (SELECT id FROM users WHERE id = ?2), ?3, ?4, ?5, ?6, ?7, ?8)",
                rusqlite::params![
                    now,
                    actor_id,
                    actor,
                    entry.ip.map(|ip| ip.to_string()),
                    station,
                    entry.action.as_str(),
                    entry.outcome.as_str(),
                    clean_detail(&entry.detail),
                ],
            )
            .map_err(|e| format!("Cannot write the audit log: {e}"))?;
        Ok(())
    }

    /// Newest first, at most `limit` (1..=MAX_PAGE), only lines with `id < before`.
    pub fn audit_page(&self, filter: &AuditFilter, before: Option<i64>, limit: usize) -> Result<Vec<AuditLine>, String> {
        let mut clauses: Vec<&str> = Vec::new();
        let mut values: Vec<Sql> = Vec::new();
        if let Some(station) = &filter.station {
            clauses.push("station = ?");
            values.push(Sql::Text(station.clone()));
        }
        if let Some(actor) = &filter.actor {
            clauses.push("actor = ?");
            values.push(Sql::Text(actor.clone()));
        }
        if let Some(action) = &filter.action {
            if action.ends_with('.') {
                clauses.push("substr(action, 1, ?) = ?");
                values.push(Sql::Integer(action.chars().count() as i64));
            } else {
                clauses.push("action = ?");
            }
            values.push(Sql::Text(action.clone()));
        }
        if let Some(from) = filter.from {
            clauses.push("at >= ?");
            values.push(Sql::Integer(from));
        }
        if let Some(to) = filter.to {
            clauses.push("at <= ?");
            values.push(Sql::Integer(to));
        }
        if let Some(before) = before {
            clauses.push("id < ?");
            values.push(Sql::Integer(before));
        }
        let mut sql = "SELECT id, at, actor, ip, station, action, outcome, detail FROM audit".to_string();
        if !clauses.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&clauses.join(" AND "));
        }
        sql.push_str(" ORDER BY id DESC LIMIT ?");
        values.push(Sql::Integer(limit.clamp(1, MAX_PAGE) as i64));

        let mut statement = self.conn.prepare(&sql).map_err(|e| format!("Cannot read the audit log: {e}"))?;
        let rows = statement
            .query_map(params_from_iter(values), |row| {
                let detail: String = row.get(7)?;
                Ok(AuditLine {
                    id: row.get(0)?,
                    at: row.get(1)?,
                    actor: row.get(2)?,
                    ip: row.get(3)?,
                    station: row.get(4)?,
                    action: row.get(5)?,
                    outcome: row.get(6)?,
                    detail: serde_json::from_str(&detail).unwrap_or_else(|_| Value::Object(Map::new())),
                })
            })
            .map_err(|e| format!("Cannot read the audit log: {e}"))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| format!("Cannot read the audit log: {e}"))
    }

    /// Delete the lines older than `cutoff`; how many went.
    pub fn audit_prune(&self, cutoff: i64) -> Result<usize, String> {
        self.conn
            .execute("DELETE FROM audit WHERE at < ?1", [cutoff])
            .map_err(|e| format!("Cannot prune the audit log: {e}"))
    }
}

/// Write the line; when that fails, say so in the process log and go on.
pub fn record(store: &Store, entry: &Entry, now: i64) {
    if let Err(e) = store.audit(entry, now) {
        log::error!("Audit: {} not written: {e}", entry.action.as_str());
    }
}

/// `record` on a blocking thread, without waiting: for the proxy and the Icecast
/// authentication, which answer first.
pub fn record_later(store: &Arc<Mutex<Store>>, entry: Entry, now: i64) {
    let store = Arc::clone(store);
    tokio::task::spawn_blocking(move || record(&store.lock().unwrap_or_else(|e| e.into_inner()), &entry, now));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn user(name: &str) -> Actor {
        Actor::User { id: 0, name: name.to_string() }
    }

    fn store() -> Store {
        Store::open(":memory:").unwrap()
    }

    #[test]
    fn the_list_of_actions_is_closed_and_round_trips() {
        let mut seen = std::collections::HashSet::new();
        for &action in Action::ALL {
            let text = action.as_str();
            assert!(text.len() <= 40, "{text}");
            assert!(seen.insert(text), "{text} twice");
            assert_eq!(Action::parse(text), Some(action));
        }
        assert_eq!(Action::parse("login"), None);
        assert_eq!(Action::parse("LOGIN.PASSWORD"), None);
    }

    #[test]
    fn action_filters_are_actions_or_known_prefixes() {
        assert_eq!(action_filter("role.set").as_deref(), Some("role.set"));
        assert_eq!(action_filter("console.").as_deref(), Some("console."));
        assert_eq!(action_filter("login.").as_deref(), Some("login."));
        for bad in ["", ".", "login", "nothing.", "role.%", "console._"] {
            assert_eq!(action_filter(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn details_are_cleaned() {
        assert_eq!(clean_detail(&json!("text")), "{}");
        assert_eq!(clean_detail(&json!({"a": "x\u{0}y\nz", "n": 3, "b": true})), r#"{"a":"xyz","b":true,"n":3}"#);
        assert_eq!(clean_detail(&json!({"nested": {"a": 1}, "list": [1], "none": null})), "{}");
        let long = "é".repeat(500);
        let cut: Value = serde_json::from_str(&clean_detail(&json!({ "a": long }))).unwrap();
        assert_eq!(cut["a"].as_str().unwrap().chars().count(), MAX_TEXT);
        let many: Map<String, Value> = (0..20).map(|i| (format!("k{i}"), Value::String("x".repeat(100)))).collect();
        assert_eq!(clean_detail(&Value::Object(many)), r#"{"truncated":true}"#);
    }

    #[test]
    fn lines_are_written_filtered_and_paged() {
        let store = store();
        let ip: IpAddr = "203.0.113.7".parse().unwrap();
        for i in 0..5 {
            let entry = Entry::new(user("ana"), Action::RoleSet, Outcome::Ok).ip(ip).station("radio-a").detail(json!({"n": i}));
            store.audit(&entry, 100 + i).unwrap();
        }
        store.audit(&Entry::new(Actor::Anonymous, Action::LoginPassword, Outcome::Denied).detail(json!({"username": "eve"})), 200).unwrap();
        store.audit(&Entry::new(Actor::Console, Action::ConsoleUnlock, Outcome::Ok), 300).unwrap();
        store.audit(&Entry::new(Actor::Icecast, Action::IcecastSource, Outcome::Ok).station("radio-b"), 400).unwrap();

        let all = store.audit_page(&AuditFilter::default(), None, 50).unwrap();
        assert_eq!(all.len(), 8);
        assert_eq!(all[0].actor, "icecast");
        assert_eq!(all[1].actor, "console");
        assert_eq!(all[2].actor, "-");
        assert_eq!(all[7].ip.as_deref(), Some("203.0.113.7"));
        assert_eq!(all[7].detail, json!({"n": 0}));

        let a = AuditFilter { station: Some("radio-a".into()), ..Default::default() };
        assert_eq!(store.audit_page(&a, None, 50).unwrap().len(), 5);
        let by = AuditFilter { actor: Some("ana".into()), ..Default::default() };
        assert_eq!(store.audit_page(&by, None, 50).unwrap().len(), 5);
        let consoles = AuditFilter { action: Some("console.".into()), ..Default::default() };
        assert_eq!(store.audit_page(&consoles, None, 50).unwrap().len(), 1);
        let exact = AuditFilter { action: Some("login.password".into()), ..Default::default() };
        assert_eq!(store.audit_page(&exact, None, 50).unwrap()[0].outcome, "denied");
        let window = AuditFilter { from: Some(101), to: Some(103), ..Default::default() };
        assert_eq!(store.audit_page(&window, None, 50).unwrap().len(), 3);

        // Pages of two: no line twice, none skipped.
        let mut ids = Vec::new();
        let mut before = None;
        loop {
            let page = store.audit_page(&AuditFilter::default(), before, 2).unwrap();
            if page.is_empty() {
                break;
            }
            before = page.last().map(|l| l.id);
            ids.extend(page.into_iter().map(|l| l.id));
        }
        let expected: Vec<i64> = all.iter().map(|l| l.id).collect();
        assert_eq!(ids, expected);
        assert_eq!(store.audit_page(&AuditFilter::default(), None, 10_000).unwrap().len(), 8);
        assert_eq!(store.audit_page(&AuditFilter::default(), None, 0).unwrap().len(), 1);
    }

    #[test]
    fn repeated_refusals_stop_filling_the_log() {
        let store = store();
        let denied = |name: &str, action, now| store.audit(&Entry::new(user(name), action, Outcome::Denied), now).unwrap();
        let count = || -> i64 { store.conn.query_row("SELECT COUNT(*) FROM audit", [], |r| r.get(0)).unwrap() };
        for i in 0..200 {
            denied("ana", Action::ProxyDenied, 1000 + i / 10);
        }
        assert_eq!(count(), MAX_REFUSALS);
        // Another user, another action, what went well and the next minute are written.
        denied("bob", Action::ProxyDenied, 1019);
        denied("ana", Action::DjConnect, 1019);
        store.audit(&Entry::new(user("ana"), Action::ProxyDenied, Outcome::Ok), 1019).unwrap();
        denied("ana", Action::ProxyDenied, 1090);
        assert_eq!(count(), MAX_REFUSALS + 4);
    }

    #[test]
    fn a_removed_user_leaves_their_name_and_old_lines_are_pruned() {
        let store = store();
        store
            .conn
            .execute(
                "INSERT INTO users (id, username, password_hash, totp_secret, created_at) VALUES (7, 'ana', 'x', 'S', 0)",
                [],
            )
            .unwrap();
        store.audit(&Entry::new(Actor::User { id: 7, name: "ana".into() }, Action::Logout, Outcome::Ok), 10).unwrap();
        store.audit(&Entry::new(Actor::Console, Action::ConsoleUnlock, Outcome::Ok), 20).unwrap();
        store.conn.execute("DELETE FROM users WHERE id = 7", []).unwrap();
        let lines = store.audit_page(&AuditFilter::default(), None, 50).unwrap();
        assert_eq!(lines[1].actor, "ana");

        assert_eq!(store.audit_prune(15).unwrap(), 1);
        let left = store.audit_page(&AuditFilter::default(), None, 50).unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].action, "console.unlock");
    }
}
