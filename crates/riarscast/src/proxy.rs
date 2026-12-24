//! The proxy from users to each station's API (docs/riarscast-1d.md, 1d-b). Checks, in
//! this order: a signed-in user, the station and the user's access to it (404 alike for
//! all), the route and its rule, the station running, the limits. Then the request goes
//! to the station with its token and nothing else of the user's, and only plain data
//! comes back. The events WebSocket is relayed one way, station to user.
//!
//! A station's MCP goes the same way, with a rule per tool (`mcp`).
//!
//! The session layer of 1e puts `CurrentUser` in the request; tests put it by hand.

mod mcp;

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::extract::ws::{Message as UserMessage, WebSocket, WebSocketUpgrade};
use axum::extract::Request;
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get};
use axum::Router;
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use http_body_util::{BodyExt, Full, Limited};
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::client::legacy::Client;
use hyper_util::rt::TokioExecutor;
use tokio_tungstenite::tungstenite::{self, client::IntoClientRequest, protocol::WebSocketConfig};

use crate::audit::{self, Action, Actor, Entry, Outcome};
use crate::authz::{allows, routes::match_route, Access, Permission, Rule};
use crate::paths::DataDir;
use crate::station::{validate_slug, Station};
use crate::store::Store;
use crate::supervisor::Running;
use crate::web::ClientIp;

/// The signed-in user, put in the request by the session layer (1e). Only the id
/// and `via` count for authorization: `caller_access` reads the rest from the database.
#[derive(Debug, Clone)]
pub struct CurrentUser {
    pub id: i64,
    pub username: String,
    pub via: Via,
}

/// What the request came with: an open WebSocket closes when it stops being good.
#[derive(Debug, Clone)]
pub enum Via {
    /// The `id_hash` of the session.
    Session(String),
    /// An API key (docs/riarscast-2d.md).
    Key { id: i64, name: String },
}

impl CurrentUser {
    /// The API key's name, for the audit log.
    pub fn key(&self) -> Option<&str> {
        match &self.via {
            Via::Session(_) => None,
            Via::Key { name, .. } => Some(name),
        }
    }
}

/// How much one user or station may use at once. Over the limit, the answer is 503
/// at once, never a wait.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub requests: usize,
    pub requests_per_station: usize,
    pub requests_per_user: usize,
    pub sockets_per_user: usize,
    pub sockets_per_station: usize,
    /// How often an open WebSocket checks that its user may still see the station.
    pub recheck: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self { requests: 32, requests_per_station: 8, requests_per_user: 4, sockets_per_user: 4, sockets_per_station: 32, recheck: Duration::from_secs(15) }
    }
}

const MAX_BODY: usize = 1024 * 1024;
const MAX_QUERY: usize = 2048;
const MAX_RESPONSE: usize = 16 * 1024 * 1024;
const MAX_MESSAGE: usize = 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(30);
const LONG_TIMEOUT: Duration = Duration::from_secs(300);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// A message to the user's WebSocket that waits longer than this closes it.
const SEND_TIMEOUT: Duration = Duration::from_secs(5);
/// Routes that scan or decode audio and may take minutes.
const LONG_ROUTES: &[(&str, &str)] = &[
    ("POST", "/api/v1/library/scan"),
    ("POST", "/api/v1/library/rescan"),
    ("POST", "/api/v1/library/folders"),
    ("POST", "/api/v1/library/metadata/apply"),
    ("POST", "/api/v1/tracks/{id}/analyze"),
    ("POST", "/api/v1/player/load"),
    ("POST", "/api/v1/playlist/drop"),
    ("POST", "/api/v1/library/tracks/for-file"),
];
const ALLOWED_TYPES: &[&str] = &["application/json", "text/csv", "text/plain"];

#[derive(Clone)]
pub struct ProxyState(Arc<Inner>);

struct Inner {
    store: Arc<Mutex<Store>>,
    data: DataDir,
    running: Running,
    limits: Limits,
    client: Client<HttpConnector, Full<Bytes>>,
    counts: Mutex<Counts>,
}

#[derive(Default)]
struct Counts {
    requests: usize,
    per_station: HashMap<String, usize>,
    per_user: HashMap<i64, usize>,
    sockets_per_station: HashMap<String, usize>,
    sockets_per_user: HashMap<i64, usize>,
}

