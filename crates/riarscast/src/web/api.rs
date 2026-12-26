//! RIARSCast's own API (docs/riarscast-1e.md, "API propia"). Every route is in
//! `api_routes()` with what it needs, and the router is built from that table: what each
//! route needs is checked in one place, `dispatch`, before its handler runs.

use std::collections::HashMap;
use std::future::Future;
use std::net::IpAddr;
use std::pin::Pin;

use axum::body::Bytes;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::Response;
use axum::routing::{on, MethodFilter, MethodRouter};
use axum::Router;
use serde::de::DeserializeOwned;
use serde::Deserialize;

use super::{internal, json, json_error, session_of, too_many, ClientIp, WebState};
use crate::accounts::sessions::Session;
use crate::audit::{Action, Actor, Entry, Outcome};
use crate::authz::roles::{RoleChange, RoleEdit};
use crate::authz::{allows, Permission, Perms, Rule};
use crate::proxy::CurrentUser;
use crate::station::NewStation;
use crate::store::streams::Bitrates;
use crate::store::AddRefused;

/// Largest body of an own-API request.
pub const MAX_BODY: usize = 16 * 1024;

/// What a route needs before its handler runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    Anyone,
    /// A full session (password and code).
    Session,
    /// A full session of a global administrator.
    Admin,
    /// A full session with this permission in the station of `{slug}`.
    Station(Permission),
    /// As `Station`, and an API key that names the station will do as well.
    StationOrKey(Permission),
}

pub(crate) type BoxResponse = Pin<Box<dyn Future<Output = Response> + Send>>;

/// What a handler gets.
pub(crate) struct Ctx {
    pub state: WebState,
    pub ip: IpAddr,
    pub headers: HeaderMap,
    /// The session of the request: full, or waiting for its code.
    pub session: Option<Session>,
    /// Who makes the request: the full session's user, or an API key's owner.
    pub user: Option<CurrentUser>,
    pub params: HashMap<String, String>,
    /// The body, read up to `MAX_BODY`; empty for a streamed route.
    pub body: Bytes,
    /// The query string's parameters, decoded; the last one wins.
    pub query: HashMap<String, String>,
    /// The unread body of a streamed route (the upload). In a `Mutex` only so that `Ctx`
    /// is `Sync`, as handlers hold `&Ctx` across awaits; `Body` is not.
    pub stream: std::sync::Mutex<Option<axum::body::Body>>,
}

pub(crate) struct ApiRoute {
    pub method: Method,
    pub path: &'static str,
    pub need: Need,
    /// The handler reads the body itself, in a stream: `dispatch` leaves it unread.
    pub streamed: bool,
    handler: fn(Ctx) -> BoxResponse,
}

macro_rules! route {
    ($method:ident, $path:literal, $need:expr, $handler:path) => {
        ApiRoute { method: Method::$method, path: $path, need: $need, streamed: false, handler: $handler }
    };
    ($method:ident, $path:literal, $need:expr, $handler:path, streamed) => {
        ApiRoute { method: Method::$method, path: $path, need: $need, streamed: true, handler: $handler }
    };
}

