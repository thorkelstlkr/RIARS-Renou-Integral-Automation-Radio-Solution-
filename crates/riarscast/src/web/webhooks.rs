//! The stations' webhooks in the panel, and telling them what happens
//! (docs/riarscast-4b.md).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::StatusCode;
use axum::response::Response;
use serde::Deserialize;

use super::api::{audit_entry, no_content, parse, BoxResponse, Ctx};
use super::{internal, json, json_error, limits, too_many, WebState};
use crate::audit::{Action, Outcome};
use crate::plays::Air;
use crate::store::webhooks::Saved;
use crate::webhooks::{request, send, About, Event, Hook, Service, Texts, Watch, What};

/// Messages on their way at once, all stations together.
const AT_ONCE: usize = 16;
/// Second try of what is not a song: that a station is off is worth it.
const AGAIN: Duration = Duration::from_secs(30);

pub(crate) struct Sending {
    places: Arc<tokio::sync::Semaphore>,
    /// The webhooks with a message on its way: the next song does not wait for them.
    busy: Mutex<HashSet<i64>>,
    /// Tries from the panel, per station: 10 a minute.
    tries: Mutex<limits::Window>,
}

impl Default for Sending {
    fn default() -> Self {
        Self {
            places: Arc::new(tokio::sync::Semaphore::new(AT_ONCE)),
            busy: Mutex::default(),
            tries: Mutex::new(limits::Window::new(10, 60, 1024)),
        }
    }
}

/// What the watch of the stations keeps between turns.
#[derive(Default)]
pub(crate) struct Telling {
    watch: Watch,
    /// When each webhook was last told a song.
    songs: HashMap<i64, i64>,
}

impl Telling {
    /// One turn: what each station had on air. `air` has only the stations with a stream;
    /// one without it is silent.
    pub(crate) async fn turn(&mut self, state: &WebState, air: &HashMap<String, Air>) {
        let mut hooks = match state.with_store(|store| store.active_webhooks()).await {
            Ok(hooks) => hooks,
            Err(e) => return log::warn!("{e}"),
        };
        for (about, _) in &mut hooks {
            about.page = page(state, &about.slug);
        }
        let now = state.now();
        let slugs: HashSet<&str> = hooks.iter().map(|(about, _)| about.slug.as_str()).collect();
        let slugs: Vec<&str> = slugs.into_iter().collect();
        self.watch.keep(&slugs);
        self.songs.retain(|id, _| hooks.iter().any(|(_, hook)| hook.id == *id));
        let events: HashMap<String, Vec<Event>> =
            slugs.iter().map(|slug| (slug.to_string(), self.watch.seen(slug, air.get(*slug).unwrap_or(&Air::Silent), now))).collect();
        for (about, hook) in hooks {
            let mut mine: Vec<Event> = events[&about.slug].iter().filter(|e| hook.texts.contains_key(&e.what)).cloned().collect();
            let busy = state.0.sending.busy.lock().unwrap_or_else(|e| e.into_inner()).contains(&hook.id);
            let soon = self.songs.get(&hook.id).is_some_and(|last| now - last < i64::from(hook.gap_minutes) * 60);
            mine.retain(|e| e.what != What::Song || !(busy || soon));
            if mine.is_empty() {
                continue;
            }
            if mine.iter().any(|e| e.what == What::Song) {
                self.songs.insert(hook.id, now);
            }
            tokio::spawn(tell(state.clone(), about, hook, mine));
        }
    }
}

fn page(state: &WebState, slug: &str) -> String {
    format!("{}/listen/{slug}", state.0.origin)
}

/// Send one webhook its messages, in order.
async fn tell(state: WebState, about: About, hook: Hook, events: Vec<Event>) {
    let id = hook.id;
    state.0.sending.busy.lock().unwrap_or_else(|e| e.into_inner()).insert(id);
    for event in events {
        let mut result = deliver(&state, &about, &hook, &event).await;
        if event.what != What::Song && result.is_err_and(|e| e.passing()) {
            tokio::time::sleep(AGAIN).await;
            result = deliver(&state, &about, &hook, &event).await;
        }
        let (now, error) = (state.now(), result.err().map(|e| e.text()).unwrap_or_default());
        match state.with_store(move |store| store.webhook_sent(id, now, &error)).await {
            Ok(false) => {}
            Ok(true) => log::warn!("Station {}: webhook {:?} keeps failing and was turned off", about.slug, hook.name),
            Err(e) => log::warn!("{e}"),
        }
    }
    state.0.sending.busy.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
}

async fn deliver(state: &WebState, about: &About, hook: &Hook, event: &Event) -> Result<(), crate::webhooks::Failure> {
    let Some(request) = request(hook, event, about) else { return Ok(()) };
    let place = Arc::clone(&state.0.sending.places).acquire_owned().await;
    let sent = tokio::task::spawn_blocking(move || {
        let _place = place;
        send(&request)
    });
    sent.await.unwrap_or(Err(crate::webhooks::Failure::Unreachable))
}

fn slug(ctx: &Ctx) -> String {
    ctx.params.get("slug").cloned().unwrap_or_default()
}

fn id(ctx: &Ctx) -> Result<i64, Response> {
    let id = ctx.params.get("hook").and_then(|id| id.parse::<i64>().ok()).filter(|id| *id > 0);
    id.ok_or_else(|| json_error(StatusCode::BAD_REQUEST, "Not the number of a webhook"))
}

fn missing() -> Response {
    json_error(StatusCode::NOT_FOUND, "Not found")
}

