//! The panel's server in memory: sign-in, delays, CSRF, the own API and the proxy behind
//! the sessions. The clock is a thread-local the tests move (the runtime of
//! `#[tokio::test]` runs on the test's thread).

use std::cell::Cell;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, OnceLock};

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Request, StatusCode};
use tower::ServiceExt;

use super::*;
use crate::accounts::users::NewUser;
use crate::accounts::{password, recovery, totp};
use crate::station::NewStation;

const ORIGIN: &str = "http://localhost:8080";
const PASSWORD: &str = "a long and quiet harbour 1984";
const SECRET: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
const T0: i64 = 2_000_000_000;

thread_local! {
    static CLOCK: Cell<i64> = const { Cell::new(T0) };
}

fn clock() -> i64 {
    CLOCK.with(|c| c.get())
}

fn advance(seconds: i64) {
    CLOCK.with(|c| c.set(c.get() + seconds));
}

fn hash() -> &'static str {
    static HASH: OnceLock<String> = OnceLock::new();
    HASH.get_or_init(|| password::hash(PASSWORD).unwrap())
}

struct World {
    state: WebState,
    store: Arc<Mutex<Store>>,
    root: std::path::PathBuf,
    recovery: Vec<String>,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn world(name: &str, permits: usize, trusted_proxy: Option<IpAddr>) -> World {
    world_with(name, permits, trusted_proxy, None)
}

/// With uploads on: files up to `max_file` bytes, checked by a program that does not exist
/// (these tests stop before it runs).
fn world_with(name: &str, permits: usize, trusted_proxy: Option<IpAddr>, max_file: Option<u64>) -> World {
    CLOCK.with(|c| c.set(T0));
    let root = std::env::temp_dir().join(format!("riarscast-web-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let data = crate::paths::DataDir::open(&root).unwrap();
    let mut store = Store::open(":memory:").unwrap();
    let recovery = recovery::new_codes().unwrap();
    for (user, admin) in [("root", true), ("boss", false), ("ana", false), ("bob", false)] {
        let hashes = if user == "ana" {
            recovery.iter().map(|c| recovery::hash_code(&recovery::normalize(c).unwrap())).collect()
        } else {
            vec![]
        };
        let new = NewUser {
            username: user.into(),
            password_hash: hash().into(),
            is_admin: admin,
            totp_secret: Some(SECRET.into()),
            totp_step: 0,
            recovery_hashes: hashes,
        };
        store.create_user(&new, 0).unwrap();
    }
    store.add(&NewStation { slug: "uno".into(), name: "Uno".into(), lang: "es".into() }, 10).unwrap();
    store.add(&NewStation { slug: "dos".into(), name: "Dos".into(), lang: "es".into() }, 10).unwrap();
    store.set_station_role("boss", "uno", "manager").unwrap();
    store.set_station_role("ana", "uno", "viewer").unwrap();
    let store = Arc::new(Mutex::new(store));
    let running = Running::default();
    let proxy = ProxyState::new(Arc::clone(&store), data, running.clone(), crate::proxy::Limits::default());
    let options = WebOptions { now: clock, argon2_permits: permits, ..WebOptions::default() };
    let files = std::env::temp_dir().join(format!("riarscast-panel-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&files).unwrap();
    for (file, text) in [("index.html", "<!doctype html><title>RIARSCast</title>"), ("app.js", "console.log(1)"), ("app.css", "body{}"),
        ("dj-worker.js", "work()"), ("dj-worklet.js", "tick()"),
        ("player.html", "<!doctype html><title>Radio</title>"), ("player.js", "play()"), ("player.css", "p{}"), ("templates.json", "[]"),
        ("podcasts.html", "<head><title>Podcasts</title></head>"), ("podcasts.js", "list()"), ("podcasts.css", "li{}")] {
        std::fs::write(files.join(file), text).unwrap();
    }
    let panel = panel::Panel::load(&files).unwrap();
    // The console has a folder of its own, without these.
    for file in ["dj-worker.js", "dj-worklet.js", "player.html", "player.js", "player.css", "templates.json", "podcasts.html", "podcasts.js", "podcasts.css"] {
        std::fs::remove_file(files.join(file)).unwrap();
    }
    std::fs::create_dir(files.join("assets")).unwrap();
    for (file, text) in [("index.html", "<!doctype html><title>RIARS</title>"), ("logo-64.png", "png"), ("notes.txt", "no"),
        ("assets/index-Ab_1.js", "console.log(2)"), ("assets/.hidden.js", "no"), ("assets/index-Ab_1.js.map", "no")] {
        std::fs::write(files.join(file), text).unwrap();
    }
    let console = console::Console::load(&files).unwrap();
    let _ = std::fs::remove_dir_all(&files);
    let mut state = WebState::new(Arc::clone(&store), running, proxy, ORIGIN.into(), trusted_proxy, [3; 32], options, Some(panel)).with_console(console);
    if let Some(max_file) = max_file {
        let data = crate::paths::DataDir::open(&root).unwrap();
        state = state.with_uploads(uploads::Uploads::new(root.join("no-such-program"), data, None, max_file, 1 << 30));
    }
    World { state, store, root, recovery }
}

#[derive(Default, Clone)]
struct Call {
    cookies: Vec<String>,
    csrf: Option<String>,
    ip: Option<&'static str>,
    origin: Option<&'static str>,
    headers: Vec<(&'static str, String)>,
}

struct Answer {
    status: StatusCode,
    headers: HeaderMap,
    body: serde_json::Value,
    raw: String,
}

impl Answer {
    /// The value of a cookie this answer sets.
    fn cookie(&self, name: &str) -> Option<String> {
        self.headers.get_all("set-cookie").iter().find_map(|v| {
            let v = v.to_str().ok()?;
            let (pair, _) = v.split_once(';')?;
            let (key, value) = pair.split_once('=')?;
            (key == name).then(|| value.to_string())
        })
    }
}

impl World {
    async fn call(&self, method: &str, path: &str, body: &str, call: &Call) -> Answer {
        let mut req = Request::builder().method(method).uri(path);
        let origin = call.origin.unwrap_or(ORIGIN);
        if !origin.is_empty() {
            req = req.header("origin", origin);
        }
        if !call.cookies.is_empty() {
            req = req.header("cookie", call.cookies.join("; "));
        }
        if let Some(csrf) = &call.csrf {
            req = req.header("x-csrf-token", csrf);
        }
        for (name, value) in &call.headers {
            req = req.header(*name, value);
        }
        let mut req = req.body(Body::from(body.to_string())).unwrap();
        let ip: IpAddr = call.ip.unwrap_or("10.0.0.1").parse().unwrap();
        req.extensions_mut().insert(ConnectInfo(SocketAddr::new(ip, 40000)));
        let response = router(self.state.clone()).oneshot(req).await.unwrap();
        let (parts, body) = response.into_parts();
        let bytes = axum::body::to_bytes(body, usize::MAX).await.unwrap();
        let raw = String::from_utf8_lossy(&bytes).into_owned();
        Answer { status: parts.status, headers: parts.headers, body: serde_json::from_str(&raw).unwrap_or_default(), raw }
    }

    /// Turn the DJs on. They stop when what comes back turns true.
    fn with_djs(&mut self) -> (crate::dj::Hub, tokio::sync::watch::Sender<bool>) {
        let hub = crate::dj::Hub::new("127.0.0.1:1".parse().unwrap()).unwrap();
        let studio = crate::dj::studio::Studio {
            hub: hub.clone(),
            store: Arc::clone(&self.store),
            data: crate::paths::DataDir::open(&self.root).unwrap(),
            running: Running::default(),
            recorder: None,
            now: clock,
            recheck: Duration::from_millis(50),
        };
        let (stop, stopped) = tokio::sync::watch::channel(false);
        let panel = djs::DjPanel { host: "radio.example.com".into(), port: 8010, tls: true, studio, stop: stopped };
        Arc::get_mut(&mut self.state.0).unwrap().dj = Some(panel);
        (hub, stop)
    }

    async fn password(&self, user: &str, password: &str, call: &Call) -> Answer {
        let body = serde_json::json!({ "username": user, "password": password }).to_string();
        self.call("POST", "/api/login", &body, call).await
    }

    async fn code(&self, pending: &str, code: &str, call: &Call) -> Answer {
        let mut call = call.clone();
        call.cookies.push(format!("{SESSION_COOKIE}={pending}"));
        self.call("POST", "/api/login/totp", &serde_json::json!({ "code": code }).to_string(), &call).await
    }

    /// Password and code: the full session's call (cookie and CSRF) and the device cookie.
    async fn sign_in(&self, user: &str, call: &Call) -> (Call, String) {
        let answer = self.password(user, PASSWORD, call).await;
        assert_eq!(answer.status, StatusCode::OK, "{}", answer.raw);
        let pending = answer.cookie(SESSION_COOKIE).unwrap();
        let answer = self.code(&pending, &code_now(), call).await;
        assert_eq!(answer.status, StatusCode::OK, "{}", answer.raw);
        let full = answer.cookie(SESSION_COOKIE).unwrap();
        assert_ne!(full, pending);
        let device = answer.cookie(DEVICE_COOKIE).unwrap_or_default();
        let signed = Call {
            cookies: vec![format!("{SESSION_COOKIE}={full}")],
            csrf: Some(answer.body["csrf"].as_str().unwrap().to_string()),
            ip: call.ip,
            ..Call::default()
        };
        (signed, device)
    }

    fn delay_rows(&self) -> i64 {
        let store = self.store.lock().unwrap();
        store.conn.query_row("SELECT COUNT(*) FROM login_delays", [], |r| r.get(0)).unwrap()
    }
}

/// A code for the current step that has not been used: the clock moves to the next step.
fn code_now() -> String {
    advance(30);
    format!("{:06}", totp::code_at(SECRET, u64::try_from(clock()).unwrap() / 30).unwrap())
}

fn at(ip: &'static str) -> Call {
    Call { ip: Some(ip), ..Call::default() }
}

#[tokio::test]
async fn a_full_sign_in_gives_a_new_session_and_safe_cookies() {
    let w = world("full", 2, None);
    let answer = w.password("ana", PASSWORD, &Call::default()).await;
    assert_eq!((answer.status, answer.body.clone()), (StatusCode::OK, serde_json::json!({ "totp": true })));
    let cookie = answer.headers["set-cookie"].to_str().unwrap();
    for part in ["__Host-riarscast=", "Path=/", "Secure", "HttpOnly", "SameSite=Strict"] {
        assert!(cookie.contains(part), "{cookie}");
    }
    // Waiting for the code: nothing but the code.
    let pending = answer.cookie(SESSION_COOKIE).unwrap();
    let waiting = Call { cookies: vec![format!("{SESSION_COOKIE}={pending}")], ..Call::default() };
    assert_eq!(w.call("GET", "/api/session", "", &waiting).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(w.call("GET", "/api/stations/uno/v1/status", "", &waiting).await.status, StatusCode::UNAUTHORIZED);

    let (signed, device) = w.sign_in("ana", &Call::default()).await;
    assert!(!device.is_empty());
    let answer = w.call("GET", "/api/session", "", &signed).await;
    assert_eq!(answer.body["username"], "ana");
    assert_eq!(answer.body["is_admin"], false);
    for (name, value) in [("x-content-type-options", "nosniff"), ("referrer-policy", "no-referrer"), ("x-frame-options", "DENY"), ("cache-control", "no-store")] {
        assert_eq!(answer.headers[name], value);
    }
    // The proxy sees the user: the station is not running, which is not a 401.
    assert_eq!(w.call("GET", "/api/stations/uno/v1/status", "", &signed).await.status, StatusCode::SERVICE_UNAVAILABLE);
    // Signing out ends the session.
    assert_eq!(w.call("POST", "/api/logout", "", &signed).await.status, StatusCode::NO_CONTENT);
    assert_eq!(w.call("GET", "/api/session", "", &signed).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn codes_work_once_and_three_wrong_ones_end_the_wait() {
    let w = world("codes", 2, None);
    let pending = w.password("ana", PASSWORD, &Call::default()).await.cookie(SESSION_COOKIE).unwrap();
    let code = code_now();
    assert_eq!(w.code(&pending, &code, &Call::default()).await.status, StatusCode::OK);
    // The same code again, in a new sign-in.
    let pending = w.password("ana", PASSWORD, &Call::default()).await.cookie(SESSION_COOKIE).unwrap();
    assert_eq!(w.code(&pending, &code, &Call::default()).await.status, StatusCode::UNAUTHORIZED);
    // A recovery code, once.
    advance(3600);
    let pending = w.password("ana", PASSWORD, &Call::default()).await.cookie(SESSION_COOKIE).unwrap();
    assert_eq!(w.code(&pending, &w.recovery[0], &Call::default()).await.status, StatusCode::OK);
    let pending = w.password("ana", PASSWORD, &Call::default()).await.cookie(SESSION_COOKIE).unwrap();
    assert_eq!(w.code(&pending, &w.recovery[0], &Call::default()).await.status, StatusCode::UNAUTHORIZED);
    // Three wrong codes (waiting out the delays) end the waiting session.
    advance(3600);
    let pending = w.password("ana", PASSWORD, &Call::default()).await.cookie(SESSION_COOKIE).unwrap();
    for _ in 0..3 {
        let _ = w.code(&pending, "000000", &Call::default()).await;
        advance(60);
    }
    advance(3600);
    assert_eq!(w.code(&pending, &code_now(), &Call::default()).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn wrong_passwords_delay_that_client_only_and_unknown_names_look_the_same() {
    let w = world("delays", 2, None);
    for _ in 0..3 {
        assert_eq!(w.password("ana", "wrong", &at("10.0.0.5")).await.status, StatusCode::UNAUTHORIZED);
        assert_eq!(w.password("ghost", "wrong", &at("10.0.0.6")).await.status, StatusCode::UNAUTHORIZED);
    }
    let known = w.password("ana", "wrong", &at("10.0.0.5")).await;
    let unknown = w.password("ghost", "wrong", &at("10.0.0.6")).await;
    assert_eq!(known.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!((known.status, known.raw.clone()), (unknown.status, unknown.raw.clone()));
    assert_eq!(known.headers["retry-after"], unknown.headers["retry-after"]);
    assert_eq!(w.delay_rows(), 2);
    // Another client of the same name is not delayed.
    assert_eq!(w.password("ana", PASSWORD, &at("10.0.0.7")).await.status, StatusCode::OK);
    // Nor is the owner's own browser, from the attacker's address.
    let (_, device) = w.sign_in("ana", &at("10.0.0.8")).await;
    let with_device = Call { cookies: vec![format!("{DEVICE_COOKIE}={device}")], ip: Some("10.0.0.5"), ..Call::default() };
    assert_eq!(w.password("ana", PASSWORD, &with_device).await.status, StatusCode::OK);
    // Another user's device cookie is just a client.
    let bob = w.password("bob", "wrong", &with_device).await;
    assert_eq!(bob.status, StatusCode::UNAUTHORIZED);
    // The delay never passes 60 s.
    for _ in 0..20 {
        advance(61);
        assert_eq!(w.password("ghost", "wrong", &at("10.0.0.6")).await.status, StatusCode::UNAUTHORIZED);
    }
    let last = w.password("ghost", "wrong", &at("10.0.0.6")).await;
    assert!(last.headers["retry-after"].to_str().unwrap().parse::<i64>().unwrap() <= 60);
}

#[tokio::test]
async fn wrong_codes_after_a_good_password_slow_new_browsers_not_known_ones() {
    let w = world("totp", 2, None);
    let (_, device) = w.sign_in("ana", &at("10.0.0.9")).await;
    for ip in ["10.0.1.1", "10.0.1.2", "10.0.1.3"] {
        advance(3600);
        let pending = w.password("ana", PASSWORD, &at(ip)).await.cookie(SESSION_COOKIE).unwrap();
        assert_eq!(w.code(&pending, "000000", &at(ip)).await.status, StatusCode::UNAUTHORIZED);
    }
    // From a new address the account's counter now asks to wait...
    let answer = w.password("ana", PASSWORD, &at("10.0.1.4")).await;
    assert_eq!(answer.status, StatusCode::TOO_MANY_REQUESTS);
    // ...but the known browser gets in.
    let known = Call { cookies: vec![format!("{DEVICE_COOKIE}={device}")], ip: Some("10.0.1.4"), ..Call::default() };
    let answer = w.password("ana", PASSWORD, &known).await;
    assert_eq!(answer.status, StatusCode::OK);
    let pending = answer.cookie(SESSION_COOKIE).unwrap();
    assert_eq!(w.code(&pending, &code_now(), &known).await.status, StatusCode::OK);
}

#[tokio::test]
async fn a_second_waiting_session_without_a_device_ends_the_first() {
    let w = world("one-pending", 2, None);
    let first = w.password("ana", PASSWORD, &at("10.0.2.1")).await.cookie(SESSION_COOKIE).unwrap();
    let _second = w.password("ana", PASSWORD, &at("10.0.2.2")).await.cookie(SESSION_COOKIE).unwrap();
    assert_eq!(w.code(&first, &code_now(), &at("10.0.2.1")).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_full_semaphore_is_503_and_gives_the_reservation_back() {
    let w = world("busy", 0, None);
    for _ in 0..2 {
        let answer = w.password("ana", PASSWORD, &Call::default()).await;
        assert_eq!(answer.status, StatusCode::SERVICE_UNAVAILABLE, "{}", answer.raw);
    }
}

#[tokio::test]
async fn ten_attempts_a_minute_per_client_and_the_proxy_address_only_from_the_proxy() {
    let w = world("per-ip", 2, Some("10.9.9.9".parse().unwrap()));
    for i in 0..10 {
        let answer = w.password(&format!("user{i}"), "wrong", &at("10.0.3.1")).await;
        assert_eq!(answer.status, StatusCode::UNAUTHORIZED);
    }
    assert_eq!(w.password("other", "wrong", &at("10.0.3.1")).await.status, StatusCode::TOO_MANY_REQUESTS);
    // A forwarded address from anyone but the proxy is ignored...
    let spoofed = Call { ip: Some("10.0.3.1"), headers: vec![("x-forwarded-for", "10.0.3.2".into())], ..Call::default() };
    assert_eq!(w.password("other", "wrong", &spoofed).await.status, StatusCode::TOO_MANY_REQUESTS);
    // ...and believed from the proxy.
    let forwarded = Call { ip: Some("10.9.9.9"), headers: vec![("x-forwarded-for", "10.0.3.1".into())], ..Call::default() };
    assert_eq!(w.password("other", "wrong", &forwarded).await.status, StatusCode::TOO_MANY_REQUESTS);
    let fresh = Call { ip: Some("10.9.9.9"), headers: vec![("x-forwarded-for", "10.0.3.3".into())], ..Call::default() };
    assert_eq!(w.password("other", "wrong", &fresh).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn changes_need_the_origin_and_the_csrf_token_also_through_the_proxy() {
    let w = world("csrf", 2, None);
    let (signed, _) = w.sign_in("boss", &Call::default()).await;
    let path = "/api/stations/uno/roles/bob";
    let body = r#"{"role":"viewer"}"#;
    let no_origin = Call { origin: Some(""), ..signed.clone() };
    let other_origin = Call { origin: Some("https://evil.example"), ..signed.clone() };
    let no_token = Call { csrf: None, ..signed.clone() };
    let bad_token = Call { csrf: Some("x".repeat(43)), ..signed.clone() };
    for call in [&no_origin, &other_origin, &no_token, &bad_token] {
        assert_eq!(w.call("PUT", path, body, call).await.status, StatusCode::FORBIDDEN);
        assert_eq!(w.call("POST", "/api/stations/uno/v1/player/play", "{}", call).await.status, StatusCode::FORBIDDEN);
    }
    assert_eq!(w.call("PUT", path, body, &signed).await.status, StatusCode::NO_CONTENT);
    // Sign-in itself checks the origin.
    let body = serde_json::json!({ "username": "ana", "password": PASSWORD }).to_string();
    assert_eq!(w.call("POST", "/api/login", &body, &Call { origin: Some(""), ..Call::default() }).await.status, StatusCode::FORBIDDEN);
    // A WebSocket from another page.
    let upgrade = Call {
        origin: Some("https://evil.example"),
        headers: vec![("upgrade", "websocket".into()), ("connection", "upgrade".into())],
        ..signed.clone()
    };
    assert_eq!(w.call("GET", "/api/stations/uno/ws/events", "", &upgrade).await.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn sessions_run_out_when_idle() {
    let w = world("idle", 2, None);
    let (signed, _) = w.sign_in("ana", &Call::default()).await;
    advance(29 * 60);
    assert_eq!(w.call("GET", "/api/session", "", &signed).await.status, StatusCode::OK);
    advance(30 * 60);
    assert_eq!(w.call("GET", "/api/session", "", &signed).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_new_password_closes_every_session_and_forgets_devices() {
    let w = world("password", 2, None);
    let (first, device) = w.sign_in("ana", &at("10.0.4.1")).await;
    let (second, _) = w.sign_in("ana", &at("10.0.4.2")).await;
    let weak = serde_json::json!({ "current": PASSWORD, "new": "short" }).to_string();
    assert_eq!(w.call("POST", "/api/account/password", &weak, &first).await.status, StatusCode::BAD_REQUEST);
    let wrong = serde_json::json!({ "current": "nope", "new": "another quiet harbour at dawn 77" }).to_string();
    assert_eq!(w.call("POST", "/api/account/password", &wrong, &first).await.status, StatusCode::UNAUTHORIZED);
    let good = serde_json::json!({ "current": PASSWORD, "new": "another quiet harbour at dawn 77" }).to_string();
    let answer = w.call("POST", "/api/account/password", &good, &first).await;
    assert_eq!(answer.status, StatusCode::NO_CONTENT, "{}", answer.raw);
    for call in [&first, &second] {
        assert_eq!(w.call("GET", "/api/session", "", call).await.status, StatusCode::UNAUTHORIZED);
    }
    let id = w.store.lock().unwrap().get_user("ana").unwrap().unwrap().id;
    let hash = crate::accounts::sessions::hash_id(&device);
    assert!(!w.store.lock().unwrap().device_for(&hash, id, clock()).unwrap());
}

#[tokio::test]
async fn roles_go_through_the_table_and_nobody_changes_their_own() {
    let w = world("roles", 2, None);
    let (boss, _) = w.sign_in("boss", &Call::default()).await;
    let (ana, _) = w.sign_in("ana", &Call::default()).await;
    let viewer = r#"{"role":"viewer"}"#;
    assert_eq!(w.call("PUT", "/api/stations/uno/roles/boss", viewer, &boss).await.status, StatusCode::FORBIDDEN);
    assert_eq!(w.call("PUT", "/api/stations/uno/roles/bob", viewer, &ana).await.status, StatusCode::FORBIDDEN);
    let unknown = w.call("PUT", "/api/stations/uno/roles/ghost", viewer, &boss).await;
    let admin = w.call("PUT", "/api/stations/uno/roles/root", viewer, &boss).await;
    let none = w.call("DELETE", "/api/stations/uno/roles/bob", "", &boss).await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
    assert_eq!((&unknown.raw, &admin.raw), (&none.raw, &none.raw));
    // A station the user cannot see is the same as one that does not exist.
    let hidden = w.call("PUT", "/api/stations/dos/roles/bob", viewer, &boss).await;
    let missing = w.call("PUT", "/api/stations/nope/roles/bob", viewer, &boss).await;
    assert_eq!((hidden.status, hidden.raw), (missing.status, missing.raw));
    assert_eq!(w.call("PUT", "/api/stations/uno/roles/bob", r#"{"role":"owner"}"#, &boss).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(w.call("PUT", "/api/stations/uno/roles/bob", viewer, &boss).await.status, StatusCode::NO_CONTENT);
    let list = w.call("GET", "/api/stations/uno/roles", "", &boss).await;
    assert_eq!(list.body.as_array().unwrap().len(), 3);
    // Only administrators enable, disable and restart.
    assert_eq!(w.call("POST", "/api/stations/uno/restart", "", &boss).await.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn each_user_sees_only_their_stations() {
    let w = world("stations", 2, None);
    let (ana, _) = w.sign_in("ana", &Call::default()).await;
    let (root, _) = w.sign_in("root", &Call::default()).await;
    let list = w.call("GET", "/api/stations", "", &ana).await.body;
    assert_eq!(list, serde_json::json!([{ "slug": "uno", "name": "Uno", "lang": "es", "enabled": true, "running": false, "role": "viewer", "permissions": ["view"] }]));
    let list = w.call("GET", "/api/stations", "", &root).await.body;
    assert_eq!(list.as_array().unwrap().len(), 2);
    assert_eq!(w.call("POST", "/api/stations/uno/disable", "", &root).await.status, StatusCode::NO_CONTENT);
    let restart = w.call("POST", "/api/stations/uno/restart", "", &root).await;
    assert_eq!((restart.status, restart.body["error"].clone()), (StatusCode::CONFLICT, "The station is disabled".into()));
    assert_eq!(w.call("POST", "/api/stations/nope/enable", "", &root).await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn every_route_in_the_table_answers_and_nothing_else_does() {
    let w = world("table", 2, None);
    let (root, _) = w.sign_in("root", &Call::default()).await;
    let routes = api::api_routes();
    let mut seen = std::collections::HashSet::new();
    for route in &routes {
        assert!(seen.insert((route.method.clone(), route.path)), "{} {} twice", route.method, route.path);
    }
    // A waiting invitation, so `DELETE /api/invitations/{username}` finds one.
    let invited = w.call("POST", "/api/invitations", r#"{"username":"zoe"}"#, &root).await;
    assert_eq!(invited.status, StatusCode::CREATED);
    // An API key, so `DELETE /api/account/keys/{id}` finds one; removing all comes before it.
    let made = body(serde_json::json!({ "current": PASSWORD, "name": "k", "days": 1, "stations": ["uno"] }));
    {
        use crate::store::podcasts::{About, Episode, EpisodeText};
        let about: About = serde_json::from_str(r#"{"title":"Noche","lang":"es","category":"Music"}"#).unwrap();
        let store = w.store.lock().unwrap();
        store.add_podcast("uno", "noche", &about, T0).unwrap().unwrap();
        let id = store.podcast("uno", "noche").unwrap().unwrap().id;
        store.set_cover(id, Some(b"jpeg"), T0).unwrap();
        let text = EpisodeText { title: "Uno".into(), description: String::new(), published_at: None };
        assert!(store.add_episode(id, &Episode { guid: "x".into(), ext: "mp3".into(), size: 1, duration_ms: 1, text }, T0).unwrap());
    }
    for route in routes.iter().filter(|r| r.path != "/api/logout") {
        let mut key = String::new();
        if route.path == "/api/account/keys/{id}" {
            key = w.call("POST", "/api/account/keys", &made, &root).await.body["id"].to_string();
        }
        let user = if route.path.starts_with("/api/invitations/") { "zoe" } else { "ana" };
        // A built-in role: changing or removing it answers 409, not 404.
        let path = route.path.replace("{slug}", "uno").replace("{username}", user).replace("{name}", "manager").replace("{id}", &key).replace("{hook}", "x").replace("{relay}", "x").replace("{podcast}", "noche").replace("{episode}", "x");
        let answer = w.call(route.method.as_str(), &path, "{}", &root).await;
        assert!(
            answer.status != StatusCode::NOT_FOUND && answer.status != StatusCode::METHOD_NOT_ALLOWED,
            "{} {path}: {}",
            route.method,
            answer.status
        );
    }
    for (method, path) in [("GET", "/api/nothing"), ("GET", "/api/user"), ("POST", "/api/session"), ("PATCH", "/api/stations")] {
        let answer = w.call(method, path, "", &root).await;
        assert_eq!(answer.status, StatusCode::NOT_FOUND, "{method} {path}");
        assert_eq!(answer.body["error"], "Not found");
    }
}

#[tokio::test]
async fn bad_bodies_get_json_errors() {
    let w = world("bodies", 2, None);
    let answer = w.call("POST", "/api/login", "{not json", &Call::default()).await;
    assert_eq!(answer.status, StatusCode::BAD_REQUEST);
    assert!(answer.body["error"].is_string());
    let big = format!(r#"{{"username":"{}","password":"x"}}"#, "a".repeat(api::MAX_BODY));
    let answer = w.call("POST", "/api/login", &big, &Call::default()).await;
    assert_eq!(answer.status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(answer.body["error"], "Request too large");
}

#[tokio::test]
async fn nothing_secret_comes_back() {
    let w = world("secrets", 2, None);
    let answer = w.password("ana", PASSWORD, &Call::default()).await;
    assert!(!answer.raw.contains(PASSWORD) && !answer.raw.contains(SECRET));
    let (signed, _) = w.sign_in("ana", &Call::default()).await;
    let answer = w.call("GET", "/api/session", "", &signed).await;
    assert!(!answer.raw.contains(SECRET) && !answer.raw.contains("argon2"));
}

#[test]
fn origins_are_checked() {
    assert_eq!(parse_origin("https://radio.example.com").unwrap(), ("https://radio.example.com".into(), false));
    assert!(parse_origin("http://localhost:8080").unwrap().1);
    for bad in ["radio.example.com", "ftp://x", "https://x/", "https://x/path", "https://a@x", "https://x:99999", "https://X.com", "https://", "https://ràdio.cat"] {
        assert!(parse_origin(bad).is_err(), "{bad}");
    }
}

#[tokio::test]
async fn the_panel_files_come_with_a_strict_policy_and_nothing_else_does() {
    let w = world("panel", 2, None);
    for (path, kind) in [("/", "text/html"), ("/index.html", "text/html"), ("/app.js", "text/javascript"), ("/app.css", "text/css")] {
        let answer = w.call("GET", path, "", &Call::default()).await;
        assert_eq!(answer.status, StatusCode::OK, "{path}");
        assert!(answer.headers["content-type"].to_str().unwrap().starts_with(kind), "{path}");
        let csp = answer.headers["content-security-policy"].to_str().unwrap();
        assert_eq!(csp, format!("{}; media-src 'self' blob:", panel::csp(ORIGIN)));
        assert!(csp.contains("connect-src 'self' ws://localhost:8080;") && csp.contains("script-src 'self';"), "{csp}");
        assert_eq!(answer.headers["x-frame-options"], "DENY");
    }
    // Only the DJ's worker runs WebAssembly, and it has nothing of the page.
    assert_eq!(w.call("GET", "/dj-worklet.js", "", &Call::default()).await.status, StatusCode::OK);
    let worker = w.call("GET", "/dj-worker.js", "", &Call::default()).await;
    let csp = worker.headers["content-security-policy"].to_str().unwrap();
    assert_eq!(csp, "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; connect-src 'self' ws://localhost:8080");
    for path in ["/app.js.map", "/src/main.tsx", "/../Cargo.toml", "/dist/app.js", "/favicon.ico"] {
        assert_eq!(w.call("GET", path, "", &Call::default()).await.status, StatusCode::NOT_FOUND, "{path}");
    }
    assert!(panel::Panel::load(std::path::Path::new("no-such-folder")).is_err());
}

#[tokio::test]
async fn the_console_comes_with_the_same_policy_and_only_its_own_files() {
    let w = world("console", 2, None);
    for (path, kind, cache) in [
        ("/station/uno", "text/html", "no-cache"),
        ("/station/not-there", "text/html", "no-cache"),
        ("/logo-64.png", "image/png", "no-cache"),
        ("/assets/index-Ab_1.js", "text/javascript", "public, max-age=31536000, immutable"),
    ] {
        let answer = w.call("GET", path, "", &Call::default()).await;
        assert_eq!(answer.status, StatusCode::OK, "{path}");
        assert!(answer.headers["content-type"].to_str().unwrap().starts_with(kind), "{path}");
        assert_eq!(answer.headers["cache-control"], cache, "{path}");
        assert_eq!(answer.headers["content-security-policy"].to_str().unwrap(), panel::csp(ORIGIN));
        assert_eq!((&answer.headers["x-frame-options"], &answer.headers["x-content-type-options"]), (&"DENY".parse().unwrap(), &"nosniff".parse().unwrap()));
    }
    assert!(w.call("GET", "/", "", &Call::default()).await.raw.contains("RIARSCast"), "the panel keeps its page");
    for path in ["/notes.txt", "/assets/.hidden.js", "/assets/index-Ab_1.js.map", "/assets/", "/assets/..%2findex.html", "/station/", "/station/UNO", "/station/uno/x", "/station/..%2f"] {
        assert_eq!(w.call("GET", path, "", &Call::default()).await.status, StatusCode::NOT_FOUND, "{path}");
    }
    let (signed, _) = w.sign_in("ana", &Call::default()).await;
    assert_eq!(w.call("GET", "/api/session", "", &signed).await.body["console"], true);
    assert!(console::Console::load(std::path::Path::new("no-such-folder")).is_err());
}

#[test]
fn the_panel_policy_names_the_secure_socket_behind_https() {
    assert!(panel::csp("https://radio.example.com").contains("connect-src 'self' wss://radio.example.com;"));
}

// Phase 1e-c: invitations, administrators, stations and one's own TOTP.

const NEW_PASSWORD: &str = "another quiet harbour at dawn 1985";

/// A code of `secret` for a step not used yet: the clock moves to the next step.
fn code_of(secret: &str) -> String {
    advance(30);
    format!("{:06}", totp::code_at(secret, u64::try_from(clock()).unwrap() / 30).unwrap())
}

/// A code of `secret` that is surely wrong now.
fn wrong_code_of(secret: &str) -> String {
    let right = totp::code_at(secret, u64::try_from(clock()).unwrap() / 30).unwrap();
    format!("{:06}", (right + 1) % 1_000_000)
}

fn body(value: serde_json::Value) -> String {
    value.to_string()
}

impl World {
    /// root's invitation for `name`: its token.
    async fn invite(&self, root: &Call, name: &str) -> String {
        let answer = self.call("POST", "/api/invitations", &body(serde_json::json!({ "username": name })), root).await;
        assert_eq!(answer.status, StatusCode::CREATED, "{}", answer.raw);
        answer.body["token"].as_str().unwrap().to_string()
    }

    async fn open_invitation(&self, token: &str) -> Answer {
        self.call("POST", "/api/invite", &body(serde_json::json!({ "token": token })), &Call::default()).await
    }

    async fn accept(&self, token: &str, password: &str, secret: &str, code: &str) -> Answer {
        let json = serde_json::json!({ "token": token, "password": password, "secret": secret, "code": code });
        self.call("POST", "/api/invite/accept", &body(json), &Call::default()).await
    }
}

#[tokio::test]
async fn an_invitation_makes_a_user_who_signs_in() {
    let w = world("invite", 2, None);
    let (root, _) = w.sign_in("root", &Call::default()).await;
    let created = w.call("POST", "/api/invitations", r#"{"username":"zoe"}"#, &root).await;
    assert_eq!(created.status, StatusCode::CREATED);
    assert_eq!(created.body["expires_at"], clock() + 72 * 3600);
    let token = created.body["token"].as_str().unwrap().to_string();
    let list = w.call("GET", "/api/invitations", "", &root).await;
    assert_eq!(list.body[0]["username"], "zoe");
    assert!(!list.raw.contains(&token));

    let opened = w.open_invitation(&token).await;
    assert_eq!(opened.status, StatusCode::OK);
    assert_eq!(opened.body["username"], "zoe");
    let secret = opened.body["secret"].as_str().unwrap().to_string();
    assert_eq!(secret.len(), 32);
    assert!(opened.body["uri"].as_str().unwrap().starts_with("otpauth://totp/RIARSCast:zoe?"));

    let accepted = w.accept(&token, NEW_PASSWORD, &secret, &code_of(&secret)).await;
    assert_eq!(accepted.status, StatusCode::CREATED, "{}", accepted.raw);
    assert_eq!(accepted.body["recovery_codes"].as_array().unwrap().len(), 10);
    assert_eq!(w.accept(&token, NEW_PASSWORD, &secret, &code_of(&secret)).await.status, StatusCode::NOT_FOUND);
    assert_eq!(w.open_invitation(&token).await.status, StatusCode::NOT_FOUND);

    let answer = w.password("zoe", NEW_PASSWORD, &Call::default()).await;
    assert_eq!(answer.status, StatusCode::OK);
    let pending = answer.cookie(SESSION_COOKIE).unwrap();
    assert_eq!(w.code(&pending, &code_of(&secret), &Call::default()).await.status, StatusCode::OK);
    let users = w.call("GET", "/api/users", "", &root).await.body;
    let zoe = users.as_array().unwrap().iter().find(|u| u["username"] == "zoe").unwrap().clone();
    assert_eq!(zoe["is_admin"], false);
}

#[tokio::test]
async fn bad_tokens_all_look_the_same() {
    let w = world("tokens", 2, None);
    let (root, _) = w.sign_in("root", &Call::default()).await;
    let expired = w.invite(&root, "eva").await;
    let revoked = w.invite(&root, "rita").await;
    assert_eq!(w.call("DELETE", "/api/invitations/rita", "", &root).await.status, StatusCode::NO_CONTENT);
    assert_eq!(w.call("DELETE", "/api/invitations/rita", "", &root).await.status, StatusCode::NOT_FOUND);
    let first = w.invite(&root, "sara").await;
    let second = w.invite(&root, "sara").await;
    assert_eq!(w.open_invitation(&first).await.status, StatusCode::NOT_FOUND);
    assert_eq!(w.open_invitation(&second).await.status, StatusCode::OK);
    advance(72 * 3600 + 1);
    for token in ["made-up", expired.as_str(), revoked.as_str()] {
        let answer = w.open_invitation(token).await;
        assert_eq!((answer.status, answer.body.clone()), (StatusCode::NOT_FOUND, serde_json::json!({ "error": "Not found" })));
    }
}

#[tokio::test]
async fn invitation_refusals() {
    let w = world("refusals", 2, None);
    let (root, _) = w.sign_in("root", &Call::default()).await;
    let exists = w.call("POST", "/api/invitations", r#"{"username":"ana"}"#, &root).await;
    assert_eq!((exists.status, exists.body["error"].clone()), (StatusCode::CONFLICT, "The user already exists".into()));
    assert_eq!(w.call("POST", "/api/invitations", r#"{"username":"Bad Name"}"#, &root).await.status, StatusCode::BAD_REQUEST);

    let token = w.invite(&root, "zoe").await;
    let secret = w.open_invitation(&token).await.body["secret"].as_str().unwrap().to_string();
    let short = w.accept(&token, "short", &secret, &code_of(&secret)).await;
    assert_eq!(short.status, StatusCode::BAD_REQUEST);
    let bad_secret = w.accept(&token, NEW_PASSWORD, "abc", "123456").await;
    assert_eq!((bad_secret.status, bad_secret.body["error"].clone()), (StatusCode::BAD_REQUEST, "Bad secret".into()));
    let wrong = w.accept(&token, NEW_PASSWORD, &secret, &wrong_code_of(&secret)).await;
    assert_eq!((wrong.status, wrong.body["error"].clone()), (StatusCode::BAD_REQUEST, "Wrong code".into()));
    assert_eq!(w.open_invitation(&token).await.status, StatusCode::OK, "the invitation still works");
}

#[tokio::test]
async fn only_administrators_manage_users() {
    let w = world("onlyadmins", 2, None);
    let (boss, _) = w.sign_in("boss", &Call::default()).await;
    for (method, path, json) in [
        ("GET", "/api/users", ""),
        ("GET", "/api/invitations", ""),
        ("POST", "/api/invitations", r#"{"username":"zoe"}"#),
        ("PUT", "/api/users/ana/admin", ""),
        ("POST", "/api/stations", r#"{"slug":"tres","name":"Tres","lang":"ca"}"#),
    ] {
        assert_eq!(w.call(method, path, json, &boss).await.status, StatusCode::FORBIDDEN, "{method} {path}");
    }
    assert_eq!(w.call("GET", "/api/users", "", &Call::default()).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn administrators_cannot_change_themselves_and_removal_signs_out() {
    let w = world("admins", 2, None);
    let (root, _) = w.sign_in("root", &Call::default()).await;
    assert_eq!(w.call("PUT", "/api/users/root/admin", "", &root).await.status, StatusCode::FORBIDDEN);
    assert_eq!(w.call("DELETE", "/api/users/root/admin", "", &root).await.status, StatusCode::FORBIDDEN);
    assert_eq!(w.call("PUT", "/api/users/ghost/admin", "", &root).await.status, StatusCode::NOT_FOUND);
    assert_eq!(w.call("PUT", "/api/users/boss/admin", "", &root).await.status, StatusCode::NO_CONTENT);
    let (boss, _) = w.sign_in("boss", &Call::default()).await;
    assert_eq!(w.call("GET", "/api/users", "", &boss).await.status, StatusCode::OK);
    assert_eq!(w.call("DELETE", "/api/users/boss/admin", "", &root).await.status, StatusCode::NO_CONTENT);
    assert_eq!(w.call("GET", "/api/session", "", &boss).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn the_panel_creates_stations() {
    let w = world("newstation", 2, None);
    let (root, _) = w.sign_in("root", &Call::default()).await;
    let json = r#"{"slug":"tres","name":"Tres","lang":"ca"}"#;
    let created = w.call("POST", "/api/stations", json, &root).await;
    assert_eq!(created.status, StatusCode::CREATED);
    assert_eq!(
        created.body,
        serde_json::json!({
            "slug": "tres", "name": "Tres", "lang": "ca", "enabled": true, "running": false, "role": "admin",
            "permissions": crate::authz::Perms::all().names(),
        })
    );
    assert_eq!(w.call("GET", "/api/stations", "", &root).await.body.as_array().unwrap().len(), 3);
    let again = w.call("POST", "/api/stations", json, &root).await;
    assert_eq!((again.status, again.body["error"].clone()), (StatusCode::CONFLICT, "The station already exists".into()));
    let bad = r#"{"slug":"Bad","name":"Bad","lang":"ca"}"#;
    assert_eq!(w.call("POST", "/api/stations", bad, &root).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(w.call("POST", "/api/stations", r#"{"slug":"cuatro","name":"Cuatro"}"#, &root).await.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn changing_ones_totp() {
    let w = world("owntotp", 2, None);
    let (ana, _) = w.sign_in("ana", &Call::default()).await;
    let fresh = w.call("POST", "/api/account/totp/secret", "", &ana).await;
    assert_eq!(fresh.status, StatusCode::OK);
    let secret = fresh.body["secret"].as_str().unwrap().to_string();
    assert_eq!(secret.len(), 32);
    assert!(fresh.body["uri"].as_str().unwrap().starts_with("otpauth://"));

    let json = |current: &str, code: String| body(serde_json::json!({ "current": current, "secret": secret, "code": code }));
    let wrong = w.call("POST", "/api/account/totp", &json("wrong password here 123", code_of(&secret)), &ana).await;
    assert_eq!((wrong.status, wrong.body["error"].clone()), (StatusCode::UNAUTHORIZED, "Incorrect password".into()));
    let changed = w.call("POST", "/api/account/totp", &json(PASSWORD, code_of(&secret)), &ana).await;
    assert_eq!(changed.status, StatusCode::OK, "{}", changed.raw);
    assert_eq!(changed.body["recovery_codes"].as_array().unwrap().len(), 10);
    assert_eq!(changed.cookie(SESSION_COOKIE).as_deref(), Some(""));
    assert_eq!(w.call("GET", "/api/session", "", &ana).await.status, StatusCode::UNAUTHORIZED);

    let pending = w.password("ana", PASSWORD, &Call::default()).await.cookie(SESSION_COOKIE).unwrap();
    assert_ne!(w.code(&pending, &code_now(), &Call::default()).await.status, StatusCode::OK, "the old secret is gone");
    let pending = w.password("ana", PASSWORD, &Call::default()).await.cookie(SESSION_COOKIE).unwrap();
    assert_eq!(w.code(&pending, &code_of(&secret), &Call::default()).await.status, StatusCode::OK);
}

#[tokio::test]
async fn uploads_are_checked_before_anything_runs() {
    let off = world("upload-off", 2, None);
    let (boss, _) = off.sign_in("boss", &Call::default()).await;
    let file = |call: &Call, name: &str, length: Option<&str>| {
        let mut call = call.clone();
        call.headers.push(("x-file-name", name.to_string()));
        if let Some(length) = length {
            call.headers.push(("content-length", length.to_string()));
        }
        call
    };
    let path = "/api/stations/uno/upload";
    assert_eq!(off.call("POST", path, "0123456789", &file(&boss, "a.mp3", Some("10"))).await.status, StatusCode::SERVICE_UNAVAILABLE);

    let w = world_with("upload", 2, None, Some(1000));
    let (boss, _) = w.sign_in("boss", &Call::default()).await;
    let (ana, _) = w.sign_in("ana", &Call::default()).await;
    let (bob, _) = w.sign_in("bob", &Call::default()).await;
    let (root, _) = w.sign_in("root", &Call::default()).await;
    let ok = |call: &Call| file(call, "Song%20One.mp3", Some("10"));
    let status = |call: Call| {
        let w = &w;
        async move { w.call("POST", path, "0123456789", &call).await.status }
    };
    assert_eq!(status(ok(&Call::default())).await, StatusCode::UNAUTHORIZED, "no session");
    assert_eq!(status(ok(&Call { csrf: None, ..boss.clone() })).await, StatusCode::FORBIDDEN);
    assert_eq!(status(ok(&ana)).await, StatusCode::FORBIDDEN, "a viewer cannot upload");
    assert_eq!(status(ok(&bob)).await, StatusCode::NOT_FOUND, "nor see a station without a role");
    assert_eq!(w.call("POST", "/api/stations/tres/upload", "0123456789", &ok(&root)).await.status, StatusCode::NOT_FOUND);
    assert_eq!(status(file(&boss, "a.mp3", None)).await, StatusCode::LENGTH_REQUIRED);
    assert_eq!(status(file(&boss, "a.mp3", Some("1001"))).await, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(status(file(&boss, "a.mp3", Some("0"))).await, StatusCode::BAD_REQUEST);
    for bad in ["", "a.exe", "..%2F..", "%zz.mp3"] {
        assert_eq!(status(file(&boss, bad, Some("10"))).await, StatusCode::BAD_REQUEST, "{bad:?}");
    }
    let answer = w.call("POST", path, "0123456789", &ok(&boss)).await;
    assert_eq!((answer.status, answer.body["error"].clone()), (StatusCode::CONFLICT, "The station is not running".into()));
    assert_eq!(status(ok(&root)).await, StatusCode::CONFLICT, "an administrator gets as far");
    assert_eq!(w.call("GET", path, "", &boss).await.status, StatusCode::NOT_FOUND, "only POST");
}

#[tokio::test]
async fn new_routes_need_origin_and_csrf() {
    let w = world("newcsrf", 2, None);
    let (root, _) = w.sign_in("root", &Call::default()).await;
    let no_csrf = Call { csrf: None, ..root.clone() };
    assert_eq!(w.call("POST", "/api/invitations", r#"{"username":"zoe"}"#, &no_csrf).await.status, StatusCode::FORBIDDEN);
    for origin in ["http://evil.example", ""] {
        let call = Call { origin: Some(origin), ..Call::default() };
        assert_eq!(w.call("POST", "/api/invite", r#"{"token":"x"}"#, &call).await.status, StatusCode::FORBIDDEN, "{origin:?}");
    }
}

#[tokio::test]
async fn the_audit_log_keeps_what_happened_and_shows_it_only_to_who_may_see_it() {
    let w = world("audit", 2, None);
    assert_eq!(w.password("ana", "wrong password here", &at("203.0.113.9")).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(w.password("ghost-typed-secret", PASSWORD, &at("203.0.113.9")).await.status, StatusCode::UNAUTHORIZED);
    let (boss, _) = w.sign_in("boss", &Call::default()).await;
    let (ana, _) = w.sign_in("ana", &Call::default()).await;
    let (root, _) = w.sign_in("root", &Call::default()).await;
    assert_eq!(w.call("PUT", "/api/stations/uno/roles/bob", r#"{"role":"viewer"}"#, &boss).await.status, StatusCode::NO_CONTENT);
    assert_eq!(w.call("PUT", "/api/stations/uno/roles/boss", r#"{"role":"viewer"}"#, &boss).await.status, StatusCode::FORBIDDEN);
    assert_eq!(w.call("POST", "/api/stations/dos/disable", "", &root).await.status, StatusCode::NO_CONTENT);

    // The administrator sees everything, newest first.
    let all = w.call("GET", "/api/audit", "", &root).await;
    assert_eq!(all.status, StatusCode::OK, "{}", all.raw);
    let lines = all.body["lines"].as_array().unwrap();
    let find = |action: &str, outcome: &str| {
        lines.iter().find(|l| l["action"] == action && l["outcome"] == outcome).cloned().unwrap_or_else(|| panic!("no {action} {outcome}"))
    };
    let failed = find("login.password", "denied");
    assert_eq!(failed["ip"], "203.0.113.9");
    let unknown: Vec<_> = lines.iter().filter(|l| l["action"] == "login.password" && l["actor"] == "-").collect();
    assert_eq!(unknown.len(), 1);
    assert_eq!(find("login.code", "ok")["detail"], serde_json::json!({ "recovery": false }));
    let set = find("role.set", "ok");
    assert_eq!((set["actor"].clone(), set["station"].clone()), ("boss".into(), "uno".into()));
    assert_eq!(set["detail"], serde_json::json!({ "username": "bob", "role": "viewer" }));
    find("role.set", "denied");
    assert_eq!(find("station.disable", "ok")["station"], "dos");
    // Never the password, the code or a name typed in by someone unknown.
    assert!(!all.raw.contains(PASSWORD) && !all.raw.contains("wrong password here") && !all.raw.contains("ghost-typed-secret"));

    // A station's manager sees that station only; a viewer there and outsiders see nothing.
    let mine = w.call("GET", "/api/stations/uno/audit?station=dos", "", &boss).await;
    assert_eq!(mine.status, StatusCode::OK);
    assert!(mine.body["lines"].as_array().unwrap().iter().all(|l| l["station"] == "uno"));
    assert!(!mine.body["lines"].as_array().unwrap().is_empty());
    assert_eq!(w.call("GET", "/api/stations/uno/audit", "", &ana).await.status, StatusCode::FORBIDDEN);
    assert_eq!(w.call("GET", "/api/stations/dos/audit", "", &boss).await.status, StatusCode::NOT_FOUND);
    assert_eq!(w.call("GET", "/api/audit", "", &boss).await.status, StatusCode::FORBIDDEN);

    // Filters and pages.
    assert_eq!(w.call("GET", "/api/audit?action=nothing", "", &root).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(w.call("GET", "/api/audit?limit=0", "", &root).await.status, StatusCode::BAD_REQUEST);
    let logins = w.call("GET", "/api/audit?action=login.&actor=ana", "", &root).await.body;
    assert!(logins["lines"].as_array().unwrap().iter().all(|l| l["actor"] == "ana" && l["action"].as_str().unwrap().starts_with("login.")));
    let first = w.call("GET", "/api/audit?limit=2", "", &root).await.body;
    let next = first["next"].as_i64().unwrap();
    let second = w.call("GET", &format!("/api/audit?limit=2&before={next}"), "", &root).await.body;
    assert!(second["lines"][0]["id"].as_i64().unwrap() < next);
}

#[tokio::test]
async fn administrators_make_roles_and_managers_give_them() {
    let w = world("customroles", 2, None);
    let (root, _) = w.sign_in("root", &Call::default()).await;
    let (boss, _) = w.sign_in("boss", &Call::default()).await;
    let (ana, _) = w.sign_in("ana", &Call::default()).await;

    // Everybody signed in sees the roles; only administrators see how many have each.
    let seen = w.call("GET", "/api/roles", "", &ana).await;
    assert_eq!(seen.status, StatusCode::OK);
    assert_eq!(seen.body[0], serde_json::json!({ "name": "manager", "builtin": true, "permissions": crate::authz::Perms::all().names(), "users": null }));
    assert_eq!(seen.body[2]["permissions"], serde_json::json!(["view", "dj"]));
    assert_eq!(w.call("GET", "/api/roles", "", &root).await.body[1]["users"], 1);

    let presenter = r#"{"name":"presenter","permissions":["playback"]}"#;
    assert_eq!(w.call("POST", "/api/roles", presenter, &boss).await.status, StatusCode::FORBIDDEN);
    let made = w.call("POST", "/api/roles", presenter, &root).await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.raw);
    assert_eq!(made.body, serde_json::json!({ "name": "presenter", "builtin": false, "permissions": ["view", "playback"], "users": 0 }));
    assert_eq!(w.call("POST", "/api/roles", presenter, &root).await.status, StatusCode::CONFLICT);
    let bad = [r#"{"name":"admin","permissions":["view"]}"#, r#"{"name":"x y","permissions":["view"]}"#, r#"{"name":"rooty","permissions":["root"]}"#, r#"{"name":"nada","permissions":[]}"#];
    for body in bad {
        assert_eq!(w.call("POST", "/api/roles", body, &root).await.status, StatusCode::BAD_REQUEST, "{body}");
    }

    // A manager gives it; the station list then says what it allows.
    assert_eq!(w.call("PUT", "/api/stations/uno/roles/ana", r#"{"role":"presenter"}"#, &boss).await.status, StatusCode::NO_CONTENT);
    assert_eq!(w.call("PUT", "/api/stations/uno/roles/ana", r#"{"role":"ghost"}"#, &boss).await.status, StatusCode::BAD_REQUEST);
    let mine = w.call("GET", "/api/stations", "", &ana).await.body;
    assert_eq!((mine[0]["role"].clone(), mine[0]["permissions"].clone()), ("presenter".into(), serde_json::json!(["view", "playback"])));

    // Changing it closes the sessions of who has it.
    let changed = w.call("PUT", "/api/roles/presenter", r#"{"permissions":["playlists"]}"#, &root).await;
    assert_eq!((changed.status, changed.body["permissions"].clone()), (StatusCode::OK, serde_json::json!(["view", "playlists"])));
    assert_eq!(w.call("GET", "/api/session", "", &ana).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(w.call("GET", "/api/session", "", &boss).await.status, StatusCode::OK);
    assert_eq!(w.call("PUT", "/api/roles/viewer", r#"{"permissions":["view"]}"#, &root).await.status, StatusCode::CONFLICT);
    assert_eq!(w.call("PUT", "/api/roles/ghost", r#"{"permissions":["view"]}"#, &root).await.status, StatusCode::NOT_FOUND);

    // In use: not removed. Once nobody has it, it goes.
    let in_use = w.call("DELETE", "/api/roles/presenter", "", &root).await;
    assert_eq!((in_use.status, in_use.body["error"].clone()), (StatusCode::CONFLICT, "The role is in use".into()));
    assert_eq!(w.call("DELETE", "/api/stations/uno/roles/ana", "", &boss).await.status, StatusCode::NO_CONTENT);
    assert_eq!(w.call("DELETE", "/api/roles/presenter", "", &root).await.status, StatusCode::NO_CONTENT);
    assert_eq!(w.call("DELETE", "/api/roles/dj", "", &root).await.status, StatusCode::CONFLICT);

    let log = w.call("GET", "/api/audit?action=role.", "", &root).await.body;
    let has = |action: &str, outcome: &str| log["lines"].as_array().unwrap().iter().any(|l| l["action"] == action && l["outcome"] == outcome);
    assert!(has("role.create", "ok") && has("role.update", "ok") && has("role.delete", "ok") && has("role.delete", "denied"));
    let update = log["lines"].as_array().unwrap().iter().find(|l| l["action"] == "role.update" && l["outcome"] == "ok").unwrap().clone();
    assert_eq!(update["detail"], serde_json::json!({ "name": "presenter", "permissions": "view,playlists", "sessions_closed": 1 }));
}

#[tokio::test]
async fn each_user_makes_their_own_dj_password() {
    let mut w = world("dj", 2, None);
    let (ana, _) = w.sign_in("ana", &Call::default()).await;
    let off = w.call("GET", "/api/stations/uno/dj", "", &ana).await;
    assert_eq!(off.body, serde_json::json!({ "enabled": false }));
    assert_eq!(w.call("POST", "/api/account/dj", "", &ana).await.status, StatusCode::CONFLICT);

    let (hub, _stop) = w.with_djs();

    let none = w.call("GET", "/api/account/dj", "", &ana).await;
    assert_eq!(none.body, serde_json::json!({ "login": "dj-ana", "created_at": null }));
    assert_eq!(w.call("POST", "/api/account/dj", "", &ana).await.status, StatusCode::BAD_REQUEST);
    let wrong = w.call("POST", "/api/account/dj", r#"{"current":"not this one"}"#, &ana).await;
    assert_eq!((wrong.status, wrong.body["error"].clone()), (StatusCode::UNAUTHORIZED, "Incorrect password".into()));
    assert!(w.call("GET", "/api/account/dj", "", &ana).await.body["created_at"].is_null());
    let made = w.call("POST", "/api/account/dj", &serde_json::json!({ "current": PASSWORD }).to_string(), &ana).await;
    assert_eq!((made.status, made.body["login"].clone()), (StatusCode::CREATED, "dj-ana".into()));
    let password = made.body["password"].as_str().unwrap().to_string();
    let user = w.store.lock().unwrap().dj_login("dj-ana", &password).unwrap().unwrap();
    assert_eq!(user.username, "ana");
    let again = w.call("GET", "/api/account/dj", "", &ana).await;
    assert!(again.body["created_at"].is_i64() && !again.raw.contains(&password), "shown only once");
    let audit: Vec<_> = w.store.lock().unwrap().audit_page(&Default::default(), None, 50).unwrap();
    assert!(audit.iter().any(|l| l.action == "dj.credential"));
    assert!(audit.iter().all(|l| !l.detail.to_string().contains(&password)));

    let live = hub.enter("uno", user.id, "ana", crate::dj::relay::Kind::Mp3, 7);
    let station = w.call("GET", "/api/stations/uno/dj", "", &ana).await;
    let expected = serde_json::json!({
        "enabled": true, "host": "radio.example.com", "port": 8010, "tls": true, "mount": "/uno-dj",
        "live": { "username": "ana", "since": 7 }, "zone": null, "times": [],
    });
    assert_eq!(station.body, expected);
    drop(live);
    assert_eq!(w.call("GET", "/api/stations/dos/dj", "", &ana).await.status, StatusCode::NOT_FOUND);
    assert_eq!(w.call("DELETE", "/api/account/dj", "", &ana).await.status, StatusCode::NO_CONTENT);
    assert!(w.store.lock().unwrap().dj_login("dj-ana", &password).unwrap().is_none());
}

#[tokio::test]
async fn a_backup_needs_an_administrator_their_password_and_a_fresh_code() {
    const PHRASE: &str = "violet trumpet harbour";
    let request = |current: &str, code: String, passphrase: &str| {
        serde_json::json!({ "current": current, "code": code, "passphrase": passphrase }).to_string()
    };
    let off = world("backup-off", 2, None);
    let (root, _) = off.sign_in("root", &Call::default()).await;
    let answer = off.call("POST", "/api/backup", &request(PASSWORD, code_now(), PHRASE), &root).await;
    assert_eq!(answer.status, StatusCode::SERVICE_UNAVAILABLE);

    let mut w = world("backup", 2, None);
    let data = crate::paths::DataDir::open(&w.root).unwrap();
    // What is backed up is the file, not the store in memory of these tests.
    drop(Store::open(&data.database().to_string_lossy()).unwrap());
    let helper = w.root.join("no-such-program");
    Arc::get_mut(&mut w.state.0).unwrap().backups = Some(backups::Backups { helper, data });
    let (root, _) = w.sign_in("root", &Call::default()).await;
    let (boss, _) = w.sign_in("boss", &Call::default()).await;
    let ask = |body: String, call: Call| {
        let w = &w;
        async move { w.call("POST", "/api/backup", &body, &call).await }
    };
    assert_eq!(ask(request(PASSWORD, code_now(), PHRASE), Call::default()).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(ask(request(PASSWORD, code_now(), PHRASE), boss).await.status, StatusCode::FORBIDDEN);
    let no_csrf = Call { csrf: None, ..root.clone() };
    assert_eq!(ask(request(PASSWORD, code_now(), PHRASE), no_csrf).await.status, StatusCode::FORBIDDEN);
    let weak = ask(request(PASSWORD, code_now(), "password1234"), root.clone()).await;
    assert_eq!(weak.status, StatusCode::BAD_REQUEST);
    assert!(weak.body["error"].as_str().unwrap().contains("passphrase"), "{}", weak.raw);
    let wrong = ask(request("wrong password here 123", code_now(), PHRASE), root.clone()).await;
    assert_eq!((wrong.status, wrong.body["error"].clone()), (StatusCode::UNAUTHORIZED, "Incorrect password".into()));
    advance(60);
    let wrong = ask(request(PASSWORD, "000000".into(), PHRASE), root.clone()).await;
    assert_eq!((wrong.status, wrong.body["error"].clone()), (StatusCode::BAD_REQUEST, "Wrong code".into()));
    advance(60);

    let body = request(PASSWORD, code_now(), PHRASE);
    let made = ask(body.clone(), root.clone()).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.raw);
    assert!(made.raw.starts_with("age-encryption.org/v1\n-> scrypt "));
    assert_eq!(made.headers["cache-control"], "no-store");
    assert!(made.headers["content-disposition"].to_str().unwrap().starts_with("attachment"));
    let left: Vec<_> = std::fs::read_dir(&w.root).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    assert!(!left.iter().any(|name| name.starts_with(".backup")), "{left:?}");

    // The same code never works twice.
    assert_eq!(ask(body, root.clone()).await.status, StatusCode::BAD_REQUEST);
    let log = w.call("GET", "/api/audit?action=backup.", "", &root).await;
    let outcomes: Vec<_> = log.body["lines"].as_array().unwrap().iter().map(|l| l["outcome"].as_str().unwrap()).collect();
    assert_eq!(outcomes, ["denied", "ok", "denied", "denied"]);
    assert!(!log.raw.contains(PHRASE));
}

// Phase 2d: API keys.

/// A call with only an API key: no cookie, no origin, no CSRF token.
fn with_key(key: &str) -> Call {
    Call { origin: Some(""), headers: vec![("authorization", format!("Bearer {key}"))], ..Call::default() }
}

impl World {
    async fn new_key(&self, who: &Call, name: &str, stations: &[&str]) -> Answer {
        let sent = serde_json::json!({ "current": PASSWORD, "name": name, "days": 30, "stations": stations });
        self.call("POST", "/api/account/keys", &body(sent), who).await
    }

    /// Station `uno` runs: a server that notes the headers of each request.
    async fn run_uno(&self) -> Arc<Mutex<Vec<HeaderMap>>> {
        let dir = crate::paths::DataDir::open(&self.root).unwrap().station("uno").unwrap();
        dir.create().unwrap();
        dir.new_token().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let noted = Arc::clone(&seen);
        let app = axum::Router::new().fallback(move |headers: HeaderMap| {
            noted.lock().unwrap().push(headers);
            async { ([("content-type", "application/json")], "{}") }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        self.state.0.running.set("uno", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        seen
    }
}

#[tokio::test]
async fn an_api_key_works_in_its_stations_and_never_reaches_them() {
    let w = world("keys", 2, None);
    let seen = w.run_uno().await;
    let (boss, _) = w.sign_in("boss", &Call::default()).await;
    let made = w.new_key(&boss, "web", &["uno"]).await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.raw);
    let key = made.body["key"].as_str().unwrap().to_string();
    let with = with_key(&key);
    assert_eq!(w.call("GET", "/api/stations/uno/v1/status", "", &with).await.status, StatusCode::OK);
    assert_eq!(w.call("POST", "/api/stations/uno/v1/player/next", "{}", &with).await.status, StatusCode::OK);
    {
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        for headers in seen.iter() {
            assert!(!format!("{headers:?}").contains("rcst_"), "{headers:?}");
            assert!(headers["authorization"].to_str().unwrap().starts_with("Bearer "));
        }
    }
    let list = w.call("GET", "/api/account/keys", "", &boss).await;
    assert!(!list.raw.contains(&key) && list.body[0]["stations"][0] == "uno" && list.body[0]["last_used"].is_i64(), "{}", list.raw);

    // Its changes and its first use are in the log with the key's name, once.
    let store = w.store.lock().unwrap();
    let lines = store.audit_page(&crate::audit::AuditFilter::default(), None, 50).unwrap();
    let of = |action: &str| lines.iter().filter(|l| l.action == action).collect::<Vec<_>>();
    assert_eq!((of("key.create").len(), of("key.first_use").len()), (1, 1));
    let change = of("proxy.change");
    assert_eq!((change[0].actor.as_str(), change[0].detail["key"].as_str()), ("boss", Some("web")));
    assert!(lines.iter().all(|l| !l.detail.to_string().contains("rcst_")));
}

#[tokio::test]
async fn an_api_key_is_good_for_nothing_else() {
    let w = world_with("keys-limits", 2, None, Some(1 << 20));
    let seen = w.run_uno().await;
    let (root, _) = w.sign_in("root", &Call::default()).await;
    let made = w.new_key(&root, "admin", &["uno"]).await;
    let key = made.body["key"].as_str().unwrap().to_string();
    let with = with_key(&key);
    // Every own route but the upload, also for an administrator's key and with their cookie.
    let mut both = root.clone();
    both.headers = with.headers.clone();
    for route in api::api_routes().iter().filter(|r| !r.streamed) {
        let path = route.path.replace("{slug}", "uno").replace("{username}", "ana").replace("{name}", "x").replace("{id}", "1");
        for call in [&with, &both] {
            let answer = w.call(route.method.as_str(), &path, "{}", call).await;
            assert_eq!(answer.status, StatusCode::FORBIDDEN, "{} {path}", route.method);
        }
    }
    // Another station looks like none, though the owner is an administrator.
    for path in ["/api/stations/dos/v1/status", "/api/stations/nope/v1/status"] {
        assert_eq!(w.call("GET", path, "", &with).await.status, StatusCode::NOT_FOUND, "{path}");
    }
    let mut file = with.clone();
    file.headers.push(("content-length", "3".into()));
    file.headers.push(("x-file-name", "a.txt".into()));
    assert_eq!(w.call("POST", "/api/stations/dos/upload", "abc", &file).await.status, StatusCode::NOT_FOUND);
    // In its own station the upload gets as far as the file's name.
    assert_eq!(w.call("POST", "/api/stations/uno/upload", "abc", &file).await.status, StatusCode::BAD_REQUEST);
    // Hidden routes stay hidden, and a key in the address or twice is no key.
    assert_eq!(w.call("GET", "/api/stations/uno/v1/stream", "", &with).await.status, StatusCode::NOT_FOUND);
    for query in ["token", "key", "api_key"] {
        let path = format!("/api/stations/uno/v1/status?{query}={key}");
        assert_eq!(w.call("GET", &path, "", &Call::default()).await.status, StatusCode::UNAUTHORIZED);
    }
    let mut twice = with.clone();
    twice.headers.extend(with.headers.clone());
    assert_eq!(w.call("GET", "/api/stations/uno/v1/status", "", &twice).await.status, StatusCode::UNAUTHORIZED);
    assert!(seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn making_a_key_needs_the_password_and_ones_own_stations() {
    let w = world("keys-make", 2, None);
    let (ana, _) = w.sign_in("ana", &Call::default()).await;
    let wrong = body(serde_json::json!({ "current": "not it", "name": "k", "days": 30, "stations": ["uno"] }));
    assert_eq!(w.call("POST", "/api/account/keys", &wrong, &ana).await.status, StatusCode::UNAUTHORIZED);
    for (stations, status) in [(&["dos"][..], 400), (&["nope"], 400), (&[], 400), (&["uno"], 201), (&["uno"], 409)] {
        assert_eq!(w.new_key(&ana, "k", stations).await.status.as_u16(), status, "{stations:?}");
    }
    // Nobody revokes another's key.
    let (bob, _) = w.sign_in("bob", &Call::default()).await;
    let id = w.call("GET", "/api/account/keys", "", &ana).await.body[0]["id"].to_string();
    let path = format!("/api/account/keys/{id}");
    assert_eq!(w.call("DELETE", &path, "", &bob).await.status, StatusCode::NOT_FOUND);
    assert_eq!(w.call("DELETE", &path, "", &ana).await.status, StatusCode::NO_CONTENT);
    assert_eq!(w.call("DELETE", &path, "", &ana).await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn keys_end_with_the_password_and_wrong_ones_are_limited() {
    let w = world("keys-end", 2, None);
    w.run_uno().await;
    let (ana, _) = w.sign_in("ana", &Call::default()).await;
    let old = w.new_key(&ana, "old", &["uno"]).await.body["key"].as_str().unwrap().to_string();
    let path = "/api/stations/uno/v1/status";
    assert_eq!(w.call("GET", path, "", &with_key(&old)).await.status, StatusCode::OK);
    let change = body(serde_json::json!({ "current": PASSWORD, "new": NEW_PASSWORD }));
    assert_eq!(w.call("POST", "/api/account/password", &change, &ana).await.status, StatusCode::NO_CONTENT);
    for _ in 0..10 {
        assert_eq!(w.call("GET", path, "", &with_key(&old)).await.status, StatusCode::UNAUTHORIZED);
    }
    let limited = w.call("GET", path, "", &with_key(&old)).await;
    assert_eq!(limited.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(limited.headers.contains_key("retry-after"));
    // Good keys of the same address keep working.
    let (boss, _) = w.sign_in("boss", &Call::default()).await;
    let good = w.new_key(&boss, "good", &["uno"]).await.body["key"].as_str().unwrap().to_string();
    assert_eq!(w.call("GET", path, "", &with_key(&good)).await.status, StatusCode::OK);
    advance(30 * 86_400);
    assert_eq!(w.call("GET", path, "", &with_key(&good)).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn anyone_sees_the_listeners_page_and_only_managers_change_it() {
    let w = world("listen", 2, None);
    let guest = Call::default();
    let page = w.call("GET", "/listen/uno", "", &guest).await;
    assert_eq!((page.status, page.headers["x-frame-options"].to_str().unwrap()), (StatusCode::OK, "DENY"));
    assert!(page.headers["content-security-policy"].to_str().unwrap().contains("frame-ancestors 'none'"));
    let embed = w.call("GET", "/embed/uno", "", &guest).await;
    assert!(!embed.headers.contains_key("x-frame-options"));
    assert!(embed.headers["content-security-policy"].to_str().unwrap().contains("frame-ancestors *"));
    // Only that page: a refusal and every other answer stay out of frames.
    for path in ["/embed/Bad_Name", "/", "/listen/uno/now", "/player.js", "/api/session"] {
        assert!(w.call("GET", path, "", &guest).await.headers.contains_key("x-frame-options"), "{path}");
    }
    // A station that is not running is silent; one that does not exist or is off is not found.
    let now = w.call("GET", "/listen/uno/now", "", &guest).await;
    assert_eq!((now.body["name"].as_str(), now.body["playing"].as_bool()), (Some("Uno"), Some(false)));
    w.store.lock().unwrap().set_enabled("dos", false).unwrap();
    for path in ["/listen/dos/now", "/listen/nope/now", "/listen/uno/logo"] {
        assert_eq!(w.call("GET", path, "", &guest).await.status, StatusCode::NOT_FOUND, "{path}");
    }

    let style: serde_json::Value = serde_json::from_str(include_str!("../../../../riarscast-web/templates/riars.json")).unwrap();
    let mut style = style.as_object().unwrap().clone();
    style.remove("name");
    style["accent"] = "#112233".into();
    let look = &serde_json::json!({ "style": style, "text": "Hola" }).to_string();
    let (boss, _) = w.sign_in("boss", &guest).await;
    let (ana, _) = w.sign_in("ana", &guest).await;
    assert_eq!(w.call("PUT", "/api/stations/uno/page", look, &guest).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(w.call("PUT", "/api/stations/uno/page", look, &ana).await.status, StatusCode::FORBIDDEN);
    assert_eq!(w.call("DELETE", "/api/stations/uno/logo", "", &ana).await.status, StatusCode::FORBIDDEN);
    assert_eq!(w.call("PUT", "/api/stations/dos/page", look, &boss).await.status, StatusCode::NOT_FOUND);
    assert_eq!(w.call("PUT", "/api/stations/uno/page", look, &boss).await.status, StatusCode::NO_CONTENT);
    let bad = look.replace("#112233", "url(x)");
    assert_eq!(w.call("PUT", "/api/stations/uno/page", &bad, &boss).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(w.call("PUT", "/api/stations/uno/logo", "<svg/>", &boss).await.status, StatusCode::UNPROCESSABLE_ENTITY);
    let large = "x".repeat(crate::store::pages::LOGO_MAX + 1);
    assert_eq!(w.call("PUT", "/api/stations/uno/logo", &large, &boss).await.status, StatusCode::PAYLOAD_TOO_LARGE);
    let now = w.call("GET", "/listen/uno/now", "", &guest).await;
    assert_eq!(now.body["look"], serde_json::json!({ "style": style, "text": "Hola", "logo": null }));
}

#[tokio::test]
async fn the_front_page_shows_ones_own_stations_and_keeps_ones_own_layout() {
    let w = world("dashboard", 2, None);
    let guest = Call::default();
    let path = format!("/api/dashboard?from={}&step=1", T0 / 3600 - 23);
    assert_eq!(w.call("GET", &path, "", &guest).await.status, StatusCode::UNAUTHORIZED);
    w.store.lock().unwrap().record_minute(&[("uno".into(), 3), ("dos".into(), 5)], T0).unwrap();
    let (root, _) = w.sign_in("root", &guest).await;
    let (ana, _) = w.sign_in("ana", &guest).await;

    let mine = w.call("GET", &path, "", &ana).await.body;
    let slugs = |body: &serde_json::Value| body["stations"].as_array().unwrap().iter().map(|s| s["slug"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(slugs(&mine), ["uno"]);
    assert_eq!((&mine["online"], &mine["layout"], &mine["measured"]), (&serde_json::Value::Null, &serde_json::Value::Null, &false.into()));
    assert_eq!(mine["stations"][0]["history"]["minutes"].as_array().unwrap().len(), 24);
    assert_eq!((&mine["stations"][0]["history"]["minutes"][23], &mine["stations"][0]["history"]["peak"]), (&1.into(), &3.into()));
    let all = w.call("GET", &path, "", &root).await.body;
    assert_eq!(slugs(&all), ["dos", "uno"]);
    assert_eq!(all["online"].as_array().unwrap().len(), 2);

    assert_eq!(w.call("PUT", "/api/dashboard/layout", r#"{"days":7}"#, &ana).await.status, StatusCode::NO_CONTENT);
    assert_eq!(w.call("GET", &path, "", &ana).await.body["layout"]["days"], 7);
    assert!(w.call("GET", &path, "", &root).await.body["layout"].is_null());
    assert_eq!(w.call("PUT", "/api/dashboard/layout", "[1]", &ana).await.status, StatusCode::BAD_REQUEST);
    let long = format!(r#"{{"a":"{}"}}"#, "x".repeat(5000));
    assert_eq!(w.call("PUT", "/api/dashboard/layout", &long, &ana).await.status, StatusCode::PAYLOAD_TOO_LARGE);
    for bad in ["/api/dashboard", "/api/dashboard?from=0&step=1", "/api/dashboard?from=x&step=24"] {
        assert_eq!(w.call("GET", bad, "", &ana).await.status, StatusCode::BAD_REQUEST, "{bad}");
    }
}

#[tokio::test]
async fn statistics_need_view_in_the_station_and_files_are_csv() {
    let w = world("stats", 2, None);
    let t0 = 1_797_724_800;
    w.store
        .lock()
        .unwrap()
        .record_sessions(&[crate::listeners::Closed {
            station: "uno".into(),
            started: t0 + 60,
            ended: t0 + 360,
            client: crate::listeners::Client::Player,
            visitor: [1; 16],
            country: Some(*b"ES"),
        }])
        .unwrap();
    let (boss, _) = w.sign_in("boss", &Call::default()).await;
    let (ana, _) = w.sign_in("ana", &Call::default()).await;
    let range = format!("from={t0}&to={}", t0 + 86_400);

    // A viewer sees them; a station one has no role in is not found.
    let seen = w.call("GET", &format!("/api/stations/uno/stats?{range}&tz=60"), "", &ana).await;
    assert_eq!(seen.status, StatusCode::OK, "{}", seen.raw);
    assert_eq!(seen.body["totals"]["listens"], 1);
    assert_eq!(seen.body["countries"][0]["code"], "ES");
    assert_eq!(w.call("GET", &format!("/api/stations/dos/stats?{range}"), "", &boss).await.status, StatusCode::NOT_FOUND);
    assert_eq!(w.call("GET", &format!("/api/stations/uno/stats?{range}"), "", &Call::default()).await.status, StatusCode::UNAUTHORIZED);

    // Bad ranges.
    for query in [
        String::new(),
        format!("from={t0}"),
        format!("from={t0}&to={t0}"),
        format!("from={t0}&to={}", t0 + 93 * 86_400),
        format!("from=-5&to={t0}"),
        format!("{range}&tz=900"),
        format!("{range}&tz=x"),
        format!("{range}&tz=60&tz_before=120"),
        format!("{range}&tz=60&tz_change={t0}&tz_before=900"),
    ] {
        let answer = w.call("GET", &format!("/api/stations/uno/stats?{query}"), "", &boss).await;
        assert_eq!(answer.status, StatusCode::BAD_REQUEST, "{query}");
    }

    // The files.
    let file = w.call("GET", &format!("/api/stations/uno/stats/listens.csv?{range}"), "", &ana).await;
    assert_eq!(file.status, StatusCode::OK);
    assert_eq!(file.headers["content-type"], "text/csv; charset=utf-8");
    assert_eq!(file.headers["content-disposition"], "attachment; filename=\"uno-listens-2026-12-20.csv\"");
    assert!(file.raw.contains("\"2026-12-20T00:01:00Z\",\"2026-12-20T00:06:00Z\",\"300\",\"player\",\"ES\""), "{}", file.raw);
    let plays = w.call("GET", &format!("/api/stations/uno/stats/plays.csv?{range}"), "", &boss).await;
    assert_eq!((plays.status, plays.raw.lines().count()), (StatusCode::OK, 1));

    // An API key is for the station's own API, not for this.
    let key = w.new_key(&boss, "stats", &["uno"]).await.body["key"].as_str().unwrap().to_string();
    let with = with_key(&key);
    assert_eq!(w.call("GET", &format!("/api/stations/uno/stats?{range}"), "", &with).await.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn only_administrators_say_where_rds_may_go() {
    let world = world("rds-hosts", 4, None);
    let (root, _) = world.sign_in("root", &Call::default()).await;
    let (boss, _) = world.sign_in("boss", &Call::default()).await;
    let path = "/api/stations/uno/rds-hosts";
    let list = r#"{"hosts":["Enc.example.com:7000","192.168.1.20:7000"]}"#;
    assert_eq!(world.call("GET", path, "", &boss).await.status, StatusCode::FORBIDDEN);
    assert_eq!(world.call("PUT", path, list, &boss).await.status, StatusCode::FORBIDDEN);
    assert_eq!(world.call("GET", path, "", &root).await.body, serde_json::json!({ "hosts": [] }));

    let saved = world.call("PUT", path, list, &root).await;
    assert_eq!(saved.status, StatusCode::OK);
    assert_eq!(saved.body, serde_json::json!({ "hosts": ["192.168.1.20:7000", "enc.example.com:7000"] }));
    assert_eq!(world.call("GET", path, "", &root).await.body, saved.body);
    for bad in [r#"{"hosts":["127.0.0.1:3100"]}"#, r#"{"hosts":["enc.example.com"]}"#, r#"{"hosts":"x"}"#, "{}"] {
        assert_eq!(world.call("PUT", path, bad, &root).await.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    assert_eq!(world.call("PUT", "/api/stations/nope/rds-hosts", list, &root).await.status, StatusCode::NOT_FOUND);

    let store = world.store.lock().unwrap();
    assert_eq!(store.get("uno").unwrap().unwrap().start_request, 1);
    let lines = store.audit_page(&Default::default(), None, 50).unwrap();
    assert_eq!(lines.iter().filter(|l| l.action == "station.rds_hosts").count(), 1);
}

#[tokio::test]
async fn whoever_manages_users_sets_when_the_djs_are_live() {
    let world = world("dj-schedule", 4, None);
    let (boss, _) = world.sign_in("boss", &Call::default()).await;
    let (bob, _) = world.sign_in("bob", &Call::default()).await;
    let path = "/api/stations/uno/dj/schedule";
    world.store.lock().unwrap().set_station_role("ana", "uno", "dj").unwrap();
    let (ana, _) = world.sign_in("ana", &Call::default()).await;
    let times = r#"{"zone":"Europe/Madrid","djs":{"ana":[{"day":4,"start":1200,"end":1320}]}}"#;
    for method in ["GET", "PUT"] {
        assert_eq!(world.call(method, path, times, &ana).await.status, StatusCode::FORBIDDEN);
        assert_eq!(world.call(method, path, times, &bob).await.status, StatusCode::NOT_FOUND);
        assert_eq!(world.call(method, "/api/stations/dos/dj/schedule", times, &boss).await.status, StatusCode::NOT_FOUND);
    }
    let empty = world.call("GET", path, "", &boss).await.body;
    assert!(empty["zone"].is_null() && empty["djs"]["ana"] == serde_json::json!([]), "{empty}");

    let saved = world.call("PUT", path, times, &boss).await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.raw);
    assert_eq!(saved.body, serde_json::from_str::<serde_json::Value>(times).map(|mut t| { t["djs"]["boss"] = serde_json::json!([]); t }).unwrap());
    for bad in [
        r#"{"zone":"Mars","djs":{}}"#,
        r#"{"zone":"UTC","djs":{"bob":[]}}"#,
        r#"{"zone":"UTC","djs":{"ana":[{"day":7,"start":0,"end":1}]}}"#,
        r#"{"zone":"UTC","djs":{"ana":[{"day":1,"start":-1,"end":1}]}}"#,
        "{}",
    ] {
        assert_eq!(world.call("PUT", path, bad, &boss).await.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    assert_eq!(world.call("GET", path, "", &boss).await.body, saved.body, "a refused change changes nothing");
    let lines = world.store.lock().unwrap().audit_page(&Default::default(), None, 50).unwrap();
    assert_eq!(lines.iter().filter(|l| l.action == "dj.schedule").count(), 1);
}

#[tokio::test]
async fn webhooks_never_show_their_tokens_nor_send_them_elsewhere() {
    let w = world("webhooks", 4, None);
    let (boss, _) = w.sign_in("boss", &Call::default()).await;
    let (ana, _) = w.sign_in("ana", &Call::default()).await;
    let path = "/api/stations/uno/webhooks";
    let make = |url: &str, secret: Option<&str>| {
        let mut body = serde_json::json!({ "service": "mastodon", "name": "M", "texts": { "song": "{title}" }, "url": url });
        if let Some(secret) = secret {
            body["secret"] = secret.into();
        }
        body.to_string()
    };
    let good = make("https://m.example", Some("top-secret"));
    assert_eq!(w.call("GET", path, "", &ana).await.status, StatusCode::FORBIDDEN);
    assert_eq!(w.call("POST", path, &good, &ana).await.status, StatusCode::FORBIDDEN);
    let made = w.call("POST", path, &good, &boss).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.raw);
    let one = format!("{path}/{}", made.body["id"]);
    let list = w.call("GET", path, "", &boss).await;
    assert_eq!((&list.body["webhooks"][0]["host"], &list.body["webhooks"][0]["has_secret"]), (&"m.example".into(), &true.into()));
    assert!(!list.raw.contains("top-secret"));

    assert_eq!(w.call("PUT", &one, &make("https://m.example/x", None), &boss).await.status, StatusCode::OK);
    let stolen = w.call("PUT", &one, &make("https://evil.example", None), &boss).await;
    assert_eq!(stolen.status, StatusCode::BAD_REQUEST, "the token is for the server it was typed for");
    assert_eq!(w.call("PUT", &one, &make("https://evil.example", Some("other")), &boss).await.status, StatusCode::OK);
    for bad in [make("http://m.example", Some("x")), make("https://m.example", Some("")), "{}".into()] {
        assert_eq!(w.call("POST", path, &bad, &boss).await.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    let near = serde_json::json!({ "service": "generic", "name": "G", "texts": { "song": "x" }, "url": "https://127.0.0.1:9/" }).to_string();
    let id = w.call("POST", path, &near, &boss).await.body["id"].clone();
    let tried = w.call("POST", &format!("{path}/{id}/test"), "", &boss).await;
    assert_eq!((tried.status, &tried.body["error"]), (StatusCode::OK, &"forbidden".into()));
    assert_eq!(w.call("DELETE", &one, "", &ana).await.status, StatusCode::FORBIDDEN);
    assert_eq!(w.call("DELETE", &one, "", &boss).await.status, StatusCode::NO_CONTENT);
    assert_eq!(w.call("DELETE", &one, "", &boss).await.status, StatusCode::NOT_FOUND);
    let lines = w.store.lock().unwrap().audit_page(&Default::default(), None, 50).unwrap();
    assert!(!format!("{lines:?}").contains("top-secret"));
    assert_eq!(lines.iter().filter(|l| l.action.starts_with("webhook.")).count(), 5);
}

#[tokio::test]
async fn djs_get_the_recordings_and_whoever_manages_users_says_if_there_are_any() {
    let world = world("dj-recordings", 4, None);
    world.store.lock().unwrap().set_station_role("bob", "uno", "dj").unwrap();
    let (boss, _) = world.sign_in("boss", &Call::default()).await;
    let (bob, _) = world.sign_in("bob", &Call::default()).await;
    let (ana, _) = world.sign_in("ana", &Call::default()).await;
    let path = "/api/stations/uno/dj/recordings";
    let file = "/api/stations/uno/dj/recordings/2027-01-15%2020-00-03%20ana.mp3";
    let on = r#"{"on":true,"keep_days":30}"#;
    for (method, path) in [("GET", path), ("PUT", path), ("GET", file), ("DELETE", file)] {
        assert_eq!(world.call(method, path, on, &ana).await.status, StatusCode::FORBIDDEN, "{method} {path}");
    }
    assert_eq!(world.call("PUT", path, on, &bob).await.status, StatusCode::FORBIDDEN);
    assert_eq!(world.call("DELETE", file, "", &bob).await.status, StatusCode::FORBIDDEN);
    // This world has no process to read the files with.
    assert_eq!(world.call("GET", path, "", &bob).await.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(world.call("GET", file, "", &bob).await.status, StatusCode::SERVICE_UNAVAILABLE);
    for bad in ["x.mp3", "..%2F..%2Friars_library.db", "2027-01-15%2020-00-03%20..%2Fana.mp3"] {
        let bad = format!("{path}/{bad}");
        assert_eq!(world.call("GET", &bad, "", &boss).await.status, StatusCode::BAD_REQUEST, "{bad}");
        assert_eq!(world.call("DELETE", &bad, "", &boss).await.status, StatusCode::BAD_REQUEST, "{bad}");
    }

    let kept = || world.store.lock().unwrap().dj_recording("uno").unwrap();
    assert_eq!(kept(), None);
    assert_eq!(world.call("PUT", path, on, &boss).await.status, StatusCode::NO_CONTENT);
    assert_eq!(kept(), Some(30));
    assert_eq!(world.call("PUT", path, r#"{"on":true,"keep_days":366}"#, &boss).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(kept(), Some(30));
    assert_eq!(world.call("PUT", path, r#"{"on":false}"#, &boss).await.status, StatusCode::NO_CONTENT);
    assert_eq!(kept(), None);
}

#[tokio::test]
async fn podcasts_are_managed_with_their_permission_and_drafts_are_not_public() {
    use crate::store::podcasts::{Episode, EpisodeText};
    let w = world_with("podcasts", 4, None, Some(1000));
    let (boss, _) = w.sign_in("boss", &Call::default()).await;
    let (ana, _) = w.sign_in("ana", &Call::default()).await;
    let guest = Call::default();
    let (base, one) = ("/api/stations/uno/podcasts", "/api/stations/uno/podcasts/noche");
    let about = r#"{"slug":"noche","title":"Noche","lang":"es","category":"Music"}"#;
    for (method, path) in [
        ("GET", base.to_string()), ("POST", base.to_string()), ("GET", one.to_string()), ("PUT", one.to_string()), ("DELETE", one.to_string()),
        ("PUT", format!("{one}/cover")), ("POST", format!("{one}/episodes")), ("POST", format!("{one}/episodes/recording")),
        ("PUT", format!("{one}/episodes/x")), ("DELETE", format!("{one}/episodes/x")), ("GET", format!("{one}/episodes/x/audio")),
    ] {
        assert_eq!(w.call(method, &path, about, &ana).await.status, StatusCode::FORBIDDEN, "{method} {path}");
        assert_eq!(w.call(method, &path, about, &guest).await.status.as_u16() / 100, 4, "{method} {path}");
    }
    for bad in [about.replace("noche", "No"), about.replace("Music", "x"), "{}".to_string()] {
        assert_eq!(w.call("POST", base, &bad, &boss).await.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    assert_eq!(w.call("POST", base, about, &boss).await.status, StatusCode::NO_CONTENT);
    assert_eq!(w.call("POST", base, about, &boss).await.status, StatusCode::BAD_REQUEST, "taken");
    assert_eq!(w.call("GET", base, "", &boss).await.body["podcasts"][0]["episodes"], 0);
    assert_eq!(w.call("PUT", &format!("{one}/cover"), "<svg/>", &boss).await.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(w.call("POST", &format!("{one}/episodes/recording"), r#"{"recording":"../x.mp3"}"#, &boss).await.status, StatusCode::BAD_REQUEST);
    let send = |name: &str| Call { headers: vec![("x-file-name", name.to_string()), ("content-length", "4".into())], ..boss.clone() };
    assert_eq!(w.call("POST", &format!("{one}/episodes"), "RIFF", &send("a.wav")).await.status, StatusCode::BAD_REQUEST);
    // This world has no process to keep the files with.
    assert_eq!(w.call("POST", &format!("{one}/episodes"), "RIFF", &send("a.mp3")).await.status, StatusCode::INTERNAL_SERVER_ERROR);

    let guid = "0123456789abcdef0123456789abcdef";
    let text = EpisodeText { title: "Uno".into(), description: String::new(), published_at: None };
    let episode = Episode { guid: guid.into(), ext: "mp3".into(), size: 1000, duration_ms: 1000, text };
    {
        let store = w.store.lock().unwrap();
        let id = store.podcast("uno", "noche").unwrap().unwrap().id;
        assert!(store.add_episode(id, &episode, T0).unwrap());
    }
    let page = "/podcasts/uno/noche";
    let public = ["/podcasts/uno".to_string(), page.to_string(), format!("{page}/feed.xml"), format!("{page}/{guid}.mp3"), "/listen/uno/podcasts/noche".to_string()];
    let head = |status| {
        let (w, public, guest) = (&w, &public, &guest);
        async move {
            for path in public {
                assert_eq!(w.call("HEAD", path, "", guest).await.status, status, "{path}");
            }
        }
    };
    head(StatusCode::NOT_FOUND).await;
    assert_eq!(w.call("GET", "/listen/uno/podcasts", "", &guest).await.body["podcasts"].as_array().unwrap().len(), 0);
    assert_eq!(w.call("GET", "/listen/uno/now", "", &guest).await.body["podcasts"], false);
    let edit = |at: i64| format!(r#"{{"title":"Dos","description":"x","published_at":{at}}}"#);
    let path = format!("{one}/episodes/{guid}");
    assert_eq!(w.call("PUT", &path, &edit(clock() + 60), &boss).await.status, StatusCode::NO_CONTENT);
    head(StatusCode::NOT_FOUND).await;
    advance(60);
    head(StatusCode::OK).await;
    let html = w.call("GET", page, "", &guest).await;
    assert!(html.raw.starts_with("<head><title>Noche · Uno</title>"), "{}", html.raw);
    assert!(html.raw.contains(&format!("type=\"application/rss+xml\" title=\"Noche\" href=\"{ORIGIN}{page}/feed.xml\"")), "{}", html.raw);
    assert_eq!((&html.headers["x-frame-options"], &html.headers["content-type"]), (&"DENY".parse().unwrap(), &"text/html; charset=utf-8".parse().unwrap()));
    assert_eq!(w.call("GET", "/podcasts/uno", "", &guest).await.raw, "<head><title>Podcasts · Uno</title></head>");
    for bad in ["/podcasts/dos", "/podcasts/Bad_Name", "/podcasts/uno/nope"] {
        let answer = w.call("GET", bad, "", &guest).await;
        assert_eq!((answer.status, answer.raw.as_str()), (StatusCode::NOT_FOUND, "<head><title>Podcasts</title></head>"), "{bad}");
    }
    assert_eq!(w.call("GET", "/podcasts.js", "", &guest).await.raw, "list()");
    assert_eq!(w.call("GET", "/listen/uno/now", "", &guest).await.body["podcasts"], true);
    let feed = w.call("GET", &public[2], "", &guest).await;
    assert!(feed.raw.contains(&format!("{ORIGIN}{page}/{guid}.mp3")), "{}", feed.raw);
    assert_eq!(feed.headers["content-type"], "application/rss+xml; charset=utf-8");
    let part = Call { headers: vec![("range", "bytes=10-19".into())], ..guest.clone() };
    let answer = w.call("HEAD", &public[3], "", &part).await;
    assert_eq!((answer.status, &answer.headers["content-range"]), (StatusCode::PARTIAL_CONTENT, &"bytes 10-19/1000".parse().unwrap()));
    let past = Call { headers: vec![("range", "bytes=1000-".into())], ..guest.clone() };
    assert_eq!(w.call("GET", &public[3], "", &past).await.status, StatusCode::RANGE_NOT_SATISFIABLE);
    for bad in ["/podcasts/uno/noche/../../x.mp3", "/podcasts/uno/noche/x.mp3", "/podcasts/uno/nope/feed.xml", "/podcasts/dos/noche/feed.xml", "/podcasts/uno/noche/cover"] {
        assert_eq!(w.call("GET", bad, "", &guest).await.status, StatusCode::NOT_FOUND, "{bad}");
    }
    assert_eq!(w.call("DELETE", one, "", &boss).await.status, StatusCode::CONFLICT, "it has an episode");
    assert_eq!(w.call("DELETE", &path, "", &boss).await.status, StatusCode::INTERNAL_SERVER_ERROR, "its audio cannot be deleted");
    assert_eq!(w.call("GET", one, "", &boss).await.body["episodes"].as_array().unwrap().len(), 1, "so it is still there");
    w.store.lock().unwrap().set_enabled("uno", false).unwrap();
    head(StatusCode::NOT_FOUND).await;
}

#[tokio::test]
async fn listeners_ask_for_songs_from_the_page_and_not_too_often() {
    let w = world("requests", 4, None);
    let guest = Call { headers: vec![("content-type", "application/json".into())], ..Call::default() };
    let (song, path) = (r#"{"id":1}"#, "/listen/uno/request");
    let other_page = Call { origin: Some("https://elsewhere.example"), ..guest.clone() };
    assert_eq!(w.call("POST", path, song, &other_page).await.status, StatusCode::FORBIDDEN);
    // Not running.
    assert_eq!(w.call("POST", path, song, &guest).await.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(w.call("GET", "/listen/uno/songs?q=mar", "", &guest).await.status, StatusCode::SERVICE_UNAVAILABLE);
    // Whoever is signed in may ask too; the page has no CSRF token of theirs.
    let (ana, _) = w.sign_in("ana", &Call::default()).await;
    let signed_in = Call { csrf: None, headers: guest.headers.clone(), ..ana };
    assert_eq!(w.call("POST", path, song, &signed_in).await.status, StatusCode::SERVICE_UNAVAILABLE);
    w.store.lock().unwrap().set_enabled("dos", false).unwrap();
    for path in ["/listen/dos/songs", "/listen/nope/songs", "/listen/Bad_Name/songs"] {
        assert_eq!(w.call("GET", path, "", &guest).await.status, StatusCode::NOT_FOUND, "{path}");
    }
    assert!(w.call("POST", path, &"x".repeat(2000), &guest).await.status.is_client_error());

    // One listener asking all the time is stopped; another is not.
    let mut last = StatusCode::OK;
    for _ in 0..40 {
        last = w.call("GET", "/listen/uno/songs?q=mar", "", &guest).await.status;
    }
    assert_eq!(last, StatusCode::TOO_MANY_REQUESTS);
    let other = Call { ip: Some("10.0.0.2"), ..guest.clone() };
    assert_eq!(w.call("GET", "/listen/uno/songs?q=mar", "", &other).await.status, StatusCode::SERVICE_UNAVAILABLE);
    advance(61);
    assert_eq!(w.call("GET", "/listen/uno/songs?q=mar", "", &guest).await.status, StatusCode::SERVICE_UNAVAILABLE);

    w.state.0.asking.songs.lock().unwrap().hit("uno 10.0.0.1", clock()).unwrap();
    assert_eq!(w.call("POST", path, song, &guest).await.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(w.call("POST", path, song, &other).await.status, StatusCode::SERVICE_UNAVAILABLE);
    advance(600);
    assert_eq!(w.call("POST", path, song, &guest).await.status, StatusCode::SERVICE_UNAVAILABLE);
}

type Socket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Open the live WebSocket of `uno`; the error is the HTTP status.
async fn go_live(at: SocketAddr, call: &Call, origin: &str) -> Result<Socket, u16> {
    use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Error};
    let mut request = format!("ws://{at}/api/stations/uno/dj/live").into_client_request().unwrap();
    request.headers_mut().insert("origin", origin.parse().unwrap());
    if !call.cookies.is_empty() {
        request.headers_mut().insert("cookie", call.cookies.join("; ").parse().unwrap());
    }
    match tokio_tungstenite::connect_async(request).await {
        Ok((socket, _)) => Ok(socket),
        Err(Error::Http(answer)) => Err(answer.status().as_u16()),
        Err(e) => panic!("{e}"),
    }
}

/// The next thing the server says: `live`, or why it ended.
async fn heard(socket: &mut Socket) -> String {
    use futures_util::StreamExt;
    let next = tokio::time::timeout(Duration::from_secs(5), socket.next()).await.expect("an answer");
    let said: serde_json::Value = serde_json::from_str(next.unwrap().unwrap().to_text().unwrap()).unwrap();
    said["why"].as_str().or(said["type"].as_str()).unwrap().to_string()
}

#[tokio::test]
async fn a_dj_goes_live_from_the_panel() {
    use futures_util::SinkExt;
    use tokio_tungstenite::tungstenite::Message;
    let mut w = world("webdj", 2, None);
    let (hub, stop) = w.with_djs();
    {
        let mut store = w.store.lock().unwrap();
        store.set_station_role("bob", "uno", "dj").unwrap();
        store.set_station_role("boss", "uno", "dj").unwrap();
    }
    let (ana, _) = w.sign_in("ana", &Call::default()).await;
    let (bob, _) = w.sign_in("bob", &Call::default()).await;
    let (boss, _) = w.sign_in("boss", &Call { ip: Some("10.0.0.2"), ..Call::default() }).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = listener.local_addr().unwrap();
    let app = router(w.state.clone()).into_make_service_with_connect_info::<SocketAddr>();
    let server = tokio::spawn(async move { axum::serve(listener, app).await });

    // Without a session, or from the page of another site, there is no WebSocket at all.
    assert_eq!(go_live(at, &Call::default(), ORIGIN).await.err(), Some(401));
    assert_eq!(go_live(at, &bob, "https://evil.example").await.err(), Some(403));
    // Ana may only look.
    assert_eq!(heard(&mut go_live(at, &ana, ORIGIN).await.unwrap()).await, "permission");
    assert!(hub.info("uno").is_none());

    // No DJ password is needed.
    let mut socket = go_live(at, &bob, ORIGIN).await.unwrap();
    assert_eq!(heard(&mut socket).await, "live");
    assert_eq!(hub.info("uno").unwrap().username, "bob");
    assert_eq!(heard(&mut go_live(at, &boss, ORIGIN).await.unwrap()).await, "busy");
    let relay = hub.relay("uno").unwrap();
    let mut reader = relay.reader().unwrap();
    let frame = [&[0xFF, 0xFB, 0x90, 0x00][..], &[7; 413]].concat();
    socket.send(Message::Binary(frame.clone().into())).await.unwrap();
    let passed = tokio::time::timeout(Duration::from_secs(5), reader.next()).await.unwrap().unwrap();
    assert_eq!(passed.as_ref(), frame);
    socket.send(Message::Text(r#"{"title":"Hello\nthere"}"#.into())).await.unwrap();
    socket.send(Message::Text("not json".into())).await.unwrap();
    for _ in 0..100 {
        if !relay.title().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(relay.title(), "Hellothere");

    // Signing out ends the show.
    assert_eq!(w.call("POST", "/api/logout", "", &bob).await.status, StatusCode::NO_CONTENT);
    assert_eq!(heard(&mut socket).await, "permission");
    assert!(hub.info("uno").is_none());

    // What is not MP3 goes nowhere, and the end of the server ends the show.
    let mut socket = go_live(at, &boss, ORIGIN).await.unwrap();
    assert_eq!(heard(&mut socket).await, "live");
    socket.send(Message::Binary(b"OggS and more".to_vec().into())).await.unwrap();
    assert_eq!(heard(&mut socket).await, "error");
    let mut socket = go_live(at, &boss, ORIGIN).await.unwrap();
    assert_eq!(heard(&mut socket).await, "live");
    stop.send(true).unwrap();
    assert_eq!(heard(&mut socket).await, "stopped");

    let audit = w.store.lock().unwrap().audit_page(&Default::default(), None, 50).unwrap();
    let whys: Vec<_> = audit.iter().filter_map(|l| l.detail["why"].as_str()).collect();
    assert_eq!(whys, ["RIARSCast stopped", "not MP3", "no longer allowed", "another DJ is live", "no DJ permission in this station"]);
    server.abort();
}

#[tokio::test]
async fn the_panel_too_keeps_to_the_times_of_each_dj() {
    let mut w = world("webdjtimes", 2, None);
    let (hub, _stop) = w.with_djs();
    w.store.lock().unwrap().set_station_role("bob", "uno", "dj").unwrap();
    let (root, _) = w.sign_in("root", &Call::default()).await;
    let (bob, _) = w.sign_in("bob", &Call::default()).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = listener.local_addr().unwrap();
    let app = router(w.state.clone()).into_make_service_with_connect_info::<SocketAddr>();
    let server = tokio::spawn(async move { axum::serve(listener, app).await });
    // T0 is a Wednesday, at 03:33 UTC.
    let times = |start: u32, end: u32| format!(r#"{{"zone":"UTC","djs":{{"bob":[{{"day":2,"start":{start},"end":{end}}}]}}}}"#);
    let path = "/api/stations/uno/dj/schedule";
    assert_eq!(w.call("PUT", path, &times(240, 300), &root).await.status, StatusCode::OK);
    assert_eq!(heard(&mut go_live(at, &bob, ORIGIN).await.unwrap()).await, "times");
    assert_eq!(w.call("PUT", path, &times(180, 240), &root).await.status, StatusCode::OK);
    let mut socket = go_live(at, &bob, ORIGIN).await.unwrap();
    assert_eq!(heard(&mut socket).await, "live");
    // Their time ends for good.
    assert_eq!(w.call("PUT", path, &times(0, 60), &root).await.status, StatusCode::OK);
    assert_eq!(heard(&mut socket).await, "times");
    assert!(hub.info("uno").is_none());
    server.abort();
}
