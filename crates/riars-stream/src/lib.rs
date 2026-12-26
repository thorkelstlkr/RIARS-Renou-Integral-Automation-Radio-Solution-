//! Icecast streaming: reads the mixed audio from the engine's `StreamTap`, encodes it to
//! MP3 and sends it to an Icecast server as a source client, reconnecting on failure.
//! `receive` is the other way: it reads a remote DJ from a mount and hands them to the engine.

mod code;
pub mod direct;
pub mod dj;
mod icy;
pub mod link;
pub mod outputs;
pub mod receive;
pub mod record;
mod socket;
pub mod tee;
mod util;

use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use mp3lame_encoder::{Bitrate, Builder, Encoder, FlushNoGap, InterleavedPcm, Quality};
use riars_core::audio::StreamTap;
use riars_core::streaming::icecast::{EncoderQuality, IcecastConfig, StreamFormat};
use serde::Serialize;

use socket::Socket;
use util::{base64_encode, url_encode};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum StreamState {
    Disconnected,
    Connecting,
    Connected,
    /// Failed; retrying with backoff while the stream stays enabled.
    Error,
}

#[derive(Debug, Clone, Serialize)]
pub struct StreamStatus {
    pub state: StreamState,
    /// `http://host:port/mount` listeners connect to.
    pub url: Option<String>,
    pub bytes_sent: u64,
    /// Unix time (s) of the current connection.
    pub connected_since: Option<u64>,
    pub last_error: Option<String>,
    pub title: Option<String>,
}

#[derive(Default)]
struct Control {
    /// `Some` while streaming is wanted.
    config: Option<IcecastConfig>,
    /// Bumped on every start/stop so the worker drops its connection.
    generation: u64,
    title: Option<String>,
    /// Settings of the last start, for `resume` (scheduled starts).
    last_config: Option<IcecastConfig>,
    /// Icecast servers `start` may connect to (`host` or `host:port`); empty means any.
    allowed_hosts: Vec<String>,
    /// The service is gone: the worker ends.
    closed: bool,
}

struct Inner {
    /// The server was chosen by a user of a shared server (`Socket::open_outside`).
    outside: bool,
    control: Mutex<Control>,
    status: Mutex<StreamStatus>,
}

/// Owns the streaming thread. Start, stop and retitle it from any thread.
pub struct StreamService {
    inner: Arc<Inner>,
    _thread: JoinHandle<()>,
}

impl Drop for StreamService {
    fn drop(&mut self) {
        let mut control = self.inner.control.lock().unwrap_or_else(|e| e.into_inner());
        control.closed = true;
        control.config = None;
        control.generation += 1;
    }
}

impl StreamService {
    pub fn new(tap: StreamTap) -> Self {
        Self::reaching(tap, false)
    }

    /// With `outside`, only to servers `Socket::open_outside` allows.
    pub(crate) fn reaching(tap: StreamTap, outside: bool) -> Self {
        let inner = Arc::new(Inner {
            outside,
            control: Mutex::new(Control::default()),
            status: Mutex::new(StreamStatus {
                state: StreamState::Disconnected,
                url: None,
                bytes_sent: 0,
                connected_since: None,
                last_error: None,
                title: None,
            }),
        });
        let worker = Arc::clone(&inner);
        let thread = std::thread::Builder::new()
            .name("riars-icecast".into())
            .spawn(move || run(worker, tap))
            .expect("cannot start streaming thread");
        Self { inner, _thread: thread }
    }

    /// Start streaming (or restart with a new config).
    pub fn start(&self, config: IcecastConfig) -> Result<(), String> {
        if config.format != StreamFormat::Mp3 {
            return Err("Only MP3 streaming is supported for now".to_string());
        }
        bitrate(config.bitrate)?;
        if !config.mount.starts_with('/') {
            return Err("mount must start with '/'".to_string());
        }
        let mut control = self.inner.control.lock().map_err(|e| e.to_string())?;
        if !host_allowed(&control.allowed_hosts, &config.host, config.port) {
            return Err(format!(
                "Icecast host {}:{} is not allowed on this server (see --stream-host)",
                config.host, config.port
            ));
        }
        control.last_config = Some(config.clone());
        control.config = Some(config);
        control.generation += 1;
        Ok(())
    }

