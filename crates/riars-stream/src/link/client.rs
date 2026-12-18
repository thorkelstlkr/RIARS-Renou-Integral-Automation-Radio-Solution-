//! The DJ's end of the link (docs/udp-dj.md), for the Android app: a session asked for
//! over the TLS of the station's direct entrance, then the microphone in Opus frames over
//! UDP. The station answers once a second and sends the return (everything on air except
//! the DJ), which `pull` hands to the app's speaker. Without an answer the session is
//! asked for again. Same shape as `StreamService`, so the app can use either.

use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use data_encoding::{BASE64, HEXLOWER};
use riars_core::audio::StreamTap;
use riars_core::streaming::icecast::IcecastConfig;
use riars_opus::{Channels, Decoder, Encoder, Purpose, FRAME, MAX_PACKET as MAX_OPUS, RATE};

use super::packet::{Kind, Opener, Sealer, MAX_PACKET};
use super::reorder::{Out, Reorder};
use super::station::SessionInfo;
use crate::direct::LINK;
use crate::socket::Socket;
use crate::util::base64_encode;
use crate::{StreamState, StreamStatus};

/// Without an answer from the station for this long, the session is over.
const SILENCE: Duration = Duration::from_secs(5);
/// More than this waiting in the tap is old: it is dropped to stay on time.
const MAX_BACKLOG: usize = FRAME * 5;
/// The longest answer to the session request.
const MAX_ANSWER: usize = 16 * 1024;
const WAIT: Duration = Duration::from_secs(2);
const MAX_BACKOFF: Duration = Duration::from_secs(30);
/// Goodbyes sent when leaving: UDP may lose one.
const GOODBYES: usize = 3;
/// Datagrams read per turn at most: a flood on the app's port must not keep it from
/// sending. The station answers about once a second.
const MAX_READS: usize = 16;
/// How long a missing frame of the return is waited for.
const RETURN_HOLD: Duration = Duration::from_millis(60);
/// The return waiting for the speaker: room for a second; above `RETURN_MAX` it is cut
/// to `RETURN_TARGET`, so the DJ hears the station on time.
const RETURN_RING: usize = RATE as usize;
/// The speaker starts (again) once this much waits, so a frame a little late is no click.
const RETURN_PRIME: usize = FRAME * 2;
const RETURN_TARGET: usize = FRAME * 3;
const RETURN_MAX: usize = FRAME * 10;
/// The frame number before the Opus frame in an audio packet.
const INDEX: usize = 8;

#[derive(Default)]
struct Control {
    config: Option<IcecastConfig>,
    generation: u64,
}

struct Inner {
    control: Mutex<Control>,
    status: Mutex<StreamStatus>,
    /// The network changed: send from a new socket, in the same session.
    renew: AtomicBool,
    /// A session started: what waits for the speaker is from before.
    fresh: AtomicBool,
}

impl Inner {
    fn generation(&self) -> u64 {
        self.control.lock().map(|c| c.generation).unwrap_or(u64::MAX)
    }

    fn set_status(&self, f: impl FnOnce(&mut StreamStatus)) {
        if let Ok(mut status) = self.status.lock() {
            f(&mut status);
        }
    }

    /// Only while `generation` is still the wanted one, so a session just stopped never
    /// shows as connected or failing. `stop` takes the status lock after the control one.
    fn set_status_of(&self, generation: u64, f: impl FnOnce(&mut StreamStatus)) {
        let Ok(control) = self.control.lock() else { return };
        if control.generation == generation {
            self.set_status(f);
        }
    }
}

pub struct LinkService {
    inner: Arc<Inner>,
    /// The return, mono at 48 kHz, for the speaker, and whether enough waited to play.
    heard: Mutex<(rtrb::Consumer<f32>, bool)>,
    _thread: JoinHandle<()>,
}

impl LinkService {
    /// `tap` must be mono at 48 kHz: the microphone of the app.
    pub fn new(tap: StreamTap) -> Self {
        let inner = Arc::new(Inner {
            control: Mutex::new(Control::default()),
            status: Mutex::new(StreamStatus {
                state: StreamState::Disconnected,
                url: None,
                bytes_sent: 0,
                connected_since: None,
                last_error: None,
                title: None,
            }),
            renew: AtomicBool::new(false),
            fresh: AtomicBool::new(false),
        });
        let worker = Arc::clone(&inner);
        let (speaker, heard) = rtrb::RingBuffer::new(RETURN_RING);
        let thread = std::thread::Builder::new()
            .name("riars-dj-link".into())
            .spawn(move || work(&worker, tap, speaker))
            .expect("cannot start the link thread");
        Self { inner, heard: Mutex::new((heard, false)), _thread: thread }
    }

