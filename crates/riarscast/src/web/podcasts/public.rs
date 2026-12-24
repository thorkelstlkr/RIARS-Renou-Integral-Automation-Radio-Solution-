//! What the listeners get of the podcasts (docs/riarscast-podcasts.md): the pages under
//! `/podcasts/{slug}`, the RSS for the applications, the covers and the audio. A draft, or
//! an episode whose time has not come, does not exist here.

use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};

use axum::body::{Body, Bytes};
use axum::extract::{Extension, Path as UrlPath, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use quick_xml::escape::escape;
use riars_source::limits::client_key;

use super::{not_found, picture, process};
use crate::podcasts::{valid_name, Task};
use crate::station::validate_slug;
use crate::store::podcasts::{Episode, Podcast};
use crate::web::listen::{csp, file};
use crate::web::{internal, json, json_error, recordings, too_many, ClientIp, WebState};

/// Files sent at once, to everybody and to one address. A player that has enough stops
/// taking it and loses its place, and asks for the rest when it needs it.
const PLACES: usize = 64;
const PER_CLIENT: usize = 12;
/// A listen is this much of an episode, or all of it.
const LISTEN_MS: u64 = 60_000;
/// Listeners remembered in a day, so that nobody counts twice.
const MAX_HEARD: usize = 200_000;

pub(crate) struct Podcasting {
    places: Arc<tokio::sync::Semaphore>,
    clients: Arc<Mutex<HashMap<String, usize>>>,
    heard: Arc<Mutex<Heard>>,
}

impl Default for Podcasting {
    fn default() -> Self {
        Self { places: Arc::new(tokio::sync::Semaphore::new(PLACES)), clients: Arc::default(), heard: Arc::default() }
    }
}

/// How much each listener took of each episode today. Only a number made with a key of this
/// run is kept of who they are, and only in memory.
#[derive(Default)]
struct Heard {
    key: RandomState,
    day: i64,
    bytes: HashMap<u64, u64>,
}

impl Heard {
    /// `true` the one time that `sent` more bytes make a listen of `enough`.
    fn add(&mut self, who: (&str, &str, &str), sent: u64, enough: u64, now: i64) -> bool {
        let day = now.div_euclid(86_400);
        if day != self.day || self.bytes.len() >= MAX_HEARD {
            *self = Heard { day, ..Heard::default() };
        }
        let total = self.bytes.entry(self.key.hash_one(who)).or_default();
        let before = *total;
        *total = total.saturating_add(sent);
        before < enough && *total >= enough
    }
}

/// One of the places, until dropped.
struct Place {
    clients: Arc<Mutex<HashMap<String, usize>>>,
    client: String,
    _permit: tokio::sync::OwnedSemaphorePermit,
}

impl Podcasting {
    fn place(&self, client: String) -> Option<Place> {
        let permit = Arc::clone(&self.places).try_acquire_owned().ok()?;
        let mut clients = self.clients.lock().unwrap_or_else(|e| e.into_inner());
        let count = clients.entry(client.clone()).or_default();
        if *count >= PER_CLIENT {
            return None;
        }
        *count += 1;
        drop(clients);
        Some(Place { clients: Arc::clone(&self.clients), client, _permit: permit })
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut clients = self.clients.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(count) = clients.get_mut(&self.client) {
            *count -= 1;
            if *count == 0 {
                clients.remove(&self.client);
            }
        }
    }
}

pub(crate) fn router(state: WebState) -> Router {
    let mut pages = Router::new();
    if let Some([html, js, css]) = state.0.panel.as_ref().map(|panel| panel.player.podcasts.clone()) {
        let (policy, js_policy, css_policy) = (csp("'none'"), csp("'none'"), csp("'none'"));
        // What the pages say is in their script; these only change what goes in the head.
        let (one, one_policy) = (html.clone(), policy.clone());
        pages = pages
            .route("/podcasts/{slug}", get(move |state, path| station_page(state, path, html, policy)))
            .route("/podcasts/{slug}/{podcast}", get(move |state, path| podcast_page(state, path, one, one_policy)))
            .route("/podcasts.js", get(move || async move { file(js, "text/javascript; charset=utf-8", &js_policy) }))
            .route("/podcasts.css", get(move || async move { file(css, "text/css; charset=utf-8", &css_policy) }));
    }
    pages
        .route("/listen/{slug}/podcasts", get(list))
        .route("/listen/{slug}/podcasts/{podcast}", get(show))
        .route("/podcasts/{slug}/{podcast}/feed.xml", get(feed))
        .route("/podcasts/{slug}/{podcast}/cover", get(cover))
        .route("/podcasts/{slug}/{podcast}/{file}", get(audio))
        .with_state(state)
}

/// The page with `head` in place of its title, or as it is and 404 when there is nothing.
fn page(html: &Bytes, head: Option<String>, policy: &HeaderValue) -> Response {
    let found = head.is_some();
    let body = match (head, std::str::from_utf8(html)) {
        (Some(head), Ok(text)) => Bytes::from(text.replacen("<title>Podcasts</title>", &head, 1)),
        _ => html.clone(),
    };
    let mut response = file(body, "text/html; charset=utf-8", policy);
    if !found {
        *response.status_mut() = StatusCode::NOT_FOUND;
    }
    response
}

/// `GET /podcasts/{slug}`.
async fn station_page(State(state): State<WebState>, UrlPath(slug): UrlPath<String>, html: Bytes, policy: HeaderValue) -> Response {
    if validate_slug(&slug).is_err() {
        return page(&html, None, &policy);
    }
    let now = state.now();
    let found = state
        .with_store(move |store| {
            let Some(station) = store.get(&slug)?.filter(|s| s.enabled) else { return Ok(None) };
            Ok(store.has_podcasts(&slug, now)?.then_some(station.name))
        })
        .await;
    match found {
        Ok(name) => page(&html, name.map(|name| format!("<title>Podcasts · {}</title>", escape(&name))), &policy),
        Err(e) => internal(e),
    }
}

/// `GET /podcasts/{slug}/{podcast}`: with what other sites show of a link to it, and where
/// a podcast application finds its RSS.
async fn podcast_page(
    State(state): State<WebState>,
    UrlPath((slug, podcast)): UrlPath<(String, String)>,
    html: Bytes,
    policy: HeaderValue,
) -> Response {
    let found = match find(&state, slug.clone(), podcast).await {
        Ok(found) => found,
        Err(response) if response.status() == StatusCode::NOT_FOUND => return page(&html, None, &policy),
        Err(response) => return response,
    };
    page(&html, Some(head(&state.0.origin, &slug, &found)), &policy)
}

fn head(origin: &str, slug: &str, found: &Found) -> String {
    let about = &found.podcast.about;
    let (title, station) = (escape(&about.title), escape(&found.station));
    let short: String = about.description.chars().take(300).collect();
    let short = escape(&short);
    let url = format!("{origin}/podcasts/{slug}/{}", found.podcast.slug);
    let image = found.podcast.cover.map(|at| format!("\n    <meta property=\"og:image\" content=\"{url}/cover?v={at}\" />")).unwrap_or_default();
    format!(
        "<title>{title} · {station}</title>\n    <link rel=\"alternate\" type=\"application/rss+xml\" title=\"{title}\" href=\"{url}/feed.xml\" />\n    \
         <meta name=\"description\" content=\"{short}\" />\n    <meta property=\"og:title\" content=\"{title}\" />\n    \
         <meta property=\"og:description\" content=\"{short}\" />\n    <meta property=\"og:url\" content=\"{url}\" />\n    \
         <meta property=\"og:site_name\" content=\"{station}\" />{image}"
    )
}

/// Fresh each time: an episode is public from its minute on.
fn fresh(body: &serde_json::Value) -> Response {
    let mut response = json(StatusCode::OK, body);
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// `GET /listen/{slug}/podcasts`: those with something to hear.
async fn list(State(state): State<WebState>, UrlPath(slug): UrlPath<String>) -> Response {
    if validate_slug(&slug).is_err() {
        return not_found();
    }
    let now = state.now();
    let found = state
        .with_store(move |store| {
            let Some(station) = store.get(&slug)?.filter(|s| s.enabled) else { return Ok(None) };
            let mut podcasts = Vec::new();
            for podcast in store.podcasts(&slug)? {
                let count = store.episodes(podcast.id)?.iter().filter(|e| e.public(now)).count();
                if count > 0 {
                    let mut shown = about(&podcast);
                    shown["episodes"] = count.into();
                    podcasts.push(shown);
                }
            }
            Ok(Some(serde_json::json!({ "name": station.name, "look": store.look(&slug)?, "podcasts": podcasts })))
        })
        .await;
    match found {
        Ok(Some(answer)) => fresh(&answer),
        Ok(None) => not_found(),
        Err(e) => internal(e),
    }
}

/// A podcast for its listeners. The email is only in the RSS.
fn about(podcast: &Podcast) -> serde_json::Value {
    let about = &podcast.about;
    serde_json::json!({
        "slug": podcast.slug, "title": about.title, "description": about.description, "author": about.author,
        "explicit": about.explicit, "cover": podcast.cover,
    })
}

struct Found {
    station: String,
    look: crate::store::pages::Look,
    podcast: Podcast,
    episodes: Vec<Episode>,
}

/// A podcast of a station that is on, with its public episodes; none, and it is not there.
async fn find(state: &WebState, slug: String, podcast: String) -> Result<Found, Response> {
    if validate_slug(&slug).is_err() || validate_slug(&podcast).is_err() {
        return Err(not_found());
    }
    let now = state.now();
    let found = state
        .with_store(move |store| {
            let Some(station) = store.get(&slug)?.filter(|s| s.enabled) else { return Ok(None) };
            let Some(podcast) = store.podcast(&slug, &podcast)? else { return Ok(None) };
            let mut episodes = store.episodes(podcast.id)?;
            episodes.retain(|e| e.public(now));
            let look = store.look(&slug)?;
            Ok((!episodes.is_empty()).then_some(Found { station: station.name, look, podcast, episodes }))
        })
        .await;
    found.map_err(internal)?.ok_or_else(not_found)
}

/// `GET /listen/{slug}/podcasts/{podcast}`.
async fn show(State(state): State<WebState>, UrlPath((slug, podcast)): UrlPath<(String, String)>) -> Response {
    let found = match find(&state, slug, podcast).await {
        Ok(found) => found,
        Err(response) => return response,
    };
    let episodes: Vec<_> = found
        .episodes
        .iter()
        .map(|e| {
            serde_json::json!({
                "file": e.file(), "title": e.text.title, "description": e.text.description, "published_at": e.text.published_at,
                "duration_ms": e.duration_ms, "size": e.size,
            })
        })
        .collect();
    fresh(&serde_json::json!({ "name": found.station, "look": found.look, "podcast": about(&found.podcast), "episodes": episodes }))
}

/// `GET /podcasts/{slug}/{podcast}/cover`.
async fn cover(State(state): State<WebState>, UrlPath((slug, podcast)): UrlPath<(String, String)>) -> Response {
    match find(&state, slug, podcast).await {
        Ok(found) => picture(&state, found.podcast.id).await,
        Err(response) => response,
    }
}

/// `GET /podcasts/{slug}/{podcast}/feed.xml`.
async fn feed(State(state): State<WebState>, UrlPath((slug, podcast)): UrlPath<(String, String)>) -> Response {
    match find(&state, slug.clone(), podcast).await {
        Ok(found) => (
            [(header::CONTENT_TYPE, "application/rss+xml; charset=utf-8"), (header::CACHE_CONTROL, "public, max-age=300"),
                (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")],
            rss(&state.0.origin, &slug, &found),
        )
            .into_response(),
        Err(response) => response,
    }
}

fn kind(ext: &str) -> &'static str {
    if ext == "m4a" { "audio/mp4" } else { "audio/mpeg" }
}

/// RSS 2.0 with the marks of Apple's directory, which the others read too.
fn rss(origin: &str, slug: &str, found: &Found) -> String {
    use std::fmt::Write;
    let (podcast, about) = (&found.podcast, &found.podcast.about);
    let page = format!("{origin}/podcasts/{slug}/{}", podcast.slug);
    let author = if about.author.is_empty() { &found.station } else { &about.author };
    let description = if about.description.trim().is_empty() { &about.title } else { &about.description };
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<rss version=\"2.0\" xmlns:itunes=\"http://www.itunes.com/dtds/podcast-1.0.dtd\" \
         xmlns:atom=\"http://www.w3.org/2005/Atom\">\n<channel>\n",
    );
    // Writing to a String cannot fail.
    let _ = writeln!(
        xml,
        "<title>{}</title>\n<link>{page}</link>\n<atom:link href=\"{page}/feed.xml\" rel=\"self\" type=\"application/rss+xml\"/>\n\
         <description>{}</description>\n<language>{}</language>\n<generator>RIARSCast</generator>\n<itunes:author>{}</itunes:author>\n\
         <itunes:category text=\"{}\"/>\n<itunes:explicit>{}</itunes:explicit>",
        escape(&about.title), escape(description), escape(&about.lang), escape(author), escape(&about.category), about.explicit,
    );
    if !about.email.is_empty() {
        let _ = writeln!(
            xml, "<itunes:owner><itunes:name>{}</itunes:name><itunes:email>{}</itunes:email></itunes:owner>",
            escape(author), escape(&about.email)
        );
    }
    if let Some(at) = podcast.cover {
        let _ = writeln!(
            xml, "<itunes:image href=\"{page}/cover?v={at}\"/>\n<image><url>{page}/cover?v={at}</url><title>{}</title><link>{page}</link></image>",
            escape(&about.title)
        );
    }
    for episode in &found.episodes {
        let at = episode.text.published_at.and_then(|at| chrono::DateTime::from_timestamp(at, 0)).unwrap_or_default();
        let _ = writeln!(
            xml,
            "<item>\n<title>{}</title>\n<description>{}</description>\n<guid isPermaLink=\"false\">{}</guid>\n<pubDate>{}</pubDate>\n\
             <enclosure url=\"{page}/{}\" length=\"{}\" type=\"{}\"/>\n<itunes:duration>{}</itunes:duration>\n</item>",
            escape(&episode.text.title), escape(&episode.text.description), episode.guid, at.to_rfc2822(), episode.file(), episode.size,
            kind(&episode.ext), episode.duration_ms / 1000,
        );
    }
    xml.push_str("</channel>\n</rss>\n");
    xml
}

/// `GET /podcasts/{slug}/{podcast}/{guid}.mp3`.
async fn audio(
    State(state): State<WebState>,
    Extension(ClientIp(ip)): Extension<ClientIp>,
    UrlPath((slug, podcast, file)): UrlPath<(String, String, String)>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    if !valid_name(&file) {
        return not_found();
    }
    let found = match find(&state, slug.clone(), podcast).await {
        Ok(found) => found,
        Err(response) => return response,
    };
    let Some(episode) = found.episodes.into_iter().find(|e| e.file() == file) else { return not_found() };
    let agent = headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    send(&state, &slug, &episode, &headers, method == Method::HEAD, ip, Some(agent)).await
}

/// The part of `size` bytes that a `Range` header asks for: `Ok(None)` is all of it, which
/// is also the answer to what is not understood, and `Err` a part that is not there.
fn part(range: Option<&str>, size: u64) -> Result<Option<(u64, u64)>, ()> {
    let Some((first, last)) = range.and_then(|r| r.trim().strip_prefix("bytes=")).and_then(|r| r.trim().split_once('-')) else { return Ok(None) };
    let number = |text: &str| (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())).then(|| text.parse::<u64>().unwrap_or(u64::MAX));
    let (from, to) = match (number(first), number(last)) {
        // The last so many bytes.
        (None, Some(0)) if first.is_empty() => return Err(()),
        (None, Some(n)) if first.is_empty() => (size.saturating_sub(n), size.saturating_sub(1)),
        (Some(from), None) if last.is_empty() => (from, size.saturating_sub(1)),
        (Some(from), Some(to)) if from <= to => (from, to.min(size.saturating_sub(1))),
        _ => return Ok(None),
    };
    if from >= size {
        return Err(());
    }
    Ok(Some((from, to - from + 1)))
}

/// An episode's audio, or the part asked for. With `agent` it is a listener, who counts.
pub(super) async fn send(
    state: &WebState,
    slug: &str,
    episode: &Episode,
    headers: &HeaderMap,
    head: bool,
    ip: IpAddr,
    agent: Option<String>,
) -> Response {
    let (size, etag) = (episode.size, format!("\"{}\"", episode.guid));
    let text = |name| headers.get(name).and_then(|v: &HeaderValue| v.to_str().ok());
    // The file of an episode never changes.
    let same = text(header::IF_RANGE).is_none_or(|tag| tag == etag);
    let wanted = part(text(header::RANGE).filter(|_| same), size);
    let (from, length) = match wanted {
        Ok(part) => part.unwrap_or((0, size)),
        Err(()) => {
            let mut response = json_error(StatusCode::RANGE_NOT_SATISFIABLE, "Not in the file");
            if let Ok(value) = HeaderValue::from_str(&format!("bytes */{size}")) {
                response.headers_mut().insert(header::CONTENT_RANGE, value);
            }
            return response;
        }
    };
    let body = if head { Ok(Body::empty()) } else { read(state, slug, episode, from, length, ip, agent).await };
    let mut response = match body {
        Ok(body) => Response::new(body),
        Err(response) => return response,
    };
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(kind(&episode.ext)));
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(length));
    headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("public, max-age=86400"));
    headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("default-src 'none'"));
    if let Ok(value) = HeaderValue::from_str(&etag) {
        headers.insert(header::ETAG, value);
    }
    if let (Ok(Some(_)), Ok(value)) = (wanted, HeaderValue::from_str(&format!("bytes {from}-{}/{size}", (from + length).saturating_sub(1)))) {
        headers.insert(header::CONTENT_RANGE, value);
        *response.status_mut() = StatusCode::PARTIAL_CONTENT;
    }
    response
}

