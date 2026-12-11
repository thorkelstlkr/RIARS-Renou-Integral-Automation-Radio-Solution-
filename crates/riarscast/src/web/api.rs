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
use crate::authz::roles::RoleChange;
use crate::authz::{allows, Access, Permission, Role, Rule};
use crate::station::NewStation;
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
}

pub(crate) type BoxResponse = Pin<Box<dyn Future<Output = Response> + Send>>;

/// What a handler gets.
pub(crate) struct Ctx {
    pub state: WebState,
    pub ip: IpAddr,
    pub headers: HeaderMap,
    /// The session of the request: full, or waiting for its code.
    pub session: Option<Session>,
    pub params: HashMap<String, String>,
    /// The body, read up to `MAX_BODY`; empty for a streamed route.
    pub body: Bytes,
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
        route!(GET, "/api/users", Need::Admin, users),
        route!(PUT, "/api/users/{username}/admin", Need::Admin, make_admin),
        route!(DELETE, "/api/users/{username}/admin", Need::Admin, unmake_admin),
        route!(GET, "/api/invitations", Need::Admin, invitations),
        route!(POST, "/api/invitations", Need::Admin, invite),
        route!(DELETE, "/api/invitations/{username}", Need::Admin, revoke),
        route!(POST, "/api/invite", Need::Anyone, open_invitation),
        route!(POST, "/api/invite/accept", Need::Anyone, accept_invitation),
        route!(GET, "/api/stations", Need::Session, stations),
        route!(POST, "/api/stations", Need::Admin, create_station),
        route!(POST, "/api/stations/{slug}/enable", Need::Admin, enable),
        route!(POST, "/api/stations/{slug}/disable", Need::Admin, disable),
        route!(POST, "/api/stations/{slug}/restart", Need::Admin, restart),
        route!(GET, "/api/stations/{slug}/roles", Need::Station(Permission::Users), roles),
        route!(PUT, "/api/stations/{slug}/roles/{username}", Need::Station(Permission::Users), set_role),
        route!(DELETE, "/api/stations/{slug}/roles/{username}", Need::Station(Permission::Users), remove_role),
        route!(POST, "/api/stations/{slug}/upload", Need::Station(Permission::Upload), super::uploads::upload, streamed),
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
        Need::Session => {}
        Need::Admin => {
            if !full.is_some_and(|s| s.is_admin) {
                return json_error(StatusCode::FORBIDDEN, "Forbidden");
            }
        }
        Need::Station(permission) => {
            let (user_id, slug) = (full.map(|s| s.user_id).unwrap_or(0), params.get("slug").cloned().unwrap_or_default());
            match state.with_store(move |store| store.station_access(user_id, &slug)).await {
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
    let ctx = Ctx { state, ip, headers: parts.headers, session, params, body, stream: std::sync::Mutex::new(stream) };
    (route.handler)(ctx).await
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

/// The full session `dispatch` already checked.
pub(crate) fn me(ctx: &Ctx) -> &Session {
    ctx.session.as_ref().expect("dispatch checked the session")
}

fn slug(ctx: &Ctx) -> String {
    ctx.params.get("slug").cloned().unwrap_or_default()
}

fn session(ctx: Ctx) -> BoxResponse {
    Box::pin(async move { json(StatusCode::OK, &super::login::session_json(me(&ctx))) })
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
            .map(|(station, access)| {
                let role = match access {
                    Access::Admin => "admin",
                    Access::Role(role) => role.as_str(),
                };
                serde_json::json!({
                    "slug": station.slug,
                    "name": station.name,
                    "lang": station.lang,
                    "enabled": station.enabled,
                    "running": ctx.state.0.running.get(&station.slug).is_some(),
                    "role": role,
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
                json(
                    StatusCode::CREATED,
                    &serde_json::json!({
                        "slug": station.slug,
                        "name": station.name,
                        "lang": station.lang,
                        "enabled": station.enabled,
                        "running": false,
                        "role": "admin",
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
                no_content()
            }
            Ok(StatusCode::CONFLICT) => json_error(StatusCode::CONFLICT, "The station is disabled"),
            Ok(_) => json_error(StatusCode::NOT_FOUND, "Not found"),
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

fn change_answer(change: Result<RoleChange, String>) -> Response {
    match change {
        Ok(RoleChange::Done) => no_content(),
        Ok(RoleChange::Forbidden) => json_error(StatusCode::FORBIDDEN, "Forbidden"),
        Ok(RoleChange::NotFound) => json_error(StatusCode::NOT_FOUND, "Not found"),
        Err(e) => internal(e),
    }
}

fn set_role(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let body: RoleBody = match parse(&ctx) {
            Ok(body) => body,
            Err(response) => return response,
        };
        let Some(role) = Role::parse(&body.role) else {
            return json_error(StatusCode::BAD_REQUEST, "Unknown role: use manager or viewer");
        };
        let actor = me(&ctx).user_id;
        if let Err(response) = role_limit(&ctx, actor) {
            return response;
        }
        let (slug, username) = (slug(&ctx), ctx.params.get("username").cloned().unwrap_or_default());
        change_answer(ctx.state.with_store(move |store| store.set_station_role_by(actor, &username, &slug, role)).await)
    })
}

fn remove_role(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let actor = me(&ctx).user_id;
        if let Err(response) = role_limit(&ctx, actor) {
            return response;
        }
        let (slug, username) = (slug(&ctx), ctx.params.get("username").cloned().unwrap_or_default());
        change_answer(ctx.state.with_store(move |store| store.remove_station_role_by(actor, &username, &slug)).await)
    })
}
