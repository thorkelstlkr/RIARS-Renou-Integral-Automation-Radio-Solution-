//! RIARSCast's own HTTP server (docs/riarscast-1e.md): sessions, sign-in, CSRF, the own
//! API and the proxy of each station behind them.
//!
//! Every request goes through `session_layer`: it finds the session in the cookie,
//! checks `Origin` and the CSRF token, and puts `Session`, `ClientIp` and, for a full
//! session only, `proxy::CurrentUser` in the request. The own API checks what each
//! route needs in one place (`api::dispatch`, from the table in `api::api_routes`).
//! A request with an API key (docs/riarscast-2d.md) has a `CurrentUser` and no `Session`.

// Handlers answer early with a ready `Response` as their error: a cold path.
#![allow(clippy::result_large_err)]

pub mod accounts;
pub mod api;
pub mod backups;
pub mod console;
pub mod dashboard;
pub mod djs;
mod hls;
pub mod keys;
pub mod listen;
pub mod login;
pub mod panel;
pub mod stats;
pub(crate) mod podcasts;
pub(crate) mod recordings;
mod relays;
pub(crate) mod requests;
pub mod uploads;
mod webdj;
pub(crate) mod webhooks;

use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{ConnectInfo, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Router;
use riars_source::limits;

use crate::accounts::sessions::Session;
use crate::proxy::{CurrentUser, ProxyState, Via};
use crate::store::Store;
use crate::supervisor::Running;

/// The session cookie and the known-device cookie.
pub const SESSION_COOKIE: &str = "__Host-riarscast";
pub const DEVICE_COOKIE: &str = "__Host-riarscast-device";

/// What tests change: the clock and the size of the Argon2 semaphore; and the most
/// stations the panel may create (`run --max-stations`).
#[derive(Clone, Copy)]
pub struct WebOptions {
    pub now: fn() -> i64,
    pub argon2_permits: usize,
    pub max_stations: usize,
    /// Days the audit log is kept; 0 keeps it all.
    pub audit_keep_days: u32,
}

impl Default for WebOptions {
    fn default() -> Self {
        Self {
            now: || crate::store::now_secs().unwrap_or(0),
            argon2_permits: std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1),
            max_stations: 20,
            audit_keep_days: 365,
        }
    }
}

#[derive(Clone)]
pub struct WebState(pub(crate) Arc<WebInner>);

pub(crate) struct WebInner {
    pub store: Arc<Mutex<Store>>,
    pub running: Running,
    pub proxy: ProxyState,
    pub origin: String,
    pub trusted_proxy: Option<IpAddr>,
    pub login_key: [u8; 32],
    pub now: fn() -> i64,
    pub argon2: Arc<tokio::sync::Semaphore>,
    pub max_stations: usize,
    pub audit_keep_days: u32,
    /// Sign-in attempts per client: 10 a minute.
    pub per_ip: Mutex<limits::Window>,
    /// Wrong API keys per client: 10 a minute.
    pub wrong_keys: Mutex<limits::Window>,
    /// Role changes per user: 30 a minute.
    pub role_changes: Mutex<limits::Window>,
    /// The panel's files, when they were found.
    pub panel: Option<panel::Panel>,
    /// Icecast's `host:port`, asked for the listeners; tests have none.
    pub icecast: Option<String>,
    /// Icecast's admin password (`with_icecast`). Never logged.
    pub icecast_admin: Option<String>,
    /// The country of each listen (docs/riarscast-stats-3.md), unless turned off.
    pub countries: Option<(Arc<crate::country::CountryDb>, crate::country::Source)>,
    pub streams: dashboard::Streams,
    pub hls: crate::hls::Hls,
    /// One long read of the statistics at a time.
    pub reports: Arc<tokio::sync::Semaphore>,
    /// What each station plays, for its listeners' page.
    pub on_air: listen::OnAirCache,
    /// Song requests from its listeners.
    pub asking: requests::Asking,
    /// The stations' console (docs/riarscast-console.md), when its files were found.
    pub console: Option<console::Console>,
    /// Music uploads (docs/riarscast-1g.md), when turned on.
    pub uploads: Option<uploads::Uploads>,
    /// Backups (docs/riarscast-2e.md), when turned on.
    pub backups: Option<backups::Backups>,
    /// Remote DJs (docs/riarscast-2c2.md), when turned on.
    pub dj: Option<djs::DjPanel>,
    /// What the stations tell other services.
    pub sending: webhooks::Sending,
    /// The audio of the podcasts, for their listeners.
    pub podcasting: podcasts::public::Podcasting,
    /// The places for downloads of recorded shows.
    pub downloads: Arc<tokio::sync::Semaphore>,
}

