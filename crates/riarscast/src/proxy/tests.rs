//! The proxy against a fake station: an axum server on a free local port that records
//! what reaches it and answers what each test asks for.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::extract::ws::{Message as WsMessage, WebSocketUpgrade};
use axum::http::{HeaderMap, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use futures_util::{SinkExt, StreamExt};
use tower::ServiceExt;

use super::*;
use crate::accounts::users::NewUser;
use crate::station::NewStation;

#[derive(Default)]
struct Fake {
    /// (method, path and query, headers) of every HTTP request.
    seen: Vec<(String, String, HeaderMap)>,
    /// The body of the last one.
    body: String,
    /// Status, content type and body of the next answers.
    answer: Option<(u16, String, String)>,
    /// The query of every WebSocket request.
    ws_queries: Vec<String>,
    /// Messages the browser side managed to send to the station's WebSocket.
    ws_received: Vec<String>,
}

struct World {
    root: std::path::PathBuf,
    state: ProxyState,
    store: Arc<Mutex<Store>>,
    running: Running,
    fake: Arc<Mutex<Fake>>,
    fake_addr: SocketAddr,
    token: String,
    admin: CurrentUser,
    viewer: CurrentUser,
    outsider: CurrentUser,
}

fn user(store: &mut Store, name: &str, admin: bool) -> CurrentUser {
    let new = NewUser {
        username: name.into(),
        password_hash: "$argon2id$fake".into(),
        is_admin: admin,
        totp_secret: Some("GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ".into()),
        totp_step: 1,
        recovery_hashes: vec![],
    };
    let id = store.create_user(&new, 0).unwrap().id;
    let now = crate::store::now_secs().unwrap();
    let (_, session) = store.create_session(id, false, "c:test", false, now).unwrap();
    CurrentUser { id, username: name.into(), via: Via::Session(session.id_hash) }
}

async fn fake_http(axum::extract::State(fake): axum::extract::State<Arc<Mutex<Fake>>>, req: Request<Body>) -> Response {
    let path = req.uri().path_and_query().map(|p| p.to_string()).unwrap_or_default();
    let (parts, body) = req.into_parts();
    let body = axum::body::to_bytes(body, usize::MAX).await.unwrap_or_default();
    let mut fake = fake.lock().unwrap();
    fake.seen.push((parts.method.to_string(), path, parts.headers));
    fake.body = String::from_utf8_lossy(&body).into_owned();
    let (status, content_type, body) = fake.answer.clone().unwrap_or((200, "application/json".into(), "{\"ok\":true}".into()));
    let mut response = (StatusCode::from_u16(status).unwrap(), body).into_response();
    if content_type.is_empty() {
        response.headers_mut().remove("content-type");
    } else {
        response.headers_mut().insert("content-type", content_type.parse().unwrap());
    }
    response.headers_mut().insert("location", "http://169.254.169.254/".parse().unwrap());
    response.headers_mut().insert("set-cookie", "station=1".parse().unwrap());
    response
}

async fn fake_ws(axum::extract::State(fake): axum::extract::State<Arc<Mutex<Fake>>>, uri: axum::http::Uri, upgrade: WebSocketUpgrade) -> Response {
    fake.lock().unwrap().ws_queries.push(uri.query().unwrap_or("").to_string());
    upgrade.on_upgrade(move |mut socket| async move {
        let _ = socket.send(WsMessage::Text("hello".into())).await;
        let mut tick = tokio::time::interval(Duration::from_millis(50));
        loop {
            tokio::select! {
                message = socket.recv() => match message {
                    Some(Ok(WsMessage::Text(text))) => fake.lock().unwrap().ws_received.push(text.to_string()),
                    Some(Ok(_)) => {}
                    _ => break,
                },
                _ = tick.tick() => {
                    if socket.send(WsMessage::Text("tick".into())).await.is_err() {
                        break;
                    }
                }
            }
        }
    })
}

async fn world(name: &str, limits: Limits) -> World {
    let root = std::env::temp_dir().join(format!("riarscast-proxy-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let data = DataDir::open(&root).unwrap();
    let mut store = Store::open(&data.database().to_string_lossy()).unwrap();
    let admin = user(&mut store, "root", true);
    let viewer = user(&mut store, "ana", false);
    let outsider = user(&mut store, "bob", false);
    store.add(&NewStation { slug: "uno".into(), name: "Uno".into(), lang: "es".into() }, 10).unwrap();
    store.set_station_role("ana", "uno", "viewer").unwrap();
    let dir = data.station("uno").unwrap();
    dir.create().unwrap();
    let token = dir.new_token().unwrap();

    let fake = Arc::new(Mutex::new(Fake::default()));
    let app = axum::Router::new()
        .route("/ws/events", axum::routing::get(fake_ws))
        .fallback(fake_http)
        .with_state(Arc::clone(&fake));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let fake_addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let running = Running::default();
    running.set("uno", fake_addr);
    let store = Arc::new(Mutex::new(store));
    let state = ProxyState::new(Arc::clone(&store), data, running.clone(), limits);
    World { root, state, store, running, fake, fake_addr, token, admin, viewer, outsider }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl World {
    async fn call(&self, user: Option<&CurrentUser>, request: axum::http::request::Builder, body: Body) -> (StatusCode, HeaderMap, String) {
        let mut request = request.body(body).unwrap();
        if let Some(user) = user {
            request.extensions_mut().insert(user.clone());
        }
        let response = router(self.state.clone()).oneshot(request).await.unwrap();
        let (parts, body) = response.into_parts();
        let body = axum::body::to_bytes(body, usize::MAX).await.unwrap();
        (parts.status, parts.headers, String::from_utf8_lossy(&body).into_owned())
    }

    async fn get(&self, user: &CurrentUser, path: &str) -> (StatusCode, HeaderMap, String) {
        self.call(Some(user), Request::get(path), Body::empty()).await
    }

    async fn post(&self, user: &CurrentUser, path: &str) -> StatusCode {
        self.call(Some(user), Request::post(path).header("content-type", "application/json"), Body::from("{}")).await.0
    }

    fn seen(&self) -> usize {
        self.fake.lock().unwrap().seen.len()
    }

    fn answer(&self, status: u16, content_type: &str, body: &str) {
        self.fake.lock().unwrap().answer = Some((status, content_type.into(), body.into()));
    }
}

#[tokio::test]
async fn nobody_signed_in_gets_401() {
    let w = world("anon", Limits::default()).await;
    let (status, _, _) = w.call(None, Request::get("/api/stations/uno/v1/status"), Body::empty()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(w.seen(), 0);
}

#[tokio::test]
async fn a_user_without_a_role_cannot_tell_a_station_exists() {
    let w = world("outsider", Limits::default()).await;
    let existing = w.get(&w.outsider, "/api/stations/uno/v1/status").await;
    let missing = w.get(&w.outsider, "/api/stations/nope/v1/status").await;
    assert_eq!(existing.0, StatusCode::NOT_FOUND);
    assert_eq!((existing.0, existing.2), (missing.0, missing.2));
    assert_eq!(w.seen(), 0);
}

#[tokio::test]
async fn a_viewer_sees_but_does_not_touch() {
    let w = world("viewer", Limits::default()).await;
    let (status, headers, body) = w.get(&w.viewer, "/api/stations/uno/v1/status").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "{\"ok\":true}");
    assert_eq!(headers["x-content-type-options"], "nosniff");
    assert_eq!(headers["content-security-policy"], "default-src 'none'; sandbox");
    assert!(headers.get("set-cookie").is_none() && headers.get("location").is_none());
    assert_eq!(w.post(&w.viewer, "/api/stations/uno/v1/player/play").await, StatusCode::FORBIDDEN);
    assert_eq!(w.seen(), 1);
    // The API root with its trailing slash.
    assert_eq!(w.get(&w.viewer, "/api/stations/uno/v1/").await.0, StatusCode::OK);
    assert_eq!(w.fake.lock().unwrap().seen[1].1, "/api/v1/");
}

#[tokio::test]
async fn a_custom_role_gets_exactly_its_permissions() {
    let w = world("custom", Limits::default()).await;
    {
        let mut store = w.store.lock().unwrap();
        let perms = crate::authz::Perms::from_names(&["playback"]).unwrap();
        store.create_role("player", perms, 0).unwrap();
        store.set_station_role("ana", "uno", "player").unwrap();
    }
    assert_eq!(w.post(&w.viewer, "/api/stations/uno/v1/player/play").await, StatusCode::OK);
    assert_eq!(w.post(&w.viewer, "/api/stations/uno/v1/playlist/clear").await, StatusCode::FORBIDDEN);
    assert_eq!(w.get(&w.viewer, "/api/stations/uno/v1/status").await.0, StatusCode::OK, "view comes with every role");
}

#[tokio::test]
async fn hidden_and_unknown_routes_are_404_even_for_an_administrator() {
    let w = world("hidden", Limits::default()).await;
    for path in ["/api/stations/uno/v1/stream/start", "/api/stations/uno/v1/live/mic"] {
        assert_eq!(w.post(&w.admin, path).await, StatusCode::NOT_FOUND, "{path}");
    }
    for path in [
        "/api/stations/uno/v1/stream",
        "/api/stations/uno/v1/nothing",
        "/api/stations/uno/v1/%2e%2e/status",
        "/api/stations/uno/v1/playlist/tabs/x%2Fy",
        "/api/stations/uno/v1//status",
        "/api/stations/uno/v1/status/",
        "/api/stations/uno/v2/status",
        "/api/stations/UNO/v1/status",
    ] {
        assert_eq!(w.get(&w.admin, path).await.0, StatusCode::NOT_FOUND, "{path}");
    }
    assert_eq!(w.seen(), 0);
}

#[tokio::test]
async fn the_station_gets_its_token_and_nothing_of_the_user() {
    let w = world("headers", Limits::default()).await;
    let request = Request::get("/api/stations/uno/v1/library/query?q=a%20b&limit=5")
        .header("cookie", "riarscast_session=secret")
        .header("authorization", "Bearer user-supplied")
        .header("x-forwarded-for", "1.2.3.4")
        .header("x-custom", "1")
        .header("accept", "application/json");
    assert_eq!(w.call(Some(&w.admin), request, Body::empty()).await.0, StatusCode::OK);
    let fake = w.fake.lock().unwrap();
    let (method, path, headers) = &fake.seen[0];
    assert_eq!((method.as_str(), path.as_str()), ("GET", "/api/v1/library/query?q=a%20b&limit=5"));
    assert_eq!(headers["authorization"], format!("Bearer {}", w.token).as_str());
    assert_eq!(headers["accept"], "application/json");
    for name in ["cookie", "x-forwarded-for", "x-custom"] {
        assert!(headers.get(name).is_none(), "{name} reached the station");
    }
}

#[tokio::test]
async fn bodies_and_queries_are_limited() {
    let w = world("limits", Limits::default()).await;
    let big = vec![b'x'; MAX_BODY + 1];
    let declared = Request::post("/api/stations/uno/v1/playlist/add").header("content-length", big.len().to_string());
    assert_eq!(w.call(Some(&w.admin), declared, Body::from(big.clone())).await.0, StatusCode::PAYLOAD_TOO_LARGE);
    // Without a length: counted while read.
    let chunks: Vec<Result<Bytes, std::io::Error>> = big.chunks(64 * 1024).map(|c| Ok(Bytes::copy_from_slice(c))).collect();
    let undeclared = Request::post("/api/stations/uno/v1/playlist/add");
    assert_eq!(
        w.call(Some(&w.admin), undeclared, Body::from_stream(futures_util::stream::iter(chunks))).await.0,
        StatusCode::PAYLOAD_TOO_LARGE
    );
    let long_query = format!("/api/stations/uno/v1/library/query?q={}", "a".repeat(MAX_QUERY + 1));
    assert_eq!(w.get(&w.admin, &long_query).await.0, StatusCode::URI_TOO_LONG);
    assert_eq!(w.seen(), 0);
}

#[tokio::test]
async fn a_stopped_or_disabled_station_is_503() {
    let w = world("stopped", Limits::default()).await;
    w.running.remove("uno");
    assert_eq!(w.get(&w.admin, "/api/stations/uno/v1/status").await.0, StatusCode::SERVICE_UNAVAILABLE);
    w.running.set("uno", w.fake_addr);
    w.store.lock().unwrap().set_enabled("uno", false).unwrap();
    assert_eq!(w.get(&w.admin, "/api/stations/uno/v1/status").await.0, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(w.seen(), 0);
}

#[tokio::test]
async fn only_plain_data_comes_back() {
    let w = world("answers", Limits::default()).await;
    w.answer(302, "application/json", "{}");
    assert_eq!(w.get(&w.admin, "/api/stations/uno/v1/status").await.0, StatusCode::BAD_GATEWAY);
    assert_eq!(w.seen(), 1, "a redirect is never followed");
    w.answer(401, "application/json", "{}");
    assert_eq!(w.get(&w.admin, "/api/stations/uno/v1/status").await.0, StatusCode::BAD_GATEWAY);
    for bad in ["text/html", "text/html; charset=utf-8", "image/svg+xml", ""] {
        w.answer(200, bad, "<script>alert(1)</script>");
        assert_eq!(w.get(&w.admin, "/api/stations/uno/v1/status").await.0, StatusCode::BAD_GATEWAY, "{bad:?}");
    }
    w.answer(204, "", "");
    assert_eq!(w.get(&w.admin, "/api/stations/uno/v1/status").await.0, StatusCode::NO_CONTENT);
    w.answer(400, "application/json; charset=utf-8", "{\"error\":\"x\"}");
    let (status, _, body) = w.get(&w.admin, "/api/stations/uno/v1/status").await;
    assert_eq!((status, body.as_str()), (StatusCode::BAD_REQUEST, "{\"error\":\"x\"}"));
    w.answer(200, "text/csv", "a,b\n");
    let (status, headers, _) = w.get(&w.admin, "/api/stations/uno/v1/automation/log.csv").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers["content-disposition"], "attachment; filename=\"log.csv\"");
}

#[tokio::test]
async fn too_many_at_once_is_503() {
    let w = world("busy", Limits { requests_per_user: 0, ..Limits::default() }).await;
    assert_eq!(w.get(&w.admin, "/api/stations/uno/v1/status").await.0, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(w.seen(), 0);
}

#[tokio::test]
async fn closing_the_connection_does_not_free_its_slot() {
    let w = world("hang", Limits { requests_per_user: 1, ..Limits::default() }).await;
    // A station that takes the request and does not answer.
    let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    w.running.set("uno", silent.local_addr().unwrap());
    let path = "/api/stations/uno/v1/status";
    assert!(tokio::time::timeout(Duration::from_millis(300), w.get(&w.admin, path)).await.is_err());
    assert_eq!(w.state.counts().requests, 1);
    assert_eq!(w.get(&w.admin, path).await.0, StatusCode::SERVICE_UNAVAILABLE);
    // The station gives up: the slot comes back.
    drop(silent.accept().await.unwrap());
    for _ in 0..100 {
        if w.state.counts().requests == 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the slot never came back");
}

#[tokio::test]
async fn slots_are_given_back() {
    let w = world("slots", Limits { requests_per_user: 1, ..Limits::default() }).await;
    for _ in 0..3 {
        assert_eq!(w.get(&w.admin, "/api/stations/uno/v1/status").await.0, StatusCode::OK);
    }
    assert_eq!(w.state.counts().requests, 0);
}

type Socket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// The proxy on a real port, with `user` signed in for every request.
async fn serve_proxy(w: &World, user: &CurrentUser) -> SocketAddr {
    let app = router(w.state.clone()).layer(axum::Extension(user.clone()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    addr
}

async fn open(addr: SocketAddr, path: &str) -> Result<Socket, tungstenite::Error> {
    tokio_tungstenite::connect_async(format!("ws://{addr}{path}")).await.map(|(socket, _)| socket)
}

async fn next_text(socket: &mut Socket) -> Option<String> {
    loop {
        match tokio::time::timeout(Duration::from_secs(5), socket.next()).await.ok()?? {
            Ok(tungstenite::Message::Text(text)) => return Some(text.to_string()),
            Ok(tungstenite::Message::Close(_)) | Err(_) => return None,
            Ok(_) => {}
        }
    }
}

#[tokio::test]
async fn events_flow_one_way_and_stop_when_the_role_goes() {
    let w = world("ws", Limits { recheck: Duration::from_millis(200), ..Limits::default() }).await;
    let addr = serve_proxy(&w, &w.viewer).await;
    let mut socket = open(addr, "/api/stations/uno/ws/events?token=x").await.unwrap();
    assert_eq!(next_text(&mut socket).await.as_deref(), Some("hello"));
    socket.send(tungstenite::Message::Text("play".into())).await.unwrap();
    assert_eq!(next_text(&mut socket).await.as_deref(), Some("tick"));
    assert_eq!(next_text(&mut socket).await.as_deref(), Some("tick"));
    assert!(w.fake.lock().unwrap().ws_received.is_empty(), "the browser reached the station");

    let mut consoles = Vec::new();
    for query in ["?token=x&console=1", "?console=11", "?console=1%26x"] {
        consoles.push(open(addr, &format!("/api/stations/uno/ws/events{query}")).await.unwrap());
    }
    assert_eq!(w.fake.lock().unwrap().ws_queries, ["", "console=1", "", ""], "only `console=1` is passed on");
    drop(consoles);

    w.store.lock().unwrap().remove_station_role("ana", "uno").unwrap();
    let closed = tokio::time::timeout(Duration::from_secs(5), async {
        while next_text(&mut socket).await.is_some() {}
    })
    .await;
    assert!(closed.is_ok(), "the socket stayed open after the role was removed");
    assert_eq!(w.seen(), 0, "no plain HTTP request for the events");
}

#[tokio::test]
async fn events_need_access_and_respect_the_socket_limit() {
    let w = world("ws-limits", Limits { sockets_per_user: 1, ..Limits::default() }).await;
    let outsider = serve_proxy(&w, &w.outsider).await;
    match open(outsider, "/api/stations/uno/ws/events").await {
        Err(tungstenite::Error::Http(response)) => assert_eq!(response.status(), StatusCode::NOT_FOUND),
        other => panic!("expected 404, got {:?}", other.map(|_| ())),
    }
    let viewer = serve_proxy(&w, &w.viewer).await;
    let mut first = open(viewer, "/api/stations/uno/ws/events").await.unwrap();
    assert_eq!(next_text(&mut first).await.as_deref(), Some("hello"));
    match open(viewer, "/api/stations/uno/ws/events").await {
        Err(tungstenite::Error::Http(response)) => assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE),
        other => panic!("expected 503, got {:?}", other.map(|_| ())),
    }
    drop(first);
}

#[tokio::test(flavor = "multi_thread")]
async fn changes_and_refusals_reach_the_audit_log_and_reads_do_not() {
    let w = world("audit", Limits::default()).await;
    assert_eq!(w.get(&w.admin, "/api/stations/uno/v1/status").await.0, StatusCode::OK);
    assert_eq!(w.post(&w.admin, "/api/stations/uno/v1/player/play?secret=no").await, StatusCode::OK);
    assert_eq!(w.post(&w.viewer, "/api/stations/uno/v1/player/play").await, StatusCode::FORBIDDEN);
    // A search is a read, whatever its method.
    assert_eq!(w.post(&w.viewer, "/api/stations/uno/v1/library/search").await, StatusCode::OK);
    // A station that answers with a redirect is a 502 to the browser, and so in the log.
    w.answer(302, "application/json", "{}");
    assert_eq!(w.post(&w.admin, "/api/stations/uno/v1/player/stop").await, StatusCode::BAD_GATEWAY);

    // The lines are written after the answers, on other threads.
    let mut lines = Vec::new();
    for _ in 0..100 {
        lines = w.store.lock().unwrap().audit_page(&crate::audit::AuditFilter::default(), None, 50).unwrap();
        if lines.len() >= 3 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(lines.len(), 3, "{lines:?}");
    let by = |action: &str, actor: &str| lines.iter().filter(|l| l.action == action && l.actor == actor).cloned().collect::<Vec<_>>();
    let changes = by("proxy.change", "root");
    assert_eq!(changes.len(), 2);
    let play = changes.iter().find(|l| l.detail["path"] == "/api/v1/player/play").unwrap();
    assert_eq!((play.outcome.as_str(), play.detail["status"].as_i64()), ("ok", Some(200)));
    assert_eq!(play.station.as_deref(), Some("uno"));
    let stop = changes.iter().find(|l| l.detail["path"] == "/api/v1/player/stop").unwrap();
    assert_eq!((stop.outcome.as_str(), stop.detail["status"].as_i64()), ("failed", Some(502)));
    let denied = by("proxy.denied", "ana");
    assert_eq!(denied.len(), 1);
    assert_eq!(denied[0].detail, serde_json::json!({ "method": "POST", "path": "/api/v1/player/play" }));
    // The query string is never kept.
    assert!(lines.iter().all(|l| !l.detail.to_string().contains("secret")));
}

#[tokio::test]
async fn revoking_a_key_closes_its_events() {
    let w = world("key-events", Limits { recheck: Duration::from_millis(100), ..Limits::default() }).await;
    let caller = {
        let store = w.store.lock().unwrap();
        let Via::Session(session) = &w.admin.via else { panic!() };
        let now = crate::store::now_secs().unwrap();
        let made = store.new_api_key(w.admin.id, session, "k", 1, &["uno".into()], now).unwrap();
        let crate::accounts::keys::NewKey::Done { secret, .. } = made else { panic!("{made:?}") };
        store.api_key_user(&secret, now).unwrap().unwrap().0
    };
    let addr = serve_proxy(&w, &caller).await;
    let (mut socket, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/api/stations/uno/ws/events")).await.unwrap();
    assert!(matches!(socket.next().await, Some(Ok(tungstenite::Message::Text(_)))));
    w.store.lock().unwrap().revoke_api_keys(w.admin.id).unwrap();
    let closed = tokio::time::timeout(Duration::from_secs(5), async { while let Some(Ok(tungstenite::Message::Text(_))) = socket.next().await {} }).await;
    assert!(closed.is_ok());
}

const MCP: &str = "/api/stations/uno/mcp";

impl World {
    /// `user` with an API key for the station.
    fn with_key(&self, user: &CurrentUser) -> CurrentUser {
        let store = self.store.lock().unwrap();
        let now = crate::store::now_secs().unwrap();
        // A new session: getting a role closed the first one.
        let (_, session) = store.create_session(user.id, false, "c:test", false, now).unwrap();
        let made = store.new_api_key(user.id, &session.id_hash, "agent", 1, &["uno".into()], now).unwrap();
        let crate::accounts::keys::NewKey::Done { secret, .. } = made else { panic!("{made:?}") };
        store.api_key_user(&secret, now).unwrap().unwrap().0
    }

    async fn mcp(&self, user: &CurrentUser, message: serde_json::Value) -> (StatusCode, serde_json::Value) {
        let (status, _, body) = self.call(Some(user), Request::post(MCP), Body::from(message.to_string())).await;
        (status, serde_json::from_str(&body).unwrap_or_default())
    }

    async fn tool(&self, user: &CurrentUser, name: &str) -> (StatusCode, serde_json::Value) {
        self.mcp(user, serde_json::json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": name, "arguments": { "a": 1 } } })).await
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_uses_only_the_tools_of_its_user() {
    let w = world("mcp", Limits::default()).await;
    let (viewer, admin) = (w.with_key(&w.viewer), w.with_key(&w.admin));

    // The list loses what the user may not use, and what nobody may.
    let tools = ["get_status", "play", "list_advertisers", "stream_stop", "made_up"].map(|name| serde_json::json!({ "name": name }));
    let list = serde_json::json!({ "jsonrpc": "2.0", "id": 1, "result": { "tools": tools } }).to_string();
    w.answer(200, "application/json", &list);
    let ask = serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
    let names = |v: &serde_json::Value| v["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(names(&w.mcp(&viewer, ask.clone()).await.1), ["get_status"]);
    assert_eq!(names(&w.mcp(&admin, ask).await.1), ["get_status", "play", "list_advertisers"]);

    // A tool the user may use goes through, with the station's key and not the user's.
    w.answer(200, "application/json", r#"{"jsonrpc":"2.0","id":7,"result":{"content":[]}}"#);
    let (status, body) = w.tool(&viewer, "get_status").await;
    assert_eq!((status, body["id"].as_i64()), (StatusCode::OK, Some(7)));
    {
        let fake = w.fake.lock().unwrap();
        let (method, path, headers) = fake.seen.last().unwrap();
        assert_eq!((method.as_str(), path.as_str()), ("POST", "/mcp"));
        assert_eq!(headers["authorization"], format!("Bearer {}", w.token).as_str());
        let sent: serde_json::Value = serde_json::from_str(&fake.body).unwrap();
        assert_eq!(sent["params"], serde_json::json!({ "name": "get_status", "arguments": { "a": 1 } }));
    }

    // One they may not, one hidden and one made up never reach the station.
    let before = w.seen();
    let (status, body) = w.tool(&viewer, "play").await;
    assert_eq!((status, body["result"]["isError"].as_bool()), (StatusCode::OK, Some(true)));
    for name in ["stream_stop", "made_up", ""] {
        assert_eq!(w.tool(&admin, name).await.1["error"]["code"], -32602, "{name}");
    }
    // The name written twice: only the one checked is the one used, and here it is refused.
    let twice = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"get_status","name":"play"}}"#;
    let (_, _, body) = w.call(Some(&viewer), Request::post(MCP), Body::from(twice)).await;
    assert!(body.contains("isError"), "{body}");
    // Methods this server does not know, a ping and a notification stay here too.
    let method = |method: &str| serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": method });
    assert_eq!(w.mcp(&admin, method("resources/list")).await.1["error"]["code"], -32601);
    assert_eq!(w.mcp(&admin, method("ping")).await.1["result"], serde_json::json!({}));
    assert_eq!(w.mcp(&admin, serde_json::json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).await.0, StatusCode::ACCEPTED);
    assert_eq!(w.mcp(&admin, serde_json::json!([method("tools/list")])).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(w.seen(), before);

    // An answer to something else is no answer.
    assert_eq!(w.mcp(&admin, method("initialize")).await.0, StatusCode::BAD_GATEWAY);
}

#[tokio::test]
async fn an_agent_needs_a_key_of_the_station() {
    let w = world("mcp-key", Limits::default()).await;
    let call = |user: Option<CurrentUser>, request: axum::http::request::Builder| {
        let w = &w;
        async move { w.call(user.as_ref(), request, Body::from("{}")).await }
    };
    let (status, headers, _) = call(None, Request::post(MCP)).await;
    assert_eq!((status, headers["www-authenticate"].to_str().unwrap()), (StatusCode::UNAUTHORIZED, "Bearer"));
    // A session is not enough, not even an administrator's.
    assert_eq!(call(Some(w.admin.clone()), Request::post(MCP)).await.0, StatusCode::FORBIDDEN);
    // Someone with no role there, and a station that does not exist, look the same.
    let outsider = CurrentUser { via: Via::Key { id: 99, name: "x".into() }, ..w.outsider.clone() };
    let admin = w.with_key(&w.admin);
    assert_eq!(call(Some(outsider), Request::post(MCP)).await.0, StatusCode::NOT_FOUND);
    assert_eq!(call(Some(admin.clone()), Request::post("/api/stations/dos/mcp")).await.0, StatusCode::NOT_FOUND);
    assert_eq!(call(Some(admin.clone()), Request::get(MCP)).await.0, StatusCode::METHOD_NOT_ALLOWED);
    let old = Request::post(MCP).header("mcp-protocol-version", "1999-01-01");
    assert_eq!(call(Some(admin.clone()), old).await.0, StatusCode::BAD_REQUEST);
    w.running.remove("uno");
    assert_eq!(w.tool(&admin, "get_status").await.0, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(w.seen(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_an_agent_changes_is_in_the_audit_log() {
    let w = world("mcp-audit", Limits::default()).await;
    let (viewer, admin) = (w.with_key(&w.viewer), w.with_key(&w.admin));
    w.answer(200, "application/json", r#"{"jsonrpc":"2.0","id":7,"result":{"content":[]}}"#);
    w.tool(&admin, "get_status").await;
    w.tool(&admin, "play").await;
    w.answer(200, "application/json", r#"{"jsonrpc":"2.0","id":7,"result":{"content":[],"isError":true}}"#);
    w.tool(&admin, "stop").await;
    w.tool(&viewer, "pause").await;
    let mut lines = Vec::new();
    for _ in 0..100 {
        lines = w.store.lock().unwrap().audit_page(&crate::audit::AuditFilter::default(), None, 50).unwrap();
        lines.retain(|l| l.action.starts_with("proxy."));
        if lines.len() >= 3 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let mut found: Vec<_> = lines.iter().map(|l| (l.detail["path"].as_str().unwrap(), l.action.as_str(), l.outcome.as_str())).collect();
    found.sort();
    assert_eq!(found, [("pause", "proxy.denied", "denied"), ("play", "proxy.change", "ok"), ("stop", "proxy.change", "failed")]);
    assert!(lines.iter().all(|l| l.detail["method"] == "MCP" && l.detail["key"].is_string()));
}
