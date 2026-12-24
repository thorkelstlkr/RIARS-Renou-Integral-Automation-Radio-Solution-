//! The route Icecast calls when a source connects (URL authentication, docs/riarscast.md §3).
//!
//! `icecast.xml` has one default mount whose URL roles point here, with a secret in the
//! path. Icecast posts the mount, user and password of every source (`stream_auth`) and
//! of every title update (`metadata_auth`, where `mount` is the request URI); this
//! answers with the header `icecast-auth-user: 1` only when the mount is `/<slug>.mp3`
//! of an enabled station, the user is its slug and the password is its source password.
//! Anything else is refused, so the global source password, a wrong password or one
//! station's password on another station's mount never get in.

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Form, Router};

use crate::audit::{self, Action, Actor, Entry, Outcome};
use crate::icecast::{ACTION_METADATA, ACTION_SOURCE, AUTH_PATH_PREFIX};
use crate::paths::DataDir;
use crate::station::validate_slug;
use crate::store::streams::read_mount;
use crate::store::Store;

/// The header Icecast waits for (`auth_header` in icecast.xml).
const ACCEPT_HEADER: &str = "icecast-auth-user";

struct AuthState {
    data: DataDir,
    secret: String,
}

/// The auth route alone; nothing else is served on this listener.
pub fn router(data: DataDir, secret: String) -> Router {
    let state = Arc::new(AuthState { data, secret });
    Router::new()
        .route(&format!("{AUTH_PATH_PREFIX}{{secret}}"), post(handle))
        // Icecast sends a few short fields.
        .layer(DefaultBodyLimit::max(4096))
        .with_state(state)
}

/// Serve the auth route on `listener` until `shutdown` completes.
pub async fn serve(
    listener: tokio::net::TcpListener,
    data: DataDir,
    secret: String,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    axum::serve(listener, router(data, secret)).with_graceful_shutdown(shutdown).await
}

/// When the last call with a wrong secret was written to the audit log.
static LAST_BAD_SECRET: AtomicI64 = AtomicI64::new(0);

/// True for the first call of each minute, which then writes its line. Only that call
/// moves the clock, so a steady flood still gets a line every minute.
fn claim_minute(last_written: &AtomicI64, now: i64) -> bool {
    let last = last_written.load(Ordering::Relaxed);
    now - last >= 60 && last_written.compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed).is_ok()
}

