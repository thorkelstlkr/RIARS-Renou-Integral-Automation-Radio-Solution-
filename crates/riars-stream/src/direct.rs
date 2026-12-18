//! The direct entrance of a riars-server (docs/dj-direct.md): the DJ's app connects here,
//! with nothing in between. Always TLS 1.3, with a certificate of its own that the app
//! knows by its fingerprint. One DJ at a time. Each connection has its thread; the bytes
//! come from hostile clients until the password is checked.

use std::collections::HashMap;
use std::io::{Error, ErrorKind, Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use data_encoding::{BASE64, BASE64URL_NOPAD, HEXLOWER};
use riars_core::session::write_private;
use riars_source::head::{basic_auth, head_end, parse_head, title_update, Head};
use riars_source::limits::{client_key, Window};
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::{ServerConfig, ServerConnection};
use serde::{Deserialize, Serialize};

use crate::code::{fingerprint_bytes, same, sha256, Code};
use crate::link::station::{self, Offer};
use crate::receive::{decode, Answer, DjInputConfig, ReceiveState, ReceiveStatus, Shared, DATA_TIMEOUT, NOT_DIRECT};
use crate::socket::PINNED_NAME;

/// The certificate, its key and the hash of the password, next to the library database.
pub const DJ_TLS_FILE: &str = "riars_dj_tls.json";
/// The only mount.
pub(crate) const MOUNT: &str = "/dj";
/// Where the app asks for a low-latency session (docs/udp-dj.md).
pub(crate) const LINK: &str = "/dj/link";
/// The app sends it because HTTP wants one; the password is what counts.
pub(crate) const USER: &str = "dj";

const MAX_CONNECTIONS: usize = 16;
/// Of those, for one client (`client_key`).
const MAX_PER_CLIENT: usize = 4;
const MAX_HEAD: usize = 8 * 1024;
/// For the TLS handshake and the request together.
const HEAD_TIMEOUT: Duration = Duration::from_secs(10);
/// How long one read waits before looking whether to stop.
const READ_STEP: Duration = Duration::from_millis(250);
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
/// A DJ silent for this long gives way to a new connection with the same code: it is the
/// same app, back after its network was cut.
const REPLACE_AFTER: Duration = Duration::from_secs(3);
/// How long a new connection waits for the old one to end.
const HANDOVER_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Serialize, Deserialize)]
struct Secret {
    cert: String,
    key: String,
    password_sha256: String,
}

impl Secret {
    fn load(path: &Path) -> Result<Option<Self>, String> {
        match std::fs::read_to_string(path) {
            // The reason is left out: it could quote the file.
            Ok(json) => serde_json::from_str(&json).map(Some).map_err(|_| format!("Invalid file {}", path.display())),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("Cannot read {}: {e}", path.display())),
        }
    }

    /// Write it readable by its owner only.
    fn save(&self, path: &Path) -> Result<(), String> {
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("json.tmp");
        write_private(&tmp, json.as_bytes()).map_err(|e| format!("Cannot write {}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, path).map_err(|e| format!("Cannot write {}: {e}", path.display()))
    }

    fn generate() -> Result<Self, String> {
        let made = rcgen::generate_simple_self_signed(vec![PINNED_NAME.to_string()])
            .map_err(|e| format!("Cannot make the certificate: {e}"))?;
        Ok(Self {
            cert: BASE64.encode(made.cert.der()),
            key: BASE64.encode(&made.signing_key.serialize_der()),
            password_sha256: String::new(),
        })
    }

    fn cert(&self) -> Result<Vec<u8>, String> {
        BASE64.decode(self.cert.as_bytes()).map_err(|_| damaged())
    }

    fn tls(&self) -> Result<Arc<ServerConfig>, String> {
        let key = BASE64.decode(self.key.as_bytes()).map_err(|_| damaged())?;
        let mut config = ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|e| format!("Cannot prepare the encryption: {e}"))?
            .with_no_client_auth()
            .with_single_cert(vec![CertificateDer::from(self.cert()?)], PrivateKeyDer::Pkcs8(key.into()))
            .map_err(|_| damaged())?;
        // Every connection checks the certificate: none goes on from an earlier one.
        config.send_tls13_tickets = 0;
        Ok(Arc::new(config))
    }
}

fn damaged() -> String {
    format!("{DJ_TLS_FILE} is damaged: create a new connection code")
}

/// What a host that offers the direct entrance keeps of it.
pub(crate) struct Direct {
    /// Chosen by whoever installs the computer, never over the API.
    bind: IpAddr,
    path: Option<PathBuf>,
    secret: Mutex<Option<Secret>>,
}

