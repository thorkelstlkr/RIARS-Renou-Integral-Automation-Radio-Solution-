//! The panel's front page (docs/riarscast-dashboard.md): `GET /api/dashboard` is what the
//! user may see of their stations now and lately, and, for an administrator, who is signed
//! in. A task asks Icecast for the listeners and keeps the history.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::Duration;

use axum::http::StatusCode;
use futures_util::future::join_all;

use super::api::{me, no_content, BoxResponse, Ctx};
use super::{internal, json, json_error, WebState};
use crate::listeners::{parse_listclients, Closed, DayKey, Sessions};
use crate::plays::{read_status, Air, Played, Plays};
use crate::store::dashboard::{Span, LAYOUT_MAX};
use crate::store::streams::read_mount;

/// How often Icecast is asked; every fourth time goes to the history.
const EVERY: Duration = Duration::from_secs(15);
const PER_MINUTE: u32 = 4;
/// The most listens followed at once.
const MAX_OPEN: usize = 100_000;

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Live {
    listeners: i64,
    /// When its stream started, as RFC 3339.
    since: Option<String>,
    /// Its streams, the main one and the others.
    mounts: Vec<String>,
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
    let mut live = HashMap::<String, Live>::new();
    for source in sources {
        let Some(mount) = source["listenurl"].as_str().and_then(|url| Some(&url[url.rfind('/')?..])) else { continue };
        let Some((slug, kbps)) = read_mount(mount) else { continue };
        // "2026-12-17T09:58:10+0000": with the colon every browser reads it.
        let since = source["stream_start_iso8601"]
            .as_str()
            .filter(|s| s.is_ascii() && s.len() == 24)
            .map(|s| format!("{}:{}", &s[..22], &s[22..]));
        let station = live.entry(slug.to_string()).or_default();
        station.listeners += source["listeners"].as_i64().unwrap_or(0).max(0);
        station.mounts.push(mount.to_string());
        // The main stream says since when; any other one while it is not there.
        if kbps.is_none() || station.since.is_none() {
            station.since = since;
        }
    }
    Some(live)
}

/// Ask Icecast until `stop` turns true, then save what was still open: the stations stop
/// next, and with them every stream.
pub(crate) async fn watch(state: WebState, mut stop: tokio::sync::watch::Receiver<bool>) {
    let (mut listens, mut plays) = (Listens::new(), Playing::default());
    tokio::select! {
        () = follow(&state, &mut listens, &mut plays) => {}
        _ = stop.wait_for(|stop| *stop) => {}
    }
    listens.closed.extend(listens.sessions.close_all());
    listens.save(&state).await;
    plays.played.extend(plays.plays.on_air(&[]));
    plays.save(&state).await;
}