impl ProxyState {
    pub fn new(store: Arc<Mutex<Store>>, data: DataDir, running: Running, limits: Limits) -> Self {
        let mut connector = HttpConnector::new();
        connector.set_connect_timeout(Some(CONNECT_TIMEOUT));
        connector.set_nodelay(true);
        // HTTP/1 only, no redirects, no proxy settings from the environment.
        let client = Client::builder(TokioExecutor::new()).build(connector);
        Self(Arc::new(Inner { store, data, running, limits, client, counts: Mutex::new(Counts::default()) }))
    }

    /// The key to the API of the station `slug`, once it has one.
    pub(crate) fn station_token(&self, slug: &str) -> Option<String> {
        self.0.data.station(slug).ok().and_then(|dir| dir.read_token())
    }

    fn counts(&self) -> std::sync::MutexGuard<'_, Counts> {
        self.0.counts.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// One request slot for `user` in `slug`, or `None` when a limit is reached.
    fn take_request(&self, slug: &str, user: i64) -> Option<Slot> {
        let limits = self.0.limits;
        let mut counts = self.counts();
        let station = counts.per_station.get(slug).copied().unwrap_or(0);
        let mine = counts.per_user.get(&user).copied().unwrap_or(0);
        if counts.requests >= limits.requests || station >= limits.requests_per_station || mine >= limits.requests_per_user {
            return None;
        }
        counts.requests += 1;
        *counts.per_station.entry(slug.to_string()).or_default() += 1;
        *counts.per_user.entry(user).or_default() += 1;
        Some(Slot { state: self.clone(), slug: slug.to_string(), user, socket: false })
    }

    fn take_socket(&self, slug: &str, user: i64) -> Option<Slot> {
        let limits = self.0.limits;
        let mut counts = self.counts();
        let station = counts.sockets_per_station.get(slug).copied().unwrap_or(0);
        let mine = counts.sockets_per_user.get(&user).copied().unwrap_or(0);
        if station >= limits.sockets_per_station || mine >= limits.sockets_per_user {
            return None;
        }
        *counts.sockets_per_station.entry(slug.to_string()).or_default() += 1;
        *counts.sockets_per_user.entry(user).or_default() += 1;
        Some(Slot { state: self.clone(), slug: slug.to_string(), user, socket: true })
    }
}

/// A place in the counts, given back when dropped.
struct Slot {
    state: ProxyState,
    slug: String,
    user: i64,
    socket: bool,
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut counts = self.state.counts();
        let counts = &mut *counts;
        let (stations, users) = if self.socket {
            (&mut counts.sockets_per_station, &mut counts.sockets_per_user)
        } else {
            counts.requests = counts.requests.saturating_sub(1);
            (&mut counts.per_station, &mut counts.per_user)
        };
        decrement(stations, &self.slug);
        decrement(users, &self.user);
    }
}

fn decrement<K: std::hash::Hash + Eq>(map: &mut HashMap<K, usize>, key: &K) {
    if let Some(n) = map.get_mut(key) {
        *n = n.saturating_sub(1);
        if *n == 0 {
            map.remove(key);
        }
    }
}

pub fn router(state: ProxyState) -> Router {
    Router::new()
        .route("/api/stations/{slug}/v1/", any(http))
        .route("/api/stations/{slug}/v1/{*rest}", any(http))
        .route("/api/stations/{slug}/ws/events", get(events))
        .route("/api/stations/{slug}/mcp", any(mcp::serve))
        // The body is read here, with its own limit.
        .layer(axum::extract::DefaultBodyLimit::disable())
        .with_state(state)
}

