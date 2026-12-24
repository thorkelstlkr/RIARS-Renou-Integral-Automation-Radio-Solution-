//! RDS output: sends the PS, RadioText and RT+ made by `riars_core::rds` to external
//! encoders, on its own thread, whenever what is on air changes and every 30 s (so an
//! encoder that restarted gets the texts back). A failed output is retried with
//! backoff; the others carry on. The same thread drives the built-in FM stereo encoder
//! (`mpx`), which puts the RDS into an MPX signal on a sound card.

pub mod ascii;
mod mpx;
mod transport;
pub mod uecp;

use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use riars_core::audio::StreamTap;
use riars_core::rds::{self, charset, OnAirInfo, RdsConfig, RdsInput, RdsProtocol, RdsTexts, RdsTransport, RT_LEN};
use riars_source::hosts::{self, AllowedHost};
use serde::{Deserialize, Serialize};

use mpx::Mpx;
pub use mpx::MpxStatus;
use transport::Link;

/// Texts are sent again this often even when nothing changed.
const REFRESH: Duration = Duration::from_secs(30);
const FIRST_RETRY: Duration = Duration::from_secs(5);
const LAST_RETRY: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OutputState {
    /// RDS or this output is turned off.
    Off,
    /// Not sent yet.
    Waiting,
    /// The last send worked.
    Ok,
    /// The last send failed; retrying.
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutputStatus {
    pub name: String,
    pub state: OutputState,
    /// Unix time (s) of the last successful send.
    pub last_sent: Option<u64>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RdsStatus {
    pub enabled: bool,
    /// What is being sent now (or would be, with RDS off).
    pub texts: RdsTexts,
    /// RadioText set by hand, while it lasts.
    pub manual: Option<String>,
    /// Unix time (s) when the manual text ends; `None` keeps it until cleared.
    pub manual_until: Option<u64>,
    pub outputs: Vec<OutputStatus>,
    /// The built-in FM stereo encoder.
    pub mpx: MpxStatus,
}

struct Manual {
    text: String,
    until: Option<SystemTime>,
}

struct Shared {
    config: RdsConfig,
    /// Bumped on every new config: the worker reopens its links.
    revision: u64,
    on_air: Option<OnAirInfo>,
    mic_on: bool,
    manual: Option<Manual>,
    /// The copy of the on-air audio for the FM stereo encoder, until the worker takes it.
    mpx_tap: Option<StreamTap>,
    /// Its sample rate, kept after the worker took it.
    mpx_in_rate: Option<u32>,
    /// Something changed since the worker last looked.
    dirty: bool,
    shutdown: bool,
}

struct Inner {
    shared: Mutex<Shared>,
    wake: Condvar,
    status: Mutex<RdsStatus>,
    /// Where the settings are saved; `None` keeps them in memory (tests).
    path: Option<PathBuf>,
    /// A remote server: network outputs only, no FM stereo encoder. Fixed at start.
    remote: bool,
    /// The only destinations over the network; `None` for any. Fixed at start.
    allowed: Option<Vec<AllowedHost>>,
}

/// Owns the RDS thread. Update it from the control loops; set it from any thread.
pub struct RdsService {
    inner: Arc<Inner>,
    _thread: Option<JoinHandle<()>>,
}

/// Every network output that is on must be in the list. Those that are off may stay, to be
/// switched on when the list has them.
fn validate_hosts(config: &RdsConfig, allowed: &[AllowedHost]) -> Result<(), String> {
    for output in config.outputs.iter().filter(|o| o.enabled) {
        if let RdsTransport::Tcp { host, port } | RdsTransport::Udp { host, port } = &output.transport {
            if !hosts::is_listed(allowed, host, *port) {
                return Err(format!("Output \"{}\": this server may not send RDS to {host}:{port}", output.name));
            }
        }
    }
    Ok(())
}

fn unix(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl RdsService {
    /// Start with the settings saved at `path` (defaults when there are none).
    pub fn new(path: Option<PathBuf>) -> Self {
        Self::start(path, false, None)
    }

    /// For a remote server (`riars-server --remote-profile`): only TCP and UDP outputs
    /// may be on and the FM stereo encoder stays off, for the life of the service. Saved
    /// settings that use more are switched off before the worker starts, so nothing local
    /// is ever opened; the file is rewritten only when a client saves new settings.
    pub fn new_remote(path: Option<PathBuf>) -> Self {
        Self::start(path, true, None)
    }

    /// As `new` or `new_remote`, sending over the network only to `allowed` (nowhere when
    /// it is empty). Every connection is checked, so saved settings with another
    /// destination show an error on that output and send nothing.
    pub fn with_hosts(path: Option<PathBuf>, remote: bool, allowed: Vec<AllowedHost>) -> Self {
        Self::start(path, remote, Some(allowed))
    }

    /// The destinations allowed over the network, as `host` or `host:port`; `None` for any.
    pub fn allowed_hosts(&self) -> Option<Vec<String>> {
        self.inner.allowed.as_ref().map(|list| list.iter().map(ToString::to_string).collect())
    }

    fn start(path: Option<PathBuf>, remote: bool, allowed: Option<Vec<AllowedHost>>) -> Self {
        let mut config = path.as_deref().map_or_else(RdsConfig::default, |p| {
            rds::load(p).unwrap_or_else(|e| {
                log::warn!("{e}; RDS starts with default settings");
                RdsConfig::default()
            })
        });
        if remote && config.restrict_to_remote() {
            log::warn!("RDS: serial, file and FM encoder outputs are off on a remote server");
        }
        if config.enabled {
            log::info!("RDS: {} outputs", config.outputs.iter().filter(|o| o.enabled).count());
        }
        let status = RdsStatus {
            enabled: config.enabled,
            texts: rds::compose(&config, &RdsInput::default()),
            manual: None,
            manual_until: None,
            outputs: Vec::new(),
            mpx: MpxStatus::default(),
        };
        let inner = Arc::new(Inner {
            shared: Mutex::new(Shared {
                config,
                revision: 0,
                on_air: None,
                mic_on: false,
                manual: None,
                mpx_tap: None,
                mpx_in_rate: None,
                dirty: true,
                shutdown: false,
            }),
            wake: Condvar::new(),
            status: Mutex::new(status),
            path,
            remote,
            allowed,
        });
        let worker = Arc::clone(&inner);
        let thread = std::thread::Builder::new()
            .name("riars-rds".into())
            .spawn(move || run(&worker))
            .map_err(|e| log::error!("Cannot start the RDS thread: {e}"))
            .ok();
        Self { inner, _thread: thread }
    }

    pub fn config(&self) -> RdsConfig {
        self.lock().config.clone()
    }

    /// Check, save and apply new settings.
    pub fn set_config(&self, config: RdsConfig) -> Result<(), String> {
        config.validate()?;
        if self.inner.remote {
            config.validate_remote()?;
        }
        if let Some(allowed) = &self.inner.allowed {
            validate_hosts(&config, allowed)?;
        }
        if let Some(path) = &self.inner.path {
            rds::save(&config, path)?;
        }
        let mut shared = self.lock();
        shared.config = config;
        shared.revision += 1;
        self.wake(shared);
        Ok(())
    }

    /// What is on air now. Cheap when nothing changed: call it on every tick.
    pub fn update(&self, on_air: Option<OnAirInfo>, mic_on: bool) {
        let mut shared = self.lock();
        if shared.on_air != on_air || shared.mic_on != mic_on {
            shared.on_air = on_air;
            shared.mic_on = mic_on;
            self.wake(shared);
        }
    }

    /// Show `text` as RadioText instead of the song, for `minutes` (until cleared when
    /// `None`). An empty or missing text goes back to the automatic texts.
    pub fn set_text(&self, text: Option<&str>, minutes: Option<u32>) -> Result<(), String> {
        let text = text.map(str::trim).filter(|t| !t.is_empty());
        if let Some(text) = text {
            if text.chars().count() > RT_LEN {
                return Err(format!("RadioText has {RT_LEN} characters at most"));
            }
        }
        if minutes.is_some_and(|m| m == 0 || m > rds::MAX_MANUAL_MINUTES) {
            return Err(format!("minutes must be between 1 and {}", rds::MAX_MANUAL_MINUTES));
        }
        let mut shared = self.lock();
        shared.manual = text.map(|text| Manual {
            text: text.to_string(),
            until: minutes.map(|m| SystemTime::now() + Duration::from_secs(m as u64 * 60)),
        });
        self.wake(shared);
        Ok(())
    }

    /// Hand over the copy of the on-air audio for the FM stereo encoder (from
    /// `AudioEngine::take_mpx_tap`). A new tap replaces the old one. A remote service
    /// drops it: it has no FM stereo encoder.
    pub fn set_mpx_tap(&self, tap: StreamTap) {
        if self.inner.remote {
            log::warn!("RDS: no FM stereo encoder on a remote server; the audio copy is dropped");
            return;
        }
        let mut shared = self.lock();
        shared.mpx_in_rate = Some(tap.sample_rate);
        shared.mpx_tap = Some(tap);
        self.wake(shared);
    }

    /// The sound cards that can play the MPX: they must run at four times the on-air
    /// rate. None on a remote server.
    pub fn mpx_devices(&self) -> Vec<String> {
        if self.inner.remote {
            return Vec::new();
        }
        let rate = self.lock().mpx_in_rate.unwrap_or(48_000) * 4;
        riars_core::audio::mpx::devices_supporting(rate)
    }

    /// The status as of the worker's last pass, with the texts as they are now.
    pub fn status(&self) -> RdsStatus {
        let mut status = self.inner.status.lock().map(|s| s.clone()).unwrap_or_else(|e| e.into_inner().clone());
        let shared = self.lock();
        status.enabled = shared.config.enabled;
        status.texts = rds::compose(&shared.config, &input(&shared));
        status.manual = shared.manual.as_ref().map(|m| m.text.clone());
        status.manual_until = shared.manual.as_ref().and_then(|m| m.until.map(unix));
        status
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Shared> {
        self.inner.shared.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn wake(&self, mut shared: std::sync::MutexGuard<'_, Shared>) {
        shared.dirty = true;
        drop(shared);
        self.inner.wake.notify_one();
    }
}

impl Drop for RdsService {
    fn drop(&mut self) {
        self.lock().shutdown = true;
        self.inner.wake.notify_one();
    }
}

fn input(shared: &Shared) -> RdsInput {
    RdsInput {
        on_air: shared.on_air.clone(),
        mic_on: shared.mic_on,
        manual: shared.manual.as_ref().map(|m| m.text.clone()),
    }
}

/// One output as the worker sees it.
struct Sender {
    link: Option<Link>,
    /// Texts the encoder has, after the last successful send.
    sent: Option<RdsTexts>,
    sent_at: Option<Instant>,
    retry_at: Option<Instant>,
    backoff: Duration,
    status: OutputStatus,
}

impl Sender {
    fn new(name: &str) -> Self {
        Self {
            link: None,
            sent: None,
            sent_at: None,
            retry_at: None,
            backoff: FIRST_RETRY,
            status: OutputStatus { name: name.to_string(), state: OutputState::Waiting, last_sent: None, last_error: None },
        }
    }

    fn off(&mut self) {
        self.link = None;
        self.sent = None;
        self.status.state = OutputState::Off;
    }
}

fn run(inner: &Inner) {
    let mut senders: Vec<Sender> = Vec::new();
    let mut mpx = Mpx::default();
    let mut revision = u64::MAX;
    loop {
        // Copy what is needed and let go of the lock before any I/O.
        let (config, input, new_revision, new_tap) = {
            let mut shared = inner.shared.lock().unwrap_or_else(|e| e.into_inner());
            while !shared.dirty && !shared.shutdown {
                let (guard, wait) = inner.wake.wait_timeout(shared, Duration::from_secs(1)).unwrap_or_else(|e| e.into_inner());
                shared = guard;
                if wait.timed_out() {
                    break;
                }
            }
            if shared.shutdown {
                return;
            }
            shared.dirty = false;
            if shared.manual.as_ref().is_some_and(|m| m.until.is_some_and(|t| SystemTime::now() >= t)) {
                shared.manual = None;
            }
            (shared.config.clone(), input(&shared), shared.revision, shared.mpx_tap.take())
        };
        // Closing the card can wait for its callback: not while holding the lock.
        if let Some(tap) = new_tap {
            mpx.set_tap(tap);
        }
        if new_revision != revision {
            senders = config.outputs.iter().map(|o| Sender::new(&o.name)).collect();
            revision = new_revision;
        }
        let texts = rds::compose(&config, &input);
        for (sender, output) in senders.iter_mut().zip(&config.outputs) {
            if !config.enabled || !output.enabled {
                sender.off();
                continue;
            }
            let now = Instant::now();
            let changed = sender.sent.as_ref() != Some(&texts);
            let stale = sender.sent_at.is_none_or(|at| now.duration_since(at) >= REFRESH);
            if !(changed || stale) || sender.retry_at.is_some_and(|at| now < at) {
                continue;
            }
            let toggle = sender.sent.as_ref().is_none_or(|sent| sent.rt != texts.rt);
            let payload = payload(&output.protocol, &config, &texts, toggle);
            let result = match &mut sender.link {
                Some(link) => link.send(&payload),
                None => Link::open(&output.transport, inner.allowed.as_deref()).and_then(|mut link| {
                    let sent = link.send(&payload);
                    sender.link = Some(link);
                    sent
                }),
            };
            match result {
                Ok(()) => {
                    sender.sent = Some(texts.clone());
                    sender.sent_at = Some(now);
                    sender.retry_at = None;
                    sender.backoff = FIRST_RETRY;
                    sender.status.state = OutputState::Ok;
                    sender.status.last_sent = Some(unix(SystemTime::now()));
                    sender.status.last_error = None;
                }
                Err(e) => {
                    if sender.status.state != OutputState::Error {
                        log::warn!("RDS output \"{}\": {e}", output.name);
                    }
                    sender.link = None;
                    sender.sent = None;
                    sender.retry_at = Some(now + sender.backoff);
                    sender.backoff = (sender.backoff * 2).min(LAST_RETRY);
                    sender.status.state = OutputState::Error;
                    sender.status.last_error = Some(e.to_string());
                }
            }
        }
        mpx.step(&config, &texts);
        if let Ok(mut status) = inner.status.lock() {
            status.outputs = senders.iter().map(|s| s.status.clone()).collect();
            status.mpx = mpx.status.clone();
        }
    }
}

fn payload(protocol: &RdsProtocol, config: &RdsConfig, texts: &RdsTexts, toggle: bool) -> Vec<u8> {
    match protocol {
        RdsProtocol::Uecp { site, encoder } => {
            let mut elements = uecp::pi(config.pi_code());
            elements.extend(uecp::ps(&charset::encode(&texts.ps)));
            elements.extend(uecp::pty(config.pty));
            elements.extend(uecp::ta_tp(config.tp, false));
            elements.extend(uecp::ms(config.music));
            elements.extend(uecp::rt(&charset::encode(&texts.rt), toggle));
            uecp::frame(*site, *encoder, &elements)
        }
        RdsProtocol::Ascii { template, charset } => ascii::render(template, *charset, config, texts),
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::net::{TcpListener, UdpSocket};

    use riars_core::playlist::playlist::ItemKind;
    use riars_core::rds::{RdsCharset, RdsOutput, DEFAULT_ASCII_TEMPLATE};

    use super::*;

    fn song(title: &str) -> Option<OnAirInfo> {
        Some(OnAirInfo { artist: "Rosalía".into(), title: title.into(), kind: ItemKind::Music })
    }

    fn config(transport: RdsTransport, protocol: RdsProtocol) -> RdsConfig {
        RdsConfig {
            enabled: true,
            pi: "C201".into(),
            ps: "RENOU".into(),
            outputs: vec![RdsOutput { name: "Encoder".into(), enabled: true, transport, protocol }],
            ..RdsConfig::default()
        }
    }

    /// Read until `needle` shows up (or fail after a few seconds).
    fn read_until(stream: &mut impl Read, needle: &[u8]) -> Vec<u8> {
        let mut got = Vec::new();
        let mut buf = [0u8; 512];
        let deadline = Instant::now() + Duration::from_secs(10);
        while !got.windows(needle.len()).any(|w| w == needle) {
            assert!(Instant::now() < deadline, "never got {:?}; got {got:02X?}", String::from_utf8_lossy(needle));
            match stream.read(&mut buf) {
                Ok(n) => got.extend_from_slice(&buf[..n]),
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                Err(e) => panic!("{e}"),
            }
        }
        got
    }

    #[test]
    fn a_remote_server_refuses_serial_file_and_mpx() {
        let uecp = || RdsProtocol::Uecp { site: 0, encoder: 0 };
        // Saved by a studio PC: a serial encoder and the FM encoder, both on.
        let saved_path = std::env::temp_dir().join(format!("riars-rds-remote-{}.json", std::process::id()));
        let mut studio = config(RdsTransport::Serial { port: "COM3".into(), baud: 9600 }, uecp());
        studio.mpx.enabled = true;
        rds::save(&studio, &saved_path).unwrap();

        // Switched off before the worker starts, so the port is never opened; kept in the list.
        let service = RdsService::new_remote(Some(saved_path.clone()));
        let now = service.config();
        assert_eq!(now.outputs.len(), 1);
        assert!(!now.outputs[0].enabled);
        assert!(!now.mpx.enabled);
        assert!(service.mpx_devices().is_empty());
        // The file keeps the studio settings until a client saves new ones.
        assert_eq!(rds::load(&saved_path).unwrap(), studio);

        let file_path = std::env::temp_dir().join("riars-rds-remote.txt").to_string_lossy().into_owned();
        let file = config(
            RdsTransport::File { path: file_path },
            RdsProtocol::Ascii { template: DEFAULT_ASCII_TEMPLATE.into(), charset: RdsCharset::Utf8 },
        );
        file.validate().unwrap();
        assert!(service.set_config(file).unwrap_err().contains("TCP or UDP"));
        let mut serial = studio.clone();
        serial.mpx.enabled = false;
        assert!(service.set_config(serial).unwrap_err().contains("TCP or UDP"));
        assert!(service.set_config(studio).unwrap_err().contains("FM stereo encoder"));

        // Network outputs are fine, next to the old serial one switched off.
        let mut tcp = now.clone();
        tcp.outputs.push(RdsOutput {
            name: "Encoder 2".into(),
            enabled: true,
            transport: RdsTransport::Tcp { host: "127.0.0.1".into(), port: 9 },
            protocol: uecp(),
        });
        service.set_config(tcp.clone()).unwrap();
        assert_eq!(rds::load(&saved_path).unwrap(), tcp);
        let _ = std::fs::remove_file(saved_path);
    }

    #[test]
    fn a_restricted_service_sends_only_to_its_list() {
        let uecp = || RdsProtocol::Uecp { site: 0, encoder: 0 };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let here = config(RdsTransport::Tcp { host: "127.0.0.1".into(), port }, uecp());
        let saved_path = std::env::temp_dir().join(format!("riars-rds-hosts-{}.json", std::process::id()));
        rds::save(&here, &saved_path).unwrap();

        // Saved before the list was: the output fails and nothing is ever connected.
        let service = RdsService::with_hosts(Some(saved_path.clone()), true, vec!["192.168.77.20:7000".parse().unwrap()]);
        assert_eq!(service.allowed_hosts().unwrap(), ["192.168.77.20:7000"]);
        let deadline = Instant::now() + Duration::from_secs(10);
        while service.status().outputs.first().is_none_or(|o| o.state != OutputState::Error) {
            assert!(Instant::now() < deadline, "{:?}", service.status());
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(service.status().outputs[0].last_error.as_deref().unwrap().contains("may not send"));
        assert!(listener.accept().is_err());

        assert!(service.set_config(here.clone()).unwrap_err().contains("may not send"));
        let mut off = here;
        off.outputs[0].enabled = false;
        service.set_config(off).unwrap();
        assert!(RdsService::new(None).allowed_hosts().is_none());
        let _ = std::fs::remove_file(saved_path);
    }

    #[test]
    fn uecp_over_tcp_follows_the_songs() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let service = RdsService::new(None);
        service.update(song("Malamente"), false);
        service
            .set_config(config(RdsTransport::Tcp { host: "127.0.0.1".into(), port }, RdsProtocol::Uecp { site: 0, encoder: 0 }))
            .unwrap();
        let (mut encoder, _) = listener.accept().unwrap();
        encoder.set_read_timeout(Some(Duration::from_millis(200))).unwrap();

        let first = read_until(&mut encoder, &charset::encode("Rosalía - Malamente"));
        assert_eq!(first[0], 0xFE);
        assert!(first.windows(5).any(|w| w == [0x01, 0, 0, 0xC2, 0x01]), "PI C201");
        assert!(first.windows(11).any(|w| w == b"\x02\x00\x00RENOU   "), "PS");

        service.update(song("Pienso en tu mirá"), false);
        read_until(&mut encoder, &charset::encode("Rosalía - Pienso en tu mirá"));

        service.set_text(Some("Llámanos: 900 100 100"), Some(5)).unwrap();
        read_until(&mut encoder, &charset::encode("Llámanos: 900 100 100"));
        let status = service.status();
        assert_eq!(status.manual.as_deref(), Some("Llámanos: 900 100 100"));
        assert!(status.manual_until.is_some());
        assert_eq!(status.outputs[0].state, OutputState::Ok);
    }

    #[test]
    fn ascii_over_udp() {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        socket.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let port = socket.local_addr().unwrap().port();
        let service = RdsService::new(None);
        service.update(song("Malamente"), false);
        service
            .set_config(config(
                RdsTransport::Udp { host: "127.0.0.1".into(), port },
                RdsProtocol::Ascii { template: DEFAULT_ASCII_TEMPLATE.into(), charset: RdsCharset::Ascii },
            ))
            .unwrap();
        let mut buf = [0u8; 512];
        let n = socket.recv(&mut buf).unwrap();
        assert_eq!(&buf[..n], b"PS=RENOU   \r\nRT=Rosalia - Malamente\r\n");
    }

    #[test]
    fn file_output_and_a_dead_encoder() {
        let path = std::env::temp_dir().join(format!("riars-rds-test-{}.txt", std::process::id()));
        let mut config = config(
            RdsTransport::File { path: path.to_string_lossy().into_owned() },
            RdsProtocol::Ascii { template: "{rt}".into(), charset: RdsCharset::Utf8 },
        );
        // Nothing listens on this port: the output fails, the file still gets written.
        let closed = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        config.outputs.push(RdsOutput {
            name: "Dead".into(),
            enabled: true,
            transport: RdsTransport::Tcp { host: "127.0.0.1".into(), port: closed },
            protocol: RdsProtocol::Uecp { site: 0, encoder: 0 },
        });
        let service = RdsService::new(None);
        service.update(song("Malamente"), false);
        service.set_config(config).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let status = service.status();
            if status.outputs.len() == 2 && status.outputs[0].state == OutputState::Ok && status.outputs[1].state == OutputState::Error {
                assert!(status.outputs[1].last_error.is_some());
                break;
            }
            assert!(Instant::now() < deadline, "{status:?}");
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "Rosalía - Malamente");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn bad_settings_and_texts_are_refused() {
        let service = RdsService::new(None);
        assert!(service.set_config(RdsConfig { pi: "nope".into(), ..RdsConfig::default() }).is_err());
        assert!(service.set_text(Some(&"x".repeat(65)), None).is_err());
        assert!(service.set_text(Some("ok"), Some(0)).is_err());
        assert!(service.set_text(Some("ok"), None).is_ok());
        assert_eq!(service.status().texts.rt, "ok");
        service.set_text(None, None).unwrap();
        assert_eq!(service.status().texts.rt, "RIARS");
        assert!(!service.status().enabled);
    }
}
