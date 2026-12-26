mod analysis_routes;
mod automation_routes;
mod console;
mod console_routes;
mod folder_routes;
mod dj_routes;
mod live_routes;
mod metadata_routes;
mod rds_routes;
mod recording_routes;
mod request_routes;
mod tab_routes;
pub mod routes;
pub mod ws;

use std::sync::{Arc, Mutex};

use axum::extract::{Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use riars_core::{AudioEngine, MediaLibrary, Scheduler};
use tower_http::cors::{AllowOrigin, Any, CorsLayer};

/// The parts are shared (`Arc`), so `riars-server` can hand the MCP tools of a remote
/// server the very same engine, library and services.
pub struct AppState {
    pub engine: Arc<Mutex<AudioEngine>>,
    pub library: Arc<Mutex<MediaLibrary>>,
    pub scheduler: Arc<Mutex<Scheduler>>,
    /// Where the schedule is saved after every change.
    pub schedule_path: std::path::PathBuf,
    /// Every request must carry it as `Authorization: Bearer <token>`
    /// (or `?token=` on the WebSocket, where browsers cannot set headers).
    pub api_token: String,
    /// Icecast streaming; `None` without a sound card (nothing to stream).
    pub stream: Option<Arc<riars_stream::StreamService>>,
    /// More streams of the same sound, for whoever started this server with
    /// `--stream-outputs` (RIARSCast); otherwise their routes answer 404.
    pub outputs: Option<riars_stream::outputs::Outputs>,
    /// Records what goes on air (`riars_stream::record`); `None` on a remote server, where
    /// RIARSCast keeps each station's files within its quota, and without audio output.
    pub recorder: Option<Arc<riars_stream::record::Recorder>>,
    /// Receives a remote DJ; `None` in tests.
    pub dj: Option<riars_stream::receive::DjInputService>,
    /// RDS texts for external encoders, following what is on air.
    pub rds: Arc<riars_rds::RdsService>,
    /// Saves playlist, position, volume, crossfade and streaming for restarts.
    pub session: Arc<Mutex<riars_core::session::SessionSaver>>,
    /// Long-term automation: playlist generator and proof-of-play log.
    pub automation: Arc<Mutex<riars_core::automation::Automation>>,
    /// Automation events (JSON with `"type": "automation"`) for WebSocket clients.
    pub automation_events: tokio::sync::broadcast::Sender<String>,
    #[cfg(not(test))]
    pub analysis: Arc<riars_core::analysis::BatchAnalyzer>,
}

impl AppState {
    pub fn analysis(&self) -> &riars_core::analysis::BatchAnalyzer {
        #[cfg(not(test))]
        {
            &self.analysis
        }
        #[cfg(test)]
        {
            test_analyzer()
        }
    }
}

#[cfg(test)]
pub(crate) fn test_analyzer() -> &'static riars_core::analysis::BatchAnalyzer {
    static ANALYZER: std::sync::OnceLock<riars_core::analysis::BatchAnalyzer> =
        std::sync::OnceLock::new();
    ANALYZER.get_or_init(riars_core::analysis::BatchAnalyzer::new)
}

pub fn create_router(state: Arc<AppState>) -> Router {
    create_router_with(state, false)
}

/// Routes that need hardware at the station: the sound cards, the monitor, the
/// microphone and the FM stereo encoder's cards. A remote server answers 404, as if
/// they did not exist. Paths are compared exactly: the router does not match other
/// spellings either. The layer sits on the outer router, which sees the full path.
/// A new route for a device must be added here (the test lists them).
pub const LOCAL_ONLY_ROUTES: &[&str] = &[
    "/api/v1/audio/devices",
    "/api/v1/player/monitor-mute",
    "/api/v1/live/mic",
    "/api/v1/live/mic/config",
    "/api/v1/live/mic/devices",
    "/api/v1/rds/mpx/devices",
    // Not a device, but RIARSCast has uploads of its own, with a quota per station.
    "/api/v1/library/upload",
    // Not a device either: recordings would fill the station's disk past its quota.
    "/api/v1/recording",
];

/// The router; with `remote_profile` (`riars-server --remote-profile`) without the
/// routes in `LOCAL_ONLY_ROUTES`.
pub fn create_router_with(state: Arc<AppState>, remote_profile: bool) -> Router {
    build_router(state, remote_profile, None)
}

