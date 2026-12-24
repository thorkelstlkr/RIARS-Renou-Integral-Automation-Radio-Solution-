//! What happens when a DJ goes live and leaves, however they connect: from a program
//! (`ingress`) or from the panel (`web::webdj`). The checks, the place in the station, the
//! name on air, the recording and the audit log.

use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::accounts::{Allowed, DjUser};
use super::record::{record, Show};
use super::relay::Kind;
use super::times::GRACE;
use super::{Hub, Place};
use crate::audit::{self, Action, Actor, Entry, Outcome};
use crate::paths::DataDir;
use crate::store::Store;
use crate::supervisor::Running;

#[derive(Clone)]
pub struct Studio {
    pub hub: Hub,
    pub store: Arc<Mutex<Store>>,
    pub data: DataDir,
    pub running: Running,
    /// Records the shows of the stations that want it (docs/riarscast-3b.md).
    pub recorder: Option<crate::recordings::Tool>,
    pub now: fn() -> i64,
    /// How often to look whether a live DJ may still be live.
    pub recheck: Duration,
}

/// How a DJ said who they are.
#[derive(Clone)]
pub enum Who {
    /// With their DJ password, in a program.
    Password(DjUser),
    /// Signed in to the panel; `session` is its `id_hash`.
    Session { id: i64, username: String, session: String },
}

impl Who {
    pub fn id(&self) -> i64 {
        match self {
            Who::Password(user) => user.id,
            Who::Session { id, .. } => *id,
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Who::Password(user) => &user.username,
            Who::Session { username, .. } => username,
        }
    }
}

/// Why a DJ may not go live.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum No {
    /// The same for a station that does not exist.
    Permission,
    Times,
    Busy,
    Broken,
}

impl No {
    pub fn why(self) -> &'static str {
        match self {
            No::Permission => "no DJ permission in this station",
            No::Times => "outside the times of this DJ",
            No::Busy => "another DJ is live",
            No::Broken => "Internal error",
        }
    }
}

/// A DJ who is live. Say `leave` when they go; dropped without it, the place is freed all
/// the same but the log does not say why.
pub struct Live {
    pub place: Place,
    pub slug: String,
    who: Who,
    ip: Option<IpAddr>,
    since: i64,
}

impl Live {
    pub fn user_id(&self) -> i64 {
        self.who.id()
    }
}