impl WebState {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        store: Arc<Mutex<Store>>,
        running: Running,
        proxy: ProxyState,
        origin: String,
        trusted_proxy: Option<IpAddr>,
        login_key: [u8; 32],
        options: WebOptions,
        panel: Option<panel::Panel>,
    ) -> Self {
        Self(Arc::new(WebInner {
            store,
            running,
            proxy,
            origin,
            trusted_proxy,
            login_key,
            now: options.now,
            argon2: Arc::new(tokio::sync::Semaphore::new(options.argon2_permits)),
            max_stations: options.max_stations,
            audit_keep_days: options.audit_keep_days,
            per_ip: Mutex::new(limits::Window::new(10, 60, 65_536)),
            wrong_keys: Mutex::new(limits::Window::new(10, 60, 65_536)),
            role_changes: Mutex::new(limits::Window::new(30, 60, 65_536)),
            panel,
            icecast: None,
            icecast_admin: None,
            countries: None,
            streams: dashboard::Streams::default(),
            hls: crate::hls::Hls::default(),
            reports: Arc::new(tokio::sync::Semaphore::new(1)),
            on_air: listen::OnAirCache::default(),
            asking: requests::Asking::default(),
            console: None,
            uploads: None,
            backups: None,
            dj: None,
            sending: webhooks::Sending::default(),
            podcasting: podcasts::public::Podcasting::default(),
            downloads: Arc::new(tokio::sync::Semaphore::new(recordings::MAX_DOWNLOADS)),
        }))
    }

    /// Turn uploads on (`run` does; tests may not). Only right after `new`, before the
    /// state is shared.
    pub fn with_uploads(mut self, uploads: uploads::Uploads) -> Self {
        Arc::get_mut(&mut self.0).expect("with_uploads is called right after new").uploads = Some(uploads);
        self
    }

    /// Ask this Icecast for the listeners. Only right after `new`, as `with_uploads`.
    /// `admin_password` is Icecast's, to read the listeners of each stream.
    pub fn with_icecast(mut self, host: String, admin_password: String) -> Self {
        let inner = Arc::get_mut(&mut self.0).expect("with_icecast is called right after new");
        inner.icecast = Some(host);
        inner.icecast_admin = Some(admin_password);
        self
    }

    /// Look up the country of each listen in DB-IP's base, from `source`. Only right after
    /// `new`, as `with_uploads`.
    pub fn with_countries(mut self, source: crate::country::Source) -> Self {
        let inner = Arc::get_mut(&mut self.0).expect("with_countries is called right after new");
        inner.countries = Some((Arc::default(), source));
        self
    }

    /// Serve the stations' console. Only right after `new`, as `with_uploads`.
    pub fn with_console(mut self, console: console::Console) -> Self {
        Arc::get_mut(&mut self.0).expect("with_console is called right after new").console = Some(console);
        self
    }

    /// Let administrators download backups. Only right after `new`, as `with_uploads`.
    pub fn with_backups(mut self, backups: backups::Backups) -> Self {
        Arc::get_mut(&mut self.0).expect("with_backups is called right after new").backups = Some(backups);
        self
    }

    /// Take remote DJs. Only right after `new`, as `with_uploads`.
    pub fn with_dj(mut self, dj: djs::DjPanel) -> Self {
        Arc::get_mut(&mut self.0).expect("with_dj is called right after new").dj = Some(dj);
        self
    }

    pub(crate) fn now(&self) -> i64 {
        (self.0.now)()
    }

    /// Write an audit line (docs/riarscast-2a.md) and wait for it; a failure only goes
    /// to the process log.
    pub(crate) async fn audit(&self, entry: crate::audit::Entry) {
        let now = self.now();
        let _ = self
            .with_store(move |store| {
                crate::audit::record(store, &entry, now);
                Ok(())
            })
            .await;
    }

    /// Run `f`, a long read, on a connection of its own, one at a time: the sign-ins, the
    /// proxy and the listeners' page do not wait for it.
    pub(crate) async fn with_reports<T, F>(&self, f: F) -> Result<T, String>
    where
        T: Send + 'static,
        F: FnOnce(&Store) -> Result<T, String> + Send + 'static,
    {
        let permit = Arc::clone(&self.0.reports).acquire_owned().await.map_err(|e| e.to_string())?;
        let store = Arc::clone(&self.0.store);
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let shared = store.lock().unwrap_or_else(|e| e.into_inner());
            match shared.reader()? {
                Some(own) => {
                    drop(shared);
                    f(&own)
                }
                None => f(&shared),
            }
        })
        .await
        .map_err(|e| format!("A database task failed: {e}"))?
    }

    /// Run `f` with the store on a blocking thread.
    pub(crate) async fn with_store<T, F>(&self, f: F) -> Result<T, String>
    where
        T: Send + 'static,
        F: FnOnce(&mut Store) -> Result<T, String> + Send + 'static,
    {
        let store = Arc::clone(&self.0.store);
        tokio::task::spawn_blocking(move || f(&mut store.lock().unwrap_or_else(|e| e.into_inner())))
            .await
            .map_err(|e| format!("A database task failed: {e}"))?
    }
}

