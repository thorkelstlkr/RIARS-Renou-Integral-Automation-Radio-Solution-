//! Remote DJs (docs/riarscast-2c2.md). A DJ connects to `ingress` as to an Icecast mount;
//! `relay` holds the last seconds of their audio and `feed` hands it to the station's
//! riars-server, which puts it on air. Icecast never sees the DJ: no mount to listen to,
//! no administration to protect.

pub mod accounts;
pub mod feed;
pub mod chunked;
pub mod ingress;
pub mod ogg;
mod record;
pub mod relay;
pub mod studio;
pub mod times;

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use hmac::{Hmac, Mac};
use tokio::sync::{watch, Notify};

use relay::{Kind, Relay, Writer};

/// The DJ's mount is the station's short name and this.
const MOUNT_SUFFIX: &str = "-dj";
/// What a station shows when nobody is live.
const DEFAULT_NAME: &str = "DJ";
/// A DJ's connection quiet for this long may be replaced by a new one of the same DJ: a
/// phone that changes network connects again long before the old connection times out.
const REPLACE_AFTER: Duration = Duration::from_secs(3);
/// How long the new connection waits for the old one to end.
const HANDOVER_TIMEOUT: Duration = Duration::from_secs(5);

pub fn mount(slug: &str) -> String {
    format!("/{slug}{MOUNT_SUFFIX}")
}

/// The station of a DJ mount.
pub(crate) fn slug_of(mount: &str) -> Option<&str> {
    let slug = mount.strip_prefix('/')?.strip_suffix(MOUNT_SUFFIX)?;
    crate::station::validate_slug(slug).ok().map(|_| slug)
}

struct Live {
    user_id: i64,
    username: String,
    since: i64,
    relay: Arc<Relay>,
    line: Arc<Line>,
}

/// The connection that holds a place: when it last brought audio, and how to end it.
struct Line {
    heard: Mutex<Instant>,
    cut: watch::Sender<bool>,
}

/// Who is connected, as the panel shows it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct LiveInfo {
    pub username: String,
    pub since: i64,
}

/// The DJs connected now, one per station at most.
#[derive(Clone)]
pub struct Hub(Arc<HubInner>);

struct HubInner {
    live: Mutex<HashMap<String, Live>>,
    /// Told whenever a place becomes free.
    freed: Notify,
    /// Of this run: each station's password for the feed comes from it.
    key: [u8; 32],
    feed: SocketAddr,
}

impl Hub {
    /// `feed` is where `feed::serve` listens.
    pub fn new(feed: SocketAddr) -> Result<Self, String> {
        let mut key = [0u8; 32];
        getrandom::getrandom(&mut key).map_err(|e| format!("No random numbers from the system: {e}"))?;
        Ok(Self(Arc::new(HubInner { live: Mutex::new(HashMap::new()), freed: Notify::new(), key, feed })))
    }

    fn live(&self) -> MutexGuard<'_, HashMap<String, Live>> {
        self.0.live.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn feed_addr(&self) -> SocketAddr {
        self.0.feed
    }

    /// What the station's riars-server signs in to the feed with.
    pub fn feed_password(&self, slug: &str) -> String {
        let mut mac = Hmac::<sha2::Sha256>::new_from_slice(&self.0.key).expect("HMAC takes keys of any length");
        mac.update(slug.as_bytes());
        data_encoding::HEXLOWER.encode(&mac.finalize().into_bytes())
    }

    /// The body of the station's `PUT /api/v1/dj`. Its DJ is the one live now, if any.
    pub fn station_config(&self, slug: &str) -> serde_json::Value {
        let name = self.info(slug).map_or_else(|| DEFAULT_NAME.to_string(), |live| live.username);
        serde_json::json!({
            "enabled": true,
            "host": self.0.feed.ip().to_string(),
            "port": self.0.feed.port(),
            "tls": false,
            "mount": mount(slug),
            "username": slug,
            "password": self.feed_password(slug),
            "name": name,
        })
    }

    /// Take the station's place for a DJ; `None` when another one has it.
    pub fn enter(&self, slug: &str, user_id: i64, username: &str, kind: Kind, now: i64) -> Option<Place> {
        let mut live = self.live();
        if live.contains_key(slug) {
            return None;
        }
        let (relay, writer) = Relay::new(kind);
        let line = Arc::new(Line { heard: Mutex::new(Instant::now()), cut: watch::channel(false).0 });
        let cut = line.cut.subscribe();
        live.insert(slug.to_string(), Live { user_id, username: username.to_string(), since: now, relay, line: Arc::clone(&line) });
        Some(Place { hub: self.clone(), slug: slug.to_string(), writer, line, cut })
    }

