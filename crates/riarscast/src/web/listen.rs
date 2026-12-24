//! The listeners' page (docs/riarscast-listen.md): `/listen/{slug}`, the same player for
//! frames in other websites (`/embed/{slug}`), what is on air and the station's logo. All
//! of it is public, as the stream is: only what a listener already gets, or what the
//! station chose to show. Its files hold none of the panel's code.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::{Path as UrlPath, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;

use super::api::{audit_entry, no_content, parse, BoxResponse, Ctx};
use super::{internal, json, json_error, WebState};
use crate::audit::{Action, Outcome};
use crate::station::validate_slug;
use crate::store::pages::{Look, LOGO_MAX};

/// How long an answer about what is on air is kept: however many listeners ask, the
/// station is asked once in this time.
const FRESH: Duration = Duration::from_secs(4);
/// The longest artist or title shown.
pub(crate) const MAX_TEXT: usize = 200;

/// An answer may go in a frame of another website: `finish` sends no `X-Frame-Options`.
#[derive(Clone)]
pub(crate) struct Framed;

#[derive(Clone)]
pub struct Player {
    html: Bytes,
    js: Bytes,
    css: Bytes,
    /// The looks to choose from, for the console.
    templates: Bytes,
    /// The podcasts' page (podcasts/public.rs).
    pub(super) podcasts: [Bytes; 3],
}

impl Player {
    /// `player.html`, `player.js`, `player.css`, `templates.json` and the podcasts' three
    /// of the panel's folder.
    pub fn load(dir: &Path) -> Result<Player, String> {
        let read = |name: &str| super::panel::read(&dir.join(name));
        Ok(Player {
            html: read("player.html")?,
            js: read("player.js")?,
            css: read("player.css")?,
            templates: read("templates.json")?,
            podcasts: [read("podcasts.html")?, read("podcasts.js")?, read("podcasts.css")?],
        })
    }
}

/// What each station last said is on air, and when it was asked.
#[derive(Default)]
pub(crate) struct OnAirCache(Mutex<HashMap<String, (Instant, serde_json::Value)>>);

impl OnAirCache {
    /// The kept answer, and whether the caller must ask the station again. Only one
    /// caller is told to: the others go on with the old answer meanwhile.
    fn take(&self, slug: &str, now: Instant) -> (serde_json::Value, bool) {
        let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let entry = map.entry(slug.to_string()).or_insert((now, serde_json::Value::Null));
        let ask = entry.1.is_null() || now.duration_since(entry.0) >= FRESH;
        if ask {
            entry.0 = now;
            if entry.1.is_null() {
                entry.1 = silence();
            }
        }
        (entry.1.clone(), ask)
    }

    fn put(&self, slug: &str, value: serde_json::Value) {
        let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        map.insert(slug.to_string(), (Instant::now(), value));
    }
}

fn silence() -> serde_json::Value {
    serde_json::json!({ "playing": false, "artist": "", "title": "", "requests": false })
}

/// What a listener may know of a station's `GET /api/v1/status`.
fn on_air(status: &serde_json::Value) -> serde_json::Value {
    let engine = &status["engine"];
    let item = &engine["on_air"];
    // A remote DJ is on air whatever the station's own list does.
    let playing = item.is_object() && (engine["state"] == "Playing" || engine["remote_dj"].is_string());
    let requests = status["requests"] == true;
    if !playing {
        let mut answer = silence();
        answer["requests"] = requests.into();
        return answer;
    }
    let text = |name: &str| item[name].as_str().unwrap_or("").chars().take(MAX_TEXT).collect::<String>();
    serde_json::json!({ "playing": true, "artist": text("artist"), "title": text("title"), "requests": requests })
}

async fn ask_station(state: &WebState, slug: &str) -> serde_json::Value {
    let Some(addr) = state.0.running.get(slug) else { return silence() };
    let Some(token) = state.0.proxy.station_token(slug) else { return silence() };
    match tokio::task::spawn_blocking(move || crate::stream::status(addr.port(), &token)).await {
        Ok(Ok(status)) => on_air(&status),
        Ok(Err(e)) => {
            log::debug!("Listeners' page: station {slug:?} did not say what is on air: {e}");
            silence()
        }
        Err(_) => silence(),
    }
}

