//! What a station tells other services (docs/riarscast-4b.md): what happened, what each
//! service is sent and the sending itself. The destination is chosen by the station's
//! people, so its address is checked after resolving the name, and nothing the service
//! answers goes back to them but how it went.

use std::collections::{BTreeMap, HashMap};
use std::net::IpAddr;
use std::time::Duration;

use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use ureq::http::Uri;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

use crate::plays::{Air, Kind as Piece};

/// Most webhooks of one station.
pub const MAX_HOOKS: usize = 10;
pub const MAX_GAP: u16 = 1440;
/// Failures in a row after which a webhook is turned off.
pub const MAX_FAILURES: u32 = 20;
const MAX_TEXT: usize = 500;
/// The message as sent: Mastodon's own limit, and enough for the rest.
const MAX_MESSAGE: usize = 500;
const TIMEOUT: Duration = Duration::from_secs(8);
/// Nothing on air for this long is worth telling.
const OFF_AFTER: i64 = 120;
/// A DJ who comes back before this has not finished.
const DJ_GONE_AFTER: i64 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Service {
    Discord,
    Telegram,
    Mastodon,
    Generic,
}

impl Service {
    pub fn as_str(self) -> &'static str {
        match self {
            Service::Discord => "discord",
            Service::Telegram => "telegram",
            Service::Mastodon => "mastodon",
            Service::Generic => "generic",
        }
    }

    pub fn parse(name: &str) -> Option<Service> {
        [Service::Discord, Service::Telegram, Service::Mastodon, Service::Generic].into_iter().find(|s| s.as_str() == name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    Song,
    DjOn,
    DjOff,
    OffAir,
    OnAir,
}

impl What {
    pub fn as_str(self) -> &'static str {
        match self {
            What::Song => "song",
            What::DjOn => "dj_on",
            What::DjOff => "dj_off",
            What::OffAir => "off_air",
            What::OnAir => "on_air",
        }
    }
}

/// The text for each thing a webhook tells; what has none is not told.
pub type Texts = BTreeMap<What, String>;

/// One webhook. `url` and `secret` may hold a password: never logged, never sent back.
#[derive(Clone, PartialEq, Eq)]
pub struct Hook {
    pub id: i64,
    pub service: Service,
    pub name: String,
    /// Empty for Telegram.
    pub url: String,
    /// The bot's token (Telegram), the access token (Mastodon) or the signing key.
    pub secret: String,
    /// Telegram's chat.
    pub chat: String,
    pub texts: Texts,
    /// Minutes between two songs told.
    pub gap_minutes: u16,
    pub enabled: bool,
    pub last_at: Option<i64>,
    /// How the last one failed (`Failure::text`); empty when it did not.
    pub last_error: String,
    pub failures: u32,
}