    /// Make room for a new connection of `user_id`, whose old one in `slug` has brought
    /// nothing for `REPLACE_AFTER`: end it and wait until its place is free. `false` when
    /// the place is someone else's, still in use, or not freed in time. Nobody can take the
    /// place of another DJ, nor of one who is still sending.
    pub async fn replace(&self, slug: &str, user_id: i64) -> bool {
        {
            let live = self.live();
            match live.get(slug) {
                None => return true,
                Some(old) if old.user_id == user_id && lock(&old.line.heard).elapsed() >= REPLACE_AFTER => {
                    old.line.cut.send_replace(true);
                }
                Some(_) => return false,
            }
        }
        let until = tokio::time::Instant::now() + HANDOVER_TIMEOUT;
        loop {
            let freed = self.0.freed.notified();
            tokio::pin!(freed);
            // Before looking, so a place freed in between is not missed.
            freed.as_mut().enable();
            if !self.live().contains_key(slug) {
                return true;
            }
            if tokio::time::timeout_at(until, freed).await.is_err() {
                return false;
            }
        }
    }

    pub fn info(&self, slug: &str) -> Option<LiveInfo> {
        self.live().get(slug).map(|l| LiveInfo { username: l.username.clone(), since: l.since })
    }

    pub(crate) fn relay(&self, slug: &str) -> Option<Arc<Relay>> {
        self.live().get(slug).map(|l| Arc::clone(&l.relay))
    }

    /// The title from the DJ live there. `false` when `user_id` is not that DJ or the
    /// stream carries its own titles (Ogg).
    pub fn set_title(&self, slug: &str, user_id: i64, title: &str) -> bool {
        match self.live().get(slug).filter(|l| l.user_id == user_id && l.relay.kind == Kind::Mp3) {
            Some(live) => {
                live.relay.set_title(title);
                true
            }
            None => false,
        }
    }
}

/// A DJ's place in a station, free again when dropped.
pub struct Place {
    hub: Hub,
    slug: String,
    pub writer: Writer,
    line: Arc<Line>,
    cut: watch::Receiver<bool>,
}

impl Place {
    /// Audio arrived.
    pub fn heard(&self) {
        *lock(&self.line.heard) = Instant::now();
    }

    /// Returns when a new connection of the same DJ takes this place.
    pub async fn replaced(&mut self) {
        let _ = self.cut.wait_for(|&cut| cut).await;
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut live = self.hub.live();
        if live.get(&self.slug).is_some_and(|l| Arc::ptr_eq(&l.line, &self.line)) {
            live.remove(&self.slug);
        }
        drop(live);
        self.hub.0.freed.notify_waiters();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mounts_name_one_station() {
        assert_eq!(mount("radio-1"), "/radio-1-dj");
        assert_eq!(slug_of("/radio-1-dj"), Some("radio-1"));
        assert_eq!(slug_of("/radio-dj-dj"), Some("radio-dj"));
        for bad in ["radio-dj", "/radio", "/-dj", "/radio.mp3", "/../x-dj", "/a/b-dj", "/Radio-dj", "//radio-dj", ""] {
            assert_eq!(slug_of(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn one_dj_per_station_and_the_place_is_freed() {
        let hub = Hub::new("127.0.0.1:1".parse().unwrap()).unwrap();
        let place = hub.enter("uno", 1, "ana", Kind::Mp3, 9).unwrap();
        assert!(hub.enter("uno", 2, "bob", Kind::Mp3, 9).is_none());
        let other = hub.enter("dos", 2, "bob", Kind::Ogg, 9).unwrap();
        assert_eq!(hub.info("uno"), Some(LiveInfo { username: "ana".into(), since: 9 }));
        assert_eq!(hub.station_config("uno")["name"], "ana");
        assert!(hub.set_title("uno", 1, "A song"));
        assert!(!hub.set_title("uno", 2, "Not yours"));
        assert!(!hub.set_title("dos", 2, "Ogg has its own"));
        assert_eq!(hub.relay("uno").unwrap().title(), "A song");
        drop(place);
        assert_eq!(hub.info("uno"), None);
        assert_eq!(hub.station_config("uno")["name"], "DJ");
        drop(other);
    }

    #[test]
    fn each_station_has_its_own_feed_password() {
        let hub = Hub::new("127.0.0.1:1".parse().unwrap()).unwrap();
        assert_eq!(hub.feed_password("uno"), hub.feed_password("uno"));
        assert_ne!(hub.feed_password("uno"), hub.feed_password("dos"));
        let next_run = Hub::new("127.0.0.1:1".parse().unwrap()).unwrap();
        assert_ne!(hub.feed_password("uno"), next_run.feed_password("uno"));
    }
}
