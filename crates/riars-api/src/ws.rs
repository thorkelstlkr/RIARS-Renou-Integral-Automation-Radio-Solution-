use std::sync::Arc;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use serde::Deserialize;

use crate::AppState;

pub fn ws_routes() -> Router<Arc<AppState>> {
    Router::new().route("/events", get(ws_handler))
}

#[derive(Deserialize)]
struct EventsQuery {
    /// `?console=1`: also the playlist revision and the meter levels, for the web console.
    #[serde(default)]
    console: u8,
}

async fn ws_handler(
    ws: WebSocketUpgrade,
    Query(query): Query<EventsQuery>,
    State(state): State<Arc<AppState>>,
) -> Response {
    ws.on_upgrade(move |socket| handle_socket(socket, state, query.console == 1))
}

/// What only the web console gets: the playlist revision when it changes, and the meter
/// levels while there is sound, plus one last zero reading that lets the meter fall.
struct ConsoleEvents {
    revision: u64,
    silent: bool,
}

impl ConsoleEvents {
    fn next(&mut self, state: &AppState) -> Vec<String> {
        let Ok(mut engine) = state.engine.lock() else { return Vec::new() };
        let (revision, levels) = (engine.playlist_revision(), engine.shared_levels());
        drop(engine);
        let mut out = Vec::new();
        if revision != self.revision {
            self.revision = revision;
            out.push(serde_json::json!({ "type": "playlist", "revision": revision }).to_string());
        }
        let quiet = levels.peak_left == 0.0 && levels.peak_right == 0.0 && levels.clipped == 0;
        if !(quiet && self.silent) {
            out.push(serde_json::json!({ "type": "levels", "levels": levels }).to_string());
        }
        self.silent = quiet;
        out
    }
}

/// Serialize the engine state, releasing the lock before the caller awaits on the socket.
fn state_json(state: &AppState) -> Option<String> {
    let engine = state.engine.lock().ok()?;
    serde_json::to_string(&engine.state_info()).ok()
}

/// The microphone (`"type": "mic"`) and the bank sounds on air (`"type": "cart"`), as
/// two messages. The microphone level is left out: it changes on every read, and
/// `GET /live/status` has it.
fn live_json(state: &AppState) -> Option<(String, String)> {
    let engine = state.engine.lock().ok()?;
    let mic = engine.mic_state();
    let carts: Vec<u32> = engine.carts_playing().iter().map(|c| c.button).collect();
    Some((
        serde_json::json!({
            "type": "mic",
            "available": mic.available,
            "on": mic.on,
            "speaking": mic.speaking,
            "device": mic.device,
        })
        .to_string(),
        serde_json::json!({ "type": "cart", "playing": carts }).to_string(),
    ))
}

/// A client gets this long to take a message; one that stops reading is dropped
/// instead of holding its task (and the state) forever.
const SEND_TIMEOUT: tokio::time::Duration = tokio::time::Duration::from_secs(5);

async fn send(socket: &mut WebSocket, text: String) -> bool {
    matches!(tokio::time::timeout(SEND_TIMEOUT, socket.send(Message::Text(text.into()))).await, Ok(Ok(())))
}

async fn handle_socket(mut socket: WebSocket, state: Arc<AppState>, console: bool) {
    log::info!("WebSocket client connected");

    // The state on connect, then only changes (while playing, that is the position).
    let mut last = state_json(&state);
    if let Some(json) = &last {
        let _ = send(&mut socket, json.clone()).await;
    }

    // Live events only on changes: nothing is sent until the microphone or the bank
    // differ from how they were on connect.
    let mut last_live = live_json(&state);

    let mut interval = tokio::time::interval(tokio::time::Duration::from_millis(500));
    let mut automation = state.automation_events.subscribe();
    let mut fast = tokio::time::interval(tokio::time::Duration::from_millis(100));
    fast.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    // 0: the console is told the revision on connect.
    let mut extra = ConsoleEvents { revision: 0, silent: true };

    loop {
        tokio::select! {
            event = automation.recv() => {
                match event {
                    Ok(json) => {
                        if !send(&mut socket, json).await {
                            break;
                        }
                    }
                    // A slow client missed some events: carry on with the next ones.
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
            _ = fast.tick(), if console => {
                for json in extra.next(&state) {
                    if !send(&mut socket, json).await {
                        return;
                    }
                }
            }
            _ = interval.tick() => {
                let json = state_json(&state);
                if json.is_some() && json != last {
                    if !send(&mut socket, json.clone().unwrap_or_default()).await {
                        break;
                    }
                    last = json;
                }
                let live = live_json(&state);
                if let Some((mic, cart)) = &live {
                    let (old_mic, old_cart) = match &last_live {
                        Some((m, c)) => (Some(m), Some(c)),
                        None => (None, None),
                    };
                    if old_mic != Some(mic) && !send(&mut socket, mic.clone()).await {
                        break;
                    }
                    if old_cart != Some(cart) && !send(&mut socket, cart.clone()).await {
                        break;
                    }
                    last_live = live;
                }
            }
            msg = socket.recv() => {
                match msg {
                    Some(Ok(Message::Text(text))) => {
                        log::debug!("WS received: {text}");
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    _ => {}
                }
            }
        }
    }

    log::info!("WebSocket client disconnected");
}