/// `GET /api/stations/{slug}/webhooks`: without the addresses and tokens, only whose
/// server it is.
pub(crate) fn list(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let name = slug(&ctx);
        match ctx.state.with_store(move |store| store.webhooks(&name)).await {
            Ok(hooks) => {
                let hooks: Vec<_> = hooks
                    .iter()
                    .map(|h| {
                        serde_json::json!({
                            "id": h.id, "service": h.service, "name": h.name, "host": h.host(), "chat": h.chat,
                            "has_secret": !h.secret.is_empty(), "texts": h.texts, "gap_minutes": h.gap_minutes,
                            "enabled": h.enabled, "last_at": h.last_at, "last_error": h.last_error,
                        })
                    })
                    .collect();
                json(StatusCode::OK, &serde_json::json!({ "webhooks": hooks }))
            }
            Err(e) => internal(e),
        }
    })
}

#[derive(Deserialize)]
struct Body {
    service: Service,
    name: String,
    /// Left out when changing a webhook: as it was.
    url: Option<String>,
    secret: Option<String>,
    #[serde(default)]
    chat: String,
    texts: Texts,
    #[serde(default)]
    gap_minutes: u16,
    #[serde(default = "yes")]
    enabled: bool,
}

fn yes() -> bool {
    true
}

/// `POST /api/stations/{slug}/webhooks`
pub(crate) fn create(ctx: Ctx) -> BoxResponse {
    Box::pin(save(ctx, None))
}

/// `PUT /api/stations/{slug}/webhooks/{hook}`
pub(crate) fn update(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        match id(&ctx) {
            Ok(id) => save(ctx, Some(id)).await,
            Err(response) => response,
        }
    })
}

async fn save(ctx: Ctx, id: Option<i64>) -> Response {
    let body: Body = match parse(&ctx) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let slug = slug(&ctx);
    let old = match id {
        None => None,
        Some(id) => {
            let name = slug.clone();
            match ctx.state.with_store(move |store| store.webhook(&name, id)).await {
                Ok(Some(old)) if old.service == body.service => Some(old),
                Ok(Some(_)) => return json_error(StatusCode::BAD_REQUEST, "A webhook keeps its service"),
                Ok(None) => return missing(),
                Err(e) => return internal(e),
            }
        }
    };
    let (old_url, old_secret, old_host) = old.as_ref().map(|o| (o.url.clone(), o.secret.clone(), o.host())).unwrap_or_default();
    let keeps_secret = body.secret.is_none() && !old_secret.is_empty();
    let mut hook = Hook {
        id: id.unwrap_or(0),
        service: body.service,
        name: body.name,
        url: body.url.unwrap_or(old_url),
        secret: body.secret.unwrap_or(old_secret),
        chat: body.chat,
        texts: body.texts,
        gap_minutes: body.gap_minutes,
        enabled: body.enabled,
        last_at: None,
        last_error: String::new(),
        failures: 0,
    };
    if let Err(why) = hook.check() {
        return json_error(StatusCode::BAD_REQUEST, &why);
    }
    // A token somebody else typed must not be sent to another server.
    if keeps_secret && hook.host() != old_host {
        return json_error(StatusCode::BAD_REQUEST, "Another server needs its own token");
    }
    let detail = serde_json::json!({ "name": hook.name, "service": hook.service, "host": hook.host(), "enabled": hook.enabled });
    let name = slug.clone();
    match ctx.state.with_store(move |store| store.save_webhook(&name, &hook)).await {
        Ok(Saved::Id(id)) => {
            ctx.state.audit(audit_entry(&ctx, Action::WebhookSet, Outcome::Ok).station(&slug).detail(detail)).await;
            json(StatusCode::OK, &serde_json::json!({ "id": id }))
        }
        Ok(Saved::TooMany) => json_error(StatusCode::CONFLICT, "The station has as many webhooks as it can"),
        Ok(Saved::Missing) => missing(),
        Err(e) => internal(e),
    }
}

/// `DELETE /api/stations/{slug}/webhooks/{hook}`
pub(crate) fn remove(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let id = match id(&ctx) {
            Ok(id) => id,
            Err(response) => return response,
        };
        let slug = slug(&ctx);
        let name = slug.clone();
        match ctx.state.with_store(move |store| store.delete_webhook(&name, id)).await {
            Ok(Some(name)) => {
                let detail = serde_json::json!({ "name": name });
                ctx.state.audit(audit_entry(&ctx, Action::WebhookDelete, Outcome::Ok).station(&slug).detail(detail)).await;
                no_content()
            }
            Ok(None) => missing(),
            Err(e) => internal(e),
        }
    })
}

/// `POST /api/stations/{slug}/webhooks/{hook}/test`: send its first message now, with
/// made-up data. Answers `{"error": ""}`, or why it failed.
pub(crate) fn test(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let id = match id(&ctx) {
            Ok(id) => id,
            Err(response) => return response,
        };
        let (slug, now) = (slug(&ctx), ctx.state.now());
        if let Err(wait) = ctx.state.0.sending.tries.lock().unwrap_or_else(|e| e.into_inner()).hit(&slug, now) {
            return too_many(wait);
        }
        let name = slug.clone();
        let read = ctx.state.with_store(move |store| Ok((store.webhook(&name, id)?, store.get(&name)?))).await;
        let (hook, station) = match read {
            Ok((Some(hook), Some(station))) => (hook, station),
            Ok(_) => return missing(),
            Err(e) => return internal(e),
        };
        let Some(what) = hook.texts.keys().next().copied() else { return missing() };
        let about = About { page: page(&ctx.state, &slug), slug, name: station.name };
        let result = deliver(&ctx.state, &about, &hook, &Event::sample(what, now)).await;
        json(StatusCode::OK, &serde_json::json!({ "error": result.err().map(|e| e.text()).unwrap_or_default() }))
    })
}