/// Every route of the own API. A route that is not here does not exist.
pub(crate) fn api_routes() -> Vec<ApiRoute> {
    use super::accounts::{
        accept_invitation, change_totp, invitations, invite, make_admin, new_totp_secret, open_invitation, revoke,
        unmake_admin, users,
    };
    use super::login::{change_password, login, login_totp, logout};
    vec![
        route!(POST, "/api/login", Need::Anyone, login),
        route!(POST, "/api/login/totp", Need::Anyone, login_totp),
        route!(POST, "/api/logout", Need::Anyone, logout),
        route!(GET, "/api/session", Need::Session, session),
        route!(POST, "/api/account/password", Need::Session, change_password),
        route!(POST, "/api/account/totp/secret", Need::Session, new_totp_secret),
        route!(POST, "/api/account/totp", Need::Session, change_totp),
        route!(GET, "/api/account/dj", Need::Session, super::djs::credential),
        route!(POST, "/api/account/dj", Need::Session, super::djs::new_credential),
        route!(DELETE, "/api/account/dj", Need::Session, super::djs::remove_credential),
        route!(GET, "/api/account/keys", Need::Session, super::keys::list),
        route!(POST, "/api/account/keys", Need::Session, super::keys::create),
        route!(DELETE, "/api/account/keys", Need::Session, super::keys::revoke_all),
        route!(DELETE, "/api/account/keys/{id}", Need::Session, super::keys::revoke),
        route!(GET, "/api/stations/{slug}/dj", Need::Station(Permission::View), super::djs::station),
        route!(GET, "/api/stations/{slug}/dj/schedule", Need::Station(Permission::Users), super::djs::schedule),
        route!(PUT, "/api/stations/{slug}/dj/schedule", Need::Station(Permission::Users), super::djs::set_schedule),
        route!(GET, "/api/stations/{slug}/dj/recordings", Need::Station(Permission::Dj), super::recordings::list),
        route!(PUT, "/api/stations/{slug}/dj/recordings", Need::Station(Permission::Users), super::recordings::set),
        route!(GET, "/api/stations/{slug}/dj/recordings/{name}", Need::Station(Permission::Dj), super::recordings::download),
        route!(DELETE, "/api/stations/{slug}/dj/recordings/{name}", Need::Station(Permission::Users), super::recordings::remove),
        route!(GET, "/api/stations/{slug}/podcasts", Need::Station(Permission::Podcasts), super::podcasts::list),
        route!(POST, "/api/stations/{slug}/podcasts", Need::Station(Permission::Podcasts), super::podcasts::create),
        route!(GET, "/api/stations/{slug}/podcasts/{podcast}", Need::Station(Permission::Podcasts), super::podcasts::show),
        route!(PUT, "/api/stations/{slug}/podcasts/{podcast}", Need::Station(Permission::Podcasts), super::podcasts::update),
        route!(DELETE, "/api/stations/{slug}/podcasts/{podcast}", Need::Station(Permission::Podcasts), super::podcasts::remove),
        route!(GET, "/api/stations/{slug}/podcasts/{podcast}/cover", Need::Station(Permission::Podcasts), super::podcasts::cover),
        route!(PUT, "/api/stations/{slug}/podcasts/{podcast}/cover", Need::Station(Permission::Podcasts), super::podcasts::set_cover, streamed),
        route!(DELETE, "/api/stations/{slug}/podcasts/{podcast}/cover", Need::Station(Permission::Podcasts), super::podcasts::remove_cover),
        route!(POST, "/api/stations/{slug}/podcasts/{podcast}/episodes", Need::Station(Permission::Podcasts), super::podcasts::upload, streamed),
        route!(POST, "/api/stations/{slug}/podcasts/{podcast}/episodes/recording", Need::Station(Permission::Podcasts), super::podcasts::from_recording),
        route!(PUT, "/api/stations/{slug}/podcasts/{podcast}/episodes/{episode}", Need::Station(Permission::Podcasts), super::podcasts::update_episode),
        route!(DELETE, "/api/stations/{slug}/podcasts/{podcast}/episodes/{episode}", Need::Station(Permission::Podcasts), super::podcasts::remove_episode),
        route!(GET, "/api/stations/{slug}/podcasts/{podcast}/episodes/{episode}/audio", Need::Station(Permission::Podcasts), super::podcasts::audio),
        route!(GET, "/api/stations/{slug}/webhooks", Need::Station(Permission::Users), super::webhooks::list),
        route!(POST, "/api/stations/{slug}/webhooks", Need::Station(Permission::Users), super::webhooks::create),
        route!(PUT, "/api/stations/{slug}/webhooks/{hook}", Need::Station(Permission::Users), super::webhooks::update),
        route!(DELETE, "/api/stations/{slug}/webhooks/{hook}", Need::Station(Permission::Users), super::webhooks::remove),
        route!(POST, "/api/stations/{slug}/webhooks/{hook}/test", Need::Station(Permission::Users), super::webhooks::test),
        route!(GET, "/api/users", Need::Admin, users),
        route!(PUT, "/api/users/{username}/admin", Need::Admin, make_admin),
        route!(DELETE, "/api/users/{username}/admin", Need::Admin, unmake_admin),
        route!(GET, "/api/invitations", Need::Admin, invitations),
        route!(POST, "/api/invitations", Need::Admin, invite),
        route!(DELETE, "/api/invitations/{username}", Need::Admin, revoke),
        route!(POST, "/api/invite", Need::Anyone, open_invitation),
        route!(POST, "/api/invite/accept", Need::Anyone, accept_invitation),
        route!(GET, "/api/stations", Need::Session, stations),
        route!(GET, "/api/dashboard", Need::Session, super::dashboard::dashboard),
        route!(PUT, "/api/dashboard/layout", Need::Session, super::dashboard::set_layout),
        route!(POST, "/api/stations", Need::Admin, create_station),
        route!(POST, "/api/stations/{slug}/enable", Need::Admin, enable),
        route!(POST, "/api/stations/{slug}/disable", Need::Admin, disable),
        route!(POST, "/api/stations/{slug}/restart", Need::Admin, restart),
        route!(GET, "/api/stations/{slug}/bitrates", Need::Admin, bitrates),
        route!(PUT, "/api/stations/{slug}/bitrates", Need::Admin, set_bitrates),
        route!(GET, "/api/stations/{slug}/relays", Need::Admin, super::relays::list),
        route!(POST, "/api/stations/{slug}/relays", Need::Admin, super::relays::create),
        route!(PUT, "/api/stations/{slug}/relays/{relay}", Need::Admin, super::relays::update),
        route!(DELETE, "/api/stations/{slug}/relays/{relay}", Need::Admin, super::relays::remove),
        route!(GET, "/api/stations/{slug}/rds-hosts", Need::Admin, rds_hosts),
        route!(PUT, "/api/stations/{slug}/rds-hosts", Need::Admin, set_rds_hosts),
        route!(GET, "/api/stations/{slug}/roles", Need::Station(Permission::Users), roles),
        route!(PUT, "/api/stations/{slug}/roles/{username}", Need::Station(Permission::Users), set_role),
        route!(DELETE, "/api/stations/{slug}/roles/{username}", Need::Station(Permission::Users), remove_role),
        route!(POST, "/api/stations/{slug}/upload", Need::StationOrKey(Permission::Upload), super::uploads::upload, streamed),
        route!(PUT, "/api/stations/{slug}/page", Need::Station(Permission::Users), super::listen::set_look),
        route!(PUT, "/api/stations/{slug}/logo", Need::Station(Permission::Users), super::listen::set_logo, streamed),
        route!(DELETE, "/api/stations/{slug}/logo", Need::Station(Permission::Users), super::listen::remove_logo),
        route!(POST, "/api/backup", Need::Admin, super::backups::download),
        route!(GET, "/api/audit", Need::Admin, audit_all),
        route!(GET, "/api/roles", Need::Session, list_roles),
        route!(POST, "/api/roles", Need::Admin, create_role),
        route!(PUT, "/api/roles/{name}", Need::Admin, update_role),
        route!(DELETE, "/api/roles/{name}", Need::Admin, delete_role),
        route!(GET, "/api/stations/{slug}/audit", Need::Station(Permission::Users), audit_station),
        route!(GET, "/api/stations/{slug}/stats", Need::Station(Permission::View), super::stats::stats),
        route!(GET, "/api/stations/{slug}/stats/listens.csv", Need::Station(Permission::View), super::stats::listens_csv),
        route!(GET, "/api/stations/{slug}/stats/plays.csv", Need::Station(Permission::View), super::stats::plays_csv),
    ]
}