impl Hook {
    /// Tidy and check what a client sent.
    pub fn check(&mut self) -> Result<(), String> {
        for text in [&mut self.name, &mut self.url, &mut self.secret, &mut self.chat] {
            *text = text.trim().to_string();
            if text.chars().any(char::is_control) {
                return Err("Control characters are not allowed".into());
            }
        }
        if !(1..=60).contains(&self.name.chars().count()) {
            return Err("The name needs 1 to 60 characters".into());
        }
        if self.secret.len() > 200 || !self.secret.is_ascii() {
            return Err("The token is too long or has strange characters".into());
        }
        if self.gap_minutes > MAX_GAP {
            return Err(format!("At most {MAX_GAP} minutes between songs"));
        }
        self.texts.retain(|_, text| !text.trim().is_empty());
        if self.texts.is_empty() {
            return Err("Nothing to tell: every message is empty".into());
        }
        if self.texts.values().any(|text| text.chars().count() > MAX_TEXT) {
            return Err(format!("A message has at most {MAX_TEXT} characters"));
        }
        if self.service != Service::Telegram {
            self.chat.clear();
        }
        match self.service {
            Service::Telegram => {
                self.url.clear();
                let (bot, key) = self.secret.split_once(':').unwrap_or_default();
                let key_ok = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'-';
                if bot.is_empty() || !bot.bytes().all(|b| b.is_ascii_digit()) || key.len() < 20 || !key.bytes().all(key_ok) {
                    return Err("That is not a Telegram bot token".into());
                }
                let name_ok = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
                let is_chat = match self.chat.strip_prefix('@') {
                    Some(name) => !name.is_empty() && name.bytes().all(name_ok),
                    None => self.chat.parse::<i64>().is_ok(),
                };
                if !is_chat || self.chat.len() > 64 {
                    return Err("The chat is a number or @name".into());
                }
            }
            Service::Discord => {
                self.secret.clear();
                let uri = address(&self.url)?;
                let host = uri.host().unwrap_or("").to_ascii_lowercase();
                let known = ["discord.com", "discordapp.com", "canary.discord.com", "ptb.discord.com"].contains(&host.as_str());
                if !known || uri.port().is_some() || !uri.path().starts_with("/api/webhooks/") {
                    return Err("That is not the address of a Discord webhook".into());
                }
            }
            Service::Mastodon => {
                let uri = address(&self.url)?;
                if self.secret.is_empty() || self.secret.contains(' ') {
                    return Err("Mastodon needs an access token".into());
                }
                self.url = format!("https://{}", uri.authority().map_or("", |a| a.as_str()));
            }
            Service::Generic => {
                address(&self.url)?;
            }
        }
        Ok(())
    }

    /// The server it sends to, without the rest of the address.
    pub fn host(&self) -> String {
        if self.service == Service::Telegram {
            return "api.telegram.org".into();
        }
        self.url.parse::<Uri>().ok().and_then(|uri| uri.authority().map(|a| a.to_string())).unwrap_or_default()
    }
}

/// An `https` address with a host and no user.
fn address(url: &str) -> Result<Uri, String> {
    let bad = || "That is not an https address".to_string();
    if url.len() > 500 || !url.is_ascii() || url.contains([' ', '#', '\\']) {
        return Err(bad());
    }
    let uri: Uri = url.parse().map_err(|_| bad())?;
    let authority = uri.authority().ok_or_else(bad)?;
    if uri.scheme_str() != Some("https") || authority.as_str().contains('@') || authority.host().is_empty() {
        return Err(bad());
    }
    Ok(uri)
}

/// Something that happened in a station.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub what: What,
    pub artist: String,
    pub title: String,
    pub dj: String,
    pub at: i64,
}

impl Event {
    fn new(what: What, at: i64) -> Event {
        Event { what, artist: String::new(), title: String::new(), dj: String::new(), at }
    }

    /// For the button that tries a webhook out.
    pub fn sample(what: What, at: i64) -> Event {
        Event { artist: "RIARS".into(), title: "Test".into(), dj: "DJ".into(), ..Event::new(what, at) }
    }
}

/// The station an event is from.
#[derive(Clone)]
pub struct About {
    pub slug: String,
    pub name: String,
    /// Its listeners' page.
    pub page: String,
}

struct Station {
    /// Artist and title of the last song told.
    song: Option<(String, String)>,
    dj: Option<String>,
    /// When the DJ was missed first.
    dj_gone: Option<i64>,
    heard: i64,
    off: bool,
}

/// What each station with webhooks was doing, to tell only what changes. A station seen
/// for the first time tells nothing: what it has on air began before.
#[derive(Default)]
pub struct Watch(HashMap<String, Station>);

impl Watch {
    /// Keep only these stations.
    pub fn keep(&mut self, stations: &[&str]) {
        self.0.retain(|slug, _| stations.contains(&slug.as_str()));
    }