    /// The return for the speaker, mono at 48 kHz, into `out`: how many samples were
    /// written. Fewer than asked (even none) when the network is late.
    pub fn pull(&self, out: &mut [f32]) -> usize {
        let Ok(mut guard) = self.heard.lock() else { return 0 };
        let (heard, primed) = &mut *guard;
        if self.inner.fresh.swap(false, Ordering::Relaxed) {
            *primed = false;
            if let Ok(old) = heard.read_chunk(heard.slots()) {
                old.commit_all();
            }
        }
        let waiting = heard.slots();
        if !*primed && waiting < RETURN_PRIME {
            return 0;
        }
        if waiting > RETURN_MAX {
            if let Ok(old) = heard.read_chunk(waiting - RETURN_TARGET) {
                old.commit_all();
            }
        }
        let ready = out.len().min(heard.slots());
        let Ok(chunk) = heard.read_chunk(ready) else { return 0 };
        let (a, b) = chunk.as_slices();
        out[..a.len()].copy_from_slice(a);
        out[a.len()..a.len() + b.len()].copy_from_slice(b);
        let n = a.len() + b.len();
        chunk.commit_all();
        // Run dry: wait for a little to gather again.
        *primed = n == out.len();
        n
    }

    /// Only for a RIARS station's direct entrance: the code gave its fingerprint.
    pub fn start(&self, config: IcecastConfig) -> Result<(), String> {
        if config.fingerprint.is_none() {
            return Err("Low latency works only with the connection code of a RIARS station".to_string());
        }
        let mut control = self.inner.control.lock().map_err(|e| e.to_string())?;
        control.config = Some(config);
        control.generation += 1;
        Ok(())
    }

    pub fn stop(&self) {
        if let Ok(mut control) = self.inner.control.lock() {
            control.config = None;
            control.generation += 1;
            self.inner.set_status(|s| {
                s.state = StreamState::Disconnected;
                s.connected_since = None;
                s.last_error = None;
            });
        }
    }

    pub fn status(&self) -> StreamStatus {
        self.inner.status.lock().map(|s| s.clone()).unwrap_or_else(|e| e.into_inner().clone())
    }

    /// The config while on air, password included: never show it.
    pub fn config_for_session(&self) -> Option<IcecastConfig> {
        self.inner.control.lock().ok()?.config.clone()
    }

    /// The phone changed its network.
    pub fn network_changed(&self) {
        self.inner.renew.store(true, Ordering::Relaxed);
    }
}