/// The client's address: the socket's, or `X-Forwarded-For` when the socket is the
/// trusted proxy and the header holds exactly one address.
#[derive(Clone, Copy, Debug)]
pub struct ClientIp(pub IpAddr);

/// The panel's router: the own API and the proxy of each station, behind the session
/// layer.
pub fn router(state: WebState) -> Router {
    let files = state.0.panel.clone().map(|p| p.router(&state.0.origin)).unwrap_or_default();
    let console = state.0.console.clone().map(|c| c.router(&state.0.origin)).unwrap_or_default();
    Router::new()
        .merge(files)
        .merge(listen::router(state.clone()))
        .merge(requests::router(state.clone()))
        .merge(hls::router(state.clone()))
        .merge(podcasts::public::router(state.clone()))
        .merge(console)
        .merge(api::router(state.clone()))
        .merge(crate::proxy::router(state.0.proxy.clone()))
        .merge(webdj::router(state.clone()))
        .fallback(|| async { json_error(StatusCode::NOT_FOUND, "Not found") })
        .layer(axum::middleware::from_fn_with_state(state, session_layer))
}

/// Serve `router(state)` on `listener` until `shutdown` turns true. Starts the clean-up
/// of sessions and delays, at once and every 10 minutes.
pub async fn serve(listener: tokio::net::TcpListener, state: WebState, mut shutdown: tokio::sync::watch::Receiver<bool>) -> Result<(), String> {
    let cleaner = {
        let state = state.clone();
        tokio::spawn(async move {
            let mut every = tokio::time::interval(Duration::from_secs(600));
            let mut pruned_at: Option<i64> = None;
            loop {
                every.tick().await;
                let now = state.now();
                // The audit log: at start, then once a day.
                let keep = i64::from(state.0.audit_keep_days) * 86_400;
                if keep > 0 && pruned_at.is_none_or(|at| now - at >= 86_400) {
                    pruned_at = Some(now);
                    match state.with_store(move |store| store.audit_prune(now - keep)).await {
                        Ok(n) if n > 0 => log::info!("Removed {n} audit lines older than the kept days"),
                        Ok(_) => {}
                        Err(e) => log::warn!("{e}"),
                    }
                }
                if let Err(e) = state.with_store(move |store| store.prune_hours(now)).await {
                    log::warn!("{e}");
                }
                if let Err(e) = state.with_store(move |store| store.prune_sessions(now).map(|_| ())).await {
                    log::warn!("{e}");
                }
                if let Err(e) = state.with_store(move |store| store.prune_plays(now).map(|_| ())).await {
                    log::warn!("{e}");
                }
                match state.with_store(move |store| store.delete_expired(now)).await {
                    Ok(n) if n > 0 => log::debug!("Removed {n} ran-out sessions and delays"),
                    Ok(_) => {}
                    Err(e) => log::warn!("Cannot clean up the sessions: {e}"),
                }
            }
        })
    };
    let watcher = tokio::spawn(dashboard::watch(state.clone(), shutdown.clone()));
    let hls = tokio::spawn(hls::keep(state.clone(), shutdown.clone()));
    let countries = state.0.countries.clone().map(|(db, source)| {
        let clock = state.clone();
        tokio::spawn(crate::country::keep(db, source, move || clock.now()))
    });
    let app = router(state).into_make_service_with_connect_info::<SocketAddr>();
    let result = axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            while !*shutdown.borrow() {
                if shutdown.changed().await.is_err() {
                    break;
                }
            }
        })
        .await
        .map_err(|e| format!("The panel server failed: {e}"));
    cleaner.abort();
    hls.abort();
    // It stops with the same signal and saves the listens still open.
    let _ = tokio::time::timeout(Duration::from_secs(5), watcher).await;
    if let Some(countries) = countries {
        countries.abort();
    }
    result
}

