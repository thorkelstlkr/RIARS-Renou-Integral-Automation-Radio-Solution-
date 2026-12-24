//! Where DJs connect (docs/riarscast-2c2.md), from the open Internet: the TLS proxy hands
//! the plain bytes here. It speaks just enough of Icecast's source protocol: `PUT` or
//! `SOURCE` on `/<slug>-dj`, and `GET /admin/metadata` for the titles. One request per
//! connection; everything else is refused.

use std::collections::HashMap;
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use riars_source::head::{basic_auth, head_end, parse_head, title_update, Head};
use riars_source::limits::{client_key, Window};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{watch, OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinSet;

use super::accounts::{Allowed, DjUser};
use super::chunked::Chunked;
use super::record::{record, Show};
use super::relay::{Kind, Writer};
use super::times::GRACE;
use super::{slug_of, Hub, Place};
use crate::audit::{self, Action, Actor, Entry, Outcome};
use crate::paths::DataDir;
use crate::store::Store;
use crate::supervisor::Running;

const MAX_HEAD: usize = 8 * 1024;
const HEAD_TIMEOUT: Duration = Duration::from_secs(10);
/// Without audio for this long the DJ is gone.
const AUDIO_TIMEOUT: Duration = Duration::from_secs(10);
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
/// Open at once, live or still saying who they are.
const MAX_CONNECTIONS: usize = 512;
/// Of those, for one network (`network_key`): nobody alone keeps the DJs out.
const MAX_PER_CLIENT: usize = 16;
/// The longest PROXY protocol v1 line, with its line break.
const MAX_PROXY_LINE: usize = 107;

pub struct Ingress {
    pub hub: Hub,
    pub store: Arc<Mutex<Store>>,
    pub data: DataDir,
    pub running: Running,
    /// Records the shows of the stations that want it (docs/riarscast-3b.md).
    pub recorder: Option<crate::recordings::Tool>,
    /// Only this address may connect, and it says who the DJ is (PROXY protocol v1).
    pub trusted_proxy: Option<IpAddr>,
    pub now: fn() -> i64,
    /// How often to look whether a live DJ may still be live.
    pub recheck: Duration,
}

struct State {
    ingress: Ingress,
    /// Wrong passwords per client: 10 a minute, as the sign-in.
    failures: Mutex<Window>,
    open: Arc<Mutex<HashMap<String, usize>>>,
}

/// One open connection of a client, counted until dropped.
struct Slot {
    open: Arc<Mutex<HashMap<String, usize>>>,
    key: String,
}

/// Whose connections count together: an IPv4 address, or the /48 of an IPv6 one, as a
/// single customer often has thousands of /64.
fn network_key(ip: IpAddr) -> String {
    match ip.to_canonical() {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => {
            let s = v6.segments();
            format!("{:x}:{:x}:{:x}::/48", s[0], s[1], s[2])
        }
    }
}

impl Slot {
    /// `None` when the client has `MAX_PER_CLIENT` already.
    fn take(open: &Arc<Mutex<HashMap<String, usize>>>, ip: IpAddr) -> Option<Self> {
        let key = network_key(ip);
        let mut counts = open.lock().unwrap_or_else(|e| e.into_inner());
        let count = counts.entry(key.clone()).or_default();
        if *count >= MAX_PER_CLIENT {
            return None;
        }
        *count += 1;
        Some(Self { open: Arc::clone(open), key })
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut counts = self.open.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(count) = counts.get_mut(&self.key) {
            *count -= 1;
            if *count == 0 {
                counts.remove(&self.key);
            }
        }
    }
}

/// Wait until `stop` turns true (or nobody can turn it any more).
pub(super) async fn stopped(stop: &mut watch::Receiver<bool>) {
    let _ = stop.wait_for(|&stop| stop).await;
}

/// The open connections: never more than some, and waited for at the end.
pub(super) struct Connections {
    slots: Arc<Semaphore>,
    next: Option<OwnedSemaphorePermit>,
    tasks: JoinSet<()>,
}

impl Connections {
    pub(super) fn new(max: usize) -> Self {
        Self { slots: Arc::new(Semaphore::new(max)), next: None, tasks: JoinSet::new() }
    }

    /// The next connection, once there is room for it; `None` when `stop` turns true.
    pub(super) async fn accept(&mut self, listener: &TcpListener, stop: &mut watch::Receiver<bool>) -> Option<(TcpStream, SocketAddr)> {
        loop {
            while self.tasks.try_join_next().is_some() {}
            let accepted = tokio::select! {
                _ = stopped(stop) => return None,
                accepted = async {
                    if self.next.is_none() {
                        self.next = Arc::clone(&self.slots).acquire_owned().await.ok();
                    }
                    listener.accept().await
                } => accepted,
            };
            match accepted {
                Ok(accepted) => return Some(accepted),
                Err(e) => {
                    // Out of file descriptors, for example: do not spin.
                    log::warn!("DJ connections: cannot accept: {e}");
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            }
        }
    }

    /// Run the connection just accepted.
    pub(super) fn spawn(&mut self, task: impl Future<Output = ()> + Send + 'static) {
        let permit = self.next.take();
        self.tasks.spawn(async move {
            task.await;
            drop(permit);
        });
    }

    /// Wait a little for the open ones: they have been told to stop.
    pub(super) async fn finish(mut self) {
        let all = async { while self.tasks.join_next().await.is_some() {} };
        let _ = tokio::time::timeout(Duration::from_secs(2), all).await;
    }
}

/// Serve the DJs until `stop` turns true.
pub async fn serve(listener: TcpListener, ingress: Ingress, mut stop: watch::Receiver<bool>) {
    let state = Arc::new(State { ingress, failures: Mutex::new(Window::new(10, 60, 65_536)), open: Arc::default() });
    let mut connections = Connections::new(MAX_CONNECTIONS);
    while let Some((socket, peer)) = connections.accept(&listener, &mut stop).await {
        let (state, stop) = (Arc::clone(&state), stop.clone());
        connections.spawn(async move { state.connection(socket, peer.ip().to_canonical(), stop).await });
    }
    connections.finish().await;
}

/// Read the request head. `buffer` holds what has arrived already; returns the head and
/// what came after it.
pub(super) async fn read_head(socket: &mut TcpStream, mut buffer: Vec<u8>) -> Result<(Head, Vec<u8>), &'static str> {
    let read = async {
        let mut from = 0;
        loop {
            if let Some(end) = head_end(&buffer, from) {
                let rest = buffer.split_off(end);
                return parse_head(&buffer).map(|head| (head, rest));
            }
            if buffer.len() >= MAX_HEAD {
                return Err("request too long");
            }
            from = buffer.len().saturating_sub(2);
            read_some(socket, &mut buffer, MAX_HEAD).await?;
        }
    };
    tokio::time::timeout(HEAD_TIMEOUT, read).await.map_err(|_| "no request in time")?
}

/// Add what arrives, up to `max` bytes in all.
async fn read_some(socket: &mut TcpStream, buffer: &mut Vec<u8>, max: usize) -> Result<(), &'static str> {
    let mut piece = [0u8; 1024];
    let room = piece.len().min(max.saturating_sub(buffer.len()));
    match socket.read(&mut piece[..room]).await {
        Ok(n) if n > 0 => {
            buffer.extend_from_slice(&piece[..n]);
            Ok(())
        }
        _ => Err("connection closed"),
    }
}

