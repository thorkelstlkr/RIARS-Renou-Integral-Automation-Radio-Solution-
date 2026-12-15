//! A remote DJ received from a mount of an Icecast server (`riars_stream::receive`).

use std::sync::Arc;

use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use riars_stream::receive::{DjInputConfig, DjInputInfo};
use serde::Deserialize;

use crate::routes::ApiError;
use crate::AppState;

pub fn router() -> Router<Arc<AppState>> {
    Router::new().route("/dj", get(get_dj).put(set_dj)).route("/dj/hold", post(hold))
}

#[derive(Deserialize)]
struct HoldRequest {
    /// True gives the air back to the station; false lets the DJ on again.
    held_back: bool,
}

fn info(state: &AppState) -> Result<Json<DjInputInfo>, ApiError> {
    let service = state.dj.as_ref().ok_or(ApiError::from("A remote DJ needs an audio output".to_string()))?;
    let dj = state.engine.lock().map_err(ApiError::internal)?.dj_status();
    Ok(Json(service.info(dj)))
}

async fn get_dj(State(state): State<Arc<AppState>>) -> Result<Json<DjInputInfo>, ApiError> {
    info(&state)
}

async fn set_dj(State(state): State<Arc<AppState>>, Json(config): Json<DjInputConfig>) -> Result<Json<DjInputInfo>, ApiError> {
    let worker = Arc::clone(&state);
    // It may resolve a name and writes a file: off the async workers.
    tokio::task::spawn_blocking(move || match &worker.dj {
        Some(service) => service.set_config(config),
        None => Ok(()),
    })
    .await
    .map_err(ApiError::internal)??;
    info(&state)
}

async fn hold(State(state): State<Arc<AppState>>, Json(req): Json<HoldRequest>) -> Result<Json<serde_json::Value>, ApiError> {
    let mut engine = state.engine.lock().map_err(ApiError::internal)?;
    engine.hold_dj(req.held_back)?;
    Ok(Json(serde_json::json!({ "held_back": req.held_back })))
}