fn work(inner: &Inner, mut tap: StreamTap, mut speaker: rtrb::Producer<f32>) {
    let mut backoff = WAIT;
    loop {
        let (config, generation) = match inner.control.lock() {
            Ok(c) => (c.config.clone(), c.generation),
            Err(_) => return,
        };
        let Some(config) = config else {
            skip(&mut tap, 0);
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        inner.set_status_of(generation, |s| {
            s.state = StreamState::Connecting;
            s.url = None;
        });
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(inner, &mut tap, &mut speaker, &config, generation, &mut backoff)))
            .unwrap_or_else(|_| Err("The link stopped unexpectedly".to_string()));
        let wait = match result {
            Ok(()) => {
                backoff = WAIT;
                continue;
            }
            Err(e) => {
                log::warn!("DJ link: {e}");
                inner.set_status_of(generation, |s| {
                    s.state = StreamState::Error;
                    s.connected_since = None;
                    s.last_error = Some(e);
                });
                let wait = backoff;
                backoff = (backoff * 2).min(MAX_BACKOFF);
                wait
            }
        };
        let until = Instant::now() + wait;
        while Instant::now() < until && inner.generation() == generation {
            skip(&mut tap, 0);
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// Drop what waits in the tap, all but `keep` samples.
fn skip(tap: &mut StreamTap, keep: usize) {
    let extra = tap.consumer.slots().saturating_sub(keep);
    if let Ok(chunk) = tap.consumer.read_chunk(extra) {
        chunk.commit_all();
    }
}

/// One session, until told to stop (`Ok`) or until it fails.
/// A session that was heard sets `backoff` back to its shortest.
fn run(
    inner: &Inner,
    tap: &mut StreamTap,
    speaker: &mut rtrb::Producer<f32>,
    config: &IcecastConfig,
    generation: u64,
    backoff: &mut Duration,
) -> Result<(), String> {
    if tap.channels != 1 || tap.sample_rate != RATE {
        return Err("The microphone must be mono at 48 kHz".to_string());
    }
    let (info, station) = ask_session(config)?;
    if info.rate != RATE || info.frame_ms != 20 {
        return Err("The station wants another kind of audio: update the app".to_string());
    }
    let key = |text: &str| BASE64.decode(text.as_bytes()).ok().and_then(|k| <[u8; 32]>::try_from(k).ok());
    let session = HEXLOWER.decode(info.session.as_bytes()).ok().and_then(|s| <[u8; 8]>::try_from(s).ok());
    let (Some(up), Some(down), Some(session)) = (key(&info.up), key(&info.down), session) else {
        return Err("The station's answer is not valid".to_string());
    };
    // The address the TLS reached, not a second lookup that could give another one.
    let target = SocketAddr::new(station, info.port);
    let mut udp = open_udp(target)?;
    let mut sealer = Sealer::new(&up, session);
    let mut opener = Opener::new(&down, session);
    let bitrate = config.bitrate.clamp(16, 64) as i32 * 1000;
    let mut encoder = Encoder::new(Channels::Mono, Purpose::Voice, bitrate).map_err(|e| e.to_string())?;
    let mut decoder = Decoder::new(Channels::Mono).map_err(|e| e.to_string())?;
    let mut reorder = Reorder::new(RETURN_HOLD);
    inner.fresh.store(true, Ordering::Relaxed);
    let (mut back, mut pcm) = (Vec::new(), [0f32; FRAME]);
    log::info!("DJ link: session open, sending to {target}");

    // What waited is old: the DJ is heard from now on.
    skip(tap, 0);
    let (mut frame, mut filled, mut index) = ([0f32; FRAME], 0, 0u64);
    let mut opus = [0u8; MAX_OPUS];
    let (mut payload, mut packet) = (Vec::with_capacity(8 + MAX_OPUS), Vec::with_capacity(MAX_PACKET));
    let mut answer = [0u8; MAX_PACKET + 1];
    let (started, mut heard, mut answered) = (Instant::now(), Instant::now(), false);
    let mut sent = 0u64;
    loop {
        if inner.generation() != generation {
            for _ in 0..GOODBYES {
                if sealer.seal(Kind::End, b"", &mut packet).is_ok() {
                    let _ = udp.send(&packet);
                }
            }
            return Ok(());
        }
        if inner.renew.swap(false, Ordering::Relaxed) {
            // If the new network is not ready yet, the old socket goes on; the station's
            // silence decides.
            match open_udp(target) {
                Ok(new) => {
                    log::info!("DJ link: the network changed, sending from a new socket");
                    udp = new;
                }
                Err(e) => log::warn!("DJ link: {e}"),
            }
        }

        // The microphone: whole 20 ms frames, never more than a few late.
        skip(tap, MAX_BACKLOG);
        let wanted = (FRAME - filled).min(tap.consumer.slots());
        if let Ok(chunk) = tap.consumer.read_chunk(wanted) {
            let (a, b) = chunk.as_slices();
            frame[filled..filled + a.len()].copy_from_slice(a);
            frame[filled + a.len()..filled + a.len() + b.len()].copy_from_slice(b);
            filled += a.len() + b.len();
            chunk.commit_all();
        }
        if filled == FRAME {
            filled = 0;
            let len = encoder.encode(&frame, &mut opus).map_err(|e| e.to_string())?;
            payload.clear();
            payload.extend_from_slice(&index.to_be_bytes());
            payload.extend_from_slice(&opus[..len]);
            index += 1;
            sealer.seal(Kind::Audio, &payload, &mut packet).map_err(|_| "The session is used up".to_string())?;
            // Without a network for a moment it fails: the station waits, the frame is lost.
            if udp.send(&packet).is_ok() {
                sent += packet.len() as u64;
            }
        } else {
            std::thread::sleep(Duration::from_millis(5));
        }

        // The station's answers.
        for _ in 0..MAX_READS {
            match udp.recv(&mut answer) {
                Ok(n) => {
                    let Ok(opened) = opener.open(&mut answer[..n]) else { continue };
                    if opened.kind == Kind::Audio {
                        if let Some((at, frame)) = opened.payload.split_first_chunk::<INDEX>().filter(|(_, f)| !f.is_empty()) {
                            reorder.push(u64::from_be_bytes(*at), frame.to_vec(), Instant::now(), &mut back);
                        }
                    }
                    if matches!(opened.kind, Kind::Alive | Kind::Audio) {
                        heard = Instant::now();
                        if !answered {
                            answered = true;
                            *backoff = WAIT;
                            log::info!("DJ link: the station hears us ({} ms)", started.elapsed().as_millis());
                            let since = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).ok();
                            inner.set_status_of(generation, |s| {
                                s.state = StreamState::Connected;
                                s.connected_since = since;
                                s.last_error = None;
                                s.url = Some(format!("udp://{target}"));
                            });
                        }
                    }
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                // An ICMP error for an earlier datagram, or a network going away: the
                // silence of the station decides.
                Err(_) => break,
            }
        }
        reorder.poll(Instant::now(), &mut back);
        for frame in back.drain(..) {
            let packet = match &frame {
                Out::Frame(bytes) => Some(bytes.as_slice()),
                Out::Lost => None,
            };
            // A frame that cannot be read is a moment of silence: the DJ talks on.
            if let Ok(frames) = decoder.decode(packet, &mut pcm) {
                let room = speaker.slots().min(frames);
                if let Ok(chunk) = speaker.write_chunk_uninit(room) {
                    chunk.fill_from_iter(pcm[..room].iter().copied());
                }
            }
        }
        inner.set_status_of(generation, |s| s.bytes_sent = sent);
        if heard.elapsed() >= SILENCE {
            return Err(if answered {
                "The station stopped answering".to_string()
            } else {
                "No answer over UDP: the station's port must be open for UDP too".to_string()
            });
        }
    }
}

fn open_udp(target: SocketAddr) -> Result<UdpSocket, String> {
    let local: SocketAddr = if target.is_ipv4() { ([0, 0, 0, 0], 0).into() } else { ([0u16; 8], 0).into() };
    let udp = UdpSocket::bind(local).map_err(|e| format!("Cannot open UDP: {e}"))?;
    udp.connect(target).map_err(|e| format!("Cannot reach {target}: {e}"))?;
    udp.set_nonblocking(true).map_err(|e| e.to_string())?;
    Ok(udp)
}

/// Ask the station for a session over the TLS of its direct entrance.
fn ask_session(config: &IcecastConfig) -> Result<(SessionInfo, IpAddr), String> {
    let mut socket = Socket::open(&config.host, config.port, true, config.fingerprint.as_deref())?;
    let station = socket.peer()?.ip();
    socket.set_timeouts(Duration::from_secs(10), Duration::from_secs(10))?;
    let auth = base64_encode(format!("{}:{}", config.username, config.password).as_bytes());
    let request = format!("POST {LINK} HTTP/1.1\r\nHost: {}\r\nAuthorization: Basic {auth}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", config.host);
    socket.write_all(request.as_bytes()).map_err(|e| format!("Cannot reach the station: {e}"))?;
    let mut answer = Vec::new();
    let mut piece = [0u8; 2048];
    loop {
        match socket.read(&mut piece) {
            Ok(0) => break,
            Ok(n) if answer.len() + n <= MAX_ANSWER => answer.extend_from_slice(&piece[..n]),
            Ok(_) => return Err("The station's answer is too long".to_string()),
            // The station closes after answering; TLS may say so rudely.
            Err(_) if answer.windows(4).any(|w| w == b"\r\n\r\n") => break,
            Err(e) => return Err(format!("The station did not answer: {e}")),
        }
    }
    let end = answer.windows(4).position(|w| w == b"\r\n\r\n").ok_or("The station's answer is not valid")?;
    let head = String::from_utf8_lossy(&answer[..end]);
    let code: u16 = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    match code {
        200 => serde_json::from_slice(&answer[end + 4..])
            .map(|info| (info, station))
            .map_err(|_| "The station's answer is not valid".to_string()),
        401 => Err("The station refused the connection code".to_string()),
        403 => Err("Another DJ is connected".to_string()),
        404 | 405 => Err("This station is too old for low latency: update RIARS".to_string()),
        429 => Err("Too many attempts: wait a minute".to_string()),
        code => Err(format!("The station answered {code}")),
    }
}