/// Read the PROXY protocol v1 line, which comes before anything else: the client's
/// address, with what came after the line left in `buffer`.
async fn read_proxy_line(socket: &mut TcpStream, buffer: &mut Vec<u8>) -> Option<IpAddr> {
    let read = async {
        loop {
            if let Some(end) = buffer.windows(2).position(|w| w == b"\r\n") {
                let ip = proxy_client(&buffer[..end]);
                buffer.drain(..end + 2);
                return ip;
            }
            if buffer.len() >= MAX_PROXY_LINE {
                return None;
            }
            read_some(socket, buffer, MAX_PROXY_LINE).await.ok()?;
        }
    };
    tokio::time::timeout(HEAD_TIMEOUT, read).await.ok()?
}

/// The client's address from a PROXY protocol v1 line, without its line break.
fn proxy_client(line: &[u8]) -> Option<IpAddr> {
    let line = std::str::from_utf8(line).ok()?;
    let parts: Vec<&str> = line.split(' ').collect();
    let &["PROXY", family, source, _, _, _] = parts.as_slice() else { return None };
    let ip: IpAddr = source.parse().ok()?;
    match (family, ip) {
        ("TCP4", IpAddr::V4(_)) | ("TCP6", IpAddr::V6(_)) => Some(ip.to_canonical()),
        _ => None,
    }
}

/// How the audio comes.
enum Body {
    Raw,
    Chunked(Chunked),
}