    /// Restrict `start` to these Icecast servers, each `host` or `host:port`
    /// (case-insensitive). An empty list allows any server.
    pub fn set_allowed_hosts(&self, hosts: Vec<String>) {
        if let Ok(mut control) = self.inner.control.lock() {
            control.allowed_hosts = hosts.into_iter().map(|h| h.trim().to_lowercase()).filter(|h| !h.is_empty()).collect();
        }
    }

    /// Leave the connection and make it again now, if there is one: a `stop` that comes at
    /// the same time wins.
    pub fn reconnect(&self) -> Result<(), String> {
        let mut control = self.inner.control.lock().map_err(|e| e.to_string())?;
        if control.config.is_some() {
            control.generation += 1;
        }
        Ok(())
    }

    /// Start again with the settings of the last `start`.
    pub fn resume(&self) -> Result<(), String> {
        let last = self.inner.control.lock().map_err(|e| e.to_string())?.last_config.clone();
        match last {
            Some(config) => self.start(config),
            None => Err("No stream settings yet: start the stream once first".to_string()),
        }
    }

    pub fn stop(&self) {
        if let Ok(mut control) = self.inner.control.lock() {
            control.config = None;
            control.generation += 1;
        }
        // The worker closes the connection within a few ms; report it now so callers
        // do not read a stale "Connected" right after stopping.
        set_status(&self.inner, |s| {
            s.state = StreamState::Disconnected;
            s.connected_since = None;
        });
    }

    /// Song title shown to listeners ("Artist - Title").
    pub fn set_title(&self, title: &str) {
        if let Ok(mut control) = self.inner.control.lock() {
            control.title = Some(title.to_string());
        }
    }

    pub fn status(&self) -> StreamStatus {
        self.inner.status.lock().map(|s| s.clone()).unwrap_or_else(|e| e.into_inner().clone())
    }

    /// The active config including its password, for the session file only (so a
    /// restart can resume streaming). Never send this to clients.
    pub fn config_for_session(&self) -> Option<IcecastConfig> {
        self.inner.control.lock().ok()?.config.clone()
    }

    /// The active config, with the password blanked.
    pub fn config(&self) -> Option<IcecastConfig> {
        let control = self.inner.control.lock().ok()?;
        control.config.clone().map(|mut c| {
            c.password = String::new();
            c
        })
    }

    /// The settings of the last start (also after a stop, or resumed from the session
    /// file at start-up), with the password blanked.
    pub fn last_config(&self) -> Option<IcecastConfig> {
        let control = self.inner.control.lock().ok()?;
        control.last_config.clone().map(|mut c| {
            c.password = String::new();
            c
        })
    }

    /// Whether the last settings carry a password `with_saved_password` can reuse.
    pub fn has_saved_password(&self) -> bool {
        self.inner
            .control
            .lock()
            .ok()
            .and_then(|c| c.last_config.as_ref().map(|l| !l.password.is_empty()))
            .unwrap_or(false)
    }

    /// Fill an empty password with the one of the last start, so the operator does not
    /// type it again after a restart. Only for the same server, port, mount and user:
    /// the saved password never goes to another server.
    pub fn with_saved_password(&self, config: IcecastConfig) -> Result<IcecastConfig, String> {
        if !config.password.is_empty() {
            return Ok(config);
        }
        let control = self.inner.control.lock().map_err(|e| e.to_string())?;
        fill_password(control.last_config.as_ref(), config)
    }
}

/// An empty password takes the saved one, only for the same account.
fn fill_password(last: Option<&IcecastConfig>, mut config: IcecastConfig) -> Result<IcecastConfig, String> {
    if config.password.is_empty() {
        match last {
            Some(last) if same_account(last, &config) && !last.password.is_empty() => config.password = last.password.clone(),
            _ => return Err("Type the password of the Icecast server".to_string()),
        }
    }
    Ok(config)
}

/// Same server, port, mount and user (the host case-insensitive). A password that was
/// only sent encrypted is not sent in the clear because a box was unticked.
fn same_account(a: &IcecastConfig, b: &IcecastConfig) -> bool {
    a.host.trim().eq_ignore_ascii_case(b.host.trim()) && a.port == b.port && a.mount == b.mount && a.username == b.username && a.fingerprint == b.fingerprint && (b.tls || !a.tls)
}

