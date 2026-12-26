//! Recording what goes on air (the logger, `riars_core::recording`): a reader of the
//! engine's tap (`tee.rs`) that encodes MP3 into one file per hour of local time. Off, it
//! empties its copy so nothing piles up. It never touches the audio thread: a disk that is
//! slow only makes this reader miss audio.

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::NaiveDateTime;
use mp3lame_encoder::{Encoder, FlushNoGap, InterleavedPcm};
use riars_core::audio::StreamTap;
use riars_core::recording::{self, RecordingConfig, PART_SUFFIX};
use riars_core::streaming::icecast::EncoderQuality;
use riars_core::MediaLibrary;
use serde::Serialize;

use crate::new_encoder;

/// How often the free space is looked at while recording.
const ROOM_EVERY: Duration = Duration::from_secs(10);
/// How long to wait after a file could not be opened or written.
const RETRY_AFTER: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct RecordingStatus {
    /// A file is being written now.
    pub recording: bool,
    /// The file being written, as it will be named once its hour is over.
    pub file: Option<String>,
    /// Unix time (s) recording was switched on, across the files of each hour.
    pub since: Option<u64>,
    /// Bytes in the file being written.
    pub bytes: u64,
    /// Why it is not recording while it should be (no room on the disk, a folder that
    /// cannot be written).
    pub last_error: Option<String>,
}

/// Settings, folder and state, for clients.
#[derive(Debug, Clone, Serialize)]
pub struct RecordingInfo {
    pub config: RecordingConfig,
    /// Where the files go.
    pub folder: String,
    pub status: RecordingStatus,
}

/// Refuses a folder the recordings may not go to; asked before each new file.
pub type FolderCheck = Arc<dyn Fn(&Path) -> Result<(), String> + Send + Sync>;

/// The check every host gives its recorder (`Recorder::set_folder_check`): never inside a
/// library folder, also when one is added while recording. A library busy right then is
/// not waited for, so the recording loses no audio; the next hour checks again.
pub fn library_check(library: Weak<Mutex<MediaLibrary>>) -> FolderCheck {
    Arc::new(move |folder: &Path| {
        let Some(library) = library.upgrade() else { return Ok(()) };
        let Ok(library) = library.try_lock() else { return Ok(()) };
        recording::check_folder(folder, &library)
    })
}

struct Control {
    config: RecordingConfig,
    folder: PathBuf,
    closed: bool,
}

struct Inner {
    control: Mutex<Control>,
    status: Mutex<RecordingStatus>,
    /// Set by the thread once it has finished its file and ended.
    ended: (Mutex<bool>, Condvar),
    check: Mutex<Option<FolderCheck>>,
    /// A check was just given: the file already open is checked too.
    recheck: std::sync::atomic::AtomicBool,
}

/// Owns the recording thread. Switch it on and off from any thread.
pub struct Recorder {
    inner: Arc<Inner>,
    settings: PathBuf,
    default_folder: PathBuf,
}

impl Drop for Recorder {
    fn drop(&mut self) {
        // The thread closes the file it is writing, so the hour is not left as `.part`.
        self.inner.control.lock().unwrap_or_else(|e| e.into_inner()).closed = true;
    }
}

impl Recorder {
    /// Reads the settings from `settings` (`riars_recording.json` next to the library
    /// database) and records if they say so. `default_folder` is used when none was chosen.
    pub fn new(tap: StreamTap, settings: PathBuf, default_folder: PathBuf) -> Self {
        let default_folder = std::path::absolute(&default_folder).unwrap_or(default_folder);
        let config = recording::load(&settings).unwrap_or_else(|e| {
            log::warn!("{e}; not recording");
            RecordingConfig::default()
        });
        let folder = config.folder_or(&default_folder);
        if config.enabled {
            log::info!("Recording what goes on air in {}", folder.display());
        }
        let inner = Arc::new(Inner {
            control: Mutex::new(Control { config, folder, closed: false }),
            status: Mutex::new(RecordingStatus::default()),
            ended: (Mutex::new(false), Condvar::new()),
            check: Mutex::new(None),
            recheck: std::sync::atomic::AtomicBool::new(false),
        });
        let worker = Arc::clone(&inner);
        std::thread::Builder::new()
            .name("riars-recorder".into())
            .spawn(move || {
                run(&worker, tap);
                let (ended, signal) = &worker.ended;
                *ended.lock().unwrap_or_else(|e| e.into_inner()) = true;
                signal.notify_all();
            })
            .expect("cannot start the recording thread");
        Self { inner, settings, default_folder }
    }