/// What the station plays, at most `FRESH` old.
pub(crate) async fn now_on_air(state: &WebState, slug: &str) -> serde_json::Value {
    let (mut answer, ask) = state.0.on_air.take(slug, Instant::now());
    if ask {
        answer = ask_station(state, slug).await;
        state.0.on_air.put(slug, answer.clone());
    }
    answer
}

fn not_found() -> Response {
    json_error(StatusCode::NOT_FOUND, "Not found")
}

/// `GET /listen/{slug}/now`.
async fn now(State(state): State<WebState>, UrlPath(slug): UrlPath<String>) -> Response {
    if validate_slug(&slug).is_err() {
        return not_found();
    }
    let (name, at) = (slug.clone(), state.now());
    let found = state
        .with_store(move |store| match store.get(&name)? {
            Some(station) if station.enabled => Ok(Some((station, store.look(&name)?, store.bitrates(&name)?, store.has_podcasts(&name, at)?))),
            _ => Ok(None),
        })
        .await;
    let (station, look, bitrates, podcasts) = match found {
        Ok(Some(found)) => found,
        Ok(None) => return not_found(),
        Err(e) => return internal(e),
    };
    let mut answer = now_on_air(&state, &slug).await;
    answer["name"] = station.name.into();
    answer["lang"] = station.lang.into();
    answer["look"] = serde_json::json!(look);
    answer["podcasts"] = podcasts.into();
    answer["bitrates"] = serde_json::json!(bitrates);
    let mut response = json(StatusCode::OK, &answer);
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// `GET /listen/{slug}/logo`. Its address changes with the picture (`?v=`).
async fn logo(State(state): State<WebState>, UrlPath(slug): UrlPath<String>) -> Response {
    if validate_slug(&slug).is_err() {
        return not_found();
    }
    match state.with_store(move |store| store.logo(&slug)).await {
        Ok(Some(png)) => {
            let mut response = (StatusCode::OK, png).into_response();
            let headers = response.headers_mut();
            headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/png"));
            headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("public, max-age=86400"));
            headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("default-src 'none'"));
            response
        }
        Ok(None) => not_found(),
        Err(e) => internal(e),
    }
}

pub(super) fn file(body: Bytes, kind: &'static str, csp: &HeaderValue) -> Response {
    let mut response = (StatusCode::OK, body).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    headers.insert(header::CONTENT_SECURITY_POLICY, csp.clone());
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    response
}

/// The policy of what listeners see: only this address, and where it may be framed.
pub(super) fn csp(frames: &str) -> HeaderValue {
    HeaderValue::from_str(&format!("default-src 'self'; frame-ancestors {frames}; base-uri 'none'; form-action 'none'"))
        .expect("a fixed text is a valid header")
}

pub(crate) fn router(state: WebState) -> Router {
    let Some(player) = state.0.panel.as_ref().map(|panel| panel.player.clone()) else { return Router::new() };
    let (closed, open) = (csp("'none'"), csp("*"));
    let page = |csp: HeaderValue, framed: bool| {
        let html = player.html.clone();
        move |UrlPath(slug): UrlPath<String>| async move {
            if validate_slug(&slug).is_err() {
                return not_found();
            }
            let mut response = file(html, "text/html; charset=utf-8", &csp);
            if framed {
                response.extensions_mut().insert(Framed);
            }
            response
        }
    };
    let (js, css, csp) = (player.js.clone(), player.css.clone(), closed.clone());
    let (css_csp, templates_csp, templates) = (closed.clone(), closed.clone(), player.templates.clone());
    Router::new()
        .route("/listen/{slug}", get(page(closed, false)))
        .route("/embed/{slug}", get(page(open, true)))
        .route("/listen/{slug}/now", get(now))
        .route("/listen/{slug}/logo", get(logo))
        .route("/player.js", get(move || async move { file(js, "text/javascript; charset=utf-8", &csp) }))
        .route("/player.css", get(move || async move { file(css, "text/css; charset=utf-8", &css_csp) }))
        .route("/templates.json", get(move || async move { file(templates, "application/json", &templates_csp) }))
        .with_state(state)
}

fn slug_of(ctx: &Ctx) -> String {
    ctx.params.get("slug").cloned().unwrap_or_default()
}