pub(crate) fn router(state: WebState) -> Router {
    let mut by_path: Vec<(&'static str, MethodRouter<WebState>)> = Vec::new();
    for (index, route) in api_routes().into_iter().enumerate() {
        let filter = MethodFilter::try_from(route.method.clone()).expect("the table uses plain methods");
        let handler = move |State(state): State<WebState>, req: Request| dispatch(state, index, req);
        match by_path.iter_mut().find(|(path, _)| *path == route.path) {
            Some((_, methods)) => {
                let merged = std::mem::take(methods).on(filter, handler);
                *methods = merged;
            }
            None => by_path.push((route.path, on(filter, handler))),
        }
    }
    let mut router = Router::new();
    for (path, methods) in by_path {
        router = router.route(path, methods.fallback(|| async { json_error(StatusCode::NOT_FOUND, "Not found") }));
    }
    router.with_state(state)
}

async fn dispatch(state: WebState, index: usize, req: Request) -> Response {
    let routes = api_routes();
    let route = &routes[index];
    let session = session_of(&req);
    let user = req.extensions().get::<CurrentUser>().cloned();
    let ip = req.extensions().get::<ClientIp>().map(|c| c.0).unwrap_or(IpAddr::from([0, 0, 0, 0]));
    let (mut parts, body) = req.into_parts();
    let params = match <Path<HashMap<String, String>> as axum::extract::FromRequestParts<WebState>>::from_request_parts(&mut parts, &state).await {
        Ok(Path(params)) => params,
        Err(_) => HashMap::new(),
    };

    // What the route needs, in one place.
    let full = session.as_ref().filter(|s| !s.pending_totp);
    match route.need {
        Need::Anyone => {}
        Need::Session | Need::Admin | Need::Station(_) if full.is_none() => {
            return json_error(StatusCode::UNAUTHORIZED, "Not signed in");
        }
        Need::StationOrKey(_) if user.is_none() => {
            return json_error(StatusCode::UNAUTHORIZED, "Not signed in");
        }
        Need::Session => {}
        Need::Admin => {
            if !full.is_some_and(|s| s.is_admin) {
                return json_error(StatusCode::FORBIDDEN, "Forbidden");
            }
        }
        Need::Station(permission) | Need::StationOrKey(permission) => {
            let Some(caller) = user.clone() else {
                return json_error(StatusCode::UNAUTHORIZED, "Not signed in");
            };
            let (slug, now) = (params.get("slug").cloned().unwrap_or_default(), state.now());
            match state.with_store(move |store| store.caller_access(&caller, &slug, now)).await {
                Ok(Some((_, access))) if allows(access, Rule::Perm(permission)) => {}
                Ok(Some(_)) => return json_error(StatusCode::FORBIDDEN, "Forbidden"),
                Ok(None) => return json_error(StatusCode::NOT_FOUND, "Not found"),
                Err(e) => return internal(e),
            }
        }
    }

    let (body, stream) = if route.streamed {
        (Bytes::new(), Some(body))
    } else {
        match axum::body::to_bytes(body, MAX_BODY).await {
            Ok(body) => (body, None),
            Err(_) => return json_error(StatusCode::PAYLOAD_TOO_LARGE, "Request too large"),
        }
    };
    let query = parts.uri.query().map(query_params).unwrap_or_default();
    let ctx = Ctx { state, ip, headers: parts.headers, session, user, params, query, body, stream: std::sync::Mutex::new(stream) };
    if route.method == Method::GET {
        return (route.handler)(ctx).await;
    }
    // A change runs in its own task: if the browser goes away, the change and its
    // audit line still both happen, instead of the change alone.
    match tokio::spawn((route.handler)(ctx)).await {
        Ok(response) => response,
        Err(e) => {
            log::error!("Panel API: a request handler failed: {e}");
            json_error(StatusCode::INTERNAL_SERVER_ERROR, "Internal error")
        }
    }
}

/// The parameters of a query string, form-decoded. A badly encoded one is left out.
fn query_params(query: &str) -> HashMap<String, String> {
    query
        .split('&')
        .filter_map(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            Some((crate::auth::percent_decode(name)?, crate::auth::percent_decode(value)?))
        })
        .filter(|(name, _)| !name.is_empty())
        .collect()
}

