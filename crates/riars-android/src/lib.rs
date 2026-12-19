//! The native part of the Android app for remote DJs (`android/`, docs/android-dj.md).
//!
//! The app records the microphone and hands the sound over; from there on it is the same
//! code as the "Remote DJ" mode of the desktop app: `riars_stream` encodes, encrypts,
//! sends and connects again. With a RIARS station and low latency chosen, the sound goes
//! as Opus over UDP instead (`riars_stream::link`, docs/udp-dj.md). `bindings` is what
//! Kotlin calls.

#[cfg(target_os = "android")]
mod bindings;
pub mod bank;
pub mod console;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;

use bank::{Bank, Button, Look};
use console::{Console, ConsoleStatus, Mixer};
use riars_core::audio::StreamTap;
use riars_stream::dj::{DjConnection, DjForm, DJ_FILE};
use riars_stream::link::LinkService;
use riars_stream::{StreamService, StreamState, StreamStatus};
use serde::Serialize;

/// What the app records: mono, 16 bits.
pub const SAMPLE_RATE: u32 = 48_000;
/// The sound that waits while the sender is busy; more is dropped.
const BUFFER_SECONDS: usize = 4;
/// The microphone is mixed in pieces of this many samples (20 ms).
const BLOCK: usize = 960;
/// The buttons waiting for the headphones; more than `MONITOR_KEEP` is old and skipped.
const MONITOR_RING: usize = SAMPLE_RATE as usize / 2;
const MONITOR_KEEP: usize = BLOCK * 5;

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
    /// Between a `start` that worked and `stop`.
    on_air: AtomicBool,
    /// Highest level (0 to 1, as bits) since the last `status`.
    peak: AtomicU32,
    /// The buttons: the screen's half, and the mixer that `push` runs.
    console: Console,
    mixer: Mutex<Mixer>,
    /// The buttons for the DJ's headphones, written by `push`, read by `pull`.
    monitor_in: Mutex<rtrb::Producer<f32>>,
    monitor_out: Mutex<rtrb::Consumer<f32>>,
    /// The headphones fell behind and buttons were dropped: what waits is old.
    monitor_stale: AtomicBool,
    /// The buttons' settings and sounds on disk.
    bank: Bank,
}

#[derive(Serialize)]
pub struct Status {
    pub state: StreamState,
    /// Why it is not connected, while it tries again.
    pub error: Option<String>,
    pub peak: f32,
    pub console: ConsoleStatus,
}

