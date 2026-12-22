//! Listener sessions for the statistics (`docs/riarscast-stats-1.md`): the parsing of
//! Icecast's `/admin/listclients`, the player type, the HMAC key of the day and the sessions
//! kept in memory until Icecast no longer lists them.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;

use hmac::{Hmac, Mac};
use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use sha2::Sha256;

/// The longest listen believed: a year.
const MAX_CONNECTED: i64 = 366 * 86_400;

/// The kind of client a user agent belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Client {
    Browser,
    Player,
    Bot,
    Other,
}

impl Client {
    /// The name kept in the database.
    pub fn as_str(self) -> &'static str {
        match self {
            Client::Browser => "browser",
            Client::Player => "player",
            Client::Bot => "bot",
            Client::Other => "other",
        }
    }
}

/// The type of a user agent: bots first, then players, then browsers, else other.
pub fn classify(user_agent: &str) -> Client {
    let ua = user_agent.to_ascii_lowercase();
    const BOTS: &[&str] = &[
        "bot",
        "crawler",
        "spider",
        "curl",
        "wget",
        "python",
        "go-http-client",
        "httpclient",
        "java/",
    ];
    const PLAYERS: &[&str] = &[
        "vlc",
        "winamp",
        "foobar",
        "itunes",
        "applecoremedia",
        "lavf",
        "stagefright",
        "exoplayer",
        "mpv",
        "mplayer",
        "xine",
        "gstreamer",
        "bass",
        "radio",
        "riars",
    ];
    if BOTS.iter().any(|b| ua.contains(b)) {
        Client::Bot
    } else if PLAYERS.iter().any(|p| ua.contains(p)) {
        Client::Player
    } else if ua.starts_with("mozilla/") {
        Client::Browser
    } else {
        Client::Other
    }
}

/// One listener as Icecast lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listener {
    pub id: u64,
    pub ip: IpAddr,
    pub user_agent: String,
    pub connected: i64,
}