/// For the settings window.
#[derive(Debug, Clone, Serialize)]
pub struct DirectInfo {
    /// The address it listens on.
    pub bind: IpAddr,
    /// Whether a connection code was created.
    pub has_code: bool,
}

impl Direct {
    pub fn new(bind: IpAddr, path: Option<PathBuf>) -> Self {
        let secret = path.as_deref().map_or(Ok(None), Secret::load).unwrap_or_else(|e| {
            log::warn!("{e}; the DJ needs a new connection code");
            None
        });
        Self { bind, path, secret: Mutex::new(secret) }
    }

    pub fn info(&self) -> DirectInfo {
        DirectInfo { bind: self.bind, has_code: lock(&self.secret).is_some() }
    }

    /// A new password, in a code for `host` and `port`. The one before stops being valid
    /// for new connections; the caller ends the open ones.
    pub fn new_code(&self, host: String, port: u16) -> Result<String, String> {
        let mut secret = lock(&self.secret);
        // A damaged certificate is replaced too.
        let mut new = match secret.clone().filter(|s| s.tls().is_ok()) {
            Some(secret) => secret,
            None => Secret::generate()?,
        };
        let mut random = [0u8; 20];
        getrandom::getrandom(&mut random).map_err(|e| format!("Cannot make the password: {e}"))?;
        let password = BASE64URL_NOPAD.encode(&random);
        new.password_sha256 = HEXLOWER.encode(&sha256(password.as_bytes()));
        let fingerprint = HEXLOWER.encode(&sha256(&new.cert()?));
        let code = Code { host, port, password, fingerprint }.to_text()?;
        // What is given out must be readable by the app.
        Code::parse(&code).map_err(|_| "Type the address of this computer, for example 192.168.1.20".to_string())?;
        if let Some(path) = &self.path {
            new.save(path)?;
        }
        *secret = Some(new);
        Ok(code)
    }
}