impl Body {
    /// Pass `data` on. `Ok(true)` when the DJ said it was the last.
    fn push(&mut self, data: &[u8], writer: &mut Writer) -> Result<bool, &'static str> {
        match self {
            Body::Raw => writer.push(data).map(|_| false),
            Body::Chunked(decoder) => {
                let mut out = Vec::with_capacity(data.len());
                let last = decoder.decode(data, &mut out)?;
                writer.push(&out).map(|_| last)
            }
        }
    }
}

/// What a source connection asks for, checked.
struct Source {
    slug: String,
    kind: Kind,
    body: Body,
    wants_continue: bool,
}

/// The status to answer, and why.
type Refusal = (&'static str, &'static str);

const FORBIDDEN: &str = "403 Forbidden";

fn source(head: &Head) -> Result<Source, Refusal> {
    const BAD: &str = "400 Bad Request";
    let one = |name: &str| head.one(name).map_err(|why| (BAD, why));
    let slug = slug_of(&head.path).ok_or((FORBIDDEN, "not a DJ mount"))?.to_string();
    // Live audio has no length to announce, and two ways of framing it would be ambiguous.
    if one("content-length")?.is_some() {
        return Err((BAD, "a live stream has no Content-Length"));
    }
    let body = match one("transfer-encoding")? {
        None => Body::Raw,
        Some(value) if value.eq_ignore_ascii_case("chunked") => Body::Chunked(Chunked::default()),
        Some(_) => return Err((BAD, "unknown Transfer-Encoding")),
    };
    let kind = Kind::parse(one("content-type")?.unwrap_or(""))
        .ok_or(("415 Unsupported Media Type", "only MP3 and Ogg Vorbis can go on air"))?;
    let wants_continue = one("expect")?.is_some_and(|v| v.eq_ignore_ascii_case("100-continue"));
    Ok(Source { slug, kind, body, wants_continue })
}

async fn write(socket: &mut TcpStream, text: &str) -> bool {
    matches!(tokio::time::timeout(WRITE_TIMEOUT, socket.write_all(text.as_bytes())).await, Ok(Ok(())))
}

/// Answer and close. What the client still sends is read for a moment: closing with
/// unread data could lose the answer on its way.
async fn answer(socket: &mut TcpStream, status: &str, body: &str) {
    let extra = match status.split(' ').next() {
        Some("401") => "WWW-Authenticate: Basic realm=\"RIARSCast DJ\"\r\n",
        Some("405") => "Allow: PUT, SOURCE, GET\r\n",
        _ => "",
    };
    let text = format!(
        "HTTP/1.0 {status}\r\n{extra}Content-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    if !write(socket, &text).await {
        return;
    }
    let _ = socket.shutdown().await;
    let drain = async {
        let mut piece = [0u8; 4096];
        for _ in 0..64 {
            if !matches!(socket.read(&mut piece).await, Ok(n) if n > 0) {
                break;
            }
        }
    };
    let _ = tokio::time::timeout(Duration::from_secs(1), drain).await;
}