async fn follow(state: &WebState, listens: &mut Listens, plays: &mut Playing) {
    let Some(icecast) = state.0.icecast.clone() else { return };
    let mut every = tokio::time::interval(EVERY);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let (mut turn, mut answered) = (0, true);
    loop {
        every.tick().await;
        let host = icecast.clone();
        let status = tokio::task::spawn_blocking(move || crate::stream::icecast_status(&host)).await;
        let live = match status {
            Ok(Ok(status)) => streams(&status).map(|mut live| {
                // Those of HLS ask RIARSCast, which is itself one of Icecast's listeners.
                for (slug, station) in &mut live {
                    let hls = &state.0.hls;
                    station.listeners = (station.listeners - hls.own(slug)).max(0) + hls.listeners(slug, state.now()).len() as i64;
                }
                live
            }),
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
        // After the panel has its numbers: the lists take up to a few seconds.
        listens.follow(state, live.as_ref().map(|live| live.iter().map(|(slug, l)| (slug.clone(), l.mounts.clone())).collect())).await;
        follow_plays(state, plays, live.as_ref()).await;
        turn = (turn + 1) % PER_MINUTE;
        if let (0, Some(live)) = (turn, live) {
            // A station whose list is over goes on streaming silence: that is not on air.
            let live: Vec<_> = live.into_iter().filter(|(slug, _)| state.0.running.get(slug).is_some()).collect();
            let on_air = join_all(live.iter().map(|(slug, _)| super::listen::now_on_air(state, slug))).await;
            let playing = live.into_iter().zip(on_air).filter(|(_, on_air)| on_air["playing"] == true);
            let minute: Vec<_> = playing.map(|((slug, live), _)| (slug, live.listeners)).collect();
            let now = state.now();
            if let Err(e) = state.with_store(move |store| store.record_minute(&minute, now)).await {
                log::warn!("{e}");
            }
        }
    }
}

/// What each stream has on air, and what ended and is not saved yet.
#[derive(Default)]
struct Playing {
    plays: Plays,
    played: Vec<Played>,
    telling: super::webhooks::Telling,
}

impl Playing {
    async fn save(&mut self, state: &WebState) {
        let played = std::mem::take(&mut self.played);
        if played.is_empty() {
            return;
        }
        if let Err(e) = state.with_store(move |store| store.record_plays(&played)).await {
            log::warn!("{e}");
        }
    }
}

/// What each stream has on air and the listeners it found and left
/// (docs/riarscast-stats-2.md). `live` is `None` when Icecast did not answer.
async fn follow_plays(state: &WebState, playing: &mut Playing, live: Option<&HashMap<String, Live>>) {
    let now = state.now();
    let Playing { plays, played, telling } = playing;
    played.extend(plays.expire(now));
    if let Some(live) = live {
        played.extend(plays.on_air(&live.keys().cloned().collect::<Vec<_>>()));
        let asked = live.iter().map(|(slug, stream)| {
            let (state, slug, listeners) = (state.clone(), slug.clone(), stream.listeners);
            // The token is a file: read off the async threads, with the question.
            tokio::task::spawn_blocking(move || {
                let station = state.0.running.get(&slug).zip(state.0.proxy.station_token(&slug));
                let air = match station.map(|(addr, token)| crate::stream::status(addr.port(), &token)) {
                    Some(Ok(status)) => read_status(&status),
                    _ => Air::Unknown,
                };
                (slug, air, listeners)
            })
        });
        let mut heard = HashMap::new();
        for (slug, air, listeners) in join_all(asked).await.into_iter().flatten() {
            heard.insert(slug.clone(), air.clone());
            played.extend(plays.seen(&slug, air, listeners, now));
        }
        telling.turn(state, &heard).await;
    }
    playing.save(state).await;
}

/// The stations on air, each with its streams.
type OnAir = Vec<(String, Vec<String>)>;

/// Who listens to each stream, kept as listens (docs/riarscast-stats-1.md). Lives in
/// `watch` alone: no lock.
struct Listens {
    /// `None` without Icecast's admin password or when no key could be made.
    day_key: Option<DayKey>,
    sessions: Sessions,
    /// Ended and not saved yet.
    closed: Vec<Closed>,
    /// The stations whose list failed last time: warned already.
    refused: HashSet<String>,
    /// Warned already: the map was full, or every listener came with Caddy's address.
    full: bool,
    proxied: bool,
    no_key: bool,
}

impl Listens {
    fn new() -> Listens {
        Listens { day_key: None, sessions: Sessions::new(MAX_OPEN), closed: Vec::new(), refused: HashSet::new(), full: false, proxied: false, no_key: false }
    }

    /// One turn: the streams on air now (`None` when Icecast did not answer), then each
    /// one's listeners; the listens that ended are saved. Without an answer only the
    /// listens unheard of for too long are closed.
    async fn follow(&mut self, state: &WebState, on_air: Option<OnAir>) {
        let (Some(host), Some(password)) = (state.0.icecast.clone(), state.0.icecast_admin.clone()) else {
            return;
        };
        let now = state.now();
        self.closed.extend(self.sessions.expire(now));
        if let Some(on_air) = on_air {
            self.listen(state, now, on_air, host, password).await;
        }
        self.save(state).await;
    }

    async fn save(&mut self, state: &WebState) {
        let closed = std::mem::take(&mut self.closed);
        if closed.is_empty() {
            return;
        }
        if let Err(e) = state.with_store(move |store| store.record_sessions(&closed)).await {
            log::warn!("{e}");
        }
    }

    /// The day's key, made or renewed; tried again next turn when there are no random
    /// numbers, keeping no key meanwhile.
    fn key(&mut self, now: i64) -> Option<&DayKey> {
        let made = match self.day_key.take() {
            Some(mut key) => key.roll(now).map(|()| key),
            None => DayKey::new(now.div_euclid(86_400)),
        };
        match made {
            Ok(key) => {
                self.no_key = false;
                self.day_key = Some(key);
            }
            Err(e) => {
                if !self.no_key {
                    self.no_key = true;
                    log::warn!("Listeners are not counted: {e}");
                }
            }
        }
        self.day_key.as_ref()
    }

    async fn listen(&mut self, state: &WebState, now: i64, on_air: OnAir, host: String, password: String) {
        self.closed.extend(self.sessions.on_air(&on_air.iter().map(|(slug, _)| slug.clone()).collect::<Vec<_>>()));
        if self.key(now).is_none() {
            return;
        }
        let asked = on_air.into_iter().map(|(slug, mounts)| {
            let (host, password) = (host.clone(), password.clone());
            tokio::task::spawn_blocking(move || {
                // One that fails makes the whole answer fail: its listeners would look gone.
                let list = mounts.iter().try_fold(Vec::new(), |mut all, mount| {
                    let xml = crate::stream::icecast_listclients(&host, &password, mount)?;
                    all.extend(parse_listclients(&xml)?);
                    Ok::<_, String>(all)
                });
                (slug, list)
            })
        });
        let proxy = state.0.trusted_proxy.map(|p| p.to_canonical());
        let countries = state.0.countries.as_ref().and_then(|(db, _)| db.get());
        let country = |ip: std::net::IpAddr| countries.as_ref().and_then(|c| c.lookup(ip));
        let (mut heard, mut via_proxy) = (0usize, 0usize);
        for answer in join_all(asked).await {
            let Ok((slug, list)) = answer else { continue };
            match list {
                Ok(mut listeners) => {
                    listeners.retain(|l| !state.0.hls.is_own(&l.user_agent));
                    listeners.extend(state.0.hls.listeners(&slug, now));
                    self.refused.remove(&slug);
                    heard += listeners.len();
                    via_proxy += listeners.iter().filter(|l| Some(l.ip.to_canonical()) == proxy).count();
                    let Some(key) = self.day_key.as_ref() else { continue };
                    let (ended, full) = self.sessions.seen(&slug, &listeners, now, key, &country);
                    self.closed.extend(ended);
                    if full && !self.full {
                        self.full = true;
                        log::warn!("Following {MAX_OPEN} listens already: new listeners are not counted");
                    }
                }
                Err(e) => {
                    if self.refused.insert(slug.clone()) {
                        log::warn!("Icecast does not list the listeners of {slug}: {e}");
                    }
                }
            }
        }
        if heard > 0 && via_proxy == heard && !self.proxied {
            self.proxied = true;
            log::warn!("Every listener comes with the proxy's address: Icecast lacks <x-forwarded-for>");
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
        let uno = Live { listeners: 3, since: Some("2026-12-17T09:58:10+00:00".into()), mounts: vec!["/radio-uno.mp3".into()] };
        let alone = streams(&serde_json::json!({ "icestats": { "source": one } })).unwrap();
        assert_eq!(alone, HashMap::from([("radio-uno".to_string(), uno.clone())]));
        let more = serde_json::json!([one, { "listenurl": "http://ice:8000/dos.mp3" }, { "listenurl": "http://ice:8000/other.ogg" }, {}]);
        let list = streams(&serde_json::json!({ "icestats": { "source": more } })).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!((&list["radio-uno"], &list["dos"]), (&uno, &Live { mounts: vec!["/dos.mp3".into()], ..Live::default() }));
        // The listeners of all the streams of one station, and the hour of the main one.
        let light = serde_json::json!({ "listenurl": "http://ice:8000/radio-uno.64.mp3", "listeners": 2, "stream_start_iso8601": "2026-12-17T11:00:00+0000" });
        for order in [serde_json::json!([one, light]), serde_json::json!([light, one])] {
            let list = streams(&serde_json::json!({ "icestats": { "source": order } })).unwrap();
            assert_eq!((list.len(), list["radio-uno"].listeners, &list["radio-uno"].since), (1, 5, &uno.since));
            assert_eq!(list["radio-uno"].mounts.len(), 2);
        }
        assert_eq!(streams(&serde_json::json!({ "icestats": {} })), Some(HashMap::new()));
        assert_eq!(streams(&serde_json::json!({})), None);
    }
}