/// Take DJs until the settings change.
pub(crate) fn listen(shared: &Arc<Shared>, config: &DjInputConfig, generation: u64) -> Result<(), String> {
    let direct = shared.direct.as_ref().ok_or(NOT_DIRECT)?;
    let secret = lock(&direct.secret).clone().ok_or("Create the connection code for the DJ")?;
    let password = fingerprint_bytes(&secret.password_sha256).ok_or_else(damaged)?;
    let tls = secret.tls()?;
    let address = SocketAddr::new(direct.bind, config.direct_port);
    let listener = TcpListener::bind(address).map_err(|e| format!("Cannot listen on {address}: {e}"))?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    // The low-latency link: the same port, in UDP. Only a session's own packets count.
    let udp = UdpSocket::bind(address).map_err(|e| format!("Cannot listen on {address} (UDP): {e}"))?;
    log::info!("Waiting for the remote DJ on {address}");
    shared.set_status(|s| *s = ReceiveStatus { state: ReceiveState::Waiting, ..Default::default() });
    let door = Arc::new(Door {
        shared: Arc::clone(shared),
        generation,
        tls,
        udp,
        password,
        failures: Mutex::new(Window::new(10, 60, 4096)),
        open: Mutex::default(),
        live: Mutex::default(),
        freed: Condvar::new(),
        started: Instant::now(),
    });
    let mut threads: Vec<std::thread::JoinHandle<()>> = Vec::new();
    while !door.closed() {
        match listener.accept() {
            Ok((socket, peer)) => {
                threads.retain(|t| !t.is_finished());
                let ip = peer.ip().to_canonical();
                let Some(slot) = Slot::take(&door, ip).filter(|_| threads.len() < MAX_CONNECTIONS) else {
                    log::debug!("DJ connection from {ip}: too many open; closing");
                    continue;
                };
                let connection = std::thread::Builder::new().name("riars-dj-direct".into()).spawn(move || {
                    if let Err(e) = slot.door.connection(socket, ip) {
                        log::debug!("DJ connection from {ip}: {e}");
                    }
                });
                match connection {
                    Ok(thread) => threads.push(thread),
                    Err(e) => log::warn!("Cannot take the DJ's connection: {e}"),
                }
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => {
                // Out of file descriptors, for example: do not spin.
                log::debug!("Cannot accept a connection: {e}");
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    }
    drop(listener);
    // All see that the settings changed: none may touch the air after this.
    for thread in threads {
        let _ = thread.join();
    }
    Ok(())
}

struct Door {
    shared: Arc<Shared>,
    generation: u64,
    tls: Arc<ServerConfig>,
    /// Read only by the session that holds the place.
    udp: UdpSocket,
    /// SHA-256 of the password.
    password: [u8; 32],
    /// Wrong passwords per client.
    failures: Mutex<Window>,
    open: Mutex<HashMap<String, usize>>,
    live: Mutex<Option<Arc<Live>>>,
    /// Told when `live` becomes empty.
    freed: Condvar,
    started: Instant,
}

/// The DJ connected now.
struct Live {
    heard: Mutex<Instant>,
    /// Another connection takes its place.
    stop: AtomicBool,
}

/// One open connection of a client, counted until dropped.
struct Slot {
    door: Arc<Door>,
    key: String,
}

impl Slot {
    fn take(door: &Arc<Door>, ip: IpAddr) -> Option<Self> {
        let key = client_key(ip);
        let mut open = lock(&door.open);
        let count = open.entry(key.clone()).or_default();
        if *count >= MAX_PER_CLIENT {
            return None;
        }
        *count += 1;
        drop(open);
        Some(Self { door: Arc::clone(door), key })
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut open = lock(&self.door.open);
        if let Some(count) = open.get_mut(&self.key) {
            *count -= 1;
            if *count == 0 {
                open.remove(&self.key);
            }
        }
    }
}

/// The place of the one DJ, free again when dropped.
struct Place {
    door: Arc<Door>,
    live: Arc<Live>,
}

impl Drop for Place {
    fn drop(&mut self) {
        *lock(&self.door.live) = None;
        self.door.freed.notify_all();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// The status to answer, and why.
type Refusal = (&'static str, &'static str);

const BAD: &str = "400 Bad Request";
const FORBIDDEN: &str = "403 Forbidden";

impl Door {
    /// Whether the settings changed: every connection ends.
    fn closed(&self) -> bool {
        self.shared.generation() != self.generation
    }

    fn connection(self: &Arc<Self>, socket: TcpStream, ip: IpAddr) -> std::io::Result<()> {
        let mut stream = Secure::new(socket, &self.tls)?;
        let (head, rest) = match self.read_head(&mut stream)? {
            Ok(read) => read,
            Err(why) => return stream.answer(BAD, why),
        };
        if let Err((status, why)) = self.sign_in(&head, ip) {
            return stream.answer(status, why);
        }
        match (head.method.as_str(), head.path.as_str()) {
            ("PUT", MOUNT) => self.source(stream, &head, rest, ip),
            ("POST", LINK) => self.link(stream, ip),
            ("GET", "/admin/metadata") => {
                let (status, text) = self.title(&head).map_or_else(|refusal| refusal, |()| ("200 OK", "Title changed"));
                stream.answer(status, text)
            }
            _ => stream.answer("405 Method Not Allowed", "Only for the RIARS app"),
        }
    }

    /// The request, and what came after it.
    #[allow(clippy::type_complexity)]
    fn read_head(&self, stream: &mut Secure) -> std::io::Result<Result<(Head, Vec<u8>), &'static str>> {
        let until = Instant::now() + HEAD_TIMEOUT;
        let (mut buffer, mut from) = (Vec::new(), 0);
        let mut piece = [0u8; 1024];
        loop {
            let room = piece.len().min(MAX_HEAD - buffer.len());
            if room == 0 {
                return Ok(Err("Request too long"));
            }
            let n = stream.read(&mut piece[..room], until, || self.closed())?;
            if n == 0 {
                return Err(ErrorKind::UnexpectedEof.into());
            }
            buffer.extend_from_slice(&piece[..n]);
            if let Some(end) = head_end(&buffer, from) {
                let rest = buffer.split_off(end);
                return Ok(parse_head(&buffer).map(|head| (head, rest)));
            }
            from = buffer.len().saturating_sub(2);
        }
    }

    /// The right password always passes: nobody's failures keep the DJ out.
    fn sign_in(&self, head: &Head, ip: IpAddr) -> Result<(), Refusal> {
        if basic_auth(head).is_some_and(|(_, password)| same(&sha256(password.as_bytes()), &self.password)) {
            return Ok(());
        }
        let now = self.started.elapsed().as_secs() as i64;
        if lock(&self.failures).hit(&client_key(ip), now).is_err() {
            return Err(("429 Too Many Requests", "Too many attempts"));
        }
        log::warn!("Remote DJ: wrong connection code from {ip}");
        Err(("401 Unauthorized", "Wrong connection code"))
    }

    fn title(&self, head: &Head) -> Result<(), Refusal> {
        let (mount, title) = title_update(head.query.as_deref().unwrap_or("")).map_err(|why| (BAD, why))?;
        if mount != MOUNT || lock(&self.live).is_none() {
            return Err((FORBIDDEN, "No DJ is live there"));
        }
        self.shared.link.set_title(&title);
        Ok(())
    }

    /// Take the place of the DJ, waiting for one that lost its network to end.
    fn claim(self: &Arc<Self>) -> Option<Place> {
        let until = Instant::now() + HANDOVER_TIMEOUT;
        let mut live = lock(&self.live);
        while let Some(other) = live.as_ref() {
            if !other.stop.load(Ordering::Relaxed) && lock(&other.heard).elapsed() < REPLACE_AFTER {
                return None;
            }
            other.stop.store(true, Ordering::Relaxed);
            let left = until.checked_duration_since(Instant::now())?;
            live = self.freed.wait_timeout(live, left).unwrap_or_else(|e| e.into_inner()).0;
        }
        let new = Arc::new(Live { heard: Mutex::new(Instant::now()), stop: AtomicBool::new(false) });
        *live = Some(Arc::clone(&new));
        drop(live);
        Some(Place { door: Arc::clone(self), live: new })
    }

    /// A low-latency session: the keys go back over this TLS connection, which then closes;
    /// the audio comes over UDP until it stops for `DATA_TIMEOUT`.
    fn link(self: &Arc<Self>, stream: Secure, ip: IpAddr) -> std::io::Result<()> {
        // All that can fail before the place is taken: taking it ends a quiet DJ.
        let offer = match Offer::new() {
            Ok(offer) => offer,
            Err(e) => {
                log::warn!("Remote DJ: {e}");
                return stream.answer("500 Internal Server Error", "Cannot open a session");
            }
        };
        let info = serde_json::to_string(&offer.info(self.udp.local_addr()?.port())).map_err(Error::other)?;
        let Some(place) = self.claim() else {
            log::warn!("Remote DJ: refused {ip}, there is one connected already");
            return stream.answer(FORBIDDEN, "Another DJ is connected");
        };
        stream.reply("200 OK", "application/json", &info)?;
        log::info!("Remote DJ connected from {ip}, on the low-latency link");
        self.shared.link.set_title("");
        let stop = || place.live.stop.load(Ordering::Relaxed) || self.closed();
        let heard = || *lock(&place.live.heard) = Instant::now();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| station::receive(&self.udp, &offer, &self.shared, stop, heard)))
            .unwrap_or_else(|_| Err("The DJ's audio could not be decoded".to_string()));
        self.ended(place, result);
        Ok(())
    }

    /// The DJ is gone: say why, and free the place.
    fn ended(&self, place: Place, result: Result<(), String>) {
        // Told to stop is not an error.
        let last_error = result.err().filter(|_| !self.closed() && !place.live.stop.load(Ordering::Relaxed));
        match &last_error {
            Some(e) => log::warn!("Remote DJ: {e}"),
            None => log::info!("The remote DJ left"),
        }
        // Before the place is free: the next DJ sets a status of its own.
        self.shared.set_status(|s| *s = ReceiveStatus { state: ReceiveState::Waiting, last_error, format: None });
        drop(place);
    }

    fn source(self: &Arc<Self>, mut stream: Secure, head: &Head, rest: Vec<u8>, ip: IpAddr) -> std::io::Result<()> {
        let (answer, wants_continue) = match wanted(head) {
            Ok(wanted) => wanted,
            Err((status, why)) => return stream.answer(status, why),
        };
        let Some(place) = self.claim() else {
            log::warn!("Remote DJ: refused {ip}, there is one connected already");
            return stream.answer(FORBIDDEN, "Another DJ is connected");
        };
        let welcome = if wants_continue { "HTTP/1.1 100 Continue\r\n\r\n" } else { "HTTP/1.0 200 OK\r\n\r\n" };
        stream.write(welcome.as_bytes())?;
        log::info!("Remote DJ connected from {ip}");
        self.shared.link.set_title("");
        let audio = Audio { stream, rest, read: 0, live: Arc::clone(&place.live), door: Arc::clone(self) };
        // Whatever arrives from outside must not end more than this connection.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| decode(audio, &answer, &self.shared)))
            .unwrap_or_else(|_| Err("The DJ's audio could not be decoded".to_string()));
        self.ended(place, result);
        Ok(())
    }
}

/// What a source connection asks for, checked: the audio and whether it waits for a 100.
fn wanted(head: &Head) -> Result<(Answer, bool), Refusal> {
    let one = |name: &str| head.one(name).map_err(|why| (BAD, why));
    // Live audio has no length to announce, and the app sends it bare.
    if one("content-length")?.is_some() || one("transfer-encoding")?.is_some() {
        return Err((BAD, "The audio must come bare"));
    }
    let content_type = one("content-type")?.unwrap_or("").split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    if content_type != "audio/mpeg" {
        return Err(("415 Unsupported Media Type", "Only MP3"));
    }
    let wants_continue = one("expect")?.is_some_and(|v| v.eq_ignore_ascii_case("100-continue"));
    Ok((Answer { code: 200, content_type, ..Default::default() }, wants_continue))
}

/// The server's end of a TLS connection. Not `rustls::StreamOwned`: that one keeps reading
/// until a whole record is there, so a client that sends it byte by byte would hold the
/// thread for hours. Here every read of the socket looks at the clock.
struct Secure {
    conn: ServerConnection,
    socket: TcpStream,
}

impl Secure {
    fn new(socket: TcpStream, tls: &Arc<ServerConfig>) -> std::io::Result<Self> {
        // On Windows it starts as the listener is.
        socket.set_nonblocking(false)?;
        socket.set_read_timeout(Some(READ_STEP))?;
        socket.set_write_timeout(Some(WRITE_TIMEOUT))?;
        let conn = ServerConnection::new(Arc::clone(tls)).map_err(Error::other)?;
        Ok(Self { conn, socket })
    }

    /// Read what is there, waiting until `until` or until `stop` says so. The handshake
    /// happens on the way.
    fn read(&mut self, buf: &mut [u8], until: Instant, stop: impl Fn() -> bool) -> std::io::Result<usize> {
        let mut ended = false;
        loop {
            if stop() {
                return Err(Error::new(ErrorKind::ConnectionAborted, "told to stop"));
            }
            match self.conn.reader().read(buf) {
                Err(e) if e.kind() == ErrorKind::WouldBlock && !ended => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock => return Err(ErrorKind::UnexpectedEof.into()),
                other => return other,
            }
            if Instant::now() >= until {
                return Err(Error::new(ErrorKind::ConnectionReset, "nothing arrived in time"));
            }
            match self.conn.read_tls(&mut self.socket) {
                Ok(n) => ended = n == 0,
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => continue,
                Err(e) => return Err(e),
            }
            let processed = self.conn.process_new_packets();
            // The handshake, or why it fails.
            let sent = self.send();
            processed.map_err(|e| Error::new(ErrorKind::InvalidData, e))?;
            sent?;
        }
    }

    fn send(&mut self) -> std::io::Result<()> {
        while self.conn.wants_write() {
            self.conn.write_tls(&mut self.socket)?;
        }
        Ok(())
    }

    fn write(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        self.conn.writer().write_all(bytes)?;
        self.send()
    }

    fn answer(self, status: &str, body: &str) -> std::io::Result<()> {
        self.reply(status, "text/plain; charset=utf-8", body)
    }

    /// Answer and close. What the client still sends is read for a moment: closing with
    /// unread data could lose the answer on its way.
    fn reply(mut self, status: &str, content_type: &str, body: &str) -> std::io::Result<()> {
        let extra = if status.starts_with("401") { "WWW-Authenticate: Basic realm=\"RIARS DJ\"\r\n" } else { "" };
        let text = format!(
            "HTTP/1.0 {status}\r\n{extra}Content-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        self.write(text.as_bytes())?;
        self.conn.send_close_notify();
        self.send()?;
        self.socket.shutdown(Shutdown::Write)?;
        let until = Instant::now() + Duration::from_secs(1);
        let mut piece = [0u8; 4096];
        while Instant::now() < until && matches!(self.socket.read(&mut piece), Ok(n) if n > 0) {}
        Ok(())
    }
}

/// The DJ's audio, for the decoder.
struct Audio {
    stream: Secure,
    /// What came with the request; `read` bytes of it are gone.
    rest: Vec<u8>,
    read: usize,
    live: Arc<Live>,
    door: Arc<Door>,
}

impl Read for Audio {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.read < self.rest.len() {
            let n = (&self.rest[self.read..]).read(buf)?;
            self.read += n;
            return Ok(n);
        }
        let stop = || self.live.stop.load(Ordering::Relaxed) || self.door.closed();
        let n = self.stream.read(buf, Instant::now() + DATA_TIMEOUT, stop)?;
        *lock(&self.live.heard) = Instant::now();
        Ok(n)
    }
}

#[cfg(test)]
#[path = "direct_tests.rs"]
mod tests;
