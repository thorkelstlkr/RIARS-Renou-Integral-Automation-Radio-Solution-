//! Song requests on the listeners' page (docs/riarscast-4a.md). Anybody may ask, so the
//! limits are here; the rules and the queue are the station's own
//! (`riars_core::automation::requests`).

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Extension, Path as UrlPath, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use riars_source::limits::{client_key, Window};
use serde::Deserialize;

use super::listen::MAX_TEXT;
use super::{internal, json, json_error, too_many, ClientIp, WebState};
use crate::station::validate_slug;

/// One song per listener and station in this time.
const APART: i64 = 10 * 60;
/// Searches and requests of one listener in a minute.
const PER_MINUTE: usize = 40;
/// Questions to the stations at once: each may go through a whole library.
const AT_ONCE: usize = 4;
const ANSWER: Duration = Duration::from_secs(5);
const MAX_SEARCH: usize = 100;

pub(crate) struct Asking {
    calls: std::sync::Mutex<Window>,
    pub(super) songs: std::sync::Mutex<Window>,
    places: Arc<tokio::sync::Semaphore>,
    /// Who is asking for a song right now: several at once count as one.
    busy: std::sync::Mutex<HashSet<String>>,
}

/// One listener asking for a song, until dropped.
struct Turn<'a>(&'a Asking, String);

impl Asking {
    fn turn(&self, key: &str) -> Option<Turn<'_>> {
        let new = self.busy.lock().unwrap_or_else(|e| e.into_inner()).insert(key.to_string());
        new.then(|| Turn(self, key.to_string()))
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        self.0.busy.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.1);
    }
}

impl Default for Asking {
    fn default() -> Self {
        Self {
            calls: std::sync::Mutex::new(Window::new(PER_MINUTE, 60, 65_536)),
            songs: std::sync::Mutex::new(Window::new(1, APART, 65_536)),
            places: Arc::new(tokio::sync::Semaphore::new(AT_ONCE)),
            busy: std::sync::Mutex::default(),
        }
    }
}

pub(crate) fn router(state: WebState) -> Router {
    Router::new()
        .route("/listen/{slug}/songs", get(songs))
        .route("/listen/{slug}/request", post(ask).layer(axum::extract::DefaultBodyLimit::max(1024)))
        .with_state(state)
}

/// One question of a listener to a station that is on.
async fn station(
    state: &WebState,
    slug: &str,
    ip: ClientIp,
    method: &'static str,
    path: String,
    body: serde_json::Value,
) -> Result<serde_json::Value, Response> {
    let missing = || json_error(StatusCode::NOT_FOUND, "Not found");
    if validate_slug(slug).is_err() {
        return Err(missing());
    }
    let asking = &state.0.asking;
    asking.calls.lock().unwrap_or_else(|e| e.into_inner()).hit(&client_key(ip.0), state.now()).map_err(too_many)?;
    let name = slug.to_string();
    if !state.with_store(move |store| Ok(store.get(&name)?.is_some_and(|s| s.enabled))).await.map_err(internal)? {
        return Err(missing());
    }
    let off = || json_error(StatusCode::SERVICE_UNAVAILABLE, "Not now");
    let place = Arc::clone(&asking.places).try_acquire_owned().map_err(|_| off())?;
    let addr = state.0.running.get(slug).ok_or_else(off)?;
    let token = state.0.proxy.station_token(slug).ok_or_else(off)?;
    let asked = tokio::task::spawn_blocking(move || {
        let _place = place;
        crate::stream::ask_within(addr.port(), &token, method, &path, &body, ANSWER)
    });
    match asked.await {
        Ok(Ok(answer)) => Ok(answer),
        Ok(Err(e)) => {
            log::warn!("Station {slug:?} did not answer a listener's request: {e}");
            Err(off())
        }
        Err(e) => Err(internal(e.to_string())),
    }
}

/// Everything but letters and digits, as the station reads it back.
fn encode(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
}

#[derive(Deserialize)]
struct Search {
    #[serde(default)]
    q: String,
}

/// `GET /listen/{slug}/songs?q=`: only each song's number, title and artist.
async fn songs(
    State(state): State<WebState>,
    UrlPath(slug): UrlPath<String>,
    Extension(ip): Extension<ClientIp>,
    Query(search): Query<Search>,
) -> Response {
    let q: String = search.q.chars().take(MAX_SEARCH).collect();
    let path = format!("/api/v1/requests/songs?q={}", encode(&q));
    let answer = match station(&state, &slug, ip, "GET", path, serde_json::Value::Null).await {
        Ok(answer) => answer,
        Err(response) => return response,
    };
    let text = |v: &serde_json::Value| v.as_str().unwrap_or("").chars().take(MAX_TEXT).collect::<String>();
    let songs: Vec<serde_json::Value> = answer["songs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| Some(serde_json::json!({ "id": s["id"].as_i64()?, "title": text(&s["title"]), "artist": text(&s["artist"]) })))
        .collect();
    json(StatusCode::OK, &serde_json::json!({ "songs": songs }))
}

#[derive(Deserialize)]
struct Song {
    id: i64,
}

/// `POST /listen/{slug}/request`: `{"result": …}` (`RequestResult`), or 429 when this
/// listener asked for another a short while ago.
async fn ask(
    State(state): State<WebState>,
    UrlPath(slug): UrlPath<String>,
    Extension(ip): Extension<ClientIp>,
    Json(song): Json<Song>,
) -> Response {
    let key = format!("{slug} {}", client_key(ip.0));
    let songs = || state.0.asking.songs.lock().unwrap_or_else(|e| e.into_inner());
    let Some(_turn) = state.0.asking.turn(&key) else { return too_many(1) };
    if songs().full(&key, state.now()) {
        return too_many(APART);
    }
    let body = serde_json::json!({ "track_id": song.id });
    let answer = match station(&state, &slug, ip, "POST", "/api/v1/requests".to_string(), body).await {
        Ok(answer) => answer,
        Err(response) => return response,
    };
    let known = ["queued", "waiting", "already", "recent", "full"];
    let result = known.into_iter().find(|k| answer["result"] == *k).unwrap_or("refused");
    // One turned down does not count.
    if matches!(result, "queued" | "waiting") {
        let _ = songs().hit(&key, state.now());
    }
    json(StatusCode::OK, &serde_json::json!({ "result": result }))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_search_cannot_change_the_address() {
        assert_eq!(super::encode("a b&c=d#/ñ\r\n"), "a%20b%26c%3Dd%23%2F%C3%B1%0D%0A");
    }

    #[test]
    fn several_requests_at_once_are_one() {
        let asking = super::Asking::default();
        let turn = asking.turn("uno 192.0.2.1");
        assert!(turn.is_some() && asking.turn("uno 192.0.2.1").is_none() && asking.turn("dos 192.0.2.1").is_some());
        drop(turn);
        assert!(asking.turn("uno 192.0.2.1").is_some());
    }
}