fn error(status: StatusCode, message: &str) -> Response {
    let body = serde_json::json!({ "error": message }).to_string();
    let mut response = (status, body).into_response();
    response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn not_found() -> Response {
    error(StatusCode::NOT_FOUND, "Not found")
}

/// What the checks found: the station's address and token.
struct Target {
    addr: SocketAddr,
    token: String,
}

/// The slug and the station's own path, taken from the raw path (never decoded):
/// `/api/stations/<slug>/v1/x` → `/api/v1/x`, `/api/stations/<slug>/ws/events` →
/// `/ws/events`.
fn split_path(raw: &str) -> Option<(&str, String)> {
    let rest = raw.strip_prefix("/api/stations/")?;
    let (slug, after) = rest.split_once('/')?;
    let station_path = if after.starts_with("v1/") {
        format!("/api/{after}")
    } else if after == "ws/events" {
        "/ws/events".to_string()
    } else {
        return None;
    };
    Some((slug, station_path))
}

/// What `user` may do in the station `slug`, if anything, and the key to its API.
#[allow(clippy::result_large_err)]
async fn access_to(state: &ProxyState, user: &CurrentUser, slug: &str) -> Result<(Option<(Station, Access)>, Option<String>), Response> {
    let (store, data, caller, slug_owned) = (Arc::clone(&state.0.store), state.0.data.clone(), user.clone(), slug.to_string());
    // The database and the token file are blocking I/O: off the async threads, and the
    // lock is never held across an await.
    tokio::task::spawn_blocking(move || {
        let access = store.lock().unwrap_or_else(|e| e.into_inner()).caller_access(&caller, &slug_owned, crate::store::now_secs()?)?;
        let token = data.station(&slug_owned).ok().and_then(|dir| dir.read_token());
        Ok::<_, String>((access, token))
    })
    .await
    .map_err(|e| {
        log::error!("Proxy: the access check failed: {e}");
        error(StatusCode::INTERNAL_SERVER_ERROR, "Internal error")
    })?
    .map_err(|e| {
        log::error!("Proxy: {e}");
        error(StatusCode::INTERNAL_SERVER_ERROR, "Internal error")
    })
}

/// The audit line of a refused request: `method` and `path`, or `MCP` and the tool.
fn log_denied(state: &ProxyState, user: &CurrentUser, ip: Option<IpAddr>, slug: &str, method: &str, path: &str, status: StatusCode) {
    log::info!("Proxy: denied {} {method} {slug:?} {path:?} ({})", user.username, status.as_u16());
    let actor = Actor::User { id: user.id, name: user.username.clone() };
    let mut entry = Entry::new(actor, Action::ProxyDenied, Outcome::Denied).station(slug);
    entry.ip = ip;
    let detail = serde_json::json!({ "method": method, "path": path, "key": user.key() });
    audit::record_later(&state.0.store, entry.detail(detail), crate::store::now_secs().unwrap_or(0));
}

/// The audit line of a change, with the status its caller gets.
#[allow(clippy::too_many_arguments)]
fn log_change(state: &ProxyState, user: &CurrentUser, ip: Option<IpAddr>, slug: &str, method: &str, path: &str, status: StatusCode, done: bool) {
    let actor = Actor::User { id: user.id, name: user.username.clone() };
    let mut entry = Entry::new(actor, Action::ProxyChange, if done { Outcome::Ok } else { Outcome::Failed }).station(slug);
    entry.ip = ip;
    let detail = serde_json::json!({ "method": method, "path": path, "status": status.as_u16(), "key": user.key() });
    audit::record_later(&state.0.store, entry.detail(detail), crate::store::now_secs().unwrap_or(0));
}

/// Steps 1 to 6 of the spec. `Err` is the answer to give (a cold path: its size is
/// no concern).
#[allow(clippy::result_large_err)]
async fn check(state: &ProxyState, user: Option<&CurrentUser>, ip: Option<IpAddr>, method: &Method, raw_path: &str) -> Result<(Station, Target, &'static str, Rule), Response> {
    let Some(user) = user else {
        return Err(error(StatusCode::UNAUTHORIZED, "Not signed in"));
    };
    let Some((slug, station_path)) = split_path(raw_path) else {
        return Err(not_found());
    };
    if validate_slug(slug).is_err() {
        return Err(not_found());
    }
    let (access, token) = access_to(state, user, slug).await?;
    let deny = |status: StatusCode, response: Response| {
        log_denied(state, user, ip, slug, method.as_str(), &station_path, status);
        response
    };
    let Some((station, access)) = access else {
        return Err(deny(StatusCode::NOT_FOUND, not_found()));
    };
    let Some((pattern, rule)) = match_route(method.as_str(), &station_path) else {
        return Err(deny(StatusCode::NOT_FOUND, not_found()));
    };
    if rule == Rule::Hidden {
        return Err(deny(StatusCode::NOT_FOUND, not_found()));
    }
    if !allows(access, rule) {
        return Err(deny(StatusCode::FORBIDDEN, error(StatusCode::FORBIDDEN, "You do not have permission for this")));
    }
    let addr = state.0.running.get(slug).filter(|_| station.enabled);
    let (Some(addr), Some(token)) = (addr, token) else {
        return Err(error(StatusCode::SERVICE_UNAVAILABLE, "The station is not running"));
    };
    Ok((station, Target { addr, token }, pattern, rule))
}

async fn http(axum::extract::State(state): axum::extract::State<ProxyState>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let user = parts.extensions.get::<CurrentUser>().cloned();
    let raw_path = parts.uri.path().to_string();
    let ip = parts.extensions.get::<ClientIp>().map(|c| c.0);
    let (station, target, pattern, rule) = match check(&state, user.as_ref(), ip, &parts.method, &raw_path).await {
        Ok(found) => found,
        Err(response) => return response,
    };
    let user = user.expect("checked above");
    let station_path = split_path(&raw_path).map(|(_, p)| p).unwrap_or_default();

    let query = parts.uri.query().unwrap_or("");
    if query.len() > MAX_QUERY {
        return error(StatusCode::URI_TOO_LONG, "Query too long");
    }
    let declared = parts
        .headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok());
    if declared.is_some_and(|n| n > MAX_BODY as u64) {
        return error(StatusCode::PAYLOAD_TOO_LARGE, "Request too large");
    }
    let Some(slot) = state.take_request(&station.slug, user.id) else {
        return error(StatusCode::SERVICE_UNAVAILABLE, "Too many requests, try again");
    };
    // A slow sender holds a slot: the body has the same time limit as the answer.
    let body = match tokio::time::timeout(TIMEOUT, Limited::new(body, MAX_BODY).collect()).await {
        Ok(Ok(collected)) => collected.to_bytes(),
        Ok(Err(_)) => return error(StatusCode::PAYLOAD_TOO_LARGE, "Request too large"),
        Err(_) => return error(StatusCode::REQUEST_TIMEOUT, "Request too slow"),
    };

    let uri = if query.is_empty() {
        format!("http://{}{}", target.addr, station_path)
    } else {
        format!("http://{}{}?{}", target.addr, station_path, query)
    };
    let mut upstream = axum::http::Request::builder().method(parts.method.clone()).uri(uri);
    for name in [header::CONTENT_TYPE, header::ACCEPT] {
        if let Some(value) = parts.headers.get(&name) {
            upstream = upstream.header(name, value);
        }
    }
    upstream = upstream.header(header::AUTHORIZATION, format!("Bearer {}", target.token));
    let upstream = match upstream.body(Full::new(body)) {
        Ok(request) => request,
        Err(_) => return not_found(),
    };

    let limit = if LONG_ROUTES.contains(&(parts.method.as_str(), pattern)) { LONG_TIMEOUT } else { TIMEOUT };
    let is_read = parts.method == Method::GET;
    // Searches and other reads that need a body are POST too: a console makes hundreds of
    // them, and they would bury the changes in the audit log. A refused one is written.
    let changes = !is_read && rule != Rule::Perm(Permission::View);
    let forwarded = forward(state, upstream, limit, parts.method, changes, user, ip, station.slug, station_path);
    // The slot goes with the request to the station, not with the browser's: closing the
    // connection must not make room for another one while the station still works.
    let finish = async move {
        let _slot = slot;
        forwarded.await
    };
    // In its own task: if the browser goes away the station still works, so the slot stays
    // taken, and the audit line of a change is written all the same.
    match tokio::spawn(finish).await {
        Ok(response) => response,
        Err(e) => {
            log::error!("Proxy: a forwarded request failed: {e}");
            error(StatusCode::INTERNAL_SERVER_ERROR, "Internal error")
        }
    }
}

