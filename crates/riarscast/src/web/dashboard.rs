//! The panel's front page (docs/riarscast-dashboard.md): `GET /api/dashboard` is what the
//! user may see of their stations now and lately, and, for an administrator, who is signed
//! in. A task asks Icecast for the listeners and keeps the history.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use axum::http::StatusCode;
use futures_util::future::join_all;

use super::api::{me, no_content, BoxResponse, Ctx};
use super::{internal, json, json_error, WebState};
use crate::store::dashboard::{Span, LAYOUT_MAX};

/// How often Icecast is asked; every fourth time goes to the history.
const EVERY: Duration = Duration::from_secs(15);
const PER_MINUTE: u32 = 4;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Live {
    listeners: i64,
    /// When its stream started, as RFC 3339.
    since: Option<String>,
}

/// The streams on air by station, as Icecast last said; `None` when it did not answer.
#[derive(Default)]
pub(crate) struct Streams(Mutex<Option<HashMap<String, Live>>>);

impl Streams {
    fn get(&self) -> Option<HashMap<String, Live>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn set(&self, streams: Option<HashMap<String, Live>>) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = streams;
    }
}

/// The streams in Icecast's `status-json.xsl`. `source` is missing without streams, and no
/// list when there is one.
fn streams(status: &serde_json::Value) -> Option<HashMap<String, Live>> {
    let stats = status.get("icestats")?;
    let sources = match &stats["source"] {
        serde_json::Value::Array(list) => list.iter().collect(),
        serde_json::Value::Object(_) => vec![&stats["source"]],
        _ => vec![],
    };
    let live = sources.into_iter().filter_map(|source| {
        let slug = source["listenurl"].as_str()?.rsplit('/').next()?.strip_suffix(".mp3")?;
        // "2026-12-17T09:58:10+0000": with the colon every browser reads it.
        let since = source["stream_start_iso8601"]
            .as_str()
            .filter(|s| s.is_ascii() && s.len() == 24)
            .map(|s| format!("{}:{}", &s[..22], &s[22..]));
        Some((slug.to_string(), Live { listeners: source["listeners"].as_i64().unwrap_or(0).max(0), since }))
    });
    Some(live.collect())
}

/// Ask Icecast until the server stops.
pub(crate) async fn watch(state: WebState) {
    let Some(icecast) = state.0.icecast.clone() else { return };
    let mut every = tokio::time::interval(EVERY);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let (mut turn, mut answered) = (0, true);
    loop {
        every.tick().await;
        let host = icecast.clone();
        let status = tokio::task::spawn_blocking(move || crate::stream::icecast_status(&host)).await;
        let live = match status {
            Ok(Ok(status)) => streams(&status),
            Ok(Err(e)) => {
                if answered {
                    log::warn!("Icecast does not say who listens: {e}");
                }
                None
            }
            Err(_) => None,
        };
        answered = live.is_some();
        state.0.streams.set(live.clone());
        turn = (turn + 1) % PER_MINUTE;
        if let (0, Some(live)) = (turn, live) {
            // A station whose list is over goes on streaming silence: that is not on air.
            let live: Vec<_> = live.into_iter().filter(|(slug, _)| state.0.running.get(slug).is_some()).collect();
            let on_air = join_all(live.iter().map(|(slug, _)| super::listen::now_on_air(&state, slug))).await;
            let playing = live.into_iter().zip(on_air).filter(|(_, on_air)| on_air["playing"] == true);
            let minute: Vec<_> = playing.map(|((slug, live), _)| (slug, live.listeners)).collect();
            let now = state.now();
            if let Err(e) = state.with_store(move |store| store.record_minute(&minute, now)).await {
                log::warn!("{e}");
            }
        }
    }
}