    pub fn seen(&mut self, slug: &str, air: &Air, now: i64) -> Vec<Event> {
        let playing = match air {
            Air::Unknown => return Vec::new(),
            Air::Silent => None,
            Air::Playing(p) => Some(p),
        };
        let dj = playing.filter(|p| p.kind == Piece::Dj).map(|p| p.title.clone());
        let song = playing.filter(|p| p.kind == Piece::Music && !p.title.is_empty()).map(|p| (p.artist.clone(), p.title.clone()));
        let Some(was) = self.0.get_mut(slug) else {
            self.0.insert(slug.into(), Station { song, dj, dj_gone: None, heard: now, off: playing.is_none() });
            return Vec::new();
        };
        let mut events = Vec::new();
        if playing.is_some() {
            was.heard = now;
            if std::mem::take(&mut was.off) {
                events.push(Event::new(What::OnAir, now));
            }
        } else if !was.off && now - was.heard >= OFF_AFTER {
            was.off = true;
            events.push(Event::new(What::OffAir, now));
        }
        if dj.is_some() && dj == was.dj {
            was.dj_gone = None;
        } else if let Some(gone) = was.dj.clone() {
            let since = *was.dj_gone.get_or_insert(now);
            if dj.is_some() || now - since >= DJ_GONE_AFTER {
                events.push(Event { dj: gone, ..Event::new(What::DjOff, now) });
                (was.dj, was.dj_gone) = (None, None);
            }
        }
        if let (None, Some(dj)) = (&was.dj, dj) {
            events.push(Event { dj: dj.clone(), ..Event::new(What::DjOn, now) });
            was.dj = Some(dj);
        }
        if song.is_some() && song != was.song {
            let (artist, title) = song.clone().unwrap_or_default();
            events.push(Event { artist, title, ..Event::new(What::Song, now) });
            was.song = song;
        }
        events
    }
}