/// Sends `upstream` to the station and reads its whole answer; `Err` is what to answer
/// when there is none.
#[allow(clippy::result_large_err)]
async fn send(state: &ProxyState, slug: &str, upstream: axum::http::Request<Full<Bytes>>, limit: Duration) -> Result<(axum::http::response::Parts, Bytes), Response> {
    let client = state.0.client.clone();
    let answer = tokio::time::timeout(limit, async move {
        let response = client.request(upstream).await.map_err(|e| e.to_string())?;
        let (head, body) = response.into_parts();
        let body = Limited::new(body, MAX_RESPONSE).collect().await.map_err(|e| e.to_string())?.to_bytes();
        Ok::<_, String>((head, body))
    })
    .await;
    match answer {
        Err(_) => Err(error(StatusCode::GATEWAY_TIMEOUT, "The station took too long")),
        Ok(Err(e)) => {
            log::warn!("Proxy: station {slug:?}: {e}");
            Err(error(StatusCode::BAD_GATEWAY, "The station gave an invalid answer"))
        }
        Ok(Ok(answer)) => Ok(answer),
    }
}

/// Sends `upstream` to the station, passes its answer back and, for a change, writes
/// the audit line with the status the browser gets.
#[allow(clippy::too_many_arguments)]
async fn forward(
    state: ProxyState,
    upstream: axum::http::Request<Full<Bytes>>,
    limit: Duration,
    method: Method,
    changes: bool,
    user: CurrentUser,
    ip: Option<IpAddr>,
    slug: String,
    station_path: String,
) -> Response {
    let answer = send(&state, &slug, upstream, limit).await;
    let status = match &answer {
        Ok((head, _)) => head.status.as_u16(),
        Err(_) => 0,
    };
    if changes {
        log::info!("Proxy: {} {} {:?} {:?} -> {}", user.username, method, slug, station_path, status);
    }
    let response = match answer {
        Err(response) => response,
        Ok((head, body)) => pass_back(&slug, &station_path, head.status, &head.headers, body),
    };
    // What the browser gets, after `pass_back`: not the station's own status.
    if changes {
        log_change(&state, &user, ip, &slug, method.as_str(), &station_path, response.status(), response.status().is_success());
    }
    response
}

