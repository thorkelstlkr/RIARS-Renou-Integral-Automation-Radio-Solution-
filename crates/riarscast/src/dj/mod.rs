//! Remote DJs (docs/riarscast-2c2.md). A DJ connects to `ingress` as to an Icecast mount;
//! `relay` holds the last seconds of their audio and `feed` hands it to the station's
//! riars-server, which puts it on air. Icecast never sees the DJ: no mount to listen to,
//! no administration to protect.

pub mod accounts;
pub mod feed;
pub mod chunked;
pub mod ingress;
pub mod ogg;
pub mod relay;

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard};

use hmac::{Hmac, Mac};

use relay::{Kind, Relay, Writer};

/// The DJ's mount is the station's short name and this.
const MOUNT_SUFFIX: &str = "-dj";
/// What a station shows when nobody is live.
const DEFAULT_NAME: &str = "DJ";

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
    /// Of this run: each station's password for the feed comes from it.
    key: [u8; 32],
    feed: SocketAddr,
}

impl Hub {
    /// `feed` is where `feed::serve` listens.
    pub fn new(feed: SocketAddr) -> Result<Self, String> {
        let mut key = [0u8; 32];
        getrandom::getrandom(&mut key).map_err(|e| format!("No random numbers from the system: {e}"))?;
        Ok(Self(Arc::new(HubInner { live: Mutex::new(HashMap::new()), key, feed })))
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
        live.insert(slug.to_string(), Live { user_id, username: username.to_string(), since: now, relay });
        Some(Place { hub: self.clone(), slug: slug.to_string(), writer })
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
}

impl Drop for Place {
    fn drop(&mut self) {
        self.hub.live().remove(&self.slug);
    }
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