/// The router with the routes of `extra` beside the API's, behind the same token.
fn build_router(state: Arc<AppState>, remote_profile: bool, extra: Option<Router>) -> Router {
    let mut router = Router::new()
        .nest("/api/v1", routes::api_routes())
        .nest("/ws", ws::ws_routes());
    if let Some(extra) = extra {
        router = router.merge(extra.with_state(()));
    }
    if remote_profile {
        router = router
            .layer(axum::Extension(RemoteProfile))
            .layer(middleware::from_fn(hide_local_only));
    }
    let router = router
        .layer(middleware::from_fn_with_state(Arc::clone(&state), require_token))
        // Added after the auth layer: the pages themselves are public, everything they
        // do goes through the API with the token.
        .route("/simple", axum::routing::get(panel));
    let router = if console::available() {
        console::routes(router)
    } else {
        router.route("/", axum::routing::get(panel))
    };
    router.with_state(state)
}

/// The simple panel: one static page for phones and slow links, at `/simple`, and at `/`
/// in a build without the console (`console.rs`).
const PANEL_HTML: &str = include_str!("panel.html");

macro_rules! panel_locales {
    ($($code:literal),* $(,)?) => {
        &[$(($code, include_str!(concat!("panel-locales/", $code, ".json")))),*]
    };
}

/// The panel's texts, one file per language of `riars_core::SUPPORTED_LANGUAGES`.
const PANEL_LOCALES: &[(&str, &str)] = panel_locales![
    "id", "ms", "bg", "ca", "cs", "da", "de", "el", "en", "es", "fr", "hr", "it", "lv", "lt", "hu", "nl", "nb", "pl",
    "pt", "pt-BR", "ru", "ro", "sk", "sl", "sr", "fi", "sv", "vi", "tr", "uk", "zh-CN", "zh-TW", "ja", "ko", "th", "he",
    "ar", "fa",
];

/// The page with every language's texts in place of its `/*LOCALES*/{}`.
fn panel_html() -> &'static str {
    static PAGE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    PAGE.get_or_init(|| {
        let mut all = serde_json::Map::new();
        for (code, text) in PANEL_LOCALES {
            // A broken file is caught by the tests; here it only loses its texts.
            let table = serde_json::from_str(text).unwrap_or_else(|_| serde_json::Value::Object(Default::default()));
            all.insert((*code).to_string(), table);
        }
        // Inside <script>, "</script" or "<!--" in a text would change how the page is
        // parsed. "<" only occurs inside JSON strings, where "\u003c" means the same.
        let json = serde_json::Value::Object(all)
            .to_string()
            .replace('<', "\\u003c")
            .replace('\u{2028}', "\\u2028")
            .replace('\u{2029}', "\\u2029");
        PANEL_HTML.replacen("/*LOCALES*/{}", &json, 1)
    })
}

async fn panel() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CONTENT_SECURITY_POLICY, "default-src 'self'; img-src 'self' data:; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self' ws: wss:; frame-ancestors 'none'"),
            (header::X_FRAME_OPTIONS, "DENY"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        panel_html(),
    )
        .into_response()
}

/// Present (as a request extension) on a remote server, where RIARSCast or another
/// supervisor manages the stream: scheduled events may not start or stop it.
#[derive(Clone, Copy)]
pub struct RemoteProfile;

async fn hide_local_only(req: Request, next: Next) -> Response {
    if LOCAL_ONLY_ROUTES.contains(&req.uri().path()) {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "Not available on a remote server" })),
        )
            .into_response();
    }
    next.run(req).await
}

async fn require_token(State(state): State<Arc<AppState>>, req: Request, next: Next) -> Response {
    let bearer = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    // Query tokens end up in logs and history, so only the WebSocket accepts them.
    let query = if req.uri().path().starts_with("/ws") {
        req.uri()
            .query()
            .and_then(|q| q.split('&').find_map(|kv| kv.strip_prefix("token=")))
    } else {
        None
    };
    let valid = bearer
        .or(query)
        .is_some_and(|token| constant_time_eq(token.as_bytes(), state.api_token.as_bytes()));
    if valid {
        next.run(req).await
    } else {
        (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "error": "Missing or invalid API token" })),
        )
            .into_response()
    }
}