/// The message: the webhook's text with what it names filled in, in one pass, so a title
/// with `{dj}` in it stays as it is.
fn message(text: &str, event: &Event, about: &About) -> String {
    // The "@" of a title must not call anybody.
    let quiet = |value: &str| value.replace('@', "@\u{200b}");
    let mut out = String::new();
    let mut rest = text.trim();
    while let Some(at) = rest.find('{') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let names: [(&str, String); 5] = [
            ("{station}", quiet(&about.name)),
            ("{artist}", quiet(&event.artist)),
            ("{title}", quiet(&event.title)),
            ("{dj}", quiet(&event.dj)),
            ("{url}", about.page.clone()),
        ];
        match names.iter().find(|(name, _)| rest.starts_with(name)) {
            Some((name, value)) => {
                out.push_str(value);
                rest = &rest[name.len()..];
            }
            None => {
                out.push('{');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    // A song without artist leaves " - Title".
    let out = out.trim().trim_start_matches("- ").trim_end_matches(" -");
    out.chars().take(MAX_MESSAGE).collect()
}

/// What goes out.
pub struct Request {
    pub url: String,
    pub headers: Vec<(&'static str, String)>,
    pub body: String,
}

/// `None` when the webhook does not tell this.
pub fn request(hook: &Hook, event: &Event, about: &About) -> Option<Request> {
    let text = message(hook.texts.get(&event.what)?, event, about);
    let (url, body) = match hook.service {
        Service::Discord => (hook.url.clone(), serde_json::json!({ "content": text, "allowed_mentions": { "parse": [] } })),
        Service::Telegram => (
            format!("https://api.telegram.org/bot{}/sendMessage", hook.secret),
            serde_json::json!({ "chat_id": hook.chat, "text": text }),
        ),
        Service::Mastodon => (format!("{}/api/v1/statuses", hook.url), serde_json::json!({ "status": text })),
        Service::Generic => (
            hook.url.clone(),
            serde_json::json!({
                "event": event.what.as_str(), "station": about.slug, "name": about.name, "url": about.page, "at": event.at,
                "artist": event.artist, "title": event.title, "dj": event.dj, "text": text,
            }),
        ),
    };
    let body = body.to_string();
    let mut headers = vec![("content-type", "application/json".to_string())];
    match hook.service {
        Service::Mastodon => headers.push(("authorization", format!("Bearer {}", hook.secret))),
        Service::Generic if !hook.secret.is_empty() => {
            let mut mac = Hmac::<Sha256>::new_from_slice(hook.secret.as_bytes()).ok()?;
            mac.update(body.as_bytes());
            let sum = data_encoding::HEXLOWER.encode(&mac.finalize().into_bytes());
            headers.push(("x-riars-signature", format!("sha256={sum}")));
        }
        _ => {}
    }
    Some(Request { url, headers, body })
}

/// Why a message did not arrive. Nothing of the answer nor of the address is in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// The name leads to this server or to a private network.
    Forbidden,
    Unreachable,
    Timeout,
    Status(u16),
}

impl Failure {
    /// As kept and as the panel reads it.
    pub fn text(self) -> String {
        match self {
            Failure::Forbidden => "forbidden".into(),
            Failure::Unreachable => "unreachable".into(),
            Failure::Timeout => "timeout".into(),
            Failure::Status(code) => code.to_string(),
        }
    }

    /// Whether another try soon may work.
    pub fn passing(self) -> bool {
        match self {
            Failure::Forbidden => false,
            Failure::Unreachable | Failure::Timeout => true,
            Failure::Status(code) => code >= 500 || code == 429,
        }
    }
}

/// Whether a webhook may go to this address: never this server nor a private network,
/// also when the address itself was written.
fn public(ip: IpAddr) -> bool {
    riars_source::hosts::address_allowed("a-name", ip)
}

/// Resolves the name and refuses it whole if any of its addresses is not public. ureq
/// connects to these very addresses, so a name that changes afterwards gains nothing.
#[derive(Debug)]
struct PublicOnly(DefaultResolver);

impl Resolver for PublicOnly {
    fn resolve(&self, uri: &Uri, config: &ureq::config::Config, timeout: NextTimeout) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let found = self.0.resolve(uri, config, timeout)?;
        if found.iter().all(|a| public(a.ip())) {
            Ok(found)
        } else {
            Err(ureq::Error::Io(std::io::Error::from(std::io::ErrorKind::PermissionDenied)))
        }
    }
}

/// Send it. Blocking, at most `TIMEOUT`.
pub fn send(request: &Request) -> Result<(), Failure> {
    let config = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(0)
        .proxy(None)
        .timeout_global(Some(TIMEOUT))
        .http_status_as_error(false)
        .user_agent("RIARSCast")
        .build();
    let agent = ureq::Agent::with_parts(config, DefaultConnector::default(), PublicOnly(DefaultResolver::default()));
    let mut post = agent.post(&request.url);
    for (name, value) in &request.headers {
        post = post.header(*name, value);
    }
    match post.send(&request.body) {
        Ok(answer) if answer.status().is_success() => Ok(()),
        Ok(answer) => Err(Failure::Status(answer.status().as_u16())),
        Err(ureq::Error::Timeout(_)) => Err(Failure::Timeout),
        Err(ureq::Error::Io(e)) if e.kind() == std::io::ErrorKind::PermissionDenied => Err(Failure::Forbidden),
        // Not logged: the text may have the address, and with it the token.
        Err(_) => Err(Failure::Unreachable),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::plays::NowPlaying;

    pub(crate) fn hook(service: Service, url: &str, secret: &str) -> Hook {
        Hook {
            id: 1,
            service,
            name: "Avisos".into(),
            url: url.into(),
            secret: secret.into(),
            chat: "@canal".into(),
            texts: Texts::from([(What::Song, "{artist} - {title}".into()), (What::OffAir, "{station} {url}".into())]),
            gap_minutes: 0,
            enabled: true,
            last_at: None,
            last_error: String::new(),
            failures: 0,
        }
    }

    const BOT: &str = "123456:AAAAAAAAAAAAAAAAAAAAAAAAA";

    fn about() -> About {
        About { slug: "uno".into(), name: "Ràdio".into(), page: "https://r.example/listen/uno".into() }
    }

    fn air(kind: Piece, artist: &str, title: &str) -> Air {
        Air::Playing(NowPlaying { kind, artist: artist.into(), title: title.into(), position_ms: 0 })
    }

    fn whats(events: Vec<Event>) -> Vec<What> {
        events.into_iter().map(|e| e.what).collect()
    }

    #[test]
    fn addresses_and_tokens_are_checked() {
        let discord = "https://discord.com/api/webhooks/1/abc";
        for (service, url, secret, good) in [
            (Service::Discord, discord, "", true),
            (Service::Discord, "https://discord.com.evil.example/api/webhooks/1/abc", "", false),
            (Service::Discord, "https://discord.com/other", "", false),
            (Service::Telegram, "", BOT, true),
            (Service::Telegram, "", "123456:AA/../../x?AAAAAAAAAAAAAAAA", false),
            (Service::Telegram, "", "", false),
            (Service::Mastodon, "https://mastodon.social/@me", "tok", true),
            (Service::Mastodon, "https://mastodon.social", "", false),
            (Service::Generic, "https://example.com/x?y=1", "", true),
            (Service::Generic, "http://example.com/x", "", false),
            (Service::Generic, "https://user:pw@example.com/", "", false),
            (Service::Generic, "https://example.com/a b", "", false),
            (Service::Generic, "https:///x", "", false),
            (Service::Generic, "file:///etc/passwd", "", false),
            (Service::Generic, "https://example.com/x\r\nHost: y", "", false),
        ] {
            assert_eq!(hook(service, url, secret).check().is_ok(), good, "{service:?} {url} {secret}");
        }
        let mut mastodon = hook(Service::Mastodon, "https://mastodon.social/@me", "tok");
        mastodon.check().unwrap();
        assert_eq!((mastodon.url.as_str(), mastodon.host().as_str()), ("https://mastodon.social", "mastodon.social"));
        for chat in ["", "@", "@a b", "canal", "1.5"] {
            assert!(Hook { chat: chat.into(), ..hook(Service::Telegram, "", BOT) }.check().is_err(), "{chat}");
        }
        assert!(Hook { chat: "-100123".into(), ..hook(Service::Telegram, "", BOT) }.check().is_ok());
        assert!(Hook { texts: Texts::from([(What::Song, "  ".into())]), ..hook(Service::Discord, discord, "") }.check().is_err());
    }

    #[test]
    fn only_public_addresses_are_reached() {
        for ip in ["127.0.0.1", "10.0.0.1", "172.17.0.1", "192.168.1.1", "169.254.169.254", "100.100.1.1", "::1", "fd00::1", "::ffff:127.0.0.1", "0.0.0.0"] {
            assert!(!public(ip.parse().unwrap()), "{ip}");
        }
        assert!(public("93.184.216.34".parse().unwrap()) && public("2606:4700::1111".parse().unwrap()));
        for url in ["https://127.0.0.1:1/", "https://localhost:1/", "https://[::1]:1/", "https://192.168.255.254:1/", "https://2130706433:1/"] {
            let request = Request { url: url.into(), headers: vec![], body: String::new() };
            let result = send(&request);
            // Some systems do not read the last one as an address at all.
            assert!(matches!(result, Err(Failure::Forbidden)) || (url.contains("2130706433") && result.is_err()), "{url}: {result:?}");
        }
        let plain = Request { url: "http://example.com/".into(), headers: vec![], body: String::new() };
        assert!(send(&plain).is_err(), "never without TLS");
    }

    #[test]
    fn each_service_gets_its_own_request() {
        let event = Event { artist: "Ana {dj}".into(), title: "@everyone".into(), dj: "Bru".into(), ..Event::new(What::Song, 7) };
        let sent = |hook: Hook| {
            let r = request(&hook, &event, &about()).unwrap();
            let body: serde_json::Value = serde_json::from_str(&r.body).unwrap();
            (r, body)
        };
        let text = "Ana {dj} - @\u{200b}everyone";
        let (_, body) = sent(hook(Service::Discord, "https://discord.com/api/webhooks/1/abc", ""));
        assert_eq!(body, serde_json::json!({ "content": text, "allowed_mentions": { "parse": [] } }));
        let (r, body) = sent(hook(Service::Telegram, "", BOT));
        assert_eq!(r.url, format!("https://api.telegram.org/bot{BOT}/sendMessage"));
        assert_eq!(body, serde_json::json!({ "chat_id": "@canal", "text": text }));
        let (r, body) = sent(hook(Service::Mastodon, "https://m.example", "tok"));
        assert_eq!((r.url.as_str(), body["status"].as_str()), ("https://m.example/api/v1/statuses", Some(text)));
        assert!(r.headers.contains(&("authorization", "Bearer tok".into())));
        let (r, body) = sent(hook(Service::Generic, "https://g.example/x", "key"));
        assert_eq!((&body["event"], &body["station"], &body["at"]), (&"song".into(), &"uno".into(), &7.into()));
        let mut mac = Hmac::<Sha256>::new_from_slice(b"key").unwrap();
        mac.update(r.body.as_bytes());
        let sum = data_encoding::HEXLOWER.encode(&mac.finalize().into_bytes());
        assert!(r.headers.contains(&("x-riars-signature", format!("sha256={sum}"))));
        assert!(request(&hook(Service::Generic, "https://g.example/x", ""), &Event::new(What::DjOn, 1), &about()).is_none());

        let untitled = Event { title: "Sola".into(), ..Event::new(What::Song, 7) };
        assert_eq!(message("{artist} - {title}", &untitled, &about()), "Sola");
        assert_eq!(message("{station}: {url} {x} {", &untitled, &about()), "Ràdio: https://r.example/listen/uno {x} {");
        assert_eq!(message(&"ñ".repeat(900), &untitled, &about()).chars().count(), MAX_MESSAGE);
    }

    #[test]
    fn only_changes_are_told() {
        let mut watch = Watch::default();
        let (one, two) = (air(Piece::Music, "A", "1"), air(Piece::Music, "A", "2"));
        assert!(watch.seen("uno", &one, 0).is_empty(), "it began before");
        assert!(watch.seen("uno", &one, 15).is_empty());
        assert!(watch.seen("uno", &air(Piece::Spot, "", "Anunci"), 30).is_empty());
        assert!(watch.seen("uno", &one, 45).is_empty(), "the same song after a spot");
        assert_eq!(whats(watch.seen("uno", &two, 60)), [What::Song]);
        // A short silence, or a station that does not answer, is nothing to tell.
        assert!(watch.seen("uno", &Air::Silent, 75).is_empty());
        assert!(watch.seen("uno", &two, 90).is_empty());
        assert!(watch.seen("uno", &Air::Unknown, 9_000).is_empty());
        assert!(watch.seen("uno", &two, 9_015).is_empty());
        assert!(watch.seen("uno", &Air::Silent, 9_030).is_empty());
        assert_eq!(whats(watch.seen("uno", &Air::Silent, 9_140)), [What::OffAir]);
        assert!(watch.seen("uno", &Air::Silent, 9_990).is_empty(), "once");
        assert_eq!(whats(watch.seen("uno", &one, 10_000)), [What::OnAir, What::Song]);
    }

    #[test]
    fn a_dj_who_comes_back_soon_has_not_left() {
        let mut watch = Watch::default();
        let (song, ana, bru) = (air(Piece::Music, "A", "1"), air(Piece::Dj, "", "Ana"), air(Piece::Dj, "", "Bru"));
        watch.seen("uno", &song, 0);
        let on = watch.seen("uno", &ana, 15);
        assert_eq!((on[0].what, on[0].dj.as_str(), on.len()), (What::DjOn, "Ana", 1));
        assert!(watch.seen("uno", &song, 30).is_empty());
        assert!(watch.seen("uno", &ana, 60).is_empty());
        let next = watch.seen("uno", &bru, 75);
        assert_eq!((next[0].dj.as_str(), next[1].dj.as_str()), ("Ana", "Bru"));
        assert_eq!(whats(next), [What::DjOff, What::DjOn]);
        assert!(watch.seen("uno", &song, 90).is_empty());
        assert_eq!(whats(watch.seen("uno", &song, 150)), [What::DjOff]);
        watch.keep(&["dos"]);
        assert!(watch.seen("uno", &ana, 165).is_empty(), "forgotten: seen for the first time");
    }
}