async fn handle(
    State(state): State<Arc<AuthState>>,
    Path(secret): Path<String>,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    if !same(&secret, &state.secret) {
        log::warn!("Icecast auth: a call with a wrong secret was refused");
        // At most one line a minute: whoever calls with a wrong secret cannot fill the log.
        let now = crate::store::now_secs().unwrap_or(0);
        if !claim_minute(&LAST_BAD_SECRET, now) {
            return StatusCode::NOT_FOUND.into_response();
        }
        let data = state.data.clone();
        tokio::task::spawn_blocking(move || {
            if let Ok(store) = Store::open(&data.database().to_string_lossy()) {
                let entry = Entry::new(Actor::Icecast, Action::IcecastSecret, Outcome::Denied);
                audit::record(&store, &entry, now);
            }
        });
        return StatusCode::NOT_FOUND.into_response();
    }
    let field = |name: &str| form.get(name).map(String::as_str).unwrap_or("");
    let request = SourceAuth {
        action: field("action").to_string(),
        mount: field("mount").to_string(),
        user: field("user").to_string(),
        pass: field("pass").to_string(),
    };
    let ip = field("ip").to_string();
    let state = Arc::clone(&state);
    let decision = tokio::task::spawn_blocking(move || {
        let store = Store::open(&state.data.database().to_string_lossy())?;
        let decision = decide(&state.data, &store, &request);
        // Title updates come with every song: only their refusals are kept. The mount of
        // a refusal comes from the network, so only its path, never a query.
        let entry = match &decision {
            Ok(slug) if request.action == ACTION_SOURCE => Some(
                Entry::new(Actor::Icecast, Action::IcecastSource, Outcome::Ok)
                    .station(slug)
                    .detail(serde_json::json!({ "mount": request.mount })),
            ),
            Ok(_) => None,
            Err(why) => {
                let path = request.mount.split('?').next().unwrap_or("");
                Some(Entry::new(Actor::Icecast, Action::IcecastSource, Outcome::Denied).detail(serde_json::json!({ "mount": path, "why": why })))
            }
        };
        if let Some(entry) = entry {
            audit::record(&store, &entry, crate::store::now_secs().unwrap_or(0));
        }
        Ok::<_, String>(decision.map_err(|why| (request.mount, why)))
    })
    .await;
    match decision {
        Ok(Ok(Ok(slug))) => {
            log::info!("Icecast auth: source for {slug} accepted ({ip:?})");
            let mut response = StatusCode::OK.into_response();
            response
                .headers_mut()
                .insert(HeaderName::from_static(ACCEPT_HEADER), HeaderValue::from_static("1"));
            response
        }
        Ok(Ok(Err((mount, why)))) => {
            // The mount comes from the network: show it escaped, never the password.
            log::warn!("Icecast auth: source for {mount:?} refused ({ip:?}): {why}");
            StatusCode::OK.into_response()
        }
        Ok(Err(e)) => {
            log::error!("Icecast auth: cannot read the stations: {e}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
        Err(e) => {
            log::error!("Icecast auth: the check failed: {e}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// What Icecast sends about a source.
#[derive(Debug, Clone)]
pub struct SourceAuth {
    pub action: String,
    pub mount: String,
    pub user: String,
    pub pass: String,
}

/// The station's slug when the source may use the mount; otherwise why not.
pub fn decide(data: &DataDir, store: &Store, request: &SourceAuth) -> Result<String, &'static str> {
    let mount = match request.action.as_str() {
        ACTION_SOURCE => request.mount.clone(),
        ACTION_METADATA => metadata_mount(&request.mount).ok_or("not a title update of one mount")?,
        _ => return Err("not a source check"),
    };
    let (slug, kbps) = read_mount(&mount).ok_or("not a station mount")?;
    validate_slug(slug).map_err(|_| "not a station mount")?;
    let station = store.get(slug).map_err(|_| "cannot read the station")?.ok_or("no such station")?;
    if !station.enabled {
        return Err("station disabled");
    }
    if let Some(kbps) = kbps {
        if !store.bitrates(slug).map_err(|_| "cannot read the station")?.more.contains(&kbps) {
            return Err("not a stream of the station");
        }
    }
    // Check the password even when the user is wrong, so both take the same time.
    let password = data.station(slug).ok().and_then(|dir| dir.read_source_password());
    let password_ok = password.is_some_and(|p| same(&request.pass, &p));
    let user_ok = same(&request.user, slug);
    if !(password_ok && user_ok) {
        return Err("wrong user or password");
    }
    Ok(station.slug)
}

/// The mount a title update is for. For these, Icecast sends the request URI as
/// `mount`: it must be `/admin/metadata` with exactly one `mount` parameter.
fn metadata_mount(uri: &str) -> Option<String> {
    let (path, query) = uri.split_once('?')?;
    if path != "/admin/metadata" {
        return None;
    }
    let mut found = None;
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        // A key that does not decode is not `mount`, for Icecast either.
        if percent_decode(key).as_deref() == Some("mount") {
            if found.is_some() {
                return None;
            }
            found = Some(percent_decode(value)?);
        }
    }
    found
}

/// Decode `%XX` and `+`; `None` for a bad escape or text that is not UTF-8.
pub(crate) fn percent_decode(text: &str) -> Option<String> {
    String::from_utf8(riars_source::percent_bytes(text)?).ok()
}

/// Compare without stopping at the first difference (the length may show).
pub(crate) fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::station::NewStation;
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    struct Fixture {
        root: std::path::PathBuf,
        data: DataDir,
        pass_a: String,
        pass_b: String,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn fixture(name: &str) -> Fixture {
        let root = std::env::temp_dir().join(format!("riarscast-auth-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data = DataDir::open(&root).unwrap();
        let mut store = Store::open(&data.database().to_string_lossy()).unwrap();
        let mut passes = Vec::new();
        for slug in ["radio-a", "radio-b"] {
            let new = NewStation { slug: slug.into(), name: slug.into(), lang: "en".into() };
            store.add(&new, 10).unwrap();
            let dir = data.station(slug).unwrap();
            dir.create().unwrap();
            passes.push(dir.source_password().unwrap());
        }
        let pass_b = passes.pop().unwrap();
        let pass_a = passes.pop().unwrap();
        Fixture { root, data, pass_a, pass_b }
    }

    fn request(mount: &str, user: &str, pass: &str) -> SourceAuth {
        SourceAuth { action: "stream_auth".into(), mount: mount.into(), user: user.into(), pass: pass.into() }
    }

    fn check(f: &Fixture, r: &SourceAuth) -> Result<String, &'static str> {
        let store = Store::open(&f.data.database().to_string_lossy()).unwrap();
        decide(&f.data, &store, r)
    }

    #[test]
    fn a_flood_of_wrong_secrets_still_gets_one_line_a_minute() {
        let clock = AtomicI64::new(0);
        assert!(claim_minute(&clock, 1000));
        // A call every second: none written for a minute, then one.
        for now in 1001..1060 {
            assert!(!claim_minute(&clock, now), "{now}");
        }
        assert!(claim_minute(&clock, 1060));
        assert!(!claim_minute(&clock, 1061));
    }

    #[test]
    fn only_the_streams_an_administrator_chose_get_in() {
        let f = fixture("bitrates");
        let store = Store::open(&f.data.database().to_string_lossy()).unwrap();
        let light = request("/radio-a.64.mp3", "radio-a", &f.pass_a);
        assert!(check(&f, &light).is_err());
        store.set_bitrates("radio-a", &crate::store::streams::Bitrates { main: 128, more: vec![64], hls: false }).unwrap();
        assert_eq!(check(&f, &light).unwrap(), "radio-a");
        assert!(check(&f, &request("/radio-a.96.mp3", "radio-a", &f.pass_a)).is_err());
        assert!(check(&f, &request("/radio-b.64.mp3", "radio-b", &f.pass_b)).is_err());
        assert!(check(&f, &request("/radio-a.64.mp3", "radio-b", &f.pass_b)).is_err());
    }

    #[test]
    fn each_station_gets_in_with_its_own_password_only() {
        let f = fixture("own");
        assert_eq!(check(&f, &request("/radio-a.mp3", "radio-a", &f.pass_a)), Ok("radio-a".into()));
        assert_eq!(check(&f, &request("/radio-b.mp3", "radio-b", &f.pass_b)), Ok("radio-b".into()));
        assert!(check(&f, &request("/radio-b.mp3", "radio-a", &f.pass_a)).is_err());
        assert!(check(&f, &request("/radio-b.mp3", "radio-b", &f.pass_a)).is_err());
        assert!(check(&f, &request("/radio-a.mp3", "radio-a", "wrong")).is_err());
        assert!(check(&f, &request("/radio-a.mp3", "source", &f.pass_a)).is_err());
        assert!(check(&f, &request("/radio-a.mp3", "radio-a", "")).is_err());
    }

    #[test]
    fn odd_mounts_and_actions_are_refused() {
        let f = fixture("odd");
        for mount in ["/radio-a.mp3?x", "/radio-a.ogg", "radio-a.mp3", "/../radio-a.mp3", "/radio-c.mp3", "/RADIO-A.mp3", ""] {
            assert!(check(&f, &request(mount, "radio-a", &f.pass_a)).is_err(), "{mount}");
        }
        let mut r = request("/radio-a.mp3", "radio-a", &f.pass_a);
        r.action = "listener_add".into();
        assert!(check(&f, &r).is_err());
    }

    #[test]
    fn a_disabled_station_or_missing_password_is_refused() {
        let f = fixture("disabled");
        let store = Store::open(&f.data.database().to_string_lossy()).unwrap();
        store.set_enabled("radio-a", false).unwrap();
        assert_eq!(check(&f, &request("/radio-a.mp3", "radio-a", &f.pass_a)), Err("station disabled"));
        std::fs::remove_file(f.data.station("radio-b").unwrap().source_password_path()).unwrap();
        assert!(check(&f, &request("/radio-b.mp3", "radio-b", &f.pass_b)).is_err());
    }

    async fn post(f: &Fixture, secret: &str, body: String) -> Response {
        router(f.data.clone(), "s".repeat(64))
            .oneshot(
                Request::post(format!("{AUTH_PATH_PREFIX}{secret}"))
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn the_route_answers_with_the_header_only_when_accepted() {
        let f = fixture("route");
        let good = format!("action=stream_auth&mount=%2Fradio-a.mp3&user=radio-a&pass={}&ip=10.0.0.2", f.pass_a);
        let response = post(&f, &"s".repeat(64), good.clone()).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers().get(ACCEPT_HEADER).unwrap(), "1");

        let bad = format!("action=stream_auth&mount=%2Fradio-a.mp3&user=radio-a&pass={}", f.pass_b);
        let response = post(&f, &"s".repeat(64), bad).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert!(response.headers().get(ACCEPT_HEADER).is_none());

        let response = post(&f, &"t".repeat(64), good).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert!(response.headers().get(ACCEPT_HEADER).is_none());

        // The source that got in and the one that did not, never with a password.
        let store = Store::open(&f.data.database().to_string_lossy()).unwrap();
        let filter = crate::audit::AuditFilter { action: Some("icecast.source".into()), ..Default::default() };
        let lines = store.audit_page(&filter, None, 50).unwrap();
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!((lines[1].outcome.as_str(), lines[1].station.as_deref(), lines[1].actor.as_str()), ("ok", Some("radio-a"), "icecast"));
        assert_eq!(lines[0].outcome, "denied");
        assert_eq!(lines[0].detail["why"], "wrong user or password");
        let all = store.audit_page(&Default::default(), None, 50).unwrap();
        assert!(all.iter().all(|l| !l.detail.to_string().contains(&f.pass_a) && !l.detail.to_string().contains(&f.pass_b)));
    }

    #[tokio::test]
    async fn a_large_body_is_refused() {
        let f = fixture("large");
        let body = format!("action=stream_auth&mount=%2Fradio-a.mp3&user=radio-a&pass={}&x={}", f.pass_a, "a".repeat(8000));
        let response = post(&f, &"s".repeat(64), body).await;
        assert!(response.headers().get(ACCEPT_HEADER).is_none());
        assert_ne!(response.status(), StatusCode::OK);
    }

    fn title(uri: &str, user: &str, pass: &str) -> SourceAuth {
        SourceAuth { action: ACTION_METADATA.into(), mount: uri.into(), user: user.into(), pass: pass.into() }
    }

    #[test]
    fn title_updates_need_the_station_of_that_mount() {
        let f = fixture("title");
        let uri = "/admin/metadata?mount=%2Fradio-a.mp3&mode=updinfo&song=A+B";
        assert_eq!(check(&f, &title(uri, "radio-a", &f.pass_a)), Ok("radio-a".into()));
        assert_eq!(check(&f, &title("/admin/metadata?mode=updinfo&mount=/radio-a.mp3", "radio-a", &f.pass_a)), Ok("radio-a".into()));
        assert_eq!(check(&f, &title("/admin/metadata?mount=/radio-a.mp3&%FF=x&song=a", "radio-a", &f.pass_a)), Ok("radio-a".into()));
        assert!(check(&f, &title(uri, "radio-b", &f.pass_b)).is_err());
        assert!(check(&f, &title(uri, "radio-a", &f.pass_b)).is_err());
        for bad in [
            "/admin/metadata?mount=/radio-a.mp3&mount=/radio-b.mp3",
            "/admin/metadata?mo%75nt=/radio-b.mp3&mount=/radio-a.mp3",
            "/admin/metadata?song=x",
            "/admin/metadata",
            "/admin/killsource?mount=/radio-a.mp3",
            "/admin/metadata.json?mount=/radio-a.mp3",
            "/admin/metadata?mount=%2",
            "/admin/metadata?mount=/radio-a.mp3&mount=%2Fradio-b.mp3",
            "/admin/metadata?mount=%+2Fradio-a.mp3",
            "/radio-a.mp3",
        ] {
            assert!(check(&f, &title(bad, "radio-a", &f.pass_a)).is_err(), "{bad}");
        }
        // A source check never takes a URI.
        assert!(check(&f, &request(uri, "radio-a", &f.pass_a)).is_err());
    }

    #[test]
    fn percent_decoding_is_strict() {
        assert_eq!(percent_decode("%2Fa+b").as_deref(), Some("/a b"));
        assert_eq!(percent_decode("%+5"), None);
        assert_eq!(percent_decode("%4"), None);
        assert_eq!(percent_decode("%ff"), None);
    }

    #[test]
    fn same_compares_whole_strings() {
        assert!(same("abc", "abc"));
        assert!(!same("abc", "abd"));
        assert!(!same("abc", "ab"));
        assert!(same("", ""));
    }
}