/// The JSON body, or the 400 to answer.
pub(crate) fn parse<T: DeserializeOwned>(ctx: &Ctx) -> Result<T, Response> {
    serde_json::from_slice(&ctx.body).map_err(|e| json_error(StatusCode::BAD_REQUEST, &format!("Bad request: {e}")))
}

pub(crate) fn no_content() -> Response {
    let mut response = json(StatusCode::NO_CONTENT, &serde_json::Value::Null);
    *response.body_mut() = axum::body::Body::empty();
    response.headers_mut().remove(axum::http::header::CONTENT_TYPE);
    response
}

/// An audit line by the request's user (its session's or its API key's), from its address.
pub(crate) fn audit_entry(ctx: &Ctx, action: Action, outcome: Outcome) -> Entry {
    let actor = match (&ctx.session, &ctx.user) {
        (Some(s), _) => Actor::User { id: s.user_id, name: s.username.clone() },
        (None, Some(u)) => Actor::User { id: u.id, name: u.username.clone() },
        (None, None) => Actor::Anonymous,
    };
    Entry::new(actor, action, outcome).ip(ctx.ip)
}

/// `GET /api/audit` (an administrator: every line) and `GET /api/stations/{slug}/audit`
/// (`Users` there: only that station's lines).
fn audit_all(ctx: Ctx) -> BoxResponse {
    Box::pin(audit_page(ctx, None))
}

fn audit_station(ctx: Ctx) -> BoxResponse {
    let station = slug(&ctx);
    Box::pin(audit_page(ctx, Some(station)))
}

