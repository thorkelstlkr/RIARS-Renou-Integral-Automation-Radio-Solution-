//! A remote DJ: reads what they send to a mount of an Icecast server, or to this computer
//! (`direct.rs`), decodes it and hands it to the engine, which puts it on air (`riars_core::audio::dj`). The network and
//! the decoder run on their own thread; the engine is never waited for.

use std::io::{BufReader, Read, Write};
use std::net::{IpAddr, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use riars_core::audio::dj::{dj_feed, DjLink, DjRules, DjStatus, DjWriter};
use riars_core::session::write_private;
use serde::{Deserialize, Serialize};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{Decoder, DecoderOptions, CODEC_TYPE_MP3, CODEC_TYPE_VORBIS};
use symphonia::core::errors::Error as MediaError;
use symphonia::core::formats::{FormatOptions, FormatReader};
use symphonia::core::io::{MediaSourceStream, ReadOnlySource};
use symphonia::core::meta::StandardTagKey;
use symphonia::default::formats::{MpaReader, OggReader};

use crate::direct::{Direct, DirectInfo, DJ_TLS_FILE};
use crate::icy::IcyReader;
use crate::socket::Socket;
use crate::util::base64_encode;
use crate::{header_value, host_allowed, Inner as StreamInner, StreamService};

/// Next to the library database.
pub const DJ_INPUT_FILE: &str = "riars_dj_input.json";

/// How often to look whether the DJ has connected.
const WAIT: Duration = Duration::from_secs(2);
const MAX_BACKOFF: Duration = Duration::from_secs(30);
/// Without data for this long the connection is dead.
pub(crate) const DATA_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_HEADER: usize = 16 * 1024;
/// Packets in a row that cannot be decoded before giving the connection up.
const MAX_BAD_PACKETS: u32 = 200;

/// Who the remote DJ connects to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DjSource {
    #[default]
    Icecast,
    /// This computer, with a connection code (docs/dj-direct.md).
    Direct,
}

/// Where the remote DJ is heard.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DjInputConfig {
    pub enabled: bool,
    pub source: DjSource,
    /// Where this computer listens with `DjSource::Direct`; the rest of the address is for
    /// Icecast.
    pub direct_port: u16,
    pub host: String,
    pub port: u16,
    /// Encrypt the connection (TLS) and check the certificate of the server.
    pub tls: bool,
    pub mount: String,
    /// Only for a mount that asks its listeners for a user.
    pub username: String,
    pub password: String,
    #[serde(flatten)]
    pub rules: DjRules,
}

impl Default for DjInputConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            source: DjSource::default(),
            direct_port: 3102,
            host: String::new(),
            port: 8000,
            tls: false,
            mount: "/live".to_string(),
            username: String::new(),
            password: String::new(),
            rules: DjRules::default(),
        }
    }
}