/// The station's answer, if it is plain data: its status, type and body, with headers
/// that keep a browser from running or sniffing it.
fn pass_back(slug: &str, station_path: &str, status: StatusCode, headers: &HeaderMap, body: Bytes) -> Response {
    if status.is_redirection() || status == StatusCode::UNAUTHORIZED {
        log::warn!("Proxy: station {slug:?} answered {} to {station_path:?}", status.as_u16());
        return error(StatusCode::BAD_GATEWAY, "The station gave an invalid answer");
    }
    // "Done, nothing to say" has no body and so no type.
    if status == StatusCode::NO_CONTENT && body.is_empty() {
        return (status, [(header::CACHE_CONTROL, "no-store")]).into_response();
    }
    let content_type = headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("");
    let media = content_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    if !ALLOWED_TYPES.contains(&media.as_str()) {
        log::warn!("Proxy: station {slug:?} answered {content_type:?} to {station_path:?}");
        return error(StatusCode::BAD_GATEWAY, "The station gave an invalid answer");
    }
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = status;
    let out = response.headers_mut();
    out.insert(header::CONTENT_TYPE, HeaderValue::from_str(content_type).unwrap_or(HeaderValue::from_static("application/json")));
    out.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    out.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("default-src 'none'; sandbox"));
    out.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if media == "text/csv" {
        // The route's last segment, from the table's own characters only.
        let name: String = station_path
            .rsplit('/')
            .next()
            .unwrap_or("export.csv")
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
            .collect();
        if let Ok(value) = HeaderValue::from_str(&format!("attachment; filename=\"{name}\"")) {
            out.insert(header::CONTENT_DISPOSITION, value);
        }
    }
    response
}