async fn audit_page(ctx: Ctx, station: Option<String>) -> Response {
    let number = |name: &str| -> Result<Option<i64>, Response> {
        match ctx.query.get(name) {
            None => Ok(None),
            Some(text) => text.parse::<i64>().map(Some).map_err(|_| json_error(StatusCode::BAD_REQUEST, &format!("Bad {name}"))),
        }
    };
    let (from, to, before, limit) = match (number("from"), number("to"), number("before"), number("limit")) {
        (Ok(from), Ok(to), Ok(before), Ok(limit)) => (from, to, before, limit),
        (Err(r), _, _, _) | (_, Err(r), _, _) | (_, _, Err(r), _) | (_, _, _, Err(r)) => return r,
    };
    let limit = match limit {
        None => 50,
        Some(n) if (1..=crate::audit::MAX_PAGE as i64).contains(&n) => n as usize,
        Some(_) => return json_error(StatusCode::BAD_REQUEST, "Bad limit"),
    };
    let action = match ctx.query.get("action") {
        None => None,
        Some(text) => match crate::audit::action_filter(text) {
            Some(action) => Some(action),
            None => return json_error(StatusCode::BAD_REQUEST, "Unknown action"),
        },
    };
    let actor = ctx.query.get("actor").cloned();
    let station = station.or_else(|| ctx.query.get("station").cloned());
    let filter = crate::audit::AuditFilter { station, actor, action, from, to };
    match ctx.state.with_store(move |store| store.audit_page(&filter, before, limit)).await {
        Ok(lines) => {
            let next = if lines.len() == limit { lines.last().map(|l| l.id) } else { None };
            json(StatusCode::OK, &serde_json::json!({ "lines": lines, "next": next }))
        }
        Err(e) => internal(e),
    }
}

/// The full session `dispatch` already checked.
pub(crate) fn me(ctx: &Ctx) -> &Session {
    ctx.session.as_ref().expect("dispatch checked the session")
}

fn slug(ctx: &Ctx) -> String {
    ctx.params.get("slug").cloned().unwrap_or_default()
}

fn session(ctx: Ctx) -> BoxResponse {
    Box::pin(async move { json(StatusCode::OK, &super::login::session_json(me(&ctx), ctx.state.0.console.is_some())) })
}

fn stations(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let user_id = me(&ctx).user_id;
        let list = match ctx.state.with_store(move |store| store.stations_for(user_id)).await {
            Ok(list) => list,
            Err(e) => return internal(e),
        };
        let items: Vec<_> = list
            .into_iter()
            .map(|(station, role, access)| {
                serde_json::json!({
                    "slug": station.slug,
                    "name": station.name,
                    "lang": station.lang,
                    "enabled": station.enabled,
                    "running": ctx.state.0.running.get(&station.slug).is_some(),
                    "role": role,
                    "permissions": access.perms().names(),
                })
            })
            .collect();
        json(StatusCode::OK, &serde_json::Value::Array(items))
    })
}

/// `POST /api/stations`. The supervisor makes its folder and source password when it
/// starts it, as after `station add`.
fn create_station(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let new: NewStation = match parse(&ctx) {
            Ok(new) => new,
            Err(response) => return response,
        };
        if let Err(why) = new.validate() {
            return json_error(StatusCode::BAD_REQUEST, &why);
        }
        let (max, who) = (ctx.state.0.max_stations, me(&ctx).username.clone());
        match ctx.state.with_store(move |store| store.add_checked(&new, max)).await {
            Ok(Ok(station)) => {
                log::info!("{who} created station {}", station.slug);
                ctx.state.audit(audit_entry(&ctx, Action::StationCreate, Outcome::Ok).station(&station.slug)).await;
                json(
                    StatusCode::CREATED,
                    &serde_json::json!({
                        "slug": station.slug,
                        "name": station.name,
                        "lang": station.lang,
                        "enabled": station.enabled,
                        "running": false,
                        "role": "admin",
                        "permissions": Perms::all().names(),
                    }),
                )
            }
            Ok(Err(AddRefused::Exists)) => json_error(StatusCode::CONFLICT, "The station already exists"),
            Ok(Err(AddRefused::Full(max))) => json_error(StatusCode::CONFLICT, &format!("At most {max} stations")),
            Err(e) => internal(e),
        }
    })
}

fn enable(ctx: Ctx) -> BoxResponse {
    Box::pin(set_enabled(ctx, true))
}