/// Compare without exiting early, so response time does not reveal how much matched.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Serve the API on `addr`. The panel is served from the same origin, so browsers
/// from other origins get no CORS access unless listed in `cors_origins`.
/// `remote_profile` hides the routes that need hardware (`create_router_with`). `extra`
/// is served beside the API and asks for the same token: the MCP of a remote server.
pub async fn serve(
    state: Arc<AppState>,
    addr: std::net::SocketAddr,
    cors_origins: &[String],
    remote_profile: bool,
    extra: Option<Router>,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut app = build_router(Arc::clone(&state), remote_profile, extra);
    if !cors_origins.is_empty() {
        let origins = cors_origins
            .iter()
            .map(|o| o.parse::<header::HeaderValue>())
            .collect::<Result<Vec<_>, _>>()?;
        // Outermost, so CORS preflight requests are answered without a token.
        app = app.layer(
            CorsLayer::new()
                .allow_origin(AllowOrigin::list(origins))
                .allow_methods(Any)
                .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE]),
        );
    }
    log::info!("RIARS API server listening on {addr}");
    let control_stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let control = tokio::spawn(auto_advance(Arc::clone(&state), Arc::clone(&control_stop)));
    let scheduler_state = Arc::clone(&state);
    std::thread::Builder::new()
        .name("riars-scheduler".into())
        .spawn(move || run_scheduler(&scheduler_state))?;
    let analysis_state = Arc::clone(&state);
    std::thread::Builder::new().name("riars-new-tracks".into()).spawn(move || {
        let library = analysis_routes::ApiLibrary(Arc::downgrade(&analysis_state));
        riars_core::analysis::auto_analysis_loop(Arc::new(library), analysis_state.analysis())
    })?;
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let stopping = Arc::new(tokio::sync::Notify::new());
    let signal = Arc::clone(&stopping);
    let server = axum::serve(listener, app).with_graceful_shutdown(async move {
        shutdown_signal().await;
        log::info!("Stopping: finishing open requests and saving the session");
        signal.notify_one();
    });
    // A long request must not hold the stop forever: give open requests a little time.
    // (Requests still running after that may change the engine; the save below takes
    // the state as it is then.)
    let result = tokio::select! {
        result = server => result,
        _ = async {
            stopping.notified().await;
            tokio::time::sleep(SHUTDOWN_GRACE).await;
        } => {
            log::warn!("Requests still open after {} s; stopping anyway", SHUTDOWN_GRACE.as_secs());
            Ok(())
        }
    };
    // The control loop saves the session too: stop it first, so the save below is the last.
    control_stop.store(true, std::sync::atomic::Ordering::SeqCst);
    if tokio::time::timeout(SHUTDOWN_GRACE, control).await.is_err() {
        log::warn!("The control loop did not stop in {} s", SHUTDOWN_GRACE.as_secs());
    }
    match state.session.lock() {
        Ok(mut saver) => saver.force_next(),
        Err(_) => log::warn!("Session saver lock poisoned; the last save may be skipped"),
    }
    save_session(&state).await;
    log::info!("Session saved; stopped");
    result.map_err(Into::into)
}

/// How long open connections may take to finish once a stop was asked for.
const SHUTDOWN_GRACE: std::time::Duration = std::time::Duration::from_secs(3);

/// Ctrl+C, or SIGTERM on Unix (sent by RIARSCast, systemd and `docker stop`).
async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(e) = tokio::signal::ctrl_c().await {
            log::warn!("Cannot listen for Ctrl+C: {e}");
            std::future::pending::<()>().await;
        }
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut term) => {
                term.recv().await;
            }
            Err(e) => {
                log::warn!("Cannot listen for SIGTERM: {e}");
                std::future::pending::<()>().await;
            }
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
    }
}

/// Move to the next playlist item when the current track ends. The desktop app does this
/// from its UI polling; the headless server needs its own loop.
async fn auto_advance(state: Arc<AppState>, stop: Arc<std::sync::atomic::AtomicBool>) {
    let mut tick = tokio::time::interval(tokio::time::Duration::from_millis(250));
    let mut last_title = String::new();
    loop {
        tick.tick().await;
        if stop.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        // A step stuck this long stalls playback: say which one, to find out why.
        let watch = Watchdog::new();
        save_session(&state).await;
        watch.step("session save");
        // Keep the stream's song title and the RDS texts in step with what is playing.
        let (title, on_air, mic_on) = match state.engine.lock() {
            Ok(e) => (e.now_playing_title(), e.rds_on_air(), e.mic_on()),
            Err(_) => (None, None, false),
        };
        state.rds.update(on_air, mic_on);
        if let Some(stream) = &state.stream {
            if let Some(title) = title.filter(|t| *t != last_title) {
                stream.set_title(&title);
                if let Some(outputs) = &state.outputs {
                    outputs.set_title(&title);
                }
                last_title = title;
            }
        }
        let next = state.engine.lock().ok().and_then(|mut engine| engine.poll());
        if let Some(index) = next {
            let state = Arc::clone(&state);
            let result = tokio::task::spawn_blocking(move || {
                riars_core::play_index_unlocked(&state.engine, index, true)
            })
            .await;
            if let Ok(Err(e)) = result {
                log::error!("Auto-advance failed: {e}");
            }
            watch.step("loading the next track");
        }
        run_automation(&state).await;
        watch.step("automation");
    }
}

/// Warns when a step of the control loop takes too long.
struct Watchdog(std::cell::Cell<std::time::Instant>);