impl Dj {
    /// `dir` is the private folder of the app: the password is saved there.
    pub fn new(dir: &Path) -> Self {
        let (producer, consumer) = rtrb::RingBuffer::new(SAMPLE_RATE as usize * BUFFER_SECONDS);
        let (link_producer, link_consumer) = rtrb::RingBuffer::new(SAMPLE_RATE as usize * BUFFER_SECONDS);
        let (monitor_in, monitor_out) = rtrb::RingBuffer::new(MONITOR_RING);
        let (console, mixer) = console::console();
        Self {
            file: dir.join(DJ_FILE),
            stream: StreamService::new(StreamTap { consumer, sample_rate: SAMPLE_RATE, channels: 1 }),
            samples: Mutex::new(producer),
            link: LinkService::new(StreamTap { consumer: link_consumer, sample_rate: SAMPLE_RATE, channels: 1 }),
            link_samples: Mutex::new(link_producer),
            low_latency: AtomicBool::new(false),
            on_air: AtomicBool::new(false),
            peak: AtomicU32::new(0),
            console,
            mixer: Mutex::new(mixer),
            monitor_in: Mutex::new(monitor_in),
            monitor_out: Mutex::new(monitor_out),
            monitor_stale: AtomicBool::new(false),
            bank: Bank::new(dir),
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
        self.on_air.store(true, Ordering::Relaxed);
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

    /// Off the air, nothing keeps playing: the next time starts quiet.
    pub fn stop(&self) {
        self.stream.stop();
        self.link.stop();
        self.on_air.store(false, Ordering::Relaxed);
        let _ = self.console.stop_all();
        // Long enough for the fades to end.
        for _ in 0..console::STOP_FADE_SAMPLES.div_ceil(BLOCK) + 1 {
            self.settle();
        }
    }

    /// Off the air nobody mixes, so what the screen sent would wait and play all at once
    /// on the next start: carry it out now, on silence that goes nowhere. On the air the
    /// recording thread does it, and this never takes its lock.
    fn settle(&self) {
        if self.on_air.load(Ordering::Relaxed) {
            return;
        }
        let mut mixer = self.mixer.lock().unwrap_or_else(|e| e.into_inner());
        let (mut air, mut heard) = ([0f32; BLOCK], [0f32; BLOCK]);
        mixer.mix(&[0; BLOCK], &mut air, &mut heard);
    }

    /// A touch on a button. Off the air nothing would hear it, so it is refused.
    pub fn press(&self, slot: usize) -> Result<(), String> {
        if !self.on_air.load(Ordering::Relaxed) {
            return Err("Go on air first".to_string());
        }
        self.console.press(slot)
    }

    pub fn set_mic(&self, open: bool) -> Result<(), String> {
        self.console.set_mic(open)?;
        self.settle();
        Ok(())
    }

    pub fn stop_all(&self) -> Result<(), String> {
        self.console.stop_all()?;
        self.settle();
        Ok(())
    }

    /// Sound from the microphone, mixed with the buttons. The app sends silence when the
    /// microphone fails, so the buttons go on. Never waits for the network and allocates
    /// nothing; these three locks are taken only by the recording thread.
    pub fn push(&self, samples: &[i16]) {
        let peak = samples.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
        self.peak.fetch_max((f32::from(peak) / 32_768.0).to_bits(), Ordering::Relaxed);
        let ring = if self.low() { &self.link_samples } else { &self.samples };
        let mut producer = ring.lock().unwrap_or_else(|e| e.into_inner());
        let mut mixer = self.mixer.lock().unwrap_or_else(|e| e.into_inner());
        let mut monitor = self.monitor_in.lock().unwrap_or_else(|e| e.into_inner());
        let (mut air, mut heard) = ([0f32; BLOCK], [0f32; BLOCK]);
        for piece in samples.chunks(BLOCK) {
            let n = piece.len();
            mixer.mix(piece, &mut air[..n], &mut heard[..n]);
            let room = producer.slots().min(n);
            if let Ok(chunk) = producer.write_chunk_uninit(room) {
                chunk.fill_from_iter(air[..room].iter().copied());
            }
            // A full ring means nobody is listening: what waits there is old by now.
            if monitor.slots() < n {
                self.monitor_stale.store(true, Ordering::Relaxed);
            } else if let Ok(chunk) = monitor.write_chunk_uninit(n) {
                chunk.fill_from_iter(heard[..n].iter().copied());
            }
        }
    }

    /// The buttons and the microphone switch, for the screen.
    pub fn console(&self) -> &Console {
        &self.console
    }

    /// Load the saved buttons (seconds: from a background thread). The warnings say
    /// which buttons were left empty and why.
    pub fn load_buttons(&self) -> Vec<String> {
        let warnings = self.bank.load(&self.console);
        self.settle();
        warnings
    }

    pub fn buttons(&self) -> Vec<Button> {
        self.bank.buttons()
    }

    /// A new sound on a button, from what the DJ picked (seconds: from a background
    /// thread). `look` is the button's JSON: name, colour, volume and mode.
    pub fn import_sound(&self, slot: usize, source: &mut impl std::io::Read, display: &str, look: &str) -> Result<Button, String> {
        let look: Look = serde_json::from_str(look).map_err(|e| format!("Invalid button: {e}"))?;
        let button = self.bank.import(&self.console, slot, source, display, look);
        self.settle();
        button
    }

    pub fn edit_button(&self, slot: usize, look: &str) -> Result<Button, String> {
        let look: Look = serde_json::from_str(look).map_err(|e| format!("Invalid button: {e}"))?;
        let button = self.bank.edit(&self.console, slot, look);
        self.settle();
        button
    }

    pub fn clear_button(&self, slot: usize) -> Result<(), String> {
        let done = self.bank.clear(&self.console, slot);
        self.settle();
        done
    }

    /// On air (or last) through the low-latency link, which brings the return.
    pub fn low_latency(&self) -> bool {
        self.low()
    }

    /// What the DJ hears, mono at 48 kHz: the buttons, plus the station's return on the
    /// low-latency link. Never the microphone. How many samples were written; never waits.
    pub fn pull(&self, out: &mut [i16]) -> usize {
        let mut monitor = self.monitor_out.lock().unwrap_or_else(|e| e.into_inner());
        // Late buttons are skipped, so the DJ hears them on time; after an overflow all of
        // it is old.
        let keep = if self.monitor_stale.swap(false, Ordering::Relaxed) { 0 } else { MONITOR_KEEP };
        let late = monitor.slots().saturating_sub(keep);
        if let Ok(chunk) = monitor.read_chunk(late) {
            chunk.commit_all();
        }
        let (mut back, mut buttons) = ([0f32; 1024], [0f32; 1024]);
        let mut done = 0;
        while done < out.len() {
            let want = (out.len() - done).min(back.len());
            let got_back = if self.low() { self.link.pull(&mut back[..want]) } else { 0 };
            let got_buttons = monitor.slots().min(want);
            if let Ok(chunk) = monitor.read_chunk(got_buttons) {
                let (a, b) = chunk.as_slices();
                buttons[..a.len()].copy_from_slice(a);
                buttons[a.len()..a.len() + b.len()].copy_from_slice(b);
                chunk.commit_all();
            }
            let got = got_back.max(got_buttons);
            for (i, to) in out[done..done + got].iter_mut().enumerate() {
                let back = if i < got_back { back[i] } else { 0.0 };
                let button = if i < got_buttons { buttons[i] } else { 0.0 };
                *to = (console::limit(back + button) * 32_767.0) as i16;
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
            console: self.console.status(),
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
    fn the_headphones_get_the_buttons_on_time_and_never_the_microphone() {
        let dir = folder("monitor");
        let dj = Dj::new(&dir);
        let mut out = [0i16; 960];
        dj.push(&[20_000; 960]);
        assert_eq!(dj.pull(&mut out), 960);
        assert!(out.iter().all(|&s| s == 0), "the microphone is not sent back");

        // Each 20 ms of the sound says which block it is.
        let blocks: console::Sound = (0..3 * 48_000).map(|n| (n / 960) as i16 * 100).collect::<Vec<_>>().into();
        dj.console().set_slot(0, Some(blocks), 0.0, console::Mode::Once).unwrap();
        dj.console().press(0).unwrap();
        // Two seconds nobody listened to (the ring holds half a second).
        for _ in 0..100 {
            dj.push(&[20_000; 960]);
        }
        assert_eq!(dj.pull(&mut out), 0, "all of it was old");
        for block in 100..103 {
            dj.push(&[20_000; 960]);
            assert_eq!(dj.pull(&mut out), 960);
            assert!(out.iter().all(|&s| (i32::from(s) - block * 100).abs() <= 1), "block {block}: {}", out[0]);
        }
        // A little behind is kept, more is skipped.
        for _ in 0..8 {
            dj.push(&[20_000; 960]);
        }
        let mut heard = 0;
        while dj.pull(&mut out) > 0 {
            heard += 1;
        }
        assert_eq!(heard, MONITOR_KEEP / 960);
        assert_eq!(dj.status().console.playing, 1);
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

    #[test]
    fn off_the_air_touches_never_pile_up_for_the_next_start() {
        let dir = std::env::temp_dir().join(format!("riars-dj-offair-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dj = Dj::new(&dir);
        assert!(dj.press(0).is_err(), "nothing would hear it");
        // Far more than the queue holds: each one is carried out at once.
        for n in 0..200 {
            dj.set_mic(n % 2 == 0).unwrap();
            dj.stop_all().unwrap();
        }
        assert!(!dj.status().console.mic_open);
        dj.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