fn disable(ctx: Ctx) -> BoxResponse {
    Box::pin(set_enabled(ctx, false))
}

async fn set_enabled(ctx: Ctx, enabled: bool) -> Response {
    let (slug, who) = (slug(&ctx), me(&ctx).username.clone());
    let slug_db = slug.clone();
    let done = ctx
        .state
        .with_store(move |store| {
            if store.get(&slug_db)?.is_none() {
                return Ok(false);
            }
            store.set_enabled(&slug_db, enabled)?;
            Ok(true)
        })
        .await;
    match done {
        Ok(true) => {
            log::info!("{who} {} station {slug}", if enabled { "enabled" } else { "disabled" });
            let action = if enabled { Action::StationEnable } else { Action::StationDisable };
            ctx.state.audit(audit_entry(&ctx, action, Outcome::Ok).station(&slug)).await;
            no_content()
        }
        Ok(false) => json_error(StatusCode::NOT_FOUND, "Not found"),
        Err(e) => internal(e),
    }
}

fn restart(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let (slug, who) = (slug(&ctx), me(&ctx).username.clone());
        let slug_db = slug.clone();
        let done = ctx
            .state
            .with_store(move |store| match store.get(&slug_db)? {
                None => Ok(StatusCode::NOT_FOUND),
                Some(station) if !station.enabled => Ok(StatusCode::CONFLICT),
                Some(_) => store.request_restart(&slug_db).map(|_| StatusCode::NO_CONTENT),
            })
            .await;
        match done {
            Ok(StatusCode::NO_CONTENT) => {
                log::info!("{who} restarted station {slug}");
                ctx.state.audit(audit_entry(&ctx, Action::StationRestart, Outcome::Ok).station(&slug)).await;
                no_content()
            }
            Ok(StatusCode::CONFLICT) => json_error(StatusCode::CONFLICT, "The station is disabled"),
            Ok(_) => json_error(StatusCode::NOT_FOUND, "Not found"),
            Err(e) => internal(e),
        }
    })
}

/// `GET /api/stations/{slug}/bitrates`: what the station streams at.
fn bitrates(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let slug = slug(&ctx);
        match ctx.state.with_store(move |store| store.bitrates(&slug)).await {
            Ok(bitrates) => json(StatusCode::OK, &serde_json::json!(bitrates)),
            Err(e) => internal(e),
        }
    })
}

/// `PUT /api/stations/{slug}/bitrates`: the supervisor starts and stops the streams.
fn set_bitrates(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let wanted = match parse::<Bitrates>(&ctx).map(Bitrates::checked) {
            Ok(Ok(wanted)) => wanted,
            Ok(Err(why)) => return json_error(StatusCode::BAD_REQUEST, &why),
            Err(response) => return response,
        };
        let (slug, new) = (slug(&ctx), wanted.clone());
        let slug_db = slug.clone();
        match ctx.state.with_store(move |store| store.set_bitrates(&slug_db, &new)).await {
            Ok(true) => {
                let entry = audit_entry(&ctx, Action::StationBitrates, Outcome::Ok).station(&slug);
                let more = wanted.more.iter().map(u32::to_string).collect::<Vec<_>>().join(" ");
                ctx.state.audit(entry.detail(serde_json::json!({ "main": wanted.main, "more": more, "hls": wanted.hls }))).await;
                json(StatusCode::OK, &serde_json::json!(wanted))
            }
            Ok(false) => json_error(StatusCode::NOT_FOUND, "Not found"),
            Err(e) => internal(e),
        }
    })
}

#[derive(Deserialize)]
struct RdsHostsBody {
    hosts: Vec<String>,
}

/// `GET /api/stations/{slug}/rds-hosts`: where the station may send RDS.
fn rds_hosts(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let slug = slug(&ctx);
        match ctx.state.with_store(move |store| store.rds_hosts(&slug)).await {
            Ok(Some(hosts)) => json(StatusCode::OK, &serde_json::json!({ "hosts": hosts })),
            Ok(None) => json_error(StatusCode::NOT_FOUND, "Not found"),
            Err(e) => internal(e),
        }
    })
}

