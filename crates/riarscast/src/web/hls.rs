//! HLS for the listeners (docs/riarscast-5c.md): `/hls/{slug}/live.m3u8`, the list of each
//! bitrate and its pieces. Public, as the stream is, and for players in any website.

use std::net::IpAddr;
use std::time::Duration;

use axum::extract::{Extension, Path as UrlPath, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;

use super::{json_error, ClientIp, WebState};
use crate::hls::{Hls, Readers};

const EVERY: Duration = Duration::from_secs(3);

pub(crate) fn router(state: WebState) -> Router {
    Router::new().route("/hls/{slug}/{file}", get(file)).with_state(state)
}

/// Hear the streams of the stations with HLS until `stop` turns true.
pub(crate) async fn keep(state: WebState, mut stop: tokio::sync::watch::Receiver<bool>) {
    let Some(icecast) = state.0.icecast.clone() else { return };
    let mut readers = Readers::new(state.0.hls.clone(), icecast);
    let work = async {
        let mut every = tokio::time::interval(EVERY);
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            every.tick().await;
            match state.with_store(|store| store.hls_stations()).await {
                Ok(stations) => readers.set(stations),
                Err(e) => log::warn!("{e}"),
            }
        }
    };
    tokio::select! {
        () = work => {}
        _ = stop.wait_for(|stop| *stop) => {}
    }
}

async fn file(
    State(state): State<WebState>,
    Extension(ClientIp(ip)): Extension<ClientIp>,
    UrlPath((slug, file)): UrlPath<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let agent = headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or("");
    answer(&state.0.hls, &slug, &file, ip, agent, state.now()).unwrap_or_else(|| {
        let mut gone = json_error(StatusCode::NOT_FOUND, "Not found");
        // Without this a player in another website does not even know it is a 404.
        gone.headers_mut().insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, header::HeaderValue::from_static("*"));
        gone
    })
}

fn answer(hls: &Hls, slug: &str, file: &str, ip: IpAddr, agent: &str, now: i64) -> Option<Response> {
    let send = |kind: &'static str, cache: &'static str, body: axum::body::Body| {
        ([(header::CONTENT_TYPE, kind), (header::CACHE_CONTROL, cache), (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")], body).into_response()
    };
    const LIST: &str = "application/vnd.apple.mpegurl";
    if file == "live.m3u8" {
        return Some(send(LIST, "no-cache", hls.master(slug)?.into()));
    }
    if let Some(kbps) = file.strip_suffix(".m3u8") {
        let list = hls.list(slug, kbps.parse().ok()?)?;
        hls.heard(slug, ip, agent, now);
        return Some(send(LIST, "no-cache", list.into()));
    }
    let (kbps, number) = file.strip_suffix(".ts")?.split_once('-')?;
    let piece = hls.piece(slug, kbps.parse().ok()?, number.parse().ok()?)?;
    Some(send("video/mp2t", "public, max-age=60", piece.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_player_gets_the_lists_and_the_pieces_and_nothing_else() {
        let (hls, ip) = (Hls::filled("uno"), IpAddr::from([192, 0, 2, 1]));
        let ask = |slug: &str, file: &str, now| answer(&hls, slug, file, ip, "VLC/3", now);
        for (file, kind, cache) in [
            ("live.m3u8", "application/vnd.apple.mpegurl", "no-cache"),
            ("128.m3u8", "application/vnd.apple.mpegurl", "no-cache"),
            ("128-2.ts", "video/mp2t", "public, max-age=60"),
        ] {
            let got = ask("uno", file, 100).unwrap();
            assert_eq!((&got.headers()["content-type"], &got.headers()["cache-control"]), (&kind.parse().unwrap(), &cache.parse().unwrap()), "{file}");
            assert_eq!(got.headers()["access-control-allow-origin"], "*");
        }
        for file in ["", "x.m3u8", "64.m3u8", "128-9.ts", "128.ts", "128--2.ts", "128-2.mp3", "../live.m3u8", "live.m3u8.mp3"] {
            assert!(ask("uno", file, 100).is_none(), "{file}");
        }
        assert!(ask("dos", "live.m3u8", 100).is_none());
        // Only who goes on asking for a bitrate's list listens.
        ask("uno", "live.m3u8", 106);
        assert!(hls.listeners("uno", 106).is_empty());
        ask("uno", "128.m3u8", 106);
        assert_eq!(hls.listeners("uno", 106).len(), 1);
    }
}
