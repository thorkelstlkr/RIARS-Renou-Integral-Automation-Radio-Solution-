//! The native part of the Android app for remote DJs (`android/`, docs/android-dj.md).
//!
//! The app records the microphone and hands the sound over; from there on it is the same
//! code as the "Remote DJ" mode of the desktop app: `riars_stream` encodes, encrypts,
//! sends and connects again. With a RIARS station and low latency chosen, the sound goes
//! as Opus over UDP instead (`riars_stream::link`, docs/udp-dj.md). `bindings` is what
//! Kotlin calls.

#[cfg(target_os = "android")]
mod bindings;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;

use riars_core::audio::StreamTap;
use riars_stream::dj::{DjConnection, DjForm, DJ_FILE};
use riars_stream::link::LinkService;
use riars_stream::{StreamService, StreamState, StreamStatus};
use serde::Serialize;

/// What the app records: mono, 16 bits.
pub const SAMPLE_RATE: u32 = 48_000;
/// The sound that waits while the sender is busy; more is dropped.
const BUFFER_SECONDS: usize = 4;

pub struct Dj {
    file: PathBuf,
    /// MP3 over TLS, and its sound.
    stream: StreamService,
    samples: Mutex<rtrb::Producer<f32>>,
    /// Opus over UDP, and its sound.
    link: LinkService,
    link_samples: Mutex<rtrb::Producer<f32>>,
    /// Which of the two is on air, or was last.
    low_latency: AtomicBool,
    /// Highest level (0 to 1, as bits) since the last `status`.
    peak: AtomicU32,
}

#[derive(Serialize)]
pub struct Status {
    pub state: StreamState,
    /// Why it is not connected, while it tries again.
    pub error: Option<String>,
    pub peak: f32,
}

impl Dj {
    /// `dir` is the private folder of the app: the password is saved there.
    pub fn new(dir: &Path) -> Self {
        let (producer, consumer) = rtrb::RingBuffer::new(SAMPLE_RATE as usize * BUFFER_SECONDS);
        let (link_producer, link_consumer) = rtrb::RingBuffer::new(SAMPLE_RATE as usize * BUFFER_SECONDS);
        Self {
            file: dir.join(DJ_FILE),
            stream: StreamService::new(StreamTap { consumer, sample_rate: SAMPLE_RATE, channels: 1 }),
            samples: Mutex::new(producer),
            link: LinkService::new(StreamTap { consumer: link_consumer, sample_rate: SAMPLE_RATE, channels: 1 }),
            link_samples: Mutex::new(link_producer),
            low_latency: AtomicBool::new(false),
            peak: AtomicU32::new(0),
        }
    }

    /// The saved connection, without its password.
    pub fn connection(&self) -> Result<Option<DjConnection>, String> {
        Ok(DjConnection::load(&self.file)?.map(DjConnection::without_password))
    }

    pub fn save(&self, form: &str) -> Result<(), String> {
        let form: DjForm = serde_json::from_str(form).map_err(|e| format!("Invalid connection: {e}"))?;
        // An unreadable file must not stop the DJ from typing the details again.
        let saved = DjConnection::load(&self.file).ok().flatten();
        DjConnection::from(form).checked(saved.as_ref())?.save(&self.file)
    }

    /// Go on air with the saved connection.
    pub fn start(&self) -> Result<(), String> {
        let connection = DjConnection::load(&self.file)?.ok_or("No DJ connection saved yet")?;
        // Only one of the two on air; the other stops once this one has started.
        let low = connection.low_latency;
        if low {
            self.link.start(connection.config)?;
            self.stream.stop();
        } else {
            self.stream.start(connection.config)?;
            self.link.stop();
        }
        self.low_latency.store(low, Ordering::Relaxed);
        Ok(())
    }

    fn low(&self) -> bool {
        self.low_latency.load(Ordering::Relaxed)
    }

    /// The phone changed its network: leave the old connection now instead of waiting for
    /// it to fail. Never goes on air by itself.
    pub fn reconnect(&self) -> Result<(), String> {
        if self.low() {
            // Same session, from the new network.
            self.link.network_changed();
            return Ok(());
        }
        match self.stream.config_for_session() {
            Some(config) => self.stream.start(config),
            None => Ok(()),
        }
    }

    pub fn stop(&self) {
        self.stream.stop();
        self.link.stop();
    }

    /// Sound from the microphone. Never waits for the network.
    pub fn push(&self, samples: &[i16]) {
        let peak = samples.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
        self.peak.fetch_max((f32::from(peak) / 32_768.0).to_bits(), Ordering::Relaxed);
        let ring = if self.low() { &self.link_samples } else { &self.samples };
        let mut producer = ring.lock().unwrap_or_else(|e| e.into_inner());
        let room = producer.slots().min(samples.len());
        if let Ok(chunk) = producer.write_chunk_uninit(room) {
            chunk.fill_from_iter(samples.iter().map(|s| f32::from(*s) / 32_768.0));
        }
    }