async fn read(state: &WebState, slug: &str, episode: &Episode, from: u64, length: u64, ip: IpAddr, agent: Option<String>) -> Result<Body, Response> {
    let client = client_key(ip);
    let Some(place) = state.0.podcasting.place(client.clone()) else { return Err(too_many(10)) };
    let name = episode.file();
    let command = process(state, slug, &Task::Read { name: name.clone(), from, length }).await?;
    let (child, out, size) = recordings::open(command).await?;
    if size != episode.size {
        return Err(internal(format!("Podcasts: {name} of {slug:?} has {size} bytes and had {}", episode.size)));
    }
    let enough = (episode.size.saturating_mul(LISTEN_MS) / episode.duration_ms.max(1)).clamp(1, episode.size.max(1));
    let (heard, state, guid) = (Arc::clone(&state.0.podcasting.heard), state.clone(), episode.guid.clone());
    Ok(recordings::pour(child, out, length, place, move |sent| {
        let Some(agent) = &agent else { return };
        let now = state.now();
        if heard.lock().unwrap_or_else(|e| e.into_inner()).add((&guid, &client, agent), sent, enough, now) {
            let (state, guid) = (state.clone(), guid.clone());
            tokio::spawn(async move {
                if let Err(e) = state.with_store(move |store| store.count_download(&guid, now)).await {
                    log::warn!("{e}");
                }
            });
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::podcasts::{About, EpisodeText};

    #[test]
    fn the_part_asked_for() {
        for (range, want) in [
            (None, Ok(None)),
            (Some("bytes=0-"), Ok(Some((0, 100)))),
            (Some("bytes=10-19"), Ok(Some((10, 10)))),
            (Some("bytes=90-500"), Ok(Some((90, 10)))),
            (Some("bytes=-30"), Ok(Some((70, 30)))),
            (Some("bytes=-500"), Ok(Some((0, 100)))),
            (Some("bytes=99-99999999999999999999999"), Ok(Some((99, 1)))),
            (Some("bytes=100-"), Err(())),
            (Some("bytes=-0"), Err(())),
            // Not understood: all of it.
            (Some("bytes=5-2"), Ok(None)),
            (Some("bytes=0-1,5-6"), Ok(None)),
            (Some("bytes=-"), Ok(None)),
            (Some("bytes=a-5"), Ok(None)),
            (Some("bytes=+1-5"), Ok(None)),
            (Some("items=0-5"), Ok(None)),
        ] {
            assert_eq!(part(range, 100), want, "{range:?}");
        }
        assert_eq!(part(Some("bytes=0-"), 0), Err(()));
    }

    #[test]
    fn a_listener_counts_once_a_day_and_only_after_a_minute() {
        let mut heard = Heard::default();
        let (ana, bob) = (("e", "192.0.2.1", "VLC"), ("e", "192.0.2.2", "VLC"));
        assert!(!heard.add(ana, 2, 100, 0) && !heard.add(ana, 97, 100, 5));
        assert!(heard.add(ana, 1, 100, 9));
        assert!(!heard.add(ana, 500, 100, 9));
        assert!(heard.add(bob, 100, 100, 9));
        assert!(heard.add(("f", ana.1, ana.2), 100, 100, 9), "another episode");
        assert!(heard.add(ana, 100, 100, 86_400), "another day");
    }

    #[test]
    fn one_address_does_not_take_every_place() {
        let podcasting = Podcasting::default();
        let mut held: Vec<_> = (0..PER_CLIENT).map(|_| podcasting.place("a".into()).unwrap()).collect();
        assert!(podcasting.place("a".into()).is_none() && podcasting.place("b".into()).is_some());
        held.pop();
        assert!(podcasting.place("a".into()).is_some());
        drop(held);
        assert!(podcasting.clients.lock().unwrap().is_empty());
        assert_eq!(podcasting.places.available_permits(), PLACES);
    }

    #[test]
    fn the_feed_is_good_xml_whatever_the_texts_say() {
        let nasty = "<b>&\"'</title> ]]>";
        let about = About {
            title: nasty.into(), description: format!("{nasty}\n\u{1f399}"), author: String::new(), email: "a&b@example.com".into(),
            lang: "es".into(), category: "Society & Culture".into(), explicit: true,
        };
        let text = EpisodeText { title: nasty.into(), description: nasty.into(), published_at: Some(1_800_039_603) };
        let episode = Episode { guid: "0".repeat(32), ext: "m4a".into(), size: 123, duration_ms: 61_900, text };
        let podcast = Podcast { id: 1, slug: "noche".into(), about, cover: Some(7) };
        let found = Found { station: "Ràdio & Uno".into(), look: Default::default(), podcast, episodes: vec![episode] };
        let html = head("https://radio.example", "uno", &found);
        assert!(!html.contains("<b>") && !html.contains("\"'") && html.matches('<').count() == 9, "{html}");
        assert!(html.contains("href=\"https://radio.example/podcasts/uno/noche/feed.xml\"") && html.contains("/noche/cover?v=7\""), "{html}");
        let xml = rss("https://radio.example", "uno", &found);
        let mut reader = quick_xml::Reader::from_str(&xml);
        let (mut texts, mut tags) = (String::new(), 0);
        loop {
            match reader.read_event().unwrap() {
                quick_xml::events::Event::Eof => break,
                quick_xml::events::Event::Start(_) | quick_xml::events::Event::Empty(_) => tags += 1,
                quick_xml::events::Event::Text(text) => texts.push_str(text.as_ref()),
                _ => {}
            }
        }
        assert!(!xml.contains("<b>") && !texts.contains('<'), "{xml}");
        assert_eq!(tags, 26, "{xml}");
        for part in [
            "<link>https://radio.example/podcasts/uno/noche</link>",
            "<enclosure url=\"https://radio.example/podcasts/uno/noche/00000000000000000000000000000000.m4a\" length=\"123\" type=\"audio/mp4\"/>",
            "<itunes:duration>61</itunes:duration>",
            "<pubDate>Fri, 15 Jan 2027 19:00:03 +0000</pubDate>",
            "<itunes:author>Ràdio &amp; Uno</itunes:author>",
            "<itunes:category text=\"Society &amp; Culture\"/>",
            "<itunes:explicit>true</itunes:explicit>",
            "cover?v=7",
        ] {
            assert!(xml.contains(part), "{part} is not in {xml}");
        }
    }
}