async fn events(
    axum::extract::State(state): axum::extract::State<ProxyState>,
    user: Option<axum::Extension<CurrentUser>>,
    ip: Option<axum::Extension<ClientIp>>,
    method: Method,
    uri: axum::http::Uri,
    upgrade: WebSocketUpgrade,
) -> Response {
    let user = user.map(|u| u.0);
    let ip = ip.map(|i| i.0 .0);
    let (station, target, _, _) = match check(&state, user.as_ref(), ip, &method, uri.path()).await {
        Ok(found) => found,
        Err(response) => return response,
    };
    let user = user.expect("checked above");
    let Some(slot) = state.take_socket(&station.slug, user.id) else {
        return error(StatusCode::SERVICE_UNAVAILABLE, "Too many requests, try again");
    };
    // The browser's query (which may carry `token=`) is not passed on: only whether it is
    // the console, which also gets the levels and the playlist's revision.
    let query = if uri.query().is_some_and(|q| q.split('&').any(|pair| pair == "console=1")) { "?console=1" } else { "" };
    let mut request = match format!("ws://{}/ws/events{query}", target.addr).into_client_request() {
        Ok(request) => request,
        Err(_) => return error(StatusCode::BAD_GATEWAY, "The station gave an invalid answer"),
    };
    match HeaderValue::from_str(&format!("Bearer {}", target.token)) {
        Ok(value) => {
            request.headers_mut().insert(header::AUTHORIZATION, value);
        }
        Err(_) => return error(StatusCode::BAD_GATEWAY, "The station gave an invalid answer"),
    }
    let config = WebSocketConfig::default().max_message_size(Some(MAX_MESSAGE)).max_frame_size(Some(MAX_MESSAGE));
    let connect = tokio_tungstenite::connect_async_with_config(request, Some(config), true);
    let station_socket = match tokio::time::timeout(CONNECT_TIMEOUT, connect).await {
        Ok(Ok((socket, _))) => socket,
        Ok(Err(e)) => {
            log::warn!("Proxy: station {:?} events: {e}", station.slug);
            return error(StatusCode::BAD_GATEWAY, "The station gave an invalid answer");
        }
        Err(_) => return error(StatusCode::GATEWAY_TIMEOUT, "The station took too long"),
    };
    upgrade
        .max_message_size(MAX_MESSAGE)
        .max_frame_size(MAX_MESSAGE)
        .on_upgrade(move |user_socket| relay(state, user, station.slug, station_socket, user_socket, slot))
}

/// Text from the station to the user; nothing from the user to the station. Ends when
/// either side closes or sends what it should not, or when the user loses access.
async fn relay(
    state: ProxyState,
    user: CurrentUser,
    slug: String,
    station: tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    user_socket: WebSocket,
    _slot: Slot,
) {
    let (mut to_station, mut from_station) = station.split();
    let (mut to_user, mut from_user) = user_socket.split();
    let mut recheck = tokio::time::interval(state.0.limits.recheck);
    recheck.tick().await;
    loop {
        tokio::select! {
            message = from_station.next() => match message {
                Some(Ok(tungstenite::Message::Text(text))) => {
                    // A user who stops reading must not hold the relay (and its access
                    // check) for ever.
                    let sent = tokio::time::timeout(SEND_TIMEOUT, to_user.send(UserMessage::Text(text.as_str().into()))).await;
                    if !matches!(sent, Ok(Ok(()))) {
                        break;
                    }
                }
                Some(Ok(tungstenite::Message::Ping(_) | tungstenite::Message::Pong(_) | tungstenite::Message::Frame(_))) => {}
                // Binary, close, an error or the end: close both sides.
                _ => break,
            },
            message = from_user.next() => match message {
                // Pings are answered by the socket itself; text and binary go nowhere.
                Some(Ok(UserMessage::Text(_) | UserMessage::Binary(_) | UserMessage::Ping(_) | UserMessage::Pong(_))) => {}
                _ => break,
            },
            _ = recheck.tick() => {
                if !still_allowed(&state, &user, &slug).await {
                    log::info!("Proxy: events of {slug:?} closed for {}: no longer allowed or not running", user.username);
                    break;
                }
            }
        }
    }
    let _ = tokio::time::timeout(SEND_TIMEOUT, to_user.send(UserMessage::Close(None))).await;
    let _ = tokio::time::timeout(SEND_TIMEOUT, to_station.close()).await;
}

async fn still_allowed(state: &ProxyState, user: &CurrentUser, slug: &str) -> bool {
    let (store, slug_owned, user) = (Arc::clone(&state.0.store), slug.to_string(), user.clone());
    let access = tokio::task::spawn_blocking(move || {
        let store = store.lock().unwrap_or_else(|e| e.into_inner());
        let now = crate::store::now_secs()?;
        if let Via::Session(session) = &user.via {
            if !store.session_alive(session, now)? {
                return Ok(None);
            }
        }
        store.caller_access(&user, &slug_owned, now)
    })
    .await
    .ok()
    .and_then(Result::ok)
    .flatten();
    let viewable = access.is_some_and(|(station, access): (Station, Access)| {
        station.enabled && allows(access, Rule::Perm(Permission::View))
    });
    viewable && state.0.running.get(slug).is_some()
}

#[cfg(test)]
mod tests;