    /// Asked before each new file, from the start (settings saved last time are not
    /// checked by anything else).
    pub fn set_folder_check(&self, check: FolderCheck) {
        *self.inner.check.lock().unwrap_or_else(|e| e.into_inner()) = Some(check);
        self.inner.recheck.store(true, std::sync::atomic::Ordering::Release);
    }

    /// Stop for good, finishing the file being written, and wait for it (a few seconds at
    /// most), so the hour is not left as `.part` when the program ends.
    pub fn close(&self) {
        self.inner.control.lock().unwrap_or_else(|e| e.into_inner()).closed = true;
        let (ended, signal) = &self.inner.ended;
        let guard = ended.lock().unwrap_or_else(|e| e.into_inner());
        let _ = signal.wait_timeout_while(guard, Duration::from_secs(5), |ended| !*ended);
    }

    pub fn info(&self) -> RecordingInfo {
        let (config, folder) = {
            let control = self.inner.control.lock().unwrap_or_else(|e| e.into_inner());
            (control.config.clone(), control.folder.to_string_lossy().into_owned())
        };
        RecordingInfo { config, folder, status: self.status() }
    }

    pub fn status(&self) -> RecordingStatus {
        self.inner.status.lock().map(|s| s.clone()).unwrap_or_else(|e| e.into_inner().clone())
    }

    /// Change the settings with `change`, check them and save them. The folder is checked
    /// against the library folders when recording is on, so the recordings never end up in
    /// the library. On an error nothing changes.
    pub fn update(&self, library: &MediaLibrary, change: impl FnOnce(&mut RecordingConfig)) -> Result<RecordingInfo, String> {
        {
            let mut control = self.inner.control.lock().map_err(|e| e.to_string())?;
            let mut config = control.config.clone();
            change(&mut config);
            config.validate()?;
            let folder = config.folder_or(&self.default_folder);
            if config.enabled {
                recording::check_folder(&folder, library)?;
            }
            if config != control.config {
                recording::save(&config, &self.settings)?;
                if config.enabled != control.config.enabled {
                    log::info!("Recording {}", if config.enabled { "on" } else { "off" });
                }
                control.config = config;
                control.folder = folder;
            }
        }
        Ok(self.info())
    }
}

fn set_status(inner: &Inner, f: impl FnOnce(&mut RecordingStatus)) {
    if let Ok(mut status) = inner.status.lock() {
        f(&mut status);
    }
}

fn unix_now() -> Option<u64> {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).ok()
}

fn drain(tap: &mut StreamTap) {
    let available = tap.consumer.slots();
    if let Ok(chunk) = tap.consumer.read_chunk(available) {
        chunk.commit_all();
    }
}