/// Parses an Icecast `/admin/listclients` reply into its listeners.
///
/// Tag names are compared without case and entities are unescaped. A listener without an id
/// or whose IP does not parse is skipped; malformed XML is an error.
pub fn parse_listclients(xml: &str) -> Result<Vec<Listener>, String> {
    let mut reader = Reader::from_str(xml);
    let mut listeners = Vec::new();
    let mut current: Option<Partial> = None;
    let mut field: Option<String> = None;
    let mut stack: Vec<String> = Vec::new();
    let mut listener_depth = 0usize;
    let mut roots = 0usize;
    loop {
        let event = reader.read_event().map_err(|e| format!("Bad listclients XML: {e}"))?;
        match event {
            Event::Start(e) => {
                let name = local_name(&e);
                if stack.is_empty() {
                    roots += 1;
                }
                stack.push(name.clone());
                if name == "listener" {
                    current = Some(Partial::from_attrs(&e)?);
                    listener_depth = stack.len();
                    field = None;
                } else if current.is_some() && stack.len() == listener_depth + 1 {
                    // Only the listener's own fields: not those inside <history>.
                    field = Some(name);
                } else {
                    field = None;
                }
            }
            Event::Empty(e) => {
                let name = local_name(&e);
                if stack.is_empty() {
                    roots += 1;
                }
                field = None;
                if name == "listener" {
                    // A self-closing listener has no IP.
                }
            }
            Event::Text(e) => {
                if let (Some(partial), Some(field)) = (current.as_mut(), field.as_deref()) {
                    let raw = e.into_inner();
                    let text = quick_xml::escape::unescape(raw.as_ref())
                        .map_err(|err| format!("Bad entity in listclients XML: {err}"))?;
                    partial.push(field, &text);
                }
            }
            Event::GeneralRef(e) => {
                if let (Some(partial), Some(field)) = (current.as_mut(), field.as_deref()) {
                    let raw = format!("&{};", e.into_inner());
                    let text = quick_xml::escape::unescape(&raw)
                        .map_err(|err| format!("Bad entity in listclients XML: {err}"))?;
                    partial.push(field, &text);
                }
            }
            Event::CData(e) => {
                if let (Some(partial), Some(field)) = (current.as_mut(), field.as_deref()) {
                    partial.push(field, &e.into_inner());
                }
            }
            Event::End(e) => {
                let name = e.local_name();
                let name = name.as_ref().to_ascii_lowercase();
                stack.pop();
                if name == "listener" {
                    if let Some(partial) = current.take() {
                        if let Some(listener) = partial.into_listener() {
                            listeners.push(listener);
                        }
                    }
                    field = None;
                } else if field.as_deref() == Some(name.as_str()) {
                    field = None;
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if !stack.is_empty() {
        return Err("Bad listclients XML: unclosed element".to_string());
    }
    if roots != 1 {
        return Err("Bad listclients XML: expected one root element".to_string());
    }
    Ok(listeners)
}

fn local_name(e: &BytesStart<'_>) -> String {
    e.local_name().as_ref().to_ascii_lowercase()
}

struct Partial {
    attr_id: Option<u64>,
    id: String,
    ip: String,
    user_agent: String,
    connected: String,
}

impl Partial {
    fn from_attrs(e: &BytesStart<'_>) -> Result<Self, String> {
        let mut partial = Partial {
            attr_id: None,
            id: String::new(),
            ip: String::new(),
            user_agent: String::new(),
            connected: String::new(),
        };
        for attr in e.attributes() {
            let attr = attr.map_err(|err| format!("Bad attribute in listclients XML: {err}"))?;
            let key = attr.key.local_name();
            if key.as_ref().eq_ignore_ascii_case("id") {
                let value = attr
                    .normalized_value(quick_xml::XmlVersion::Explicit1_0)
                    .map_err(|err| format!("Bad attribute value in listclients XML: {err}"))?;
                partial.attr_id = value.trim().parse().ok();
            }
        }
        Ok(partial)
    }

    fn push(&mut self, field: &str, text: &str) {
        match field {
            "id" => self.id.push_str(text),
            "ip" => self.ip.push_str(text),
            "useragent" => self.user_agent.push_str(text),
            "connected" => self.connected.push_str(text),
            _ => {}
        }
    }

    fn into_listener(self) -> Option<Listener> {
        let id = self.id.trim().parse().ok().or(self.attr_id);
        Some(Listener {
            id: id?,
            ip: self.ip.trim().parse().ok()?,
            user_agent: self.user_agent,
            connected: self.connected.trim().parse().unwrap_or(0),
        })
    }
}

/// The HMAC key of one UTC day, kept only in memory.
pub struct DayKey {
    day: i64,
    key: [u8; 32],
}

impl std::fmt::Debug for DayKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DayKey").field("day", &self.day).finish_non_exhaustive()
    }
}

impl DayKey {
    /// A random key for `day` (the UTC day, `now.div_euclid(86_400)`).
    pub fn new(day: i64) -> Result<DayKey, String> {
        let mut key = [0u8; 32];
        getrandom::getrandom(&mut key).map_err(|e| format!("No random numbers: {e}"))?;
        Ok(DayKey { day, key })
    }

    /// A fixed key for tests.
    #[cfg(test)]
    pub fn with_key(day: i64, key: [u8; 32]) -> DayKey {
        DayKey { day, key }
    }

    /// Replaces the key with a fresh random one when `now` is in another day.
    pub fn roll(&mut self, now: i64) -> Result<(), String> {
        let day = now.div_euclid(86_400);
        if day != self.day {
            let mut key = [0u8; 32];
            getrandom::getrandom(&mut key).map_err(|e| format!("No random numbers: {e}"))?;
            self.day = day;
            self.key = key;
        }
        Ok(())
    }

    /// The first 16 bytes of HMAC-SHA256(key, client_key(ip)): the visitor of the day.
    pub fn visitor(&self, ip: IpAddr) -> [u8; 16] {
        let mut mac =
            Hmac::<Sha256>::new_from_slice(&self.key).expect("HMAC accepts any key length");
        mac.update(riars_source::limits::client_key(ip).as_bytes());
        let tag = mac.finalize().into_bytes();
        let mut out = [0u8; 16];
        out.copy_from_slice(&tag[..16]);
        out
    }
}

/// A listening session that ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Closed {
    pub station: String,
    pub started: i64,
    pub ended: i64,
    pub client: Client,
    pub visitor: [u8; 16],
    /// Two capital letters (docs/riarscast-stats-3.md), when known.
    pub country: Option<[u8; 2]>,
}

/// The listening sessions open in memory, keyed by station and Icecast listener id.
pub struct Sessions {
    open: HashMap<(String, u64), Open>,
    /// When the listens closed while their listener may still be there ended: if they come
    /// back, that time is not counted again.
    ended: HashMap<(String, u64), i64>,
    last_answer: HashMap<String, i64>,
    cap: usize,
    warned: bool,
}

struct Open {
    started: i64,
    /// The start by Icecast's count, to know the listener again; `started` may be later.
    counted: i64,
    last_seen: i64,
    client: Client,
    visitor: [u8; 16],
    country: Option<[u8; 2]>,
}

impl Open {
    fn into_closed(self, station: &str) -> Option<Closed> {
        if self.last_seen - self.started < 1 {
            return None;
        }
        Some(Closed {
            station: station.to_string(),
            started: self.started,
            ended: self.last_seen,
            client: self.client,
            visitor: self.visitor,
            country: self.country,
        })
    }
}

impl Sessions {
    /// A map of at most `cap` sessions, clamped to 1..=100_000.
    pub fn new(cap: usize) -> Sessions {
        Sessions {
            open: HashMap::new(),
            ended: HashMap::new(),
            last_answer: HashMap::new(),
            cap: cap.clamp(1, 100_000),
            warned: false,
        }
    }

    /// One station answered `listclients` at `now`.
    ///
    /// New ids open a session with `started = now - connected`, known ids keep it (and a
    /// computed start more than 30 s away closes it at its last answer and opens a new one),
    /// and ids absent from this answer close at their last answer. At the cap new sessions
    /// are not opened; `warn` is true the first time only. `country` gives the
    /// country of an address when the session opens; the address is not kept.
    pub fn seen(
        &mut self,
        station: &str,
        listeners: &[Listener],
        now: i64,
        key: &DayKey,
        country: &dyn Fn(IpAddr) -> Option<[u8; 2]>,
    ) -> (Vec<Closed>, bool) {
        self.last_answer.insert(station.to_string(), now);
        let mut closed = Vec::new();
        let mut present = HashSet::new();
        let mut warn = false;
        for listener in listeners {
            present.insert(listener.id);
            // Icecast's own count; a year at most, so no odd answer overflows.
            let started = now.saturating_sub(listener.connected.clamp(0, MAX_CONNECTED));
            let map_key = (station.to_string(), listener.id);
            match self.open.get(&map_key) {
                Some(open) if (started - open.counted).abs() <= 30 => {
                    if let Some(open) = self.open.get_mut(&map_key) {
                        open.last_seen = now;
                    }
                }
                Some(open) => {
                    self.ended.insert(map_key.clone(), open.last_seen);
                    self.close(&map_key, &mut closed);
                    warn |= self.open_new(station, listener, started, now, key, country);
                }
                None => {
                    warn |= self.open_new(station, listener, started, now, key, country);
                }
            }
        }
        let stale: Vec<(String, u64)> = self
            .open
            .keys()
            .filter(|k| k.0 == station && !present.contains(&k.1))
            .cloned()
            .collect();
        for key in stale {
            self.close(&key, &mut closed);
        }
        self.ended.retain(|k, _| k.0 != station || present.contains(&k.1));
        (closed, warn)
    }

    /// The stations on air now: closes every session of a station not in the list.
    pub fn on_air(&mut self, stations: &[String]) -> Vec<Closed> {
        let on: HashSet<&str> = stations.iter().map(|s| s.as_str()).collect();
        let stale: Vec<(String, u64)> =
            self.open.keys().filter(|k| !on.contains(k.0.as_str())).cloned().collect();
        let mut closed = Vec::new();
        for key in stale {
            self.close(&key, &mut closed);
        }
        self.last_answer.retain(|station, _| on.contains(station.as_str()));
        self.ended.retain(|k, _| on.contains(k.0.as_str()));
        closed
    }

    /// Closes the sessions of stations whose last answer is older than 300 s.
    pub fn expire(&mut self, now: i64) -> Vec<Closed> {
        let stale: Vec<String> = self
            .last_answer
            .iter()
            .filter(|(_, answered)| now - **answered > 300)
            .map(|(station, _)| station.clone())
            .collect();
        let mut closed = Vec::new();
        for station in stale {
            let keys: Vec<(String, u64)> =
                self.open.keys().filter(|k| k.0 == station).cloned().collect();
            for key in keys {
                if let Some(open) = self.open.get(&key) {
                    self.ended.insert(key.clone(), open.last_seen);
                }
                self.close(&key, &mut closed);
            }
            self.last_answer.remove(&station);
        }
        closed
    }

    /// Closes every session where last seen: RIARSCast stops.
    pub fn close_all(&mut self) -> Vec<Closed> {
        self.on_air(&[])
    }

    /// The number of open sessions.
    pub fn len(&self) -> usize {
        self.open.len()
    }

    pub fn is_empty(&self) -> bool {
        self.open.is_empty()
    }

    fn close(&mut self, key: &(String, u64), closed: &mut Vec<Closed>) {
        if let Some(open) = self.open.remove(key) {
            if let Some(session) = open.into_closed(&key.0) {
                closed.push(session);
            }
        }
    }

    fn open_new(
        &mut self,
        station: &str,
        listener: &Listener,
        started: i64,
        now: i64,
        key: &DayKey,
        country: &dyn Fn(IpAddr) -> Option<[u8; 2]>,
    ) -> bool {
        if self.open.len() >= self.cap {
            if !self.warned {
                self.warned = true;
                return true;
            }
            return false;
        }
        let map_key = (station.to_string(), listener.id);
        let counted = started;
        let started = self.ended.get(&map_key).map_or(started, |ended| started.max(*ended));
        self.open.insert(
            map_key,
            Open {
                started,
                counted,
                last_seen: now,
                client: classify(&listener.user_agent),
                visitor: key.visitor(listener.ip),
                country: country(listener.ip),
            },
        );
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none(_: IpAddr) -> Option<[u8; 2]> {
        None
    }

    /// What Icecast 2.5.0 answered on mediaserver, 2026-12-21.
    const ICECAST_25: &str = r#"<?xml version="1.0"?>
<icestats><modules/><source mount="/uno.mp3"><listeners>2</listeners><listener id="8"><id>8</id><ip>172.17.0.1</ip><useragent>Mozilla/5.0 (X &amp; Y)</useragent><host>127.0.0.1:18000</host><connected>4</connected><tls>false</tls><protocol>http</protocol><history><mount>/uno.mp3</mount></history></listener><listener id="9"><id>9</id><ip>203.0.113.9</ip><useragent>VLC/3.0.20 LibVLC/3.0.20</useragent><host>127.0.0.1:18000</host><connected>4</connected><tls>false</tls><protocol>http</protocol><history><mount>/uno.mp3</mount><ip>198.51.100.1</ip></history></listener><geoip><country><listeners>2</listeners><tls>0</tls><ipv6>0</ipv6></country></geoip></source></icestats>"#;

    #[test]
    fn icecast_25_is_read_and_only_the_listeners_own_fields_count() {
        let listeners = parse_listclients(ICECAST_25).unwrap();
        assert_eq!(listeners.len(), 2);
        assert_eq!(listeners[0].user_agent, "Mozilla/5.0 (X & Y)");
        assert_eq!((listeners[0].id, listeners[0].connected), (8, 4));
        // An <ip> inside <history> does not replace the listener's.
        assert_eq!(listeners[1].ip, "203.0.113.9".parse::<IpAddr>().unwrap());
        assert_eq!(classify(&listeners[1].user_agent), Client::Player);
    }

    const SAMPLE: &str = r#"<?xml version="1.0"?>
<icestats><source mount="/uno.mp3"><Listeners>2</Listeners><listener id="7"><IP>203.0.113.5</IP><UserAgent>VLC/3.0.20 LibVLC/3.0.20</UserAgent><Connected>42</Connected><ID>7</ID></listener><listener id="9"><IP>2001:db8::1</IP><UserAgent>Mozilla/5.0 (X &amp; Y)</UserAgent><Connected>5</Connected><ID>9</ID></listener></source></icestats>"#;

    fn listener(id: u64, ip: &str, ua: &str, connected: i64) -> Listener {
        Listener { id, ip: ip.parse().unwrap(), user_agent: ua.to_string(), connected }
    }

    fn key() -> DayKey {
        DayKey::with_key(0, [1u8; 32])
    }

    #[test]
    fn parses_the_icecast_reply() {
        let listeners = parse_listclients(SAMPLE).unwrap();
        assert_eq!(
            listeners,
            vec![
                Listener {
                    id: 7,
                    ip: "203.0.113.5".parse().unwrap(),
                    user_agent: "VLC/3.0.20 LibVLC/3.0.20".to_string(),
                    connected: 42,
                },
                Listener {
                    id: 9,
                    ip: "2001:db8::1".parse().unwrap(),
                    user_agent: "Mozilla/5.0 (X & Y)".to_string(),
                    connected: 5,
                },
            ]
        );
    }

    #[test]
    fn parses_no_listeners() {
        let xml = r#"<icestats><source mount="/uno.mp3"><Listeners>0</Listeners></source></icestats>"#;
        assert!(parse_listclients(xml).unwrap().is_empty());
    }

    #[test]
    fn parses_tags_in_another_case_and_the_id_attribute() {
        let xml = r#"<ICESTATS><SOURCE><LISTENER ID="3"><ip>198.51.100.7</ip><useragent>mpv</useragent><connected>9</connected></LISTENER></SOURCE></ICESTATS>"#;
        let listeners = parse_listclients(xml).unwrap();
        assert_eq!(listeners, vec![listener(3, "198.51.100.7", "mpv", 9)]);
    }

    #[test]
    fn skips_a_listener_without_id_or_with_a_bad_ip() {
        let xml = r#"<icestats><source>
            <listener id="1"><IP>not-an-ip</IP><UserAgent>VLC</UserAgent><Connected>3</Connected><ID>1</ID></listener>
            <listener><IP>203.0.113.5</IP><UserAgent>VLC</UserAgent><Connected>3</Connected></listener>
            <listener id="2"><IP>203.0.113.6</IP><UserAgent>VLC</UserAgent><Connected>3</Connected><ID>2</ID></listener>
        </source></icestats>"#;
        let listeners = parse_listclients(xml).unwrap();
        assert_eq!(listeners, vec![listener(2, "203.0.113.6", "VLC", 3)]);
    }

    #[test]
    fn broken_xml_is_an_error() {
        assert!(parse_listclients("<icestats><source></icestats>").is_err());
        assert!(parse_listclients("<icestats><source>").is_err());
        assert!(parse_listclients("").is_err());
    }

    #[test]
    fn classifies_bots() {
        for ua in [
            "Googlebot/2.1",
            "curl/8.0",
            "Wget/1.21",
            "python-requests/2.31",
            "Go-http-client/1.1",
            "Apache-HttpClient/4.5",
            "Java/17",
            "some crawler",
            "spider",
            "CURL/8",
        ] {
            assert_eq!(classify(ua), Client::Bot, "{ua}");
        }
        assert_eq!(Client::Bot.as_str(), "bot");
    }

    #[test]
    fn classifies_players() {
        for ua in [
            "VLC/3.0.20 LibVLC/3.0.20",
            "WinampMPEG/5.09",
            "foobar2000/2.0",
            "iTunes/12.11",
            "AppleCoreMedia/1.0.0",
            "Lavf/58.76",
            "stagefright/1.2",
            "ExoPlayer/2.19",
            "mpv 0.35",
            "MPlayer",
            "xine",
            "GStreamer",
            "BASS/2.4",
            "MyRadio/1.0",
            "RIARS/0.1",
            "vlc",
        ] {
            assert_eq!(classify(ua), Client::Player, "{ua}");
        }
        assert_eq!(Client::Player.as_str(), "player");
    }

    #[test]
    fn classifies_browsers_other_and_checks_order() {
        assert_eq!(classify("Mozilla/5.0 (Windows NT 10.0)"), Client::Browser);
        assert_eq!(classify("mozilla/5.0"), Client::Browser);
        assert_eq!(Client::Browser.as_str(), "browser");
        assert_eq!(classify(""), Client::Other);
        assert_eq!(classify("SomeAgent/1.0"), Client::Other);
        assert_eq!(Client::Other.as_str(), "other");

        assert_eq!(classify("Mozilla/5.0 (compatible; Googlebot/2.1)"), Client::Bot);
        assert_eq!(classify("Mozilla/5.0 curl/8"), Client::Bot);
        assert_eq!(classify("Mozilla/5.0 (Linux; radio)"), Client::Player);
        assert_eq!(classify("Mozilla/5.0 VLC"), Client::Player);
    }

    #[test]
    fn the_same_ip_has_the_same_visitor_in_the_same_day_only() {
        let ip: IpAddr = "203.0.113.5".parse().unwrap();
        let k = DayKey::with_key(1, [7u8; 32]);
        assert_eq!(k.visitor(ip), k.visitor(ip));
        let other = DayKey::with_key(2, [9u8; 32]);
        assert_ne!(k.visitor(ip), other.visitor(ip));
    }

    #[test]
    fn roll_changes_the_key_only_on_another_day() {
        let ip: IpAddr = "203.0.113.5".parse().unwrap();
        let mut k = key();
        let first = k.visitor(ip);
        k.roll(86_399).unwrap();
        assert_eq!(k.day, 0);
        assert_eq!(k.visitor(ip), first);
        k.roll(86_400).unwrap();
        assert_eq!(k.day, 1);
        assert_ne!(k.visitor(ip), first);
    }

    #[test]
    fn ipv6_visitors_are_grouped_by_64() {
        let k = key();
        let a: IpAddr = "2001:db8:1:2::1".parse().unwrap();
        let b: IpAddr = "2001:db8:1:2:ffff:ffff:ffff:ffff".parse().unwrap();
        let c: IpAddr = "2001:db8:1:3::1".parse().unwrap();
        assert_eq!(k.visitor(a), k.visitor(b));
        assert_ne!(k.visitor(a), k.visitor(c));
    }

    #[test]
    fn ipv4_mapped_as_ipv6_counts_as_ipv4() {
        let k = key();
        let v4: IpAddr = "1.2.3.4".parse().unwrap();
        let mapped: IpAddr = "::ffff:1.2.3.4".parse().unwrap();
        assert_eq!(k.visitor(v4), k.visitor(mapped));
    }

    #[test]
    fn debug_does_not_print_the_key() {
        let k = DayKey::with_key(5, [0xAB; 32]);
        let text = format!("{k:?}");
        assert!(text.contains("day: 5"));
        assert!(!text.contains("ab") && !text.contains("171"));
    }

    #[test]
    fn opens_keeps_and_closes_on_absence() {
        let k = key();
        let mut sessions = Sessions::new(10);
        let l = listener(1, "203.0.113.5", "VLC/3", 10);
        let (closed, warn) = sessions.seen("a", std::slice::from_ref(&l), 1000, &k, &none);
        assert!(closed.is_empty() && !warn);
        assert_eq!(sessions.len(), 1);

        let (closed, _) = sessions.seen("a", &[l], 1010, &k, &none);
        assert!(closed.is_empty());
        assert_eq!(sessions.len(), 1);

        let (closed, _) = sessions.seen("a", &[], 1020, &k, &none);
        assert_eq!(
            closed,
            vec![Closed {
                country: None,
                station: "a".to_string(),
                started: 990,
                ended: 1010,
                client: Client::Player,
                visitor: k.visitor("203.0.113.5".parse().unwrap()),
            }]
        );
        assert_eq!(sessions.len(), 0);
    }

    #[test]
    fn closes_when_the_mount_disappears() {
        let k = key();
        let mut sessions = Sessions::new(10);
        let l = listener(1, "203.0.113.5", "VLC/3", 10);
        sessions.seen("a", std::slice::from_ref(&l), 1000, &k, &none);
        sessions.seen("b", &[l], 1000, &k, &none);
        let closed = sessions.on_air(&["b".to_string()]);
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].station, "a");
        assert_eq!(closed[0].ended, 1000);
        assert_eq!(sessions.len(), 1);
    }

    #[test]
    fn reuses_an_id_when_the_start_moves_more_than_30_seconds() {
        let k = key();
        let mut sessions = Sessions::new(10);
        sessions.seen("a", &[listener(1, "203.0.113.5", "VLC/3", 10)], 1000, &k, &none);
        let (closed, _) =
            sessions.seen("a", &[listener(1, "203.0.113.5", "VLC/3", 500)], 1100, &k, &none);
        assert_eq!(closed.len(), 1);
        assert_eq!((closed[0].started, closed[0].ended), (990, 1000));
        assert_eq!(sessions.len(), 1);
        let (closed, _) = sessions.seen("a", &[], 1110, &k, &none);
        assert_eq!(closed.len(), 1);
        // Its start was 600, but until 1000 it is counted already.
        assert_eq!((closed[0].started, closed[0].ended), (1000, 1100));
    }

    #[test]
    fn a_small_start_difference_keeps_the_session() {
        let k = key();
        let mut sessions = Sessions::new(10);
        sessions.seen("a", &[listener(1, "203.0.113.5", "VLC/3", 10)], 1000, &k, &none);
        let (closed, _) =
            sessions.seen("a", &[listener(1, "203.0.113.5", "VLC/3", 10)], 1030, &k, &none);
        assert!(closed.is_empty());
        assert_eq!(sessions.len(), 1);
    }

    #[test]
    fn no_answer_closes_nothing_until_five_minutes() {
        let k = key();
        let mut sessions = Sessions::new(10);
        sessions.seen("a", &[listener(1, "203.0.113.5", "VLC/3", 10)], 1000, &k, &none);
        assert!(sessions.expire(1300).is_empty());
        assert_eq!(sessions.len(), 1);
        let closed = sessions.expire(1301);
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].ended, 1000);
        assert_eq!(sessions.len(), 0);
    }

    #[test]
    fn a_listener_seen_again_after_a_gap_is_not_counted_twice() {
        let mut sessions = Sessions::new(10);
        let one = |connected| [listener(1, "10.0.0.1", "vlc", connected)];
        sessions.seen("uno", &one(1000), 2000, &key(), &none);
        let first = sessions.expire(2400);
        assert_eq!((first[0].started, first[0].ended), (1000, 2000));
        // Back with the same start: only what follows is new.
        assert!(sessions.seen("uno", &one(1500), 2500, &key(), &none).0.is_empty());
        assert!(sessions.seen("uno", &one(1515), 2515, &key(), &none).0.is_empty(), "known the next turn");
        // The clock jumps 40 s.
        let second = sessions.seen("uno", &one(1530), 2570, &key(), &none).0;
        assert_eq!((second[0].started, second[0].ended), (2000, 2515));
        let third = sessions.close_all();
        assert_eq!((third[0].started, third[0].ended), (2515, 2570));
        assert!(sessions.is_empty() && sessions.ended.is_empty());
    }

    #[test]
    fn sessions_shorter_than_a_second_are_dropped() {
        let k = key();
        let mut sessions = Sessions::new(10);
        sessions.seen("a", &[listener(1, "203.0.113.5", "VLC/3", 0)], 1000, &k, &none);
        let (closed, _) = sessions.seen("a", &[], 1000, &k, &none);
        assert!(closed.is_empty());
        assert_eq!(sessions.len(), 0);
    }

    #[test]
    fn the_cap_refuses_new_listeners_and_warns_once() {
        let k = key();
        let mut sessions = Sessions::new(1);
        let a = listener(1, "203.0.113.5", "VLC/3", 10);
        let b = listener(2, "203.0.113.6", "VLC/3", 10);
        let (closed, warn) = sessions.seen("a", std::slice::from_ref(&a), 1000, &k, &none);
        assert!(closed.is_empty() && !warn);
        assert_eq!(sessions.len(), 1);

        let (closed, warn) = sessions.seen("a", &[a.clone(), b.clone()], 1010, &k, &none);
        assert!(closed.is_empty());
        assert!(warn);
        assert_eq!(sessions.len(), 1);

        let (closed, warn) = sessions.seen("a", &[a, b], 1020, &k, &none);
        assert!(closed.is_empty());
        assert!(!warn);
        assert_eq!(sessions.len(), 1);
    }

    #[test]
    fn the_cap_is_clamped() {
        let mut sessions = Sessions::new(0);
        assert_eq!(sessions.cap, 1);
        let k = key();
        let a = listener(1, "203.0.113.5", "VLC/3", 10);
        let b = listener(2, "203.0.113.6", "VLC/3", 10);
        let (_, warn) = sessions.seen("a", &[a, b], 1000, &k, &none);
        assert!(warn);
        assert_eq!(sessions.len(), 1);
        assert_eq!(Sessions::new(usize::MAX).cap, 100_000);
    }

    #[test]
    fn the_country_is_looked_up_once_and_kept() {
        let k = DayKey::new(1000).unwrap();
        let mut sessions = Sessions::new(10);
        let asked = std::cell::Cell::new(0);
        let spain = |ip: IpAddr| {
            asked.set(asked.get() + 1);
            (ip == "203.0.113.5".parse::<IpAddr>().unwrap()).then_some(*b"ES")
        };
        sessions.seen("a", &[listener(1, "203.0.113.5", "VLC/3", 10), listener(2, "198.51.100.1", "VLC/3", 10)], 1000, &k, &spain);
        sessions.seen("a", &[listener(1, "203.0.113.5", "VLC/3", 20), listener(2, "198.51.100.1", "VLC/3", 20)], 1010, &k, &spain);
        assert_eq!(asked.get(), 2);
        let (mut closed, _) = sessions.seen("a", &[], 1020, &k, &spain);
        closed.sort_by_key(|c| c.started);
        let countries: Vec<Option<[u8; 2]>> = closed.iter().map(|c| c.country).collect();
        assert_eq!(countries.len(), 2);
        assert!(countries.contains(&Some(*b"ES")) && countries.contains(&None));
    }
}