fn bitrate(kbps: u32) -> Result<Bitrate, String> {
    Ok(match kbps {
        64 => Bitrate::Kbps64,
        96 => Bitrate::Kbps96,
        128 => Bitrate::Kbps128,
        160 => Bitrate::Kbps160,
        192 => Bitrate::Kbps192,
        256 => Bitrate::Kbps256,
        320 => Bitrate::Kbps320,
        other => return Err(format!("Unsupported bitrate {other}; use 64, 96, 128, 160, 192, 256 or 320")),
    })
}

fn set_status(inner: &Inner, f: impl FnOnce(&mut StreamStatus)) {
    if let Ok(mut status) = inner.status.lock() {
        f(&mut status);
    }
}

/// Worker loop: idle (draining the tap) while disabled, otherwise connect and stream,
/// retrying with backoff on errors.
fn run(inner: Arc<Inner>, mut tap: StreamTap) {
    let mut backoff = Duration::from_secs(1);
    let titles = Titles::new(inner.outside);
    loop {
        let (config, generation) = match inner.control.lock() {
            Ok(c) if c.closed => return,
            Ok(c) => (c.config.clone(), c.generation),
            Err(_) => return,
        };
        let Some(config) = config else {
            set_status(&inner, |s| {
                s.state = StreamState::Disconnected;
                s.connected_since = None;
                s.url = None;
            });
            drain(&mut tap);
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };

        set_status(&inner, |s| {
            s.state = StreamState::Connecting;
            s.url = Some(public_url(&config));
        });
        let result = connect(&config, inner.outside).and_then(|socket| {
            backoff = Duration::from_secs(1);
            stream(&inner, &mut tap, socket, &config, generation, titles.as_ref())
        });
        match result {
            Ok(()) => {} // stopped or reconfigured
            Err(e) => {
                log::warn!("Icecast stream error: {e}");
                set_status(&inner, |s| {
                    s.state = StreamState::Error;
                    s.connected_since = None;
                    s.last_error = Some(e);
                });
                // Wait before retrying, unless the stream is stopped or reconfigured.
                let until = Instant::now() + backoff;
                while Instant::now() < until && current_generation(&inner) == generation {
                    drain(&mut tap);
                    std::thread::sleep(Duration::from_millis(50));
                }
                backoff = (backoff * 2).min(Duration::from_secs(30));
            }
        }
    }
}

fn current_generation(inner: &Inner) -> u64 {
    inner.control.lock().map(|c| c.generation).unwrap_or(0)
}

/// Audio piled up while the network was stuck (more than half a second) is dropped, all
/// but the last 200 ms, rather than sent in a burst: a burst goes over the bitrate, and
/// some hosts (Caster.fm) cut a source that sends more than it said. The listeners had the
/// gap anyway. Returns the frames dropped.
fn skip_backlog(tap: &mut StreamTap) -> usize {
    let channels = tap.channels.max(1) as usize;
    let frames = tap.consumer.slots() / channels;
    let keep = tap.sample_rate as usize / 5;
    if frames <= tap.sample_rate as usize / 2 {
        return 0;
    }
    let skip = frames - keep;
    match tap.consumer.read_chunk(skip * channels) {
        Ok(chunk) => {
            chunk.commit_all();
            skip
        }
        Err(_) => 0,
    }
}

fn drain(tap: &mut StreamTap) {
    let available = tap.consumer.slots();
    if let Ok(chunk) = tap.consumer.read_chunk(available) {
        chunk.commit_all();
    }
}

/// Header values come from user config: strip CR/LF so they cannot inject headers.
fn header_value(value: &str) -> String {
    value.chars().filter(|c| *c != '\r' && *c != '\n').collect()
}

/// What listeners open.
fn public_url(config: &IcecastConfig) -> String {
    let scheme = if config.tls { "https" } else { "http" };
    format!("{scheme}://{}:{}{}", config.host, config.port, config.mount)
}

fn open(config: &IcecastConfig, outside: bool) -> Result<Socket, String> {
    let open = if outside { Socket::open_outside } else { Socket::open };
    open(&config.host, config.port, config.tls, config.fingerprint.as_deref())
}