fn run(inner: &Inner, mut tap: StreamTap) {
    let mut session = Session::default();
    let mut pcm: Vec<i16> = Vec::new();
    // Folder whose crashed files were finished already.
    let mut tidied: Option<PathBuf> = None;
    let mut room_checked: Option<Instant> = None;
    let mut room = true;
    let mut retry_at: Option<Instant> = None;
    loop {
        let (config, folder, closed) = match inner.control.lock() {
            Ok(c) => (c.config.clone(), c.folder.clone(), c.closed),
            Err(_) => (RecordingConfig::default(), PathBuf::new(), true),
        };
        if closed {
            session.stop();
            return;
        }
        if !config.enabled {
            if session.started.is_some() || session.file.is_some() {
                session.stop();
                set_status(inner, |s| *s = RecordingStatus::default());
            }
            retry_at = None;
            drain(&mut tap);
            std::thread::sleep(Duration::from_millis(100));
            continue;
        }
        if session.started.is_none() {
            session.started = unix_now();
            set_status(inner, |s| s.since = session.started);
        }
        // New settings take effect with a new file.
        if session.file.as_ref().is_some_and(|f| f.folder != folder || f.bitrate != config.bitrate) {
            session.close();
        }
        if tidied.as_ref() != Some(&folder) {
            if std::fs::create_dir_all(&folder).is_ok() {
                let done = recording::finish_parts(&folder);
                if done > 0 {
                    log::info!("Finished {done} recordings left unfinished in {}", folder.display());
                }
            }
            tidied = Some(folder.clone());
        }
        let channels = tap.channels.max(1) as usize;
        let frames = tap.consumer.slots() / channels;
        if frames < tap.sample_rate as usize / 10 {
            std::thread::sleep(Duration::from_millis(40));
            continue;
        }
        if room_checked.is_none_or(|at| at.elapsed() >= ROOM_EVERY) {
            room = recording::has_room(&folder);
            room_checked = Some(Instant::now());
        }
        let waiting = retry_at.is_some_and(|at| Instant::now() < at);
        if !room || waiting {
            if !room && session.file.is_some() {
                session.close();
                log::warn!("Recording paused: less than 512 MB free in {}", folder.display());
            }
            if !room {
                set_status(inner, |s| {
                    s.recording = false;
                    s.file = None;
                    s.bytes = 0;
                    s.last_error = Some(format!("Less than 512 MB free in {}: recording is paused", folder.display()));
                });
            }
            drain(&mut tap);
            std::thread::sleep(Duration::from_millis(100));
            continue;
        }

        let Ok(chunk) = tap.consumer.read_chunk(frames * channels) else { continue };
        let (first, second) = chunk.as_slices();
        to_pcm(first, second, channels, &mut pcm);
        chunk.commit_all();
        let now = chrono::Local::now().naive_local();
        let check = inner.check.lock().ok().and_then(|c| c.clone());
        // The file opened before the host gave its check (at start) is checked now.
        if inner.recheck.swap(false, std::sync::atomic::Ordering::AcqRel) && session.file.is_some() {
            if let Some(Err(e)) = check.as_ref().map(|check| check(&folder)) {
                log::warn!("Recording: {e}");
                session.close();
                retry_at = Some(Instant::now() + RETRY_AFTER);
                set_status(inner, |s| {
                    s.recording = false;
                    s.file = None;
                    s.bytes = 0;
                    s.last_error = Some(e);
                });
                continue;
            }
        }
        match session.feed(&pcm, now, &folder, config.bitrate, config.keep_days, tap.sample_rate, check.as_ref()) {
            Ok(()) => {
                retry_at = None;
                let (file, bytes) = session.file.as_ref().map(|f| (Some(f.name.clone()), f.bytes)).unwrap_or((None, 0));
                set_status(inner, |s| {
                    s.recording = true;
                    s.file = file;
                    s.bytes = bytes;
                    s.last_error = None;
                });
            }
            Err(e) => {
                log::warn!("Recording: {e}");
                session.close();
                retry_at = Some(Instant::now() + RETRY_AFTER);
                set_status(inner, |s| {
                    s.recording = false;
                    s.file = None;
                    s.bytes = 0;
                    s.last_error = Some(e);
                });
            }
        }
    }
}

/// Time from `now` to the next hour on the clock.
fn left_in_hour(now: NaiveDateTime) -> Duration {
    let next = recording::hour_of(now) + chrono::Duration::hours(1);
    (next - now).to_std().unwrap_or(Duration::ZERO)
}

