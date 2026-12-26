//! RDS (see `riars_rds`): the settings, what is being sent to external encoders and
//! the built-in FM stereo encoder, and a RadioText typed by hand that replaces the
//! song's for a while.

use std::sync::Arc;

use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use riars_core::rds::RdsConfig;
use riars_rds::RdsStatus;
use serde::{Deserialize, Serialize};

use crate::routes::ApiError;
use crate::AppState;

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/rds", get(get_rds).put(set_config))
        .route("/rds/text", post(set_text).delete(clear_text))
        .route("/rds/mpx/devices", get(mpx_devices))
}

#[derive(Serialize)]
struct RdsResponse {
    config: RdsConfig,
    status: RdsStatus,
    /// Where this server may send RDS over the network; missing for anywhere.
    #[serde(skip_serializing_if = "Option::is_none")]
    allowed_hosts: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct TextRequest {
    text: String,
    /// How long the text stays; missing keeps it until cleared.
    #[serde(default)]
    minutes: Option<u32>,
}

fn response(state: &AppState) -> Json<RdsResponse> {
    Json(RdsResponse { config: state.rds.config(), status: state.rds.status(), allowed_hosts: state.rds.allowed_hosts() })
}

async fn get_rds(State(state): State<Arc<AppState>>) -> Json<RdsResponse> {
    response(&state)
}

async fn set_config(State(state): State<Arc<AppState>>, Json(config): Json<RdsConfig>) -> Result<Json<RdsResponse>, ApiError> {
    let worker = Arc::clone(&state);
    // Saving writes a file: off the async workers.
    tokio::task::spawn_blocking(move || worker.rds.set_config(config)).await.map_err(ApiError::internal)??;
    Ok(response(&state))
}

/// Sound cards that can play the MPX (at four times the on-air rate).
async fn mpx_devices(State(state): State<Arc<AppState>>) -> Result<Json<Vec<String>>, ApiError> {
    let worker = Arc::clone(&state);
    let devices = tokio::task::spawn_blocking(move || worker.rds.mpx_devices()).await.map_err(ApiError::internal)?;
    Ok(Json(devices))
}

async fn set_text(State(state): State<Arc<AppState>>, Json(req): Json<TextRequest>) -> Result<Json<RdsResponse>, ApiError> {
    state.rds.set_text(Some(&req.text), req.minutes)?;
    Ok(response(&state))
}

async fn clear_text(State(state): State<Arc<AppState>>) -> Result<Json<RdsResponse>, ApiError> {
    state.rds.set_text(None, None)?;
    Ok(response(&state))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Mutex;

    use riars_core::automation::Automation;
    use riars_core::rds::{RdsCharset, RdsOutput, RdsProtocol, RdsTransport};
    use riars_core::session::SessionSaver;
    use riars_core::{AudioEngine, MediaLibrary, Scheduler};

    use super::*;

    fn temp_path(suffix: &str) -> PathBuf {
        std::env::temp_dir().join(format!("riars-api-rds-{}{suffix}", std::process::id()))
    }

    fn test_state() -> Arc<AppState> {
        Arc::new(AppState {
            engine: Arc::new(Mutex::new(AudioEngine::new_headless().unwrap())),
            library: Arc::new(Mutex::new(MediaLibrary::open(":memory:").unwrap())),
            scheduler: Arc::new(Mutex::new(Scheduler::new())),
            schedule_path: temp_path(".schedule.json"),
            api_token: "t".into(),
            stream: None,
            outputs: None,
            recorder: None,
            dj: None,
            rds: Arc::new(riars_rds::RdsService::new(Some(temp_path(".rds.json")))),
            session: Arc::new(Mutex::new(SessionSaver::new(temp_path(".session.json")))),
            automation: Arc::new(Mutex::new(Automation::new())),
            automation_events: tokio::sync::broadcast::channel(4).0,
        })
    }

    fn must<T>(result: Result<T, ApiError>) -> T {
        match result {
            Ok(value) => value,
            Err(error) => panic!("{}", error.1),
        }
    }

    #[tokio::test]
    async fn settings_are_checked_saved_and_texts_set_by_hand() {
        let state = test_state();
        let file = temp_path(".rds.txt");
        let config = RdsConfig {
            enabled: true,
            pi: "E2A1".into(),
            ps: "RENOU".into(),
            station_text: "Radio Renou".into(),
            outputs: vec![RdsOutput {
                name: "Archivo".into(),
                enabled: true,
                transport: RdsTransport::File { path: file.to_string_lossy().into_owned() },
                protocol: RdsProtocol::Ascii { template: "{rt}".into(), charset: RdsCharset::Utf8 },
            }],
            ..RdsConfig::default()
        };
        let Json(saved) = must(set_config(State(state.clone()), Json(config.clone())).await);
        assert_eq!(saved.config, config);
        assert_eq!(saved.status.texts.rt, "Radio Renou");
        assert_eq!(riars_core::rds::load(&temp_path(".rds.json")).unwrap(), config);

        let bad = RdsConfig { pty: 40, ..config.clone() };
        assert!(set_config(State(state.clone()), Json(bad)).await.is_err());

        let Json(manual) = must(set_text(State(state.clone()), Json(TextRequest { text: "Llama al 900".into(), minutes: Some(10) })).await);
        assert_eq!(manual.status.texts.rt, "Llama al 900");
        assert!(set_text(State(state.clone()), Json(TextRequest { text: "x".repeat(65), minutes: None })).await.is_err());
        let Json(cleared) = must(clear_text(State(state.clone())).await);
        assert_eq!(cleared.status.texts.rt, "Radio Renou");
        assert_eq!(cleared.status.manual, None);

        let _ = std::fs::remove_file(temp_path(".rds.json"));
        let _ = std::fs::remove_file(file);
    }

    async fn status_of(router: &axum::Router, method: &str, path: &str, token: Option<&str>) -> axum::http::StatusCode {
        use tower::ServiceExt;
        let mut request = axum::http::Request::builder().method(method).uri(path);
        if let Some(token) = token {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        router.clone().oneshot(request.body(axum::body::Body::empty()).unwrap()).await.unwrap().status()
    }

    #[tokio::test]
    async fn a_remote_server_hides_the_hardware_routes() {
        use axum::http::StatusCode;
        let state = test_state();
        let remote = crate::create_router_with(Arc::clone(&state), true);
        let local = crate::create_router(state);
        // Each hidden route with the method it is served with: the list must name real routes.
        let routes = [
            ("GET", "/api/v1/audio/devices"),
            ("POST", "/api/v1/player/monitor-mute"),
            ("POST", "/api/v1/live/mic"),
            ("GET", "/api/v1/live/mic/config"),
            ("GET", "/api/v1/live/mic/devices"),
            ("GET", "/api/v1/rds/mpx/devices"),
            ("POST", "/api/v1/library/upload"),
            ("GET", "/api/v1/recording"),
        ];
        assert_eq!(routes.map(|(_, path)| path), crate::LOCAL_ONLY_ROUTES);
        for (method, path) in routes {
            assert_ne!(status_of(&local, method, path, Some("t")).await, StatusCode::NOT_FOUND, "{method} {path}");
            for any in ["GET", "POST", "PUT"] {
                assert_eq!(status_of(&remote, any, path, Some("t")).await, StatusCode::NOT_FOUND, "{any} {path}");
            }
            // The token is still checked first: no answer tells a stranger what exists.
            assert_eq!(status_of(&remote, method, path, None).await, StatusCode::UNAUTHORIZED, "{path}");
        }
        // Other spellings do not reach the handlers either.
        for path in ["/api/v1/live/mic/", "/api/v1//live/mic", "/api/v1/live/%6Dic", "/API/v1/live/mic"] {
            assert_eq!(status_of(&remote, "POST", path, Some("t")).await, StatusCode::NOT_FOUND, "{path}");
        }
        assert_eq!(status_of(&remote, "GET", "/api/v1/live/mic?x=1", Some("t")).await, StatusCode::NOT_FOUND);
        // The rest of the API still works.
        assert_eq!(status_of(&remote, "GET", "/api/v1/rds", Some("t")).await, StatusCode::OK);
        assert_eq!(status_of(&remote, "GET", "/api/v1/live/status", Some("t")).await, StatusCode::OK);
        // RIARSCast says here where the station hears its DJ, and hides it from its users.
        assert_ne!(status_of(&remote, "GET", "/api/v1/dj", Some("t")).await, StatusCode::NOT_FOUND);
    }

    async fn post_json(router: &axum::Router, path: &str, body: serde_json::Value) -> axum::http::StatusCode {
        use tower::ServiceExt;
        let request = axum::http::Request::builder()
            .method("POST")
            .uri(path)
            .header("Authorization", "Bearer t")
            .header("Content-Type", "application/json")
            .body(axum::body::Body::from(body.to_string()))
            .unwrap();
        router.clone().oneshot(request).await.unwrap().status()
    }

    #[tokio::test]
    async fn a_remote_server_refuses_scheduled_stream_events() {
        use axum::http::StatusCode;
        let state = test_state();
        let remote = crate::create_router_with(Arc::clone(&state), true);
        let local = crate::create_router(Arc::clone(&state));
        for action in ["StartStreaming", "StopStreaming"] {
            let event = serde_json::json!({"name": "x", "trigger": {"Hourly": {"minute": 5}}, "action": action});
            assert_eq!(post_json(&remote, "/api/v1/schedule/add", event.clone()).await, StatusCode::BAD_REQUEST, "{action}");
            assert_eq!(post_json(&local, "/api/v1/schedule/add", event).await, StatusCode::OK, "{action}");
        }
        // One added locally and switched off cannot be switched back on remotely; off is fine.
        let id = state.scheduler.lock().unwrap().events()[0].id.clone();
        assert_eq!(post_json(&remote, "/api/v1/schedule/toggle", serde_json::json!({"id": id})).await, StatusCode::OK);
        assert_eq!(post_json(&remote, "/api/v1/schedule/toggle", serde_json::json!({"id": id})).await, StatusCode::BAD_REQUEST);
        assert_eq!(state.scheduler.lock().unwrap().disable_stream_events(), 1);
        let _ = std::fs::remove_file(temp_path(".schedule.json"));
    }
}