impl DjInputConfig {
    fn load(path: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Ok(json) => serde_json::from_str(&json).map_err(|e| format!("Invalid file {}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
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

    /// Clean what was typed and check it. An empty password keeps the one in `saved`, only
    /// for the same mount and user.
    fn checked(mut self, saved: &Self) -> Result<Self, String> {
        self.rules.name = self.rules.name.trim().to_string();
        self.rules.validate()?;
        self.host = self.host.trim().to_string();
        if self.direct_port < 1024 {
            return Err("The port must be between 1024 and 65535".to_string());
        }
        if (self.enabled && self.source == DjSource::Icecast) || !self.host.is_empty() {
            self.tls |= crate::dj::asks_for_tls(&self.host);
            let (host, port) = crate::dj::split_address(&self.host)?;
            self.host = host;
            self.port = port.unwrap_or(self.port);
        }
        if self.port == 0 {
            return Err("The port must be between 1 and 65535".to_string());
        }
        self.mount = format!("/{}", self.mount.trim().trim_start_matches('/'));
        if self.mount.len() < 2 || self.mount.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err("Type the mount of the DJ, for example /live".to_string());
        }
        self.username = self.username.trim().to_string();
        if self.username.contains(':') || self.username.chars().any(char::is_control) {
            return Err("The user name cannot contain ':'".to_string());
        }
        if self.username.is_empty() {
            self.password.clear();
        } else if self.password.is_empty() {
            let same = self.host.eq_ignore_ascii_case(&saved.host)
                && (self.port, &self.mount, &self.username) == (saved.port, &saved.mount, &saved.username)
                && (self.tls || !saved.tls);
            if !same || saved.password.is_empty() {
                return Err("Type the password of the mount".to_string());
            }
            self.password = saved.password.clone();
        }
        Ok(self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub enum ReceiveState {
    #[default]
    Off,
    Connecting,
    /// The server answers, but no DJ is connected.
    Waiting,
    Receiving,
    /// Failed; trying again with growing waits.
    Error,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ReceiveStatus {
    pub state: ReceiveState,
    pub last_error: Option<String>,
    /// For example "MP3, 44100 Hz".
    pub format: Option<String>,
}

/// Everything the settings window shows; the password is never in it.
#[derive(Debug, Clone, Serialize)]
pub struct DjInputInfo {
    pub config: DjInputConfig,
    pub saved_password: bool,
    pub receiver: ReceiveStatus,
    pub dj: DjStatus,
    /// `None` where a DJ cannot connect directly.
    pub direct: Option<DirectInfo>,
}

struct Control {
    config: DjInputConfig,
    /// Bumped on every change so the worker drops its connection.
    generation: u64,
}

pub(crate) struct Shared {
    control: Mutex<Control>,
    status: Mutex<ReceiveStatus>,
    pub(crate) link: DjLink,
    /// Only where the host offers the direct entrance.
    pub(crate) direct: Option<Direct>,
    allowed_hosts: Vec<String>,
    /// The station's own stream: reading it back on air would be a loop.
    own_stream: Option<Arc<StreamInner>>,
}

/// Owns the receiving thread.
pub struct DjInputService {
    shared: Arc<Shared>,
    path: Option<PathBuf>,
    _thread: JoinHandle<()>,
}

impl DjInputService {
    /// Start with the settings saved in `path`. `allowed_hosts` as in
    /// `StreamService::set_allowed_hosts`. With `direct`, a DJ may connect to this
    /// computer, on that address.
    pub fn new(
        link: DjLink,
        path: Option<PathBuf>,
        stream: Option<&StreamService>,
        allowed_hosts: &[String],
        direct: Option<IpAddr>,
    ) -> Self {
        let config = path.as_deref().map_or_else(|| Ok(DjInputConfig::default()), DjInputConfig::load).unwrap_or_else(|e| {
            log::warn!("{e}; the remote DJ is off");
            DjInputConfig::default()
        });
        link.set_rules(config.rules.clone());
        let shared = Arc::new(Shared {
            control: Mutex::new(Control { config, generation: 0 }),
            status: Mutex::new(ReceiveStatus::default()),
            link,
            direct: direct.map(|bind| Direct::new(bind, path.as_deref().map(|p| p.with_file_name(DJ_TLS_FILE)))),
            allowed_hosts: allowed_hosts.iter().map(|h| h.trim().to_lowercase()).filter(|h| !h.is_empty()).collect(),
            own_stream: stream.map(|s| Arc::clone(&s.inner)),
        });
        let worker = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("riars-dj-input".into())
            .spawn(move || run(&worker))
            .expect("cannot start the remote DJ thread");
        Self { shared, path, _thread: thread }
    }

    /// Check, save and use new settings. May resolve a host name and writes a file: not
    /// for async workers.
    pub fn set_config(&self, config: DjInputConfig) -> Result<(), String> {
        let saved = self.shared.control.lock().map_err(|e| e.to_string())?.config.clone();
        let config = config.checked(&saved)?;
        match config.source {
            DjSource::Icecast if config.enabled => self.shared.check_address(&config)?,
            DjSource::Direct if self.shared.direct.is_none() => return Err(NOT_DIRECT.to_string()),
            _ => {}
        }
        if let Some(path) = &self.path {
            config.save(path)?;
        }
        self.shared.link.set_rules(config.rules.clone());
        let mut control = self.shared.control.lock().map_err(|e| e.to_string())?;
        // A new name or wait does not need a new connection.
        let same = DjInputConfig { rules: control.config.rules.clone(), ..config.clone() } == control.config;
        control.config = config;
        if !same {
            control.generation += 1;
        }
        Ok(())
    }

    /// A new connection code for a DJ who connects directly: `address` is where their app
    /// finds this computer, with a port only if it is not the one it listens on. It is the
    /// only time the code is seen; the one before stops working and its DJ is cut off.
    /// Writes a file: not for async workers.
    pub fn new_code(&self, address: &str) -> Result<String, String> {
        let direct = self.shared.direct.as_ref().ok_or(NOT_DIRECT)?;
        let (host, port) = crate::dj::split_address(address)?;
        let listening = self.shared.control.lock().map_err(|e| e.to_string())?.config.direct_port;
        let code = direct.new_code(host, port.unwrap_or(listening))?;
        let mut control = self.shared.control.lock().map_err(|e| e.to_string())?;
        if control.config.source == DjSource::Direct {
            control.generation += 1;
        }
        Ok(code)
    }

    /// The settings and the state, with what the engine says of the DJ.
    pub fn info(&self, dj: DjStatus) -> DjInputInfo {
        let mut config = self.shared.control.lock().map(|c| c.config.clone()).unwrap_or_default();
        let saved_password = !config.password.is_empty();
        config.password.clear();
        let receiver = self.shared.status.lock().map(|s| s.clone()).unwrap_or_default();
        DjInputInfo { config, saved_password, receiver, dj, direct: self.shared.direct.as_ref().map(Direct::info) }
    }
}

impl Shared {
    pub(crate) fn generation(&self) -> u64 {
        self.control.lock().map(|c| c.generation).unwrap_or(0)
    }

    pub(crate) fn set_status(&self, f: impl FnOnce(&mut ReceiveStatus)) {
        if let Ok(mut status) = self.status.lock() {
            f(&mut status);
        }
    }

    fn check_address(&self, config: &DjInputConfig) -> Result<(), String> {
        if !host_allowed(&self.allowed_hosts, &config.host, config.port) {
            return Err(format!("Host {}:{} is not allowed on this server (see --stream-host)", config.host, config.port));
        }
        let own = self.own_stream.as_ref().and_then(|s| {
            let control = s.control.lock().ok()?;
            control.config.clone().or_else(|| control.last_config.clone())
        });
        if let Some(own) = own.filter(|own| own.mount == config.mount && (own.port == config.port || own.tls != config.tls)) {
            let resolve = |host: &str| (host, config.port).to_socket_addrs().map(Vec::from_iter).unwrap_or_default();
            let same = own.host.trim().eq_ignore_ascii_case(&config.host)
                || resolve(own.host.trim()).iter().any(|a| resolve(&config.host).contains(a));
            if same {
                return Err("This mount is the station's own stream: the DJ needs another one".to_string());
            }
        }
        Ok(())
    }
}

pub(crate) const NOT_DIRECT: &str = "A DJ cannot connect directly to this RIARS";

/// How a connection ended, when it was not an error.
enum Ended {
    /// No DJ in the mount, or the DJ left.
    NoDj,
    Changed,
}

fn run(shared: &Arc<Shared>) {
    let mut backoff = WAIT;
    let mut fed = false;
    loop {
        let (config, generation) = match shared.control.lock() {
            Ok(c) => (c.config.clone(), c.generation),
            Err(_) => return,
        };
        let wait = if config.enabled {
            fed = true;
            shared.set_status(|s| {
                if s.state != ReceiveState::Waiting {
                    s.state = ReceiveState::Connecting;
                }
            });
            // Whatever arrives from outside must not end this thread.
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match config.source {
                DjSource::Icecast => receive(shared, &config, generation),
                DjSource::Direct => crate::direct::listen(shared, &config, generation).map(|()| Ended::Changed),
            }))
                .unwrap_or_else(|_| Err("The DJ's audio could not be decoded".to_string()));
            match result {
                Ok(Ended::NoDj) => {
                    backoff = WAIT;
                    shared.set_status(|s| *s = ReceiveStatus { state: ReceiveState::Waiting, ..Default::default() });
                    WAIT
                }
                Ok(Ended::Changed) => {
                    backoff = WAIT;
                    Duration::ZERO
                }
                Err(e) => {
                    log::warn!("Remote DJ: {e}");
                    shared.set_status(|s| {
                        // It worked until now: an old failure does not make this one wait.
                        if s.state == ReceiveState::Receiving {
                            backoff = WAIT;
                        }
                    });
                    shared.set_status(|s| *s = ReceiveStatus { state: ReceiveState::Error, last_error: Some(e), format: None });
                    let wait = backoff;
                    backoff = (backoff * 2).min(MAX_BACKOFF);
                    wait
                }
            }
        } else {
            if std::mem::take(&mut fed) {
                shared.link.set_feed(None);
            }
            shared.set_status(|s| *s = ReceiveStatus::default());
            WAIT
        };
        let until = Instant::now() + wait;
        while Instant::now() < until && shared.generation() == generation {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// The socket, giving up when the settings change or the data stops.
struct Guarded {
    socket: Socket,
    shared: Arc<Shared>,
    generation: u64,
}

impl Read for Guarded {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        use std::io::{Error, ErrorKind};
        let start = Instant::now();
        loop {
            if self.shared.generation() != self.generation {
                return Err(Error::new(ErrorKind::ConnectionAborted, "settings changed"));
            }
            match self.socket.read(buf) {
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {
                    if start.elapsed() > DATA_TIMEOUT {
                        return Err(Error::new(ErrorKind::ConnectionReset, "no data from the server"));
                    }
                }
                other => return other,
            }
        }
    }
}

fn request(config: &DjInputConfig) -> String {
    let auth = if config.username.is_empty() {
        String::new()
    } else {
        format!("Authorization: Basic {}\r\n", base64_encode(format!("{}:{}", config.username, config.password).as_bytes()))
    };
    // HTTP/1.0: the answer is the bare audio, never in chunks.
    format!(
        "GET {} HTTP/1.0\r\nHost: {}:{}\r\nUser-Agent: RIARS/{}\r\nIcy-MetaData: 1\r\n{auth}Connection: close\r\n\r\n",
        header_value(&config.mount),
        header_value(&config.host),
        config.port,
        env!("CARGO_PKG_VERSION"),
    )
}

#[derive(Debug, Default, PartialEq)]
pub(crate) struct Answer {
    pub(crate) code: u16,
    pub(crate) content_type: String,
    pub(crate) metaint: usize,
    pub(crate) chunked: bool,
}

fn read_answer(reader: &mut impl Read) -> Result<Answer, String> {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") && !head.ends_with(b"\n\n") {
        if head.len() >= MAX_HEADER {
            return Err("The server's answer is not valid".to_string());
        }
        match reader.read(&mut byte) {
            Ok(0) => return Err("The server closed the connection".to_string()),
            Ok(_) => head.push(byte[0]),
            Err(e) => return Err(format!("No answer from the server: {e}")),
        }
    }
    let head = String::from_utf8_lossy(&head);
    let mut lines = head.lines();
    let code = lines
        .next()
        .filter(|l| l.starts_with("HTTP/") || l.starts_with("ICY "))
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|c| c.parse().ok())
        .ok_or("The server's answer is not valid")?;
    let mut answer = Answer { code, ..Default::default() };
    for (name, value) in lines.filter_map(|l| l.split_once(':')) {
        let value = value.trim();
        match name.trim().to_ascii_lowercase().as_str() {
            "content-type" => answer.content_type = value.split(';').next().unwrap_or("").trim().to_ascii_lowercase(),
            "icy-metaint" => answer.metaint = value.parse().map_err(|_| "The server's answer is not valid")?,
            "transfer-encoding" => answer.chunked = value.eq_ignore_ascii_case("chunked"),
            _ => {}
        }
    }
    Ok(answer)
}

/// One connection, from the request until the DJ leaves.
fn receive(shared: &Arc<Shared>, config: &DjInputConfig, generation: u64) -> Result<Ended, String> {
    shared.check_address(config)?;
    let mut socket = Socket::open(&config.host, config.port, config.tls, None)?;
    socket.set_timeouts(Duration::from_millis(500), Duration::from_secs(5))?;
    socket.write_all(request(config).as_bytes()).map_err(|e| format!("Cannot ask for the mount: {e}"))?;
    let mut reader = BufReader::new(Guarded { socket, shared: Arc::clone(shared), generation });
    let changed = || shared.generation() != generation;
    let answer = match read_answer(&mut reader) {
        Err(_) if changed() => return Ok(Ended::Changed),
        other => other?,
    };
    match answer.code {
        200 => {}
        404 => return Ok(Ended::NoDj),
        401 | 403 => return Err("The server refused the user or password of the mount".to_string()),
        code => return Err(format!("The server answered {code}")),
    }
    if answer.chunked {
        return Err("The server's answer is not valid".to_string());
    }
    shared.link.set_title("");
    match decode(reader, &answer, shared) {
        _ if changed() => Ok(Ended::Changed),
        Ok(()) => {
            log::info!("The remote DJ left");
            Ok(Ended::NoDj)
        }
        Err(e) => Err(e),
    }
}

/// Decode until the connection ends (`Ok`) or cannot go on.
pub(crate) fn decode(reader: impl Read + Send + Sync + 'static, answer: &Answer, shared: &Arc<Shared>) -> Result<(), String> {
    let titles = shared.link.clone();
    let audio = IcyReader::new(reader, answer.metaint, Box::new(move |title| titles.set_title(&title)));
    let source = MediaSourceStream::new(Box::new(ReadOnlySource::new(audio)), Default::default());
    let options = FormatOptions::default();
    let unreadable = |e: MediaError| format!("The DJ's audio cannot be read: {e}");
    // Chosen by what the server says, not by guessing from the bytes.
    let mut format: Box<dyn FormatReader> = match answer.content_type.as_str() {
        "audio/mpeg" | "audio/mp3" => Box::new(MpaReader::try_new(source, &options).map_err(unreadable)?),
        "application/ogg" | "audio/ogg" | "audio/vorbis" => Box::new(OggReader::try_new(source, &options).map_err(unreadable)?),
        other => return Err(format!("The DJ sends \"{other}\": only MP3 and Ogg Vorbis can go on air")),
    };
    let (mut track, mut decoder, mut codec) = open_track(format.as_ref())?;
    set_vorbis_title(format.as_mut(), &shared.link);
    let mut writer: Option<(u32, DjWriter)> = None;
    let mut samples: Option<SampleBuffer<f32>> = None;
    let mut bad = 0;
    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            // Ogg starts again with every song.
            Err(MediaError::ResetRequired) => {
                (track, decoder, codec) = open_track(format.as_ref())?;
                set_vorbis_title(format.as_mut(), &shared.link);
                continue;
            }
            Err(MediaError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(MediaError::DecodeError(_)) if bad < MAX_BAD_PACKETS => {
                bad += 1;
                continue;
            }
            Err(e) => return Err(format!("The DJ's connection was lost: {e}")),
        };
        if packet.track_id() != track {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(decoded) => decoded,
            Err(MediaError::DecodeError(_)) if bad < MAX_BAD_PACKETS => {
                bad += 1;
                continue;
            }
            Err(e) => return Err(unreadable(e)),
        };
        bad = 0;
        let spec = *decoded.spec();
        let channels = spec.channels.count();
        if channels == 0 || decoded.frames() == 0 {
            continue;
        }
        if !(8_000..=192_000).contains(&spec.rate) {
            return Err(format!("The DJ sends audio at {} Hz, which is not supported", spec.rate));
        }
        // The engine gets a new feed for a new connection and for a new rate.
        if writer.as_ref().is_none_or(|(rate, _)| *rate != spec.rate) {
            let (fresh, feed) = dj_feed(spec.rate);
            shared.link.set_feed(Some(feed));
            writer = Some((spec.rate, fresh));
            let text = format!("{codec}, {} Hz", spec.rate);
            log::info!("Receiving a remote DJ: {text}");
            shared.set_status(|s| *s = ReceiveStatus { state: ReceiveState::Receiving, last_error: None, format: Some(text) });
        }
        let needed = decoded.capacity() * channels;
        if samples.as_ref().is_none_or(|b| b.capacity() < needed) {
            samples = Some(SampleBuffer::new(decoded.capacity() as u64, spec));
        }
        if let (Some(buffer), Some((_, writer))) = (samples.as_mut(), writer.as_mut()) {
            buffer.copy_interleaved_ref(decoded);
            for frame in buffer.samples().chunks_exact(channels) {
                writer.write(frame[0], frame[1.min(channels - 1)]);
            }
        }
    }
}

type Opened = (u32, Box<dyn Decoder>, &'static str);

fn open_track(format: &dyn FormatReader) -> Result<Opened, String> {
    let supported = format.tracks().iter().find_map(|t| match t.codec_params.codec {
        CODEC_TYPE_MP3 => Some((t, "MP3")),
        CODEC_TYPE_VORBIS => Some((t, "Ogg Vorbis")),
        _ => None,
    });
    let (track, name) = supported.ok_or("Only MP3 and Ogg Vorbis can go on air")?;
    let decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| format!("The DJ's audio cannot be read: {e}"))?;
    Ok((track.id, decoder, name))
}

/// "Artist - Title" from the Ogg comments (MP3 streams send ICY titles instead).
fn set_vorbis_title(format: &mut dyn FormatReader, link: &DjLink) {
    let mut metadata = format.metadata();
    let Some(revision) = metadata.skip_to_latest() else { return };
    let tag = |key| {
        revision.tags().iter().find(|t| t.std_key == Some(key)).map(|t| {
            t.value.to_string().chars().filter(|c| !c.is_control()).take(100).collect::<String>().trim().to_string()
        })
    };
    let Some(title) = tag(StandardTagKey::TrackTitle).filter(|t| !t.is_empty()) else { return };
    match tag(StandardTagKey::Artist).filter(|a| !a.is_empty()) {
        Some(artist) => link.set_title(&format!("{artist} - {title}")),
        None => link.set_title(&title),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::net::TcpListener;

    use mp3lame_encoder::{Builder, FlushNoGap, InterleavedPcm};
    use riars_core::AudioEngine;

    use super::*;

    fn config(port: u16) -> DjInputConfig {
        DjInputConfig { enabled: true, host: "127.0.0.1".into(), port, mount: "/dj".into(), ..Default::default() }
    }

    #[test]
    fn what_is_typed_is_cleaned_and_the_password_stays_with_its_mount() {
        let empty = DjInputConfig::default();
        let typed = DjInputConfig {
            host: " http://radio.example.com:8010/x ".into(),
            mount: "live".into(),
            username: "dj".into(),
            password: "secret".into(),
            ..config(8000)
        };
        let saved = typed.checked(&empty).unwrap();
        assert_eq!((saved.host.as_str(), saved.port, saved.mount.as_str()), ("radio.example.com", 8010, "/live"));
        let again = DjInputConfig { password: String::new(), ..saved.clone() };
        assert_eq!(again.clone().checked(&saved).unwrap().password, "secret");
        for other in [
            DjInputConfig { host: "evil.example.com".into(), ..again.clone() },
            DjInputConfig { port: 1, ..again.clone() },
            DjInputConfig { mount: "/x".into(), ..again.clone() },
        ] {
            assert!(other.checked(&saved).is_err());
        }
        // Without a user there is no password, and switched off it may be empty.
        assert_eq!(DjInputConfig { username: String::new(), ..again }.checked(&saved).unwrap().password, "");
        assert!(DjInputConfig::default().checked(&empty).is_ok());
        let short: DjInputConfig = serde_json::from_str(r#"{"enabled":false}"#).unwrap();
        assert_eq!(short, empty);
        for wrong in [
            DjInputConfig { host: String::new(), ..config(8000) },
            DjInputConfig { mount: "/".into(), ..config(8000) },
            DjInputConfig { mount: "/a b".into(), ..config(8000) },
            DjInputConfig { username: "a:b".into(), ..config(8000) },
        ] {
            assert!(wrong.checked(&empty).is_err());
        }
    }

    #[test]
    fn answers_are_read_and_limited() {
        let ok = b"HTTP/1.0 200 OK\r\nContent-Type: audio/mpeg; x=1\r\nicy-metaint:16000\r\n\r\nAUDIO";
        let mut rest = &ok[..];
        let answer = read_answer(&mut rest).unwrap();
        assert_eq!(answer, Answer { code: 200, content_type: "audio/mpeg".into(), metaint: 16000, chunked: false });
        assert_eq!(rest, b"AUDIO");
        assert!(read_answer(&mut &b"nonsense\r\n\r\n"[..]).is_err());
        assert!(read_answer(&mut &b"HTTP/1.0 200 OK\r\n"[..]).is_err());
        assert!(read_answer(&mut std::io::repeat(b'a')).is_err());
    }

    pub(crate) fn mp3(secs: usize) -> Vec<u8> {
        let mut builder = Builder::new().unwrap();
        builder.set_num_channels(2).unwrap();
        builder.set_sample_rate(44_100).unwrap();
        builder.set_brate(mp3lame_encoder::Bitrate::Kbps128).unwrap();
        let mut encoder = builder.build().unwrap();
        let pcm: Vec<f32> = (0..secs * 44_100).flat_map(|i| [(i as f32 * 0.06).sin() * 0.5; 2]).collect();
        let mut out = Vec::with_capacity(mp3lame_encoder::max_required_buffer_size(pcm.len()) + 7200);
        encoder.encode_to_vec(InterleavedPcm(&pcm), &mut out).unwrap();
        encoder.flush_to_vec::<FlushNoGap>(&mut out).unwrap();
        out
    }

    /// The whole way: a mount with nobody, then a DJ, who goes on air and leaves.
    #[test]
    fn a_dj_goes_on_air_and_the_station_comes_back() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let accept = || {
                let (mut socket, _) = listener.accept().unwrap();
                let mut head = Vec::new();
                let mut byte = [0];
                while !head.ends_with(b"\r\n\r\n") {
                    socket.read_exact(&mut byte).unwrap();
                    head.push(byte[0]);
                }
                (socket, String::from_utf8(head).unwrap())
            };
            let (mut first, request) = accept();
            assert!(request.starts_with("GET /dj HTTP/1.0\r\n") && !request.contains("Authorization"), "{request}");
            first.write_all(b"HTTP/1.0 404 Not Found\r\n\r\n").unwrap();
            drop(first);
            let (mut second, _) = accept();
            let audio = mp3(4);
            second.write_all(b"HTTP/1.0 200 OK\r\nContent-Type: audio/mpeg\r\nicy-metaint: 8000\r\n\r\n").unwrap();
            let mut title = "StreamTitle='Ana - Canción';".as_bytes().to_vec();
            title.resize(32, 0);
            for (i, block) in audio.chunks(8000).enumerate() {
                second.write_all(block).unwrap();
                if block.len() == 8000 {
                    second.write_all(if i == 0 { &[2] } else { &[0] }).unwrap();
                    if i == 0 {
                        second.write_all(&title).unwrap();
                    }
                }
            }
        });

        let mut engine = AudioEngine::new_headless().unwrap();
        let service = DjInputService::new(engine.dj_link(), None, None, &[], None);
        let mut settings = config(port);
        settings.rules = DjRules { name: "Ana".into(), return_secs: 1, silence_secs: 30 };
        service.set_config(settings).unwrap();
        let mut wait_for = |live: bool| {
            let start = Instant::now();
            while engine.dj_status().live != live {
                assert!(start.elapsed() < Duration::from_secs(20), "live: {live}");
                engine.poll();
                std::thread::sleep(Duration::from_millis(50));
            }
            (engine.now_playing_title(), engine.take_play_records())
        };
        let (title, _) = wait_for(true);
        assert_eq!(title.as_deref(), Some("Ana - Canción"));
        let (title, records) = wait_for(false);
        assert_eq!(title, None);
        assert_eq!((records.len(), records[0].item.title.as_str()), (1, "Ana"));
        server.join().unwrap();
    }

    #[test]
    fn the_stations_own_stream_and_hosts_not_allowed_are_refused() {
        let mut engine = AudioEngine::new_headless().unwrap();
        let stream = StreamService::new(engine.take_stream_tap().unwrap());
        let own = riars_core::streaming::icecast::IcecastConfig {
            host: "localhost".into(),
            port: 1,
            mount: "/dj".into(),
            ..Default::default()
        };
        stream.start(own).unwrap();
        let service = DjInputService::new(engine.dj_link(), None, Some(&stream), &["127.0.0.1".into()], None);
        assert!(service.set_config(config(1)).unwrap_err().contains("own stream"));
        assert!(service.set_config(DjInputConfig { host: "10.0.0.1".into(), ..config(1) }).unwrap_err().contains("not allowed"));
        stream.stop();
    }
}