impl State {
    /// Run `f` with the store on a blocking thread.
    async fn with_store<T: Send + 'static>(&self, f: impl FnOnce(&mut Store) -> Result<T, String> + Send + 'static) -> Result<T, String> {
        let store = Arc::clone(&self.ingress.store);
        tokio::task::spawn_blocking(move || f(&mut store.lock().unwrap_or_else(|e| e.into_inner())))
            .await
            .map_err(|e| format!("A database task failed: {e}"))?
    }

    async fn audit(&self, entry: Entry) {
        let now = (self.ingress.now)();
        let _ = self
            .with_store(move |store| {
                audit::record(store, &entry, now);
                Ok(())
            })
            .await;
    }

    fn failures(&self) -> std::sync::MutexGuard<'_, Window> {
        self.failures.lock().unwrap_or_else(|e| e.into_inner())
    }

    async fn connection(&self, mut socket: TcpStream, peer: IpAddr, stop: watch::Receiver<bool>) {
        let mut buffer = Vec::new();
        let ip = match self.ingress.trusted_proxy {
            None => peer,
            Some(proxy) if proxy.to_canonical() != peer => {
                log::warn!("DJ connections: refused {peer}, which is not the proxy");
                return;
            }
            Some(_) => match read_proxy_line(&mut socket, &mut buffer).await {
                Some(ip) => ip,
                None => {
                    log::debug!("DJ connections: no PROXY line from the proxy; closing");
                    return;
                }
            },
        };
        let Some(_slot) = Slot::take(&self.open, ip) else {
            log::debug!("DJ connection from {ip}: it has {MAX_PER_CLIENT} open already; closing");
            return;
        };
        let (head, rest) = match read_head(&mut socket, buffer).await {
            Ok(read) => read,
            Err(why) => {
                log::debug!("DJ connection from {ip}: {why}");
                return answer(&mut socket, "400 Bad Request", "Bad request").await;
            }
        };
        let is_source = matches!(head.method.as_str(), "PUT" | "SOURCE");
        if !is_source && !(head.method == "GET" && head.path == "/admin/metadata") {
            return answer(&mut socket, "405 Method Not Allowed", "Only for DJs").await;
        }
        let user = match self.sign_in(&head, ip).await {
            Ok(user) => user,
            Err(status) => return answer(&mut socket, status, "Wrong user or password").await,
        };
        if is_source {
            self.source(socket, &head, rest, user, ip, stop).await;
        } else {
            self.title(socket, &head, &user).await;
        }
    }

    /// The DJ of the request, or the status to answer.
    async fn sign_in(&self, head: &Head, ip: IpAddr) -> Result<DjUser, &'static str> {
        let (key, now) = (client_key(ip), (self.ingress.now)());
        if self.failures().full(&key, now) {
            return Err("429 Too Many Requests");
        }
        // A client that asks first without a password has not failed anything yet.
        if head.headers.iter().all(|(name, _)| name != "authorization") {
            return Err("401 Unauthorized");
        }
        let found = match basic_auth(head) {
            Some((login, password)) => self.with_store(move |store| store.dj_login(&login, &password)).await,
            None => Ok(None),
        };
        match found {
            Ok(Some(user)) => Ok(user),
            Ok(None) => {
                let _ = self.failures().hit(&key, now);
                log::warn!("DJ: wrong user or password from {ip}");
                let detail = serde_json::json!({ "why": "wrong user or password" });
                self.audit(Entry::new(Actor::Anonymous, Action::DjConnect, Outcome::Denied).ip(ip).detail(detail)).await;
                Err("401 Unauthorized")
            }
            Err(e) => {
                log::error!("DJ: {e}");
                Err("500 Internal Server Error")
            }
        }
    }

    async fn allowed(&self, user: &DjUser, slug: &str, at: i64) -> Result<Allowed, String> {
        let (user, slug) = (user.clone(), slug.to_string());
        self.with_store(move |store| store.dj_allowed(&user, &slug, at)).await
    }

    /// The same for who is live: when their time ends they have `GRACE` more.
    async fn may_stay(&self, user: &DjUser, slug: &str) -> Result<Allowed, String> {
        let now = (self.ingress.now)();
        match self.allowed(user, slug, now).await? {
            Allowed::NotNow => self.allowed(user, slug, now - GRACE).await,
            other => Ok(other),
        }
    }

    async fn title(&self, mut socket: TcpStream, head: &Head, user: &DjUser) {
        let asked = title_update(head.query.as_deref().unwrap_or(""))
            .and_then(|(mount, title)| slug_of(&mount).map(|slug| (slug.to_string(), title)).ok_or("not a DJ mount"));
        match asked {
            Ok((slug, title)) if self.ingress.hub.set_title(&slug, user.id, &title) => {
                answer(&mut socket, "200 OK", "Metadata update successful").await;
            }
            Ok(_) => answer(&mut socket, FORBIDDEN, "You are not live there with MP3").await,
            Err(why) => answer(&mut socket, "400 Bad Request", why).await,
        }
    }

    async fn source(&self, mut socket: TcpStream, head: &Head, rest: Vec<u8>, user: DjUser, ip: IpAddr, stop: watch::Receiver<bool>) {
        let entry = |action, outcome| Entry::new(Actor::User { id: user.id, name: user.username.clone() }, action, outcome).ip(ip);
        let wanted = match source(head) {
            Ok(wanted) => match self.allowed(&user, &wanted.slug, (self.ingress.now)()).await {
                Ok(Allowed::Yes) => Ok(wanted),
                Ok(Allowed::NotNow) => Err((FORBIDDEN, "outside the times of this DJ")),
                // The same for a station that does not exist.
                Ok(Allowed::No) => Err((FORBIDDEN, "no DJ permission in this station")),
                Err(e) => {
                    log::error!("DJ: {e}");
                    return answer(&mut socket, "500 Internal Server Error", "Internal error").await;
                }
            },
            Err(refusal) => Err(refusal),
        };
        let now = (self.ingress.now)();
        let entered = match wanted {
            Ok(wanted) => {
                let hub = &self.ingress.hub;
                let mut place = hub.enter(&wanted.slug, user.id, &user.username, wanted.kind, now);
                // The same DJ again, after changing network: the old connection went quiet.
                if place.is_none() && hub.replace(&wanted.slug, user.id).await {
                    log::info!("DJ {} from {ip} replaces their own connection, which went quiet", user.username);
                    place = hub.enter(&wanted.slug, user.id, &user.username, wanted.kind, now);
                }
                place.map(|place| (wanted, place)).ok_or((FORBIDDEN, "another DJ is live"))
            }
            Err(refusal) => Err(refusal),
        };
        let (wanted, mut place) = match entered {
            Ok(entered) => entered,
            Err((status, why)) => {
                log::warn!("DJ {} from {ip} refused: {why}", user.username);
                let mut line = entry(Action::DjConnect, Outcome::Denied).detail(serde_json::json!({ "why": why }));
                if let Some(slug) = slug_of(&head.path) {
                    line = line.station(slug);
                }
                self.audit(line).await;
                return answer(&mut socket, status, why).await;
            }
        };
        let Source { slug, mut body, wants_continue, kind } = wanted;
        let reader = self.ingress.hub.relay(&slug).and_then(|relay| relay.reader());
        self.name_the_dj(&slug).await;
        let welcome = if wants_continue { "HTTP/1.1 100 Continue\r\n\r\n" } else { "HTTP/1.0 200 OK\r\n\r\n" };
        if !write(&mut socket, welcome).await {
            return;
        }
        log::info!("DJ {} from {ip} is live in {slug}", user.username);
        let detail = serde_json::json!({ "format": kind.content_type() });
        self.audit(entry(Action::DjConnect, Outcome::Ok).station(&slug).detail(detail)).await;
        if let (Some(tool), Some(reader)) = (self.ingress.recorder.clone(), reader) {
            let show = Show { slug: slug.clone(), user_id: user.id, username: user.username.clone(), since: now };
            tokio::spawn(record(tool, Arc::clone(&self.ingress.store), self.ingress.now, show, reader));
        }

        let why = match body.push(&rest, &mut place.writer) {
            Ok(false) => self.carry(&mut socket, &mut body, &mut place, &user, &slug, stop).await,
            Ok(true) => "the DJ left",
            Err(why) => why,
        };
        drop(place);
        let seconds = ((self.ingress.now)() - now).max(0);
        log::info!("DJ {} left {slug} after {seconds} s: {why}", user.username);
        let detail = serde_json::json!({ "seconds": seconds, "why": why });
        self.audit(entry(Action::DjDisconnect, Outcome::Ok).station(&slug).detail(detail)).await;
    }

    /// Pass the audio on until it ends; returns why it did.
    async fn carry(
        &self,
        socket: &mut TcpStream,
        body: &mut Body,
        place: &mut Place,
        user: &DjUser,
        slug: &str,
        mut stop: watch::Receiver<bool>,
    ) -> &'static str {
        let mut recheck = tokio::time::interval(self.ingress.recheck);
        let mut piece = vec![0u8; 16 * 1024];
        let mut heard = tokio::time::Instant::now();
        loop {
            tokio::select! {
                read = tokio::time::timeout_at(heard + AUDIO_TIMEOUT, socket.read(&mut piece)) => match read {
                    Err(_) => return "no audio",
                    Ok(Ok(0)) => return "the DJ left",
                    Ok(Err(_)) => return "connection lost",
                    Ok(Ok(n)) => {
                        heard = tokio::time::Instant::now();
                        place.heard();
                        match body.push(&piece[..n], &mut place.writer) {
                            Ok(false) => {}
                            Ok(true) => return "the DJ left",
                            Err(why) => return why,
                        }
                    }
                },
                _ = recheck.tick() => match self.may_stay(user, slug).await {
                    Ok(Allowed::Yes) => {}
                    Ok(Allowed::NotNow) => return "their time is over",
                    Ok(Allowed::No) => return "no longer allowed",
                    // A busy database is no reason to cut a programme.
                    Err(e) => log::warn!("DJ: {e}"),
                },
                _ = stopped(&mut stop) => return "RIARSCast stopped",
                _ = place.replaced() => return "replaced by a new connection of the same DJ",
            }
        }
    }

    /// Tell the station who is live, for when they send no titles. Without this it still
    /// plays them.
    async fn name_the_dj(&self, slug: &str) {
        let Some(addr) = self.ingress.running.get(slug) else { return };
        let (data, config, station) = (self.ingress.data.clone(), self.ingress.hub.station_config(slug), slug.to_string());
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

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