fn connect(config: &IcecastConfig, outside: bool) -> Result<Socket, String> {
    let mut socket = open(config, outside)?;
    socket.set_timeouts(Duration::from_secs(5), Duration::from_secs(10))?;

    let auth = base64_encode(format!("{}:{}", config.username, config.password).as_bytes());
    let request = format!(
        "PUT {mount} HTTP/1.1\r\n\
         Host: {host}:{port}\r\n\
         Authorization: Basic {auth}\r\n\
         User-Agent: RIARS/{version}\r\n\
         Content-Type: audio/mpeg\r\n\
         Ice-Public: 0\r\n\
         Ice-Name: {name}\r\n\
         Ice-Description: {description}\r\n\
         Ice-Genre: {genre}\r\n\
         Ice-Url: {url}\r\n\
         Ice-Audio-Info: ice-bitrate={bitrate}\r\n\
         Expect: 100-continue\r\n\r\n",
        mount = header_value(&config.mount),
        host = header_value(&config.host),
        port = config.port,
        version = env!("CARGO_PKG_VERSION"),
        name = header_value(&config.station_name),
        description = header_value(&config.station_description),
        genre = header_value(&config.station_genre),
        url = header_value(&config.station_url),
        bitrate = config.bitrate,
    );
    socket
        .write_all(request.as_bytes())
        .map_err(|e| format!("Cannot send request: {e}"))?;

    let status_line = read_status_line(&mut socket)?;
    let code = status_line.split_whitespace().nth(1).unwrap_or("");
    match code {
        "100" | "200" => Ok(socket),
        // A riars-server, with a connection code (`direct.rs`).
        "401" if config.fingerprint.is_some() => {
            Err("The station does not accept this connection code: ask for the current one".to_string())
        }
        "403" if config.fingerprint.is_some() => Err("Another DJ is connected to the station".to_string()),
        "401" => Err("Icecast rejected the username or password".to_string()),
        "403" => Err(format!("Icecast refused the mount (already in use?): {status_line}")),
        _ => Err(format!("Unexpected Icecast reply: {status_line}")),
    }
}

/// Read the response head and return its first line.
fn read_status_line(socket: &mut Socket) -> Result<String, String> {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        match socket.read(&mut byte) {
            Ok(0) => break,
            Ok(_) => head.push(byte[0]),
            Err(e) => return Err(format!("No reply from Icecast: {e}")),
        }
        if head.len() > 8192 {
            return Err("Icecast reply too long".to_string());
        }
    }
    let text = String::from_utf8_lossy(&head);
    text.lines()
        .next()
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .ok_or_else(|| "Empty reply from Icecast".to_string())
}

pub(crate) fn new_encoder(sample_rate: u32, kbps: u32, quality: EncoderQuality) -> Result<Encoder, String> {
    let mut builder = Builder::new().ok_or("Cannot create MP3 encoder")?;
    builder.set_num_channels(2).map_err(|e| e.to_string())?;
    builder.set_sample_rate(sample_rate).map_err(|e| e.to_string())?;
    builder.set_brate(bitrate(kbps)?).map_err(|e| e.to_string())?;
    let quality = match quality {
        EncoderQuality::Fast => Quality::Ok,
        EncoderQuality::Balanced => Quality::Good,
        EncoderQuality::High => Quality::NearBest,
    };
    builder.set_quality(quality).map_err(|e| e.to_string())?;
    builder.build().map_err(|e| e.to_string())
}