/// `GET /api/dashboard?from=<hour>&step=<1|6|24>`.
pub(crate) fn dashboard(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let number = |name: &str| ctx.query.get(name).and_then(|v| v.parse::<i64>().ok());
        let now = ctx.state.now();
        let Some(span) = number("from").zip(number("step")).and_then(|(from, step)| Span::new(from, step, now)) else {
            return json_error(StatusCode::BAD_REQUEST, "Bad from or step");
        };
        let (user_id, admin) = (me(&ctx).user_id, me(&ctx).is_admin);
        let read = ctx
            .state
            .with_store(move |store| {
                let mut list = Vec::new();
                for (station, role, access) in store.stations_for(user_id)? {
                    let (look, history) = (store.look(&station.slug)?, store.history(station.id, span)?);
                    list.push((station, role, access, look, history));
                }
                let online = if admin { Some(store.online(now)?) } else { None };
                Ok((list, online, store.layout(user_id)?, store.first_hour()?))
            })
            .await;
        let (list, online, layout, first) = match read {
            Ok(read) => read,
            Err(e) => return internal(e),
        };
        let streams = ctx.state.0.streams.get();
        let on_air = join_all(list.iter().map(|(station, ..)| super::listen::now_on_air(&ctx.state, &station.slug))).await;
        let stations: Vec<_> = list
            .into_iter()
            .zip(on_air)
            .map(|((station, role, access, look, history), on_air)| {
                let live = streams.as_ref().and_then(|s| s.get(&station.slug));
                serde_json::json!({
                    "slug": station.slug,
                    "name": station.name,
                    "lang": station.lang,
                    "enabled": station.enabled,
                    "running": ctx.state.0.running.get(&station.slug).is_some(),
                    "role": role,
                    "permissions": access.perms().names(),
                    "logo": look.logo,
                    "on_air": on_air,
                    "live": live.is_some(),
                    "listeners": live.map(|l| l.listeners),
                    "since": live.and_then(|l| l.since.clone()),
                    "history": history,
                })
            })
            .collect();
        let layout: serde_json::Value = layout.and_then(|l| serde_json::from_str(&l).ok()).unwrap_or_default();
        json(
            StatusCode::OK,
            &serde_json::json!({
                "stations": stations,
                // Without Icecast's answer nobody knows who is on air or listening.
                "measured": streams.is_some(),
                "first": first,
                "online": online,
                "layout": layout,
            }),
        )
    })
}

/// `PUT /api/dashboard/layout`: the user's own arrangement. Only their page reads it, so
/// here it only has to be a small JSON object.
pub(crate) fn set_layout(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        if ctx.body.len() > LAYOUT_MAX {
            return json_error(StatusCode::PAYLOAD_TOO_LARGE, "Request too large");
        }
        let Ok(serde_json::Value::Object(layout)) = serde_json::from_slice(&ctx.body) else {
            return json_error(StatusCode::BAD_REQUEST, "Bad request");
        };
        let (user_id, layout) = (me(&ctx).user_id, serde_json::Value::Object(layout).to_string());
        match ctx.state.with_store(move |store| store.set_layout(user_id, &layout)).await {
            Ok(()) => no_content(),
            Err(e) => internal(e),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icecast_names_its_streams_alone_or_in_a_list() {
        let one = serde_json::json!({ "listenurl": "http://ice:8000/radio-uno.mp3", "listeners": 3, "stream_start_iso8601": "2026-12-17T09:58:10+0000" });
        let uno = Live { listeners: 3, since: Some("2026-12-17T09:58:10+00:00".into()) };
        let alone = streams(&serde_json::json!({ "icestats": { "source": one } })).unwrap();
        assert_eq!(alone, HashMap::from([("radio-uno".to_string(), uno.clone())]));
        let more = serde_json::json!([one, { "listenurl": "http://ice:8000/dos.mp3" }, { "listenurl": "http://ice:8000/other.ogg" }, {}]);
        let list = streams(&serde_json::json!({ "icestats": { "source": more } })).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!((&list["radio-uno"], &list["dos"]), (&uno, &Live { listeners: 0, since: None }));
        assert_eq!(streams(&serde_json::json!({ "icestats": {} })), Some(HashMap::new()));
        assert_eq!(streams(&serde_json::json!({})), None);
    }
}