impl Watchdog {
    const LIMIT: std::time::Duration = std::time::Duration::from_secs(2);

    fn new() -> Self {
        Self(std::cell::Cell::new(std::time::Instant::now()))
    }

    fn step(&self, name: &str) {
        let took = self.0.get().elapsed();
        if took > Self::LIMIT {
            log::warn!("Control loop: {name} took {took:?}");
        }
        self.0.set(std::time::Instant::now());
    }
}

/// Log what aired and keep the on-air playlist topped up, when there is work.
async fn run_automation(state: &Arc<AppState>) {
    // Engine first, released before the automation lock (see `automation::runner`).
    let Ok((revision, records)) = state.engine.lock().map(|e| (e.playlist_revision(), e.has_play_records())) else {
        return;
    };
    if !state.automation.lock().is_ok_and(|a| a.wants_tick(revision, records)) {
        return;
    }
    let worker = Arc::clone(state);
    let now = chrono::Local::now().naive_local();
    let result = tokio::task::spawn_blocking(move || {
        riars_core::automation::tick(&worker.engine, &worker.library, &worker.automation, now)
    })
    .await;
    match result {
        Ok(Ok(report)) => {
            if report.generated > 0 {
                log::info!("Automation: {} items added", report.generated);
            }
            if report.generated > 0 || report.logged > 0 || report.cut_to.is_some() || !report.warnings.is_empty() {
                let event = serde_json::json!({
                    "type": "automation",
                    "generated": report.generated,
                    "logged": report.logged,
                    "cut_to": report.cut_to,
                    "warnings": report.warnings,
                });
                // No subscribers is fine.
                let _ = state.automation_events.send(event.to_string());
            }
        }
        Ok(Err(e)) => log::warn!("Automation: {e}"),
        Err(_) => {}
    }
}

/// Scheduled events, on a blocking thread because an action may decode a track.
fn run_scheduler(state: &AppState) {
    let mut stream = |command| stream_command(state.stream.as_deref(), command);
    riars_core::automation::scheduler_loop(&state.engine, &state.library, &state.scheduler, &state.schedule_path, &mut stream)
}

pub fn stream_command(
    stream: Option<&riars_stream::StreamService>,
    command: riars_core::automation::StreamCommand,
) -> Result<(), String> {
    use riars_core::automation::StreamCommand;
    match (stream, command) {
        (Some(s), StreamCommand::Start) => s.resume(),
        (Some(s), StreamCommand::Stop) => {
            s.stop();
            Ok(())
        }
        (None, _) => Err("Streaming needs an audio output".to_string()),
    }
}

/// Write the session file when something changed, off the async workers.
async fn save_session(state: &Arc<AppState>) {
    let stream = state.stream.as_ref().and_then(|s| s.config_for_session());
    let due = match (state.session.lock(), state.engine.lock()) {
        (Ok(mut saver), Ok(engine)) => saver.due(&engine, stream),
        _ => None,
    };
    if let Some(session) = due {
        let state = Arc::clone(state);
        let _ = tokio::task::spawn_blocking(move || {
            if let Ok(saver) = state.session.lock() {
                saver.write(&session);
            }
        })
        .await;
    }
}

#[cfg(test)]
mod tests {
    use super::constant_time_eq;

    #[test]
    fn token_comparison() {
        assert!(constant_time_eq(b"abc123", b"abc123"));
        assert!(!constant_time_eq(b"abc123", b"abc124"));
        assert!(!constant_time_eq(b"abc", b"abc123"));
        assert!(!constant_time_eq(b"", b"abc"));
    }

    #[test]
    fn the_panel_has_every_language_and_only_english_keys() {
        let codes: Vec<&str> = super::PANEL_LOCALES.iter().map(|(code, _)| *code).collect();
        assert_eq!(codes, riars_core::SUPPORTED_LANGUAGES);
        let english: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(super::PANEL_LOCALES.iter().find(|l| l.0 == "en").unwrap().1).unwrap();
        for (code, text) in super::PANEL_LOCALES {
            let table: serde_json::Map<String, serde_json::Value> =
                serde_json::from_str(text).unwrap_or_else(|e| panic!("panel-locales/{code}.json: {e}"));
            for (key, value) in &table {
                assert!(english.contains_key(key), "panel-locales/{code}.json: unknown key {key}");
                assert!(value.is_string(), "panel-locales/{code}.json: {key} is not text");
            }
        }
        let page = super::panel_html();
        assert!(!page.contains("/*LOCALES*/"));
        assert!(page.contains("\"pt-BR\":") && page.contains("\"tokenHelp\":"));
        // One <script> element, whatever the texts hold.
        assert_eq!(page.matches("</script").count(), 1);
    }
}