/// Encode and send until the stream is stopped/reconfigured (Ok) or fails (Err).
fn stream(
    inner: &Inner,
    tap: &mut StreamTap,
    mut socket: Socket,
    config: &IcecastConfig,
    generation: u64,
    titles: Option<&Titles>,
) -> Result<(), String> {
    // Start from live audio, not from what piled up while connecting.
    drain(tap);
    let mut encoder = new_encoder(tap.sample_rate, config.bitrate, config.encoder_quality)?;
    let channels = tap.channels.max(1) as usize;
    let since = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).ok();
    set_status(inner, |s| {
        s.state = StreamState::Connected;
        s.connected_since = since;
        s.last_error = None;
    });
    log::info!("Streaming to {}", public_url(config));

    let mut pcm: Vec<i16> = Vec::new();
    let mut mp3: Vec<u8> = Vec::new();
    let mut sent_title: Option<String> = None;
    let mut encoded_any = false;
    // Audio skipped to stay in real time, and when that was last said.
    let mut dropped = 0u64;
    let mut dropped_logged: Option<std::time::Instant> = None;
    loop {
        let (wanted, title) = match inner.control.lock() {
            Ok(c) => (c.generation == generation, c.title.clone()),
            Err(_) => (false, None),
        };
        if !wanted {
            // Flush LAME's last frames, if it got any audio at all: flushing an unused
            // encoder fails (and, with no buffer room, brought the process down).
            if encoded_any {
                mp3.clear();
                mp3.reserve(16 * 1024);
                if encoder.flush_to_vec::<FlushNoGap>(&mut mp3).is_ok() {
                    let _ = socket.write_all(&mp3);
                }
            }
            socket.close();
            log::info!("Stopped streaming");
            return Ok(());
        }
        if title.is_some() && title != sent_title {
            sent_title = title.clone();
            match titles {
                Some(titles) => {
                    let _ = titles.0.send((config.clone(), title.unwrap_or_default()));
                }
                None => log::warn!("Cannot update the stream title: no worker thread"),
            }
            set_status(inner, |s| s.title = sent_title.clone());
        }

        // Encode about 100 ms at a time: fewer wakeups, and listeners buffer seconds anyway.
        let mut frames = tap.consumer.slots() / channels;
        if frames < tap.sample_rate as usize / 10 {
            std::thread::sleep(Duration::from_millis(40));
            continue;
        }
        let skipped = skip_backlog(tap);
        if skipped > 0 {
            frames = tap.consumer.slots() / channels;
            dropped += skipped as u64;
            if dropped_logged.is_none_or(|at| at.elapsed() > Duration::from_secs(60)) {
                log::warn!(
                    "The stream fell behind (network): skipped {:.1} s of audio to stay at {} kbps",
                    dropped as f64 / tap.sample_rate as f64,
                    config.bitrate
                );
                dropped = 0;
                dropped_logged = Some(std::time::Instant::now());
            }
        }
        let chunk = tap
            .consumer
            .read_chunk(frames * channels)
            .map_err(|e| e.to_string())?;
        pcm.clear();
        let (first, second) = chunk.as_slices();
        let samples = first.iter().chain(second.iter());
        // Stereo out: mono is doubled, extra channels are dropped.
        let mut frame = Vec::with_capacity(channels);
        for &sample in samples {
            frame.push(sample);
            if frame.len() == channels {
                let left = frame[0];
                let right = if channels > 1 { frame[1] } else { frame[0] };
                pcm.push((left.clamp(-1.0, 1.0) * i16::MAX as f32) as i16);
                pcm.push((right.clamp(-1.0, 1.0) * i16::MAX as f32) as i16);
                frame.clear();
            }
        }
        chunk.commit_all();

        mp3.clear();
        mp3.reserve(mp3lame_encoder::max_required_buffer_size(pcm.len() / 2));
        encoder
            .encode_to_vec(InterleavedPcm(&pcm), &mut mp3)
            .map_err(|e| format!("MP3 encoding failed: {e}"))?;
        encoded_any = true;
        socket
            .write_all(&mp3)
            .map_err(|e| format!("Connection to the server lost: {e}"))?;
        let sent = mp3.len() as u64;
        set_status(inner, |s| s.bytes_sent += sent);
    }
}

/// Whether `host:port` is in `allowed` (lowercase `host` or `host:port` entries).
fn host_allowed(allowed: &[String], host: &str, port: u16) -> bool {
    if allowed.is_empty() {
        return true;
    }
    let host = host.trim().to_lowercase();
    let with_port = format!("{host}:{port}");
    allowed.iter().any(|a| *a == host || *a == with_port)
}

/// Updates the song title through Icecast's admin endpoint, off the streaming thread. One
/// for each stream: titles replaced while it was busy are skipped, and a server that does
/// not answer holds up no other stream's.
struct Titles(std::sync::mpsc::Sender<(IcecastConfig, String)>);

impl Titles {
    fn new(outside: bool) -> Option<Titles> {
        let (sender, receiver) = std::sync::mpsc::channel::<(IcecastConfig, String)>();
        std::thread::Builder::new()
            .name("riars-icecast-title".into())
            .spawn(move || {
                while let Ok(mut latest) = receiver.recv() {
                    while let Ok(newer) = receiver.try_recv() {
                        latest = newer;
                    }
                    let (config, title) = latest;
                    post_title(&config, outside, &title);
                }
            })
            .ok()
            .map(|_| Titles(sender))
    }
}