/// `PUT /api/stations/{slug}/rds-hosts`: replace the list. The station restarts with it.
fn set_rds_hosts(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let body: RdsHostsBody = match parse(&ctx) {
            Ok(body) => body,
            Err(response) => return response,
        };
        let hosts = match crate::store::rds::read_hosts(&body.hosts) {
            Ok(hosts) => hosts,
            Err(why) => return json_error(StatusCode::BAD_REQUEST, &why),
        };
        let (slug, new) = (slug(&ctx), hosts.clone());
        let slug_db = slug.clone();
        match ctx.state.with_store(move |store| store.set_rds_hosts(&slug_db, &new)).await {
            Ok(Some(changed)) => {
                if changed {
                    log::info!("{} changed where station {slug} may send RDS", me(&ctx).username);
                    let entry = audit_entry(&ctx, Action::StationRdsHosts, Outcome::Ok).station(&slug);
                    ctx.state.audit(entry.detail(serde_json::json!({ "hosts": hosts.join(" ") }))).await;
                }
                json(StatusCode::OK, &serde_json::json!({ "hosts": hosts }))
            }
            Ok(None) => json_error(StatusCode::NOT_FOUND, "Not found"),
            Err(e) => internal(e),
        }
    })
}

fn roles(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let slug = slug(&ctx);
        match ctx.state.with_store(move |store| store.station_roles(Some(&slug))).await {
            Ok(list) => {
                let items: Vec<_> = list
                    .into_iter()
                    .map(|(user, _, role)| serde_json::json!({ "username": user, "role": role.as_str() }))
                    .collect();
                json(StatusCode::OK, &serde_json::Value::Array(items))
            }
            Err(e) => internal(e),
        }
    })
}

#[derive(Deserialize)]
struct RoleBody {
    role: String,
}

/// Count a role change of `user_id`; `Err` is the 429 to answer.
pub(crate) fn role_limit(ctx: &Ctx, user_id: i64) -> Result<(), Response> {
    let now = ctx.state.now();
    let mut window = ctx.state.0.role_changes.lock().unwrap_or_else(|e| e.into_inner());
    window.hit(&user_id.to_string(), now).map_err(too_many)
}

/// The answer to a role change, after its audit line.
async fn change_answer(ctx: &Ctx, action: Action, detail: serde_json::Value, change: Result<RoleChange, String>) -> Response {
    let outcome = match &change {
        Ok(RoleChange::Done) => Some(Outcome::Ok),
        Ok(RoleChange::Forbidden) => Some(Outcome::Denied),
        _ => None,
    };
    if let Some(outcome) = outcome {
        ctx.state.audit(audit_entry(ctx, action, outcome).station(&slug(ctx)).detail(detail)).await;
    }
    match change {
        Ok(RoleChange::Done) => no_content(),
        Ok(RoleChange::Forbidden) => json_error(StatusCode::FORBIDDEN, "Forbidden"),
        Ok(RoleChange::NotFound) => json_error(StatusCode::NOT_FOUND, "Not found"),
        Ok(RoleChange::UnknownRole) => json_error(StatusCode::BAD_REQUEST, "Unknown role"),
        Err(e) => internal(e),
    }
}

fn set_role(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let body: RoleBody = match parse(&ctx) {
            Ok(body) => body,
            Err(response) => return response,
        };
        let role = body.role;
        let actor = me(&ctx).user_id;
        if let Err(response) = role_limit(&ctx, actor) {
            return response;
        }
        let (slug, username) = (slug(&ctx), ctx.params.get("username").cloned().unwrap_or_default());
        let detail = serde_json::json!({ "username": username, "role": role });
        let change = ctx.state.with_store(move |store| store.set_station_role_by(actor, &username, &slug, &role)).await;
        change_answer(&ctx, Action::RoleSet, detail, change).await
    })
}

fn remove_role(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let actor = me(&ctx).user_id;
        if let Err(response) = role_limit(&ctx, actor) {
            return response;
        }
        let (slug, username) = (slug(&ctx), ctx.params.get("username").cloned().unwrap_or_default());
        let detail = serde_json::json!({ "username": username });
        let change = ctx.state.with_store(move |store| store.remove_station_role_by(actor, &username, &slug)).await;
        change_answer(&ctx, Action::RoleRemove, detail, change).await
    })
}

/// `GET /api/roles`. How many users have each role is for administrators only.
fn list_roles(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let admin = me(&ctx).is_admin;
        match ctx.state.with_store(|store| store.roles()).await {
            Ok(list) => {
                let items: Vec<_> = list
                    .into_iter()
                    .map(|role| {
                        serde_json::json!({
                            "name": role.name,
                            "builtin": role.builtin,
                            "permissions": role.permissions,
                            "users": if admin { Some(role.users) } else { None },
                        })
                    })
                    .collect();
                json(StatusCode::OK, &serde_json::Value::Array(items))
            }
            Err(e) => internal(e),
        }
    })
}