async fn session_layer(State(state): State<WebState>, mut req: Request, next: Next) -> Response {
    let ip = client_ip(&state, &req);
    req.extensions_mut().insert(ClientIp(ip));

    // With an API key the cookies are not even read: one request never has two owners.
    if let Some(key) = keys::sent_key(req.headers()) {
        return match keys::user_of(&state, key, ip, req.uri().path()).await {
            Ok(user) => {
                req.extensions_mut().insert(user);
                finish(next.run(req).await, true)
            }
            Err(response) => finish(response, true),
        };
    }

    let session = match cookie(req.headers(), SESSION_COOKIE) {
        Some(id) => {
            let now = state.now();
            match state.with_store(move |store| store.session(&id, now)).await {
                Ok(session) => session,
                Err(e) => {
                    log::error!("Cannot read a session: {e}");
                    return finish(json_error(StatusCode::INTERNAL_SERVER_ERROR, "Internal error"), true);
                }
            }
        }
        None => None,
    };

    let unsafe_method = !matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    let upgrade = req
        .headers()
        .get(header::UPGRADE)
        .is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(b"websocket"));
    if unsafe_method || upgrade {
        let origin_ok = req.headers().get(header::ORIGIN).is_some_and(|o| o.as_bytes() == state.0.origin.as_bytes());
        let csrf_ok = match &session {
            // A listener's request: it does nothing in the name of who is signed in.
            _ if req.uri().path().starts_with("/listen/") => true,
            Some(s) if !s.pending_totp => req
                .headers()
                .get("x-csrf-token")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|token| !token.is_empty() && crate::auth::same(token, &s.csrf_token)),
            _ => true,
        };
        if !origin_ok || (unsafe_method && !csrf_ok) {
            return finish(json_error(StatusCode::FORBIDDEN, "Forbidden"), true);
        }
    }

    if let Some(session) = &session {
        if !session.pending_totp {
            req.extensions_mut().insert(CurrentUser {
                id: session.user_id,
                username: session.username.clone(),
                via: Via::Session(session.id_hash.clone()),
            });
        }
    }
    if let Some(session) = session {
        req.extensions_mut().insert(session);
    }
    let is_api = req.uri().path().starts_with("/api/");
    finish(next.run(req).await, is_api)
}

