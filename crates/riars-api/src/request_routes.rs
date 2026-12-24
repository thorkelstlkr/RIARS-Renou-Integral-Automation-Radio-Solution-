//! Song requests from the listeners (docs/riarscast-4a.md): the rules and the queue
//! (`riars_core::automation::requests`). The host that takes them from the public limits
//! how often each listener asks.

use std::sync::{Arc, MutexGuard};

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use riars_core::automation::requests::{RequestConfig, RequestResult, RequestSong, SongRequest};
use riars_core::MediaLibrary;
use serde::{Deserialize, Serialize};

use crate::routes::ApiError;
use crate::AppState;

/// Songs in one answer to a search.
const MAX_SONGS: usize = 25;

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/requests", get(list).post(ask))
        .route("/requests/config", put(set_config))
        .route("/requests/songs", get(songs))
        .route("/requests/{id}/approve", post(approve))
        .route("/requests/{id}", delete(remove))
}

fn library(state: &AppState) -> Result<MutexGuard<'_, MediaLibrary>, ApiError> {
    state.library.lock().map_err(ApiError::internal)
}

#[derive(Serialize)]
struct Requests {
    config: RequestConfig,
    requests: Vec<SongRequest>,
}

async fn list(State(state): State<Arc<AppState>>) -> Result<Json<Requests>, ApiError> {
    let library = library(&state)?;
    Ok(Json(Requests { config: library.request_config()?, requests: library.song_requests()? }))
}

async fn set_config(State(state): State<Arc<AppState>>, Json(config): Json<RequestConfig>) -> Result<StatusCode, ApiError> {
    library(&state)?.save_request_config(&config)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct Search {
    q: String,
}

#[derive(Serialize)]
struct Songs {
    songs: Vec<RequestSong>,
}

async fn songs(State(state): State<Arc<AppState>>, Query(search): Query<Search>) -> Result<Json<Songs>, ApiError> {
    // It may go through the whole library: off the async workers.
    let songs = tokio::task::spawn_blocking(move || state.library.lock().map_err(|e| e.to_string())?.request_songs(&search.q, MAX_SONGS))
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(Songs { songs }))
}

#[derive(Deserialize)]
struct Ask {
    track_id: i64,
}

#[derive(Serialize)]
struct Answer {
    result: RequestResult,
}

/// A request the rules turn down is an answer, not an error.
async fn ask(State(state): State<Arc<AppState>>, Json(req): Json<Ask>) -> Result<Json<Answer>, ApiError> {
    let now = chrono::Local::now().naive_local();
    let result = tokio::task::spawn_blocking(move || state.library.lock().map_err(|e| e.to_string())?.request_song(req.track_id, now))
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(Answer { result }))
}

fn found(found: bool) -> Result<StatusCode, ApiError> {
    if found {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err("No such request".to_string().into())
    }
}

async fn approve(State(state): State<Arc<AppState>>, Path(id): Path<i64>) -> Result<StatusCode, ApiError> {
    found(library(&state)?.approve_request(id)?)
}

async fn remove(State(state): State<Arc<AppState>>, Path(id): Path<i64>) -> Result<StatusCode, ApiError> {
    found(library(&state)?.remove_request(id)?)
}
