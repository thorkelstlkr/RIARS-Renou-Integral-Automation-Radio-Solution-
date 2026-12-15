//! Small queries and playlist edits the web console needs, the same ones the desktop
//! interface gets from Tauri commands. See `docs/web-console.md`.

use std::sync::{Arc, MutexGuard};

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use riars_core::analysis::TrackCues;
use riars_core::automation::model::CandidateRow;
use riars_core::library::folders::track_for_file;
use riars_core::playlist::tabs;
use riars_core::{MediaLibrary, Playlist, Track, TrackMetadata};
use serde::{Deserialize, Serialize};

use crate::routes::ApiError;
use crate::AppState;

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/playlist/changes", get(playlist_changes))
        .route("/playlist/remove-played", post(remove_played))
        .route("/playlist/tabs/{id}/next", post(play_next))
        .route("/library/tracks/for-file", post(for_file))
        .route("/library/metadata/missing", get(metadata_missing))
        .route("/tracks/metadata/by-path", post(metadata_by_path))
        .route("/tracks/cues/by-path", post(cues_by_path))
        .route("/live/active-bank", get(active_bank))
        .route("/live/preload", post(preload))
        .route("/automation/categories/{id}/tracks", get(category_tracks))
        .route("/automation/tracks/list", post(tracks_by_id))
}

fn library(state: &AppState) -> Result<MutexGuard<'_, MediaLibrary>, ApiError> {
    state.library.lock().map_err(ApiError::internal)
}

fn at_most(limit: usize, count: usize) -> Result<(), ApiError> {
    if count > limit {
        return Err(format!("At most {limit} at once").into());
    }
    Ok(())
}

#[derive(Deserialize)]
struct SinceQuery {
    since: Option<u64>,
}

#[derive(Serialize)]
struct PlaylistChange {
    revision: u64,
    playlist: Playlist,
}

/// The list on air if it changed since `since`, else null.
async fn playlist_changes(
    State(state): State<Arc<AppState>>,
    Query(query): Query<SinceQuery>,
) -> Result<Json<Option<PlaylistChange>>, ApiError> {
    let engine = state.engine.lock().map_err(ApiError::internal)?;
    let revision = engine.playlist_revision();
    Ok(Json(
        (query.since != Some(revision)).then(|| PlaylistChange { revision, playlist: engine.playlist().clone() }),
    ))
}

async fn remove_played(State(state): State<Arc<AppState>>) -> Result<Json<Playlist>, ApiError> {
    let mut engine = state.engine.lock().map_err(ApiError::internal)?;
    engine.playlist_mut().prune_played(0);
    Ok(Json(engine.playlist().clone()))
}

#[derive(Deserialize)]
struct ItemRequest {
    item_id: String,
}

/// Move an item of a tab right after the one on air.
async fn play_next(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(req): Json<ItemRequest>,
) -> Result<Json<Playlist>, ApiError> {
    let (_, playlist) = tabs::edit_list(&state.engine, &state.library, Some(&id), |playlist| {
        if let Some(index) = playlist.index_of(&req.item_id) {
            playlist.move_to_next(index);
        }
    })?;
    Ok(Json(playlist))
}

#[derive(Deserialize)]
struct PathRequest {
    path: String,
}

#[derive(Deserialize)]
struct PathsRequest {
    paths: Vec<String>,
}

/// The library track of an audio file, adding the file when it is not in the library.
async fn for_file(
    State(state): State<Arc<AppState>>,
    Json(req): Json<PathRequest>,
) -> Result<Json<Track>, ApiError> {
    library(&state)?.check_media_path(&req.path)?;
    let track = tokio::task::spawn_blocking(move || track_for_file(&state.library, &req.path))
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(track))
}

#[derive(Serialize)]
struct MissingCount {
    /// Tracks the whole-library lookup would take.
    missing: usize,
    /// Tracks with gaps it leaves out for being shorter than a minute.
    short: usize,
}

async fn metadata_missing(State(state): State<Arc<AppState>>) -> Result<Json<MissingCount>, ApiError> {
    let library = library(&state)?;
    let missing = library.tracks_missing_metadata(riars_meta::MIN_SONG_MS, riars_meta::MAX_TRACKS)?.len();
    let all = library.tracks_missing_metadata(0, usize::MAX)?.len();
    Ok(Json(MissingCount { missing, short: all.saturating_sub(missing) }))
}

async fn metadata_by_path(
    State(state): State<Arc<AppState>>,
    Json(req): Json<PathsRequest>,
) -> Result<Json<Vec<TrackMetadata>>, ApiError> {
    at_most(10_000, req.paths.len())?;
    Ok(Json(library(&state)?.metadata_for_paths(&req.paths)?))
}

#[derive(Serialize)]
struct PathCues {
    path: String,
    cues: TrackCues,
}

/// Cues of the tracks at these paths; unknown or never analysed ones are left out.
async fn cues_by_path(
    State(state): State<Arc<AppState>>,
    Json(req): Json<PathsRequest>,
) -> Result<Json<Vec<PathCues>>, ApiError> {
    at_most(1000, req.paths.len())?;
    let library = library(&state)?;
    let mut found = Vec::with_capacity(req.paths.len());
    for path in req.paths {
        if let Some(cues) = library.track_cues_by_path(&path)? {
            found.push(PathCues { path, cues });
        }
    }
    Ok(Json(found))
}

async fn active_bank(State(state): State<Arc<AppState>>) -> Result<Json<Option<i64>>, ApiError> {
    Ok(Json(library(&state)?.active_cart_bank()?))
}

/// Decode the short sounds of a cart page ahead, so the first press is instant.
async fn preload(State(state): State<Arc<AppState>>, Json(req): Json<PathsRequest>) -> Result<StatusCode, ApiError> {
    at_most(100, req.paths.len())?;
    let guard = library(&state)?.media_guard()?;
    // A button whose file is gone must not stop the others.
    let paths: Vec<String> = req.paths.into_iter().filter(|path| guard.check(path).is_ok()).collect();
    tokio::task::spawn_blocking(move || riars_core::preload_carts_unlocked(&state.engine, &paths))
        .await
        .map_err(ApiError::internal)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct PageQuery {
    #[serde(default = "default_limit")]
    limit: usize,
    #[serde(default)]
    offset: usize,
}

fn default_limit() -> usize {
    100
}

#[derive(Serialize)]
struct CategoryMembers {
    total: usize,
    tracks: Vec<CandidateRow>,
}

/// A page of the tracks of a category, sorted by artist and title.
async fn category_tracks(
    State(state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    Query(page): Query<PageQuery>,
) -> Result<Json<CategoryMembers>, ApiError> {
    let rows = library(&state)?.category_candidates(id)?;
    let total = rows.len();
    let tracks = rows.into_iter().skip(page.offset).take(page.limit.clamp(1, 500)).collect();
    Ok(Json(CategoryMembers { total, tracks }))
}

#[derive(Deserialize)]
struct IdsRequest {
    ids: Vec<i64>,
}

async fn tracks_by_id(
    State(state): State<Arc<AppState>>,
    Json(req): Json<IdsRequest>,
) -> Result<Json<Vec<Track>>, ApiError> {
    at_most(1000, req.ids.len())?;
    let library = library(&state)?;
    let mut tracks = Vec::with_capacity(req.ids.len());
    for id in req.ids {
        tracks.extend(library.get_track(id)?);
    }
    Ok(Json(tracks))
}