    /// On air (or last) through the low-latency link, which brings the return.
    pub fn low_latency(&self) -> bool {
        self.low()
    }

    /// The return for the speaker, mono at 48 kHz: how many samples were written. Only on
    /// the low-latency link; never waits.
    pub fn pull(&self, out: &mut [i16]) -> usize {
        if !self.low() {
            return 0;
        }
        let mut piece = [0f32; 1024];
        let mut done = 0;
        while done < out.len() {
            let want = (out.len() - done).min(piece.len());
            let got = self.link.pull(&mut piece[..want]);
            for (to, from) in out[done..done + got].iter_mut().zip(&piece[..got]) {
                *to = (from.clamp(-1.0, 1.0) * 32_767.0) as i16;
            }
            done += got;
            if got < want {
                break;
            }
        }
        done
    }

    pub fn status(&self) -> Status {
        let (status, on): (StreamStatus, bool) = if self.low() {
            (self.link.status(), self.link.config_for_session().is_some())
        } else {
            (self.stream.status(), self.stream.config_for_session().is_some())
        };
        Status {
            error: status.last_error.filter(|_| status.state != StreamState::Connected && on),
            state: status.state,
            peak: f32::from_bits(self.peak.swap(0, Ordering::Relaxed)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::time::{Duration, Instant};

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("riars-android-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn form(port: u16, password: &str) -> String {
        format!(
            r#"{{"server":"icecast","host":"127.0.0.1","port":{port},"tls":false,"mount":"dj","username":"ana","password":"{password}","bitrate":128}}"#
        )
    }

    /// Take a connection, answer it and wait for MP3.
    fn take(listener: &TcpListener) -> (TcpStream, String) {
        let (mut socket, _) = listener.accept().unwrap();
        socket.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let (mut head, mut byte) = (Vec::new(), [0u8; 1]);
        while !head.ends_with(b"\r\n\r\n") {
            socket.read_exact(&mut byte).unwrap();
            head.push(byte[0]);
        }
        socket.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").unwrap();
        let mut frame = [0u8; 2];
        socket.read_exact(&mut frame).unwrap();
        assert_eq!((frame[0], frame[1] & 0xe0), (0xff, 0xe0), "not an MP3 frame");
        (socket, String::from_utf8(head).unwrap())
    }

    #[test]
    fn the_microphone_reaches_the_station_also_after_changing_network() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let dir = folder("air");
        let dj = std::sync::Arc::new(Dj::new(&dir));
        dj.save(&form(listener.local_addr().unwrap().port(), "secret")).unwrap();

        // Changing network off air must not go on air.
        dj.reconnect().unwrap();
        assert!(dj.stream.config_for_session().is_none());

        dj.start().unwrap();
        let microphone = std::sync::Arc::clone(&dj);
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop = std::sync::Arc::clone(&done);
        let recording = std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                microphone.push(&[16_384; 960]);
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        let (first, head) = take(&listener);
        assert!(head.starts_with("PUT /dj HTTP/1.1\r\n"), "{head}");
        assert!(head.contains("Authorization: Basic YW5hOnNlY3JldA=="), "{head}");
        let status = dj.status();
        assert_eq!((status.state, status.peak), (StreamState::Connected, 0.5));

        dj.reconnect().unwrap();
        let second = take(&listener);
        dj.stop();
        let until = Instant::now() + Duration::from_secs(5);
        while dj.status().state != StreamState::Disconnected && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(dj.status().state, StreamState::Disconnected);
        done.store(true, Ordering::Relaxed);
        recording.join().unwrap();
        drop((first, second));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_password_is_kept_but_never_shown() {
        let dir = folder("saved");
        let dj = Dj::new(&dir);
        assert!(dj.connection().unwrap().is_none());
        assert!(dj.start().is_err());
        assert!(dj.save("{}").is_err());
        dj.save(&form(8000, "secret")).unwrap();
        let shown = serde_json::to_string(&dj.connection().unwrap()).unwrap();
        assert!(shown.contains("ana") && !shown.contains("secret"), "{shown}");
        // Left empty for the same account it stays; another server asks for it.
        dj.save(&form(8000, "")).unwrap();
        assert_eq!(DjConnection::load(&dj.file).unwrap().unwrap().config.password, "secret");
        assert!(dj.save(&form(8001, "")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_full_buffer_drops_sound_instead_of_waiting() {
        let dir = folder("full");
        let dj = Dj::new(&dir);
        let long = vec![i16::MIN; SAMPLE_RATE as usize * (BUFFER_SECONDS + 1)];
        dj.push(&long);
        assert_eq!(dj.status().peak, 1.0);
        assert_eq!(dj.status().peak, 0.0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