#[derive(Deserialize)]
struct NewRoleBody {
    name: String,
    permissions: Vec<String>,
}

#[derive(Deserialize)]
struct RolePermsBody {
    permissions: Vec<String>,
}

/// The answer to creating, changing or removing a role, after its audit line.
async fn role_edit_answer(ctx: &Ctx, action: Action, name: &str, edit: Result<RoleEdit, String>, created: bool) -> Response {
    let (outcome, detail) = match &edit {
        Ok(RoleEdit::Done(info, closed)) => {
            let mut detail = serde_json::json!({ "name": name });
            if action != Action::RoleDelete {
                detail["permissions"] = info.permissions.join(",").into();
            }
            if action == Action::RoleUpdate {
                detail["sessions_closed"] = (*closed).into();
            }
            (Some(Outcome::Ok), detail)
        }
        Ok(RoleEdit::InUse) | Ok(RoleEdit::Builtin) => (Some(Outcome::Denied), serde_json::json!({ "name": name })),
        _ => (None, serde_json::Value::Null),
    };
    if let Some(outcome) = outcome {
        ctx.state.audit(audit_entry(ctx, action, outcome).detail(detail)).await;
    }
    match edit {
        Ok(RoleEdit::Done(_, _)) if action == Action::RoleDelete => no_content(),
        Ok(RoleEdit::Done(info, _)) => {
            let status = if created { StatusCode::CREATED } else { StatusCode::OK };
            let mut body = serde_json::to_value(&info).unwrap_or_default();
            body["users"] = info.users.into();
            json(status, &body)
        }
        Ok(RoleEdit::Invalid(why)) => json_error(StatusCode::BAD_REQUEST, &why),
        Ok(RoleEdit::Exists) => json_error(StatusCode::CONFLICT, "The role already exists"),
        Ok(RoleEdit::NotFound) => json_error(StatusCode::NOT_FOUND, "Not found"),
        Ok(RoleEdit::Builtin) => json_error(StatusCode::CONFLICT, "Built-in roles cannot be changed"),
        Ok(RoleEdit::InUse) => json_error(StatusCode::CONFLICT, "The role is in use"),
        Err(e) => internal(e),
    }
}

/// The permissions sent, or the 400 to answer.
fn sent_perms(names: &[String]) -> Result<Perms, Response> {
    Perms::from_names(names).map_err(|why| json_error(StatusCode::BAD_REQUEST, &why))
}

fn create_role(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let body: NewRoleBody = match parse(&ctx) {
            Ok(body) => body,
            Err(response) => return response,
        };
        let perms = match sent_perms(&body.permissions) {
            Ok(perms) => perms,
            Err(response) => return response,
        };
        if let Err(response) = role_limit(&ctx, me(&ctx).user_id) {
            return response;
        }
        let (name, now) = (body.name, ctx.state.now());
        let key = name.clone();
        let edit = ctx.state.with_store(move |store| store.create_role(&key, perms, now)).await;
        role_edit_answer(&ctx, Action::RoleCreate, &name, edit, true).await
    })
}

fn update_role(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let body: RolePermsBody = match parse(&ctx) {
            Ok(body) => body,
            Err(response) => return response,
        };
        let perms = match sent_perms(&body.permissions) {
            Ok(perms) => perms,
            Err(response) => return response,
        };
        if let Err(response) = role_limit(&ctx, me(&ctx).user_id) {
            return response;
        }
        let name = ctx.params.get("name").cloned().unwrap_or_default();
        let key = name.clone();
        let edit = ctx.state.with_store(move |store| store.update_role(&key, perms)).await;
        role_edit_answer(&ctx, Action::RoleUpdate, &name, edit, false).await
    })
}

fn delete_role(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        if let Err(response) = role_limit(&ctx, me(&ctx).user_id) {
            return response;
        }
        let name = ctx.params.get("name").cloned().unwrap_or_default();
        let key = name.clone();
        let edit = ctx.state.with_store(move |store| store.delete_role(&key)).await;
        role_edit_answer(&ctx, Action::RoleDelete, &name, edit, false).await
    })
}