fn post_title(config: &IcecastConfig, outside: bool, title: &str) {
    let result = (|| -> Result<String, String> {
        let mut socket = open(config, outside)?;
        socket.set_timeouts(Duration::from_secs(5), Duration::from_secs(5))?;
        let auth = base64_encode(format!("{}:{}", config.username, config.password).as_bytes());
        let request = format!(
            "GET /admin/metadata?mount={}&mode=updinfo&song={} HTTP/1.0\r\n\
             Host: {}:{}\r\nAuthorization: Basic {auth}\r\nUser-Agent: RIARS/{}\r\n\r\n",
            url_encode(&config.mount),
            url_encode(title),
            header_value(&config.host),
            config.port,
            env!("CARGO_PKG_VERSION"),
        );
        socket.write_all(request.as_bytes()).map_err(|e| e.to_string())?;
        read_status_line(&mut socket)
    })();
    match result {
        Ok(line) if line.contains(" 200") => log::info!("Stream title: {title}"),
        Ok(line) => log::warn!("Icecast refused the title update: {line}"),
        Err(e) => log::warn!("Cannot update the stream title: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_values_cannot_inject_lines() {
        assert_eq!(header_value("Radio\r\nX-Evil: 1"), "RadioX-Evil: 1");
    }

    #[test]
    fn allowed_hosts_match_host_or_host_and_port() {
        let list = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(host_allowed(&[], "anything.example", 1));
        let host = list(&["radio.example.com"]);
        assert!(host_allowed(&host, "Radio.Example.com", 8000));
        assert!(host_allowed(&host, "radio.example.com", 9000));
        assert!(!host_allowed(&host, "evil.example.com", 8000));
        let port = list(&["radio.example.com:8000"]);
        assert!(host_allowed(&port, "radio.example.com", 8000));
        assert!(!host_allowed(&port, "radio.example.com", 22));
    }

    #[test]
    fn an_empty_password_reuses_the_saved_one_for_the_same_account_only() {
        let saved = IcecastConfig {
            host: "radio.example.com".into(),
            port: 8000,
            mount: "/live".into(),
            password: "secret".into(),
            ..IcecastConfig::default()
        };
        let form = IcecastConfig { password: String::new(), host: "Radio.Example.com".into(), ..saved.clone() };
        assert_eq!(fill_password(Some(&saved), form.clone()).unwrap().password, "secret");
        // A typed password wins.
        let typed = IcecastConfig { password: "new".into(), ..form.clone() };
        assert_eq!(fill_password(Some(&saved), typed).unwrap().password, "new");
        // Never sent to another server, port, mount or user.
        for other in [
            IcecastConfig { host: "evil.example.com".into(), ..form.clone() },
            IcecastConfig { port: 8001, ..form.clone() },
            IcecastConfig { mount: "/other".into(), ..form.clone() },
            IcecastConfig { username: "admin".into(), ..form.clone() },
        ] {
            assert!(fill_password(Some(&saved), other).is_err());
        }
        // Encrypting later is fine; going back to plain text asks for it again.
        let secure = IcecastConfig { tls: true, ..form.clone() };
        assert!(fill_password(Some(&saved), secure.clone()).is_ok());
        let saved_secure = IcecastConfig { tls: true, ..saved.clone() };
        assert!(fill_password(Some(&saved_secure), secure).is_ok());
        assert!(fill_password(Some(&saved_secure), form.clone()).is_err());
        assert!(fill_password(None, form).is_err());
    }

    #[test]
    fn a_backlog_is_skipped_but_normal_audio_is_not() {
        let rate = 48_000usize;
        let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(rate * 2 * 2);
        let mut tap = StreamTap { consumer, sample_rate: rate as u32, channels: 2 };
        // 140 ms, what a normal turn finds: nothing skipped.
        for i in 0..(rate * 14 / 100 * 2) {
            producer.push(i as f32).unwrap();
        }
        assert_eq!(skip_backlog(&mut tap), 0);
        assert_eq!(tap.consumer.slots(), rate * 14 / 100 * 2);
        // 1.5 s after the network was stuck: only the newest 200 ms stay.
        while tap.consumer.slots() < rate * 3 {
            producer.push(0.0).unwrap();
        }
        let last = rate as f32 * 9.0;
        producer.push(last).unwrap();
        producer.push(last).unwrap();
        assert_eq!(skip_backlog(&mut tap), rate * 3 / 2 + 1 - rate / 5);
        assert_eq!(tap.consumer.slots(), rate / 5 * 2);
        let kept: Vec<f32> = tap.consumer.read_chunk(rate / 5 * 2).unwrap().into_iter().collect();
        assert_eq!(*kept.last().unwrap(), last);
    }

    #[test]
    fn only_lame_bitrates() {
        assert!(bitrate(128).is_ok());
        assert!(bitrate(127).is_err());
    }
}
