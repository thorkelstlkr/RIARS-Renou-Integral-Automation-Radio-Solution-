//! Going live from the panel (docs/riarscast-4d.md): `GET /api/stations/<slug>/dj/live`, a
//! WebSocket. The browser sends MP3 in binary messages and `{"title": "..."}` in text ones;
//! the server says `{"type": "live"}` or `{"type": "end", "why": "..."}` and closes. From
//! there it is a DJ like the others (`dj::studio`).
//!
//! The session layer has checked the session and that the page is the panel's.

use std::net::IpAddr;
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::get;
use axum::{Extension, Router};
use tokio::time::{timeout, timeout_at, Instant};

use super::{json_error, ClientIp, WebState};
use crate::dj::ingress::stopped;
use crate::dj::relay::Kind;
use crate::dj::studio::{Live, No, Studio, Who};
use crate::proxy::{CurrentUser, Via};
use crate::station::validate_slug;

/// Of one message: some seconds of MP3.
const MAX_MESSAGE: usize = 256 * 1024;
/// Without audio for this long the DJ is gone, as in `dj::ingress`.
const AUDIO_TIMEOUT: Duration = Duration::from_secs(10);
const SEND_TIMEOUT: Duration = Duration::from_secs(5);

pub fn router(state: WebState) -> Router {
    Router::new().route("/api/stations/{slug}/dj/live", get(live)).with_state(state)
}

async fn live(
    State(state): State<WebState>,
    Path(slug): Path<String>,
    user: Option<Extension<CurrentUser>>,
    ip: Option<Extension<ClientIp>>,
    upgrade: WebSocketUpgrade,
) -> Response {
    let Some(Extension(CurrentUser { id, username, via: Via::Session(session) })) = user else {
        return json_error(StatusCode::UNAUTHORIZED, "Not signed in");
    };
    let Some(dj) = state.0.dj.as_ref() else {
        return json_error(StatusCode::CONFLICT, "This server does not take remote DJs");
    };
    if validate_slug(&slug).is_err() {
        return json_error(StatusCode::NOT_FOUND, "Not found");
    }
    let (studio, stop) = (dj.studio.clone(), dj.stop.clone());
    let who = Who::Session { id, username, session };
    // A browser never sees the answer to a refused WebSocket: the reason goes inside.
    upgrade
        .max_message_size(MAX_MESSAGE)
        .max_frame_size(MAX_MESSAGE)
        .on_upgrade(move |socket| serve(socket, studio, who, slug, ip.map(|i| i.0 .0), stop))
}

async fn say(socket: &mut WebSocket, message: serde_json::Value) -> bool {
    matches!(timeout(SEND_TIMEOUT, socket.send(Message::Text(message.to_string().into()))).await, Ok(Ok(())))
}

async fn serve(mut socket: WebSocket, studio: Studio, who: Who, slug: String, ip: Option<IpAddr>, stop: tokio::sync::watch::Receiver<bool>) {
    let mut live = match studio.enter(&who, &slug, Kind::Mp3, ip).await {
        Ok(live) => live,
        Err(no) => {
            let why = match no {
                No::Permission => "permission",
                No::Times => "times",
                No::Busy => "busy",
                No::Broken => "error",
            };
            say(&mut socket, serde_json::json!({ "type": "end", "why": why })).await;
            let _ = timeout(SEND_TIMEOUT, socket.send(Message::Close(None))).await;
            return;
        }
    };
    studio.begin(&live, Kind::Mp3).await;
    let (code, why) = if say(&mut socket, serde_json::json!({ "type": "live" })).await {
        carry(&mut socket, &studio, &mut live, stop).await
    } else {
        ("lost", "connection lost")
    };
    studio.leave(live, why).await;
    if code != "lost" {
        say(&mut socket, serde_json::json!({ "type": "end", "why": code })).await;
        let _ = timeout(SEND_TIMEOUT, socket.send(Message::Close(None))).await;
    }
}

/// Pass the audio on until it ends: the word for the page and the reason for the log.
async fn carry(socket: &mut WebSocket, studio: &Studio, live: &mut Live, mut stop: tokio::sync::watch::Receiver<bool>) -> (&'static str, &'static str) {
    let mut recheck = tokio::time::interval(studio.recheck);
    let mut heard = Instant::now();
    let mut started = false;
    loop {
        tokio::select! {
            message = timeout_at(heard + AUDIO_TIMEOUT, socket.recv()) => match message {
                Err(_) => return ("silent", "no audio"),
                Ok(Some(Ok(Message::Binary(audio)))) => {
                    if audio.is_empty() {
                        continue;
                    }
                    // Whole frames, so the first bytes are the start of one.
                    if !started && !(audio.len() > 1 && audio[0] == 0xFF && audio[1] & 0xE0 == 0xE0) {
                        return ("error", "not MP3");
                    }
                    started = true;
                    heard = Instant::now();
                    live.place.heard();
                    if let Err(why) = live.place.writer.push(&audio) {
                        return ("error", why);
                    }
                }
                Ok(Some(Ok(Message::Text(text)))) => {
                    if let Some(title) = serde_json::from_str::<serde_json::Value>(&text).ok().as_ref().and_then(|v| v["title"].as_str()) {
                        studio.hub.set_title(&live.slug, live.user_id(), &riars_source::head::clean_title(title.as_bytes()));
                    }
                }
                Ok(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => {}
                Ok(Some(Ok(Message::Close(_)))) => return ("left", "the DJ left"),
                Ok(None | Some(Err(_))) => return ("lost", "connection lost"),
            },
            _ = recheck.tick() => if let Some(why) = studio.must_leave(live).await {
                return (if why == "their time is over" { "times" } else { "permission" }, why);
            },
            _ = stopped(&mut stop) => return ("stopped", "RIARSCast stopped"),
            _ = live.place.replaced() => return ("replaced", "replaced by a new connection of the same DJ"),
        }
    }
}