/// `PUT /api/stations/{slug}/page`: the style and the text.
pub(crate) fn set_look(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let look: Look = match parse(&ctx) {
            Ok(look) => look,
            Err(response) => return response,
        };
        if let Err(e) = look.validate() {
            return json_error(StatusCode::BAD_REQUEST, &e);
        }
        let slug = slug_of(&ctx);
        let detail = serde_json::json!({ "style": look.style, "text": look.text });
        let station = slug.clone();
        if let Err(e) = ctx.state.with_store(move |store| store.set_look(&station, &look)).await {
            return internal(e);
        }
        ctx.state.audit(audit_entry(&ctx, Action::StationPage, Outcome::Ok).station(&slug).detail(detail)).await;
        no_content()
    })
}

/// `PUT /api/stations/{slug}/logo`: the body is a PNG.
pub(crate) fn set_logo(mut ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let body = ctx.stream.get_mut().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default();
        let read = tokio::time::timeout(Duration::from_secs(60), axum::body::to_bytes(body, LOGO_MAX)).await;
        let Ok(Ok(png)) = read else {
            return json_error(StatusCode::PAYLOAD_TOO_LARGE, "The logo is larger than 1 MB");
        };
        if !crate::store::pages::is_logo(&png) {
            return json_error(StatusCode::UNPROCESSABLE_ENTITY, "The logo must be a PNG of at most 1024 x 1024");
        }
        save_logo(ctx, Some(png.to_vec())).await
    })
}

/// `DELETE /api/stations/{slug}/logo`.
pub(crate) fn remove_logo(ctx: Ctx) -> BoxResponse {
    Box::pin(save_logo(ctx, None))
}

async fn save_logo(ctx: Ctx, png: Option<Vec<u8>>) -> Response {
    let slug = slug_of(&ctx);
    let detail = serde_json::json!({ "logo": png.as_ref().map_or(0, Vec::len) });
    let station = slug.clone();
    let at = ctx.state.now();
    if let Err(e) = ctx.state.with_store(move |store| store.set_logo(&station, png.as_deref(), at)).await {
        return internal(e);
    }
    ctx.state.audit(audit_entry(&ctx, Action::StationPage, Outcome::Ok).station(&slug).detail(detail)).await;
    no_content()
}

/// Whether the player's answer may be framed (`finish`).
pub(crate) fn framed(response: &Response) -> bool {
    response.extensions().get::<Framed>().is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listeners_learn_only_what_is_on_air() {
        let status = |state: &str, dj: serde_json::Value, item: serde_json::Value| {
            serde_json::json!({ "library_tracks": 9, "engine": { "state": state, "volume": 1.0, "remote_dj": dj, "on_air": item } })
        };
        let item = serde_json::json!({ "artist": "Ana", "title": "x".repeat(500) });
        let shown = on_air(&status("Playing", serde_json::Value::Null, item.clone()));
        assert_eq!(shown["artist"], "Ana");
        assert_eq!(shown["title"].as_str().unwrap().len(), MAX_TEXT);
        assert_eq!(shown.as_object().unwrap().len(), 4);
        assert_eq!(shown["requests"], false);
        assert_eq!(on_air(&serde_json::json!({ "requests": true }))["requests"], true);
        assert_eq!(on_air(&status("Paused", serde_json::Value::Null, item.clone())), silence());
        assert_eq!(on_air(&status("Paused", "Eva".into(), item))["playing"], true);
        assert_eq!(on_air(&status("Playing", serde_json::Value::Null, serde_json::Value::Null)), silence());
        assert_eq!(on_air(&serde_json::Value::Null), silence());
    }

    #[test]
    fn many_listeners_ask_the_station_once() {
        let cache = OnAirCache::default();
        let start = Instant::now();
        assert!(cache.take("uno", start).1);
        assert!(!cache.take("uno", start).1, "another is asking");
        cache.put("uno", serde_json::json!({ "playing": true }));
        assert_eq!(cache.take("uno", Instant::now()), (serde_json::json!({ "playing": true }), false));
        assert!(cache.take("uno", Instant::now() + FRESH).1);
        assert!(!cache.take("uno", Instant::now() + FRESH).1);
    }
}