/// Interleaved floats of any channel count to stereo 16-bit: mono is doubled, extra
/// channels are dropped.
fn to_pcm(first: &[f32], second: &[f32], channels: usize, pcm: &mut Vec<i16>) {
    let sample = |s: f32| (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
    pcm.clear();
    let mut left = 0i16;
    for (i, &s) in first.iter().chain(second).enumerate() {
        match i % channels {
            0 if channels == 1 => pcm.extend([sample(s), sample(s)]),
            0 => left = sample(s),
            1 => pcm.extend([left, sample(s)]),
            _ => {}
        }
    }
}

/// The files of one stretch of recording, one per hour.
#[derive(Default)]
struct Session {
    started: Option<u64>,
    file: Option<HourFile>,
}

impl Session {
    /// Write `pcm`, heard at `now` (local time), into the file of its hour.
    #[allow(clippy::too_many_arguments)]
    fn feed(
        &mut self,
        pcm: &[i16],
        now: NaiveDateTime,
        folder: &Path,
        bitrate: u32,
        keep_days: u32,
        rate: u32,
        check: Option<&FolderCheck>,
    ) -> Result<(), String> {
        // The hour on the clock, or an hour gone by: when clocks go back, the repeated hour
        // gets a file of its own.
        if self.file.as_ref().is_some_and(|f| f.hour != recording::hour_of(now) || Instant::now() >= f.until) {
            self.close();
        }
        if self.file.is_none() {
            if let Some(check) = check {
                check(folder)?;
            }
            let file = HourFile::open(folder, now, bitrate, rate)?;
            log::info!("Recording into {}", file.name);
            let gone = recording::prune(folder, keep_days, now);
            if gone > 0 {
                log::info!("Deleted {gone} recordings older than {keep_days} days");
            }
            self.file = Some(file);
        }
        match self.file.as_mut() {
            Some(file) => file.write(pcm),
            None => Ok(()),
        }
    }

    /// Finish the file being written.
    fn close(&mut self) {
        if let Some(file) = self.file.take() {
            let name = file.name.clone();
            if let Err(e) = file.finish() {
                log::warn!("Cannot finish the recording {name}: {e}");
            }
        }
    }

    fn stop(&mut self) {
        self.close();
        self.started = None;
    }
}

/// The file of one hour, written as `<name>.part` and renamed when it is finished. Written
/// straight to the file (about ten writes a second): what a crash loses is only what the
/// system had not saved yet, not seconds held in a buffer of our own.
struct HourFile {
    folder: PathBuf,
    name: String,
    hour: NaiveDateTime,
    /// A little after the end of its hour, by the monotonic clock.
    until: Instant,
    bitrate: u32,
    out: File,
    encoder: Encoder,
    encoded_any: bool,
    mp3: Vec<u8>,
    bytes: u64,
}

impl HourFile {
    fn open(folder: &Path, now: NaiveDateTime, bitrate: u32, rate: u32) -> Result<HourFile, String> {
        std::fs::create_dir_all(folder).map_err(|e| format!("Cannot make {}: {e}", folder.display()))?;
        let name = recording::free_name(folder, now);
        let part = folder.join(format!("{name}{PART_SUFFIX}"));
        let encoder = new_encoder(rate, bitrate, EncoderQuality::Balanced)?;
        let file = File::create_new(&part).map_err(|e| format!("Cannot write {}: {e}", part.display()))?;
        Ok(HourFile {
            folder: folder.to_path_buf(),
            name,
            hour: recording::hour_of(now),
            until: Instant::now() + left_in_hour(now) + Duration::from_secs(2),
            bitrate,
            out: file,
            encoder,
            encoded_any: false,
            mp3: Vec::new(),
            bytes: 0,
        })
    }

    fn write(&mut self, pcm: &[i16]) -> Result<(), String> {
        if pcm.is_empty() {
            return Ok(());
        }
        self.mp3.clear();
        self.mp3.reserve(mp3lame_encoder::max_required_buffer_size(pcm.len() / 2));
        self.encoder
            .encode_to_vec(InterleavedPcm(pcm), &mut self.mp3)
            .map_err(|e| format!("MP3 encoding failed: {e}"))?;
        self.encoded_any = true;
        self.out.write_all(&self.mp3).map_err(|e| format!("Cannot write {}: {e}", self.name))?;
        self.bytes += self.mp3.len() as u64;
        Ok(())
    }

    /// Flush LAME's last frames (only if it got audio: flushing an unused encoder fails),
    /// close the file and give it its final name.
    fn finish(mut self) -> Result<(), String> {
        if self.encoded_any {
            self.mp3.clear();
            self.mp3.reserve(16 * 1024);
            if self.encoder.flush_to_vec::<FlushNoGap>(&mut self.mp3).is_ok() {
                self.out.write_all(&self.mp3).map_err(|e| e.to_string())?;
            }
        }
        let _ = self.out.sync_all();
        drop(self.out);
        let part = self.folder.join(format!("{}{PART_SUFFIX}", self.name));
        std::fs::rename(&part, self.folder.join(&self.name)).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").unwrap()
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("riars-record-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// 100 ms of a 440 Hz tone, stereo.
    fn tone() -> Vec<i16> {
        (0..4800).flat_map(|i| {
            let s = ((i as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin() * 8000.0) as i16;
            [s, s]
        })
        .collect()
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    fn is_mp3(path: &Path) -> bool {
        let bytes = std::fs::read(path).unwrap();
        bytes.len() > 1000 && bytes[0] == 0xFF && bytes[1] & 0xE0 == 0xE0
    }

    #[test]
    fn a_new_file_starts_on_the_hour_and_finished_ones_lose_part() {
        let dir = temp_dir("hours");
        let mut session = Session::default();
        for second in 50..60 {
            session.feed(&tone(), at(&format!("2027-01-15 20:59:{second}")), &dir, 128, 30, 48_000, None).unwrap();
        }
        assert_eq!(names(&dir), ["2027-01-15 20-59.mp3.part"]);
        for second in 0..10 {
            session.feed(&tone(), at(&format!("2027-01-15 21:00:0{second}")), &dir, 128, 30, 48_000, None).unwrap();
        }
        assert_eq!(names(&dir), ["2027-01-15 20-59.mp3", "2027-01-15 21-00.mp3.part"]);
        session.stop();
        assert_eq!(names(&dir), ["2027-01-15 20-59.mp3", "2027-01-15 21-00.mp3"]);
        assert!(is_mp3(&dir.join("2027-01-15 20-59.mp3")));
        assert!(is_mp3(&dir.join("2027-01-15 21-00.mp3")));
        // Started again in the same minute: a file of its own, nothing overwritten.
        session.feed(&tone(), at("2027-01-15 21:00:30"), &dir, 128, 30, 48_000, None).unwrap();
        session.stop();
        assert_eq!(names(&dir).len(), 3);
        assert!(dir.join("2027-01-15 21-00 2.mp3").is_file());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn old_recordings_go_when_a_new_hour_starts() {
        let dir = temp_dir("prune");
        std::fs::write(dir.join("2027-01-01 10-00.mp3"), b"old").unwrap();
        std::fs::write(dir.join("keep me.mp3"), b"mine").unwrap();
        let mut session = Session::default();
        session.feed(&tone(), at("2027-01-15 10:00:00"), &dir, 64, 7, 48_000, None).unwrap();
        session.stop();
        assert_eq!(names(&dir), ["2027-01-15 10-00.mp3", "keep me.mp3"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_folder_is_checked_before_each_new_file() {
        let dir = temp_dir("check");
        let mut session = Session::default();
        let refuse: FolderCheck = Arc::new(|_: &Path| Err("inside the library".to_string()));
        assert!(session.feed(&tone(), at("2027-01-15 10:00:00"), &dir, 64, 7, 48_000, Some(&refuse)).is_err());
        assert!(names(&dir).is_empty());
        assert_eq!(left_in_hour(at("2027-01-15 10:59:30")), Duration::from_secs(30));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn floats_become_stereo_whatever_the_channels() {
        let mut pcm = Vec::new();
        to_pcm(&[1.0, -1.0], &[2.0], 1, &mut pcm);
        assert_eq!(pcm, [i16::MAX, i16::MAX, -i16::MAX, -i16::MAX, i16::MAX, i16::MAX]);
        to_pcm(&[0.5, 0.0, 9.0], &[0.0, 0.5, 9.0], 3, &mut pcm);
        assert_eq!(pcm, [i16::MAX / 2, 0, 0, i16::MAX / 2]);
    }

    fn recorder(tag: &str) -> (Recorder, rtrb::Producer<f32>, PathBuf) {
        let dir = temp_dir(tag);
        let (engine, consumer) = rtrb::RingBuffer::new(48_000);
        let recorder = Recorder::new(StreamTap { consumer, sample_rate: 48_000, channels: 2 }, dir.join("settings.json"), dir.join("rec"));
        (recorder, engine, dir)
    }

    fn until(what: &str, mut done: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < end, "never: {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn off_it_empties_its_copy_and_on_it_writes_and_saves() {
        let (recorder, mut engine, dir) = recorder("thread");
        let library = MediaLibrary::open(":memory:").unwrap();
        for _ in 0..48_000 {
            let _ = engine.push(0.1);
        }
        until("the copy is emptied", || engine.slots() == 48_000);
        assert!(recorder.update(&library, |c| c.bitrate = 100).is_err());
        let info = recorder.update(&library, |c| c.enabled = true).unwrap();
        assert!(info.config.enabled && info.folder.ends_with("rec"));
        assert!(recording::load(&dir.join("settings.json")).unwrap().enabled);
        until("a file is written", || {
            for _ in 0..9_600 {
                let _ = engine.push(0.1);
            }
            std::thread::sleep(Duration::from_millis(30));
            recorder.status().bytes > 0
        });
        let status = recorder.status();
        assert!(status.recording && status.since.is_some() && status.last_error.is_none());
        let file = status.file.unwrap();
        recorder.update(&library, |c| c.enabled = false).unwrap();
        until("the file is finished", || dir.join("rec").join(&file).is_file());
        until("the status is cleared", || recorder.status() == RecordingStatus::default());
        // Closing while recording finishes the file before it returns.
        recorder.update(&library, |c| c.enabled = true).unwrap();
        until("a second file is written", || {
            for _ in 0..9_600 {
                let _ = engine.push(0.1);
            }
            std::thread::sleep(Duration::from_millis(30));
            recorder.status().bytes > 0
        });
        let second = recorder.status().file.unwrap();
        recorder.close();
        assert!(dir.join("rec").join(&second).is_file(), "{second} is finished");
        drop(recorder);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_folder_in_the_library_is_refused() {
        let (recorder, _engine, dir) = recorder("library");
        let mut library = MediaLibrary::open(":memory:").unwrap();
        library.add_folder(&dir.to_string_lossy()).unwrap();
        assert!(recorder.update(&library, |c| c.enabled = true).is_err());
        assert!(!recorder.info().config.enabled);
        // Off, it is not checked: it records nothing.
        assert!(recorder.update(&library, |c| c.keep_days = 3).is_ok());
        let _ = std::fs::remove_dir_all(dir);
    }
}