impl Studio {
    /// Run `f` with the store on a blocking thread.
    pub(super) async fn with_store<T: Send + 'static>(&self, f: impl FnOnce(&mut Store) -> Result<T, String> + Send + 'static) -> Result<T, String> {
        let store = Arc::clone(&self.store);
        tokio::task::spawn_blocking(move || f(&mut store.lock().unwrap_or_else(|e| e.into_inner())))
            .await
            .map_err(|e| format!("A database task failed: {e}"))?
    }

    pub(super) async fn audit(&self, entry: Entry) {
        let now = (self.now)();
        let _ = self
            .with_store(move |store| {
                audit::record(store, &entry, now);
                Ok(())
            })
            .await;
    }

    fn entry(&self, who: &Who, ip: Option<IpAddr>, action: Action, outcome: Outcome) -> Entry {
        let mut entry = Entry::new(Actor::User { id: who.id(), name: who.name().to_string() }, action, outcome);
        entry.ip = ip;
        entry
    }

    async fn allowed(&self, who: &Who, slug: &str, at: i64) -> Result<Allowed, String> {
        let (who, slug, now) = (who.clone(), slug.to_string(), (self.now)());
        self.with_store(move |store| match &who {
            Who::Password(user) => store.dj_allowed(user, &slug, at),
            Who::Session { id, session, .. } => store.dj_session_allowed(*id, session, &slug, at, now),
        })
        .await
    }

    /// Why someone live must leave now, if they must. When their time ends they have
    /// `GRACE` more.
    pub async fn must_leave(&self, live: &Live) -> Option<&'static str> {
        let now = (self.now)();
        let found = match self.allowed(&live.who, &live.slug, now).await {
            Ok(Allowed::NotNow) => self.allowed(&live.who, &live.slug, now - GRACE).await,
            other => other,
        };
        match found {
            Ok(Allowed::Yes) => None,
            Ok(Allowed::NotNow) => Some("their time is over"),
            Ok(Allowed::No) => Some("no longer allowed"),
            // A busy database is no reason to cut a programme.
            Err(e) => {
                log::warn!("DJ: {e}");
                None
            }
        }
    }

    /// Take the place of `slug` for `who`, or say why not (and write it in the log).
    pub async fn enter(&self, who: &Who, slug: &str, kind: Kind, ip: Option<IpAddr>) -> Result<Live, No> {
        let now = (self.now)();
        let entered = match self.allowed(who, slug, now).await {
            Ok(Allowed::Yes) => {
                let mut place = self.hub.enter(slug, who.id(), who.name(), kind, now);
                // The same DJ again, after changing network: the old connection went quiet.
                if place.is_none() && self.hub.replace(slug, who.id()).await {
                    log::info!("DJ {} replaces their own connection, which went quiet", who.name());
                    place = self.hub.enter(slug, who.id(), who.name(), kind, now);
                }
                place.ok_or(No::Busy)
            }
            Ok(Allowed::NotNow) => Err(No::Times),
            Ok(Allowed::No) => Err(No::Permission),
            Err(e) => {
                log::error!("DJ: {e}");
                return Err(No::Broken);
            }
        };
        match entered {
            Ok(place) => Ok(Live { place, slug: slug.to_string(), who: who.clone(), ip, since: now }),
            Err(no) => {
                self.refused(who, Some(slug), ip, no.why()).await;
                Err(no)
            }
        }
    }

    pub(super) async fn refused(&self, who: &Who, slug: Option<&str>, ip: Option<IpAddr>, why: &str) {
        log::warn!("DJ {} refused: {why}", who.name());
        let mut line = self.entry(who, ip, Action::DjConnect, Outcome::Denied).detail(serde_json::json!({ "why": why }));
        if let Some(slug) = slug {
            line = line.station(slug);
        }
        self.audit(line).await;
    }

    /// The DJ has been told that they are live: name them on air, record them and write it
    /// in the log. Before their first audio, so the recording has it all.
    pub async fn begin(&self, live: &Live, kind: Kind) {
        let (slug, who) = (&live.slug, &live.who);
        let reader = self.hub.relay(slug).and_then(|relay| relay.reader());
        self.name_the_dj(slug).await;
        log::info!("DJ {} is live in {slug}", who.name());
        let detail = serde_json::json!({ "format": kind.content_type(), "web": matches!(who, Who::Session { .. }) });
        self.audit(self.entry(who, live.ip, Action::DjConnect, Outcome::Ok).station(slug).detail(detail)).await;
        if let (Some(tool), Some(reader)) = (self.recorder.clone(), reader) {
            let show = Show { slug: slug.clone(), user_id: who.id(), username: who.name().to_string(), since: live.since };
            tokio::spawn(record(tool, Arc::clone(&self.store), self.now, show, reader));
        }
    }

    /// Free the place and write why in the log.
    pub async fn leave(&self, live: Live, why: &str) {
        let Live { place, slug, who, ip, since } = live;
        drop(place);
        let seconds = ((self.now)() - since).max(0);
        log::info!("DJ {} left {slug} after {seconds} s: {why}", who.name());
        let detail = serde_json::json!({ "seconds": seconds, "why": why });
        self.audit(self.entry(&who, ip, Action::DjDisconnect, Outcome::Ok).station(&slug).detail(detail)).await;
    }

    /// Tell the station who is live, for when they send no titles. Without this it still
    /// plays them.
    async fn name_the_dj(&self, slug: &str) {
        let Some(addr) = self.running.get(slug) else { return };
        let (data, config, station) = (self.data.clone(), self.hub.station_config(slug), slug.to_string());
        let told = tokio::task::spawn_blocking(move || {
            let token = data.station(&station)?.read_token().ok_or("the station has no token")?;
            crate::stream::put_dj(addr.port(), &token, &config)
        })
        .await;
        if let Ok(Err(e)) = told {
            log::warn!("Station {slug}: cannot say who the DJ is: {e}");
        }
    }
}