/// The headers every answer carries.
fn finish(mut response: Response, api: bool) -> Response {
    let framed = listen::framed(&response);
    let headers = response.headers_mut();
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    if !framed {
        headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    }
    if api {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    response
}

fn client_ip(state: &WebState, req: &Request) -> IpAddr {
    let socket = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0.ip())
        .unwrap_or(IpAddr::from([0, 0, 0, 0]));
    let socket = socket.to_canonical();
    if state.0.trusted_proxy.map(|p| p.to_canonical()) != Some(socket) {
        return socket;
    }
    let forwarded = req.headers().get_all("x-forwarded-for").iter().collect::<Vec<_>>();
    let parsed = match forwarded.as_slice() {
        [one] => one.to_str().ok().and_then(|s| s.trim().parse::<IpAddr>().ok()),
        _ => None,
    };
    parsed.unwrap_or_else(|| {
        log::warn!("The proxy sent no single valid X-Forwarded-For address; using its own");
        socket
    })
}

/// The value of cookie `name`, if the request has exactly one.
pub(crate) fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    let mut found = None;
    for value in headers.get_all(header::COOKIE) {
        let Ok(value) = value.to_str() else { continue };
        for pair in value.split(';') {
            if let Some((key, val)) = pair.trim().split_once('=') {
                if key == name {
                    if found.is_some() {
                        return None;
                    }
                    found = Some(val.to_string());
                }
            }
        }
    }
    found.filter(|v| !v.is_empty() && v.len() <= 64)
}

/// `Set-Cookie` for one of RIARSCast's cookies; `None` clears it.
pub(crate) fn set_cookie(name: &str, value: Option<&str>, max_age: Option<i64>) -> HeaderValue {
    let text = match value {
        Some(value) => {
            let age = max_age.map(|s| format!("; Max-Age={s}")).unwrap_or_default();
            format!("{name}={value}; Path=/; Secure; HttpOnly; SameSite=Strict{age}")
        }
        None => format!("{name}=; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age=0"),
    };
    HeaderValue::from_str(&text).expect("cookie values are Base64 URL")
}

pub(crate) fn json(status: StatusCode, body: &serde_json::Value) -> Response {
    let mut response = (status, body.to_string()).into_response();
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    response
}

pub(crate) fn json_error(status: StatusCode, message: &str) -> Response {
    json(status, &serde_json::json!({ "error": message }))
}

pub(crate) fn too_many(seconds: i64) -> Response {
    let mut response = json_error(StatusCode::TOO_MANY_REQUESTS, "Too many attempts, wait");
    response.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from(seconds.max(1)));
    response
}

pub(crate) fn internal(e: String) -> Response {
    log::error!("{e}");
    json_error(StatusCode::INTERNAL_SERVER_ERROR, "Internal error")
}

/// The session of the request, full or waiting for its code.
pub(crate) fn session_of(req: &Request) -> Option<Session> {
    req.extensions().get::<Session>().cloned()
}

/// Check `--origin`: `http(s)://host[:port]`, nothing after it. Returns it and whether
/// the host is `localhost`.
pub fn parse_origin(origin: &str) -> Result<(String, bool), String> {
    let bad = || format!("Bad --origin \"{}\": use scheme://host[:port], like https://radio.example.com", origin.escape_debug());
    let (scheme, rest) = origin.split_once("://").ok_or_else(bad)?;
    if !matches!(scheme, "http" | "https") || rest.is_empty() {
        return Err(bad());
    }
    if rest.contains(['/', '?', '#', '@', '\\']) || rest.chars().any(|c| !c.is_ascii() || c.is_control() || c.is_whitespace()) {
        return Err(bad());
    }
    if let Some((_, port)) = rest.rsplit_once(':').filter(|_| !rest.ends_with(']')) {
        port.parse::<u16>().map_err(|_| bad())?;
    }
    let host = origin_host(origin);
    if host.is_empty() || host.chars().any(|c| c.is_ascii_uppercase()) {
        return Err(bad());
    }
    Ok((origin.to_string(), host == "localhost"))
}

/// The host of an origin `parse_origin` accepts.
pub fn origin_host(origin: &str) -> &str {
    let rest = origin.split_once("://").map_or(origin, |(_, rest)| rest);
    match rest.rsplit_once(':') {
        Some((host, _)) if !rest.ends_with(']') => host,
        _ => rest,
    }
}

#[cfg(test)]
mod tests;
