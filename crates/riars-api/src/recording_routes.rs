//! Recording what goes on air (`riars_stream::record`): its state and settings. The folder
//! is not set here: the files go next to the library database unless the desktop app chose
//! another folder. A remote server has no recorder (`LOCAL_ONLY_ROUTES`).

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use riars_stream::record::{Recorder, RecordingInfo};
use serde::Deserialize;

use crate::routes::ApiError;
use crate::AppState;

pub fn router() -> Router<Arc<AppState>> {
    Router::new().route("/recording", get(get_recording).put(set_recording))
}

/// What a client may change; missing fields stay as they are.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RecordingChange {
    enabled: Option<bool>,
    bitrate: Option<u32>,
    keep_days: Option<u32>,
}

fn recorder(state: &AppState) -> Result<&Arc<Recorder>, ApiError> {
    state
        .recorder
        .as_ref()
        // Not 404: the route exists, this server has nothing to record.
        .ok_or_else(|| ApiError(StatusCode::SERVICE_UNAVAILABLE, "Recording is not available: there is no audio output".into()))
}

async fn get_recording(State(state): State<Arc<AppState>>) -> Result<Json<RecordingInfo>, ApiError> {
    Ok(Json(recorder(&state)?.info()))
}

async fn set_recording(
    State(state): State<Arc<AppState>>,
    Json(change): Json<RecordingChange>,
) -> Result<Json<RecordingInfo>, ApiError> {
    recorder(&state)?;
    let worker = Arc::clone(&state);
    // Checking the folder and saving the settings touch the disk: off the async workers.
    let info = tokio::task::spawn_blocking(move || -> Result<RecordingInfo, String> {
        let library = worker.library.lock().map_err(|e| e.to_string())?;
        let recorder = worker.recorder.as_ref().ok_or("Recording is not available")?;
        recorder.update(&library, |config| {
            if let Some(enabled) = change.enabled {
                config.enabled = enabled;
            }
            if let Some(bitrate) = change.bitrate {
                config.bitrate = bitrate;
            }
            if let Some(keep_days) = change.keep_days {
                config.keep_days = keep_days;
            }
        })
    })
    .await
    .map_err(ApiError::internal)??;
    Ok(Json(info))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Mutex;

    use axum::http::StatusCode;
    use riars_core::automation::Automation;
    use riars_core::session::SessionSaver;
    use riars_core::{AudioEngine, MediaLibrary, Scheduler};
    use tower::ServiceExt;

    use super::*;

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("riars-api-recording-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn state(dir: &std::path::Path) -> Arc<AppState> {
        let mut engine = AudioEngine::new_headless().unwrap();
        let tap = engine.take_stream_tap().unwrap();
        Arc::new(AppState {
            engine: Arc::new(Mutex::new(engine)),
            library: Arc::new(Mutex::new(MediaLibrary::open(":memory:").unwrap())),
            scheduler: Arc::new(Mutex::new(Scheduler::new())),
            schedule_path: dir.join("schedule.json"),
            api_token: "t".into(),
            stream: None,
            outputs: None,
            recorder: Some(Arc::new(Recorder::new(tap, dir.join("riars_recording.json"), dir.join("recordings")))),
            dj: None,
            rds: Arc::new(riars_rds::RdsService::new(None)),
            session: Arc::new(Mutex::new(SessionSaver::new(dir.join("session.json")))),
            automation: Arc::new(Mutex::new(Automation::new())),
            automation_events: tokio::sync::broadcast::channel(4).0,
        })
    }

    async fn send(router: &Router, method: &str, body: &str) -> (StatusCode, serde_json::Value) {
        let request = axum::http::Request::builder()
            .method(method)
            .uri("/api/v1/recording")
            .header("Authorization", "Bearer t")
            .header("Content-Type", "application/json")
            .body(axum::body::Body::from(body.to_string()))
            .unwrap();
        let response = router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null))
    }

    #[tokio::test]
    async fn settings_are_read_checked_and_saved_but_never_the_folder() {
        let dir = temp_dir();
        let router = crate::create_router(state(&dir));
        let (status, body) = send(&router, "GET", "").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["config"]["enabled"], false);
        assert!(body["folder"].as_str().unwrap().ends_with("recordings"));
        assert_eq!(send(&router, "PUT", r#"{"bitrate": 100}"#).await.0, StatusCode::BAD_REQUEST);
        assert_eq!(send(&router, "PUT", r#"{"keep_days": 99999}"#).await.0, StatusCode::BAD_REQUEST);
        // No path from a client.
        assert_eq!(send(&router, "PUT", r#"{"folder": "C:\\Windows"}"#).await.0, StatusCode::UNPROCESSABLE_ENTITY);
        let (status, body) = send(&router, "PUT", r#"{"enabled": true, "bitrate": 192, "keep_days": 7}"#).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!((body["config"]["enabled"].as_bool(), body["config"]["bitrate"].as_u64()), (Some(true), Some(192)));
        let saved = riars_core::recording::load(&dir.join("riars_recording.json")).unwrap();
        assert!(saved.enabled && saved.keep_days == 7 && saved.folder.is_none());
        assert_eq!(send(&router, "PUT", r#"{"enabled": false}"#).await.0, StatusCode::OK);
        // A remote server has no recorder.
        let remote = crate::create_router_with(state(&dir), true);
        assert_eq!(send(&remote, "GET", "").await.0, StatusCode::NOT_FOUND);
        let _ = std::fs::remove_dir_all(dir);
    }
}
