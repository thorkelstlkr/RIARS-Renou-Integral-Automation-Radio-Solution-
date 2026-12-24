//! A remote DJ on air: audio that arrives over the network takes the place of the music.
//!
//! riars-core has no network. Whoever receives the audio (riars-stream) decodes it on its
//! own thread and writes it into a lock-free ring with a `DjWriter`; the `DjFeed` at the
//! other end is read in the output callback. The engine decides when the DJ is on air
//! (`AudioEngine::poll`). In the callback there are no locks, no allocation and no I/O.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crossbeam_channel::Sender;
use serde::{Deserialize, Serialize};

/// How much audio a feed keeps waiting, which is how late the DJ is heard.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reserve {
    /// What the feed aims for. It absorbs the hiccups of the network.
    target_secs: f64,
    /// Playback starts (again) once this much waits.
    prime_secs: f64,
    /// Above this the oldest audio is dropped, down to the target.
    max_secs: f64,
}

impl Reserve {
    /// MP3 or Ogg over TCP, which stalls and then catches up.
    pub const STREAM: Self = Self { target_secs: 1.5, prime_secs: 1.0, max_secs: 4.0 };
    /// The low-latency link (docs/udp-dj.md): the frames come already in order, every
    /// 20 ms, and a late one is given up after 60 ms.
    pub const LINK: Self = Self { target_secs: 0.12, prime_secs: 0.08, max_secs: 0.4 };
    // Only these two: `render` needs 0 < prime <= target < max.
}
const RING_SECS: usize = 10;
/// The DJ's clock and ours never run at the same speed: the feed is read up to this much
/// faster or slower to keep the buffer at its target (0.3% is not heard).
const MAX_DRIFT: f64 = 0.003;
/// Below this linear level (-50 dBFS) the DJ is sending silence.
const SILENCE_LEVEL: f32 = 0.00316;
/// Fade between the music and the DJ.
pub(crate) const DJ_FADE_MS: f64 = 1500.0;
/// Fade at the edges of a gap, so it does not click.
const EDGE_MS: f64 = 5.0;

/// The return: what goes on air without the DJ (mix-minus), mono, at most this long
/// waiting for the thread that sends it. More is dropped.
const RETURN_SAMPLES: usize = 96_000;

/// A ring for audio at `rate`: the network side writes, the output callback reads.
pub fn dj_feed(rate: u32) -> (DjWriter, Box<DjFeed>) {
    dj_feed_with(rate, Reserve::STREAM)
}

/// As `dj_feed`, keeping `reserve` waiting.
pub fn dj_feed_with(rate: u32, reserve: Reserve) -> (DjWriter, Box<DjFeed>) {
    let rate = rate.clamp(8_000, 192_000);
    let (producer, consumer) = rtrb::RingBuffer::new(rate as usize * 2 * RING_SECS);
    let feed = DjFeed {
        consumer,
        rate: f64::from(rate),
        reserve,
        history: [[0.0; 2]; 4],
        pos: 0.0,
        primed: false,
        edge: 0.0,
        waiting_avg: 0.0,
        ret: None,
    };
    (DjWriter { producer }, Box::new(feed))
}

/// As `dj_feed_with`, and the callback also hands back the return: everything on air
/// except this DJ, for them to hear (docs/udp-dj.md).
pub fn dj_feed_with_return(rate: u32, reserve: Reserve) -> (DjWriter, Box<DjFeed>, ReturnReader) {
    let (writer, mut feed) = dj_feed_with(rate, reserve);
    let (producer, consumer) = rtrb::RingBuffer::new(RETURN_SAMPLES);
    let rate = Arc::new(AtomicU32::new(0));
    feed.ret = Some(ReturnTap { producer, rate: Arc::clone(&rate) });
    (writer, feed, ReturnReader { consumer, rate })
}

struct ReturnTap {
    producer: rtrb::Producer<f32>,
    /// The output rate, written by the callback.
    rate: Arc<AtomicU32>,
}

/// The return, for the thread that sends it to the DJ: mono at the output rate. Once the
/// feed is gone (the DJ left) nothing more comes.
pub struct ReturnReader {
    consumer: rtrb::Consumer<f32>,
    rate: Arc<AtomicU32>,
}

impl ReturnReader {
    /// The output rate, or 0 before the first sound.
    pub fn rate(&self) -> u32 {
        self.rate.load(Ordering::Relaxed)
    }

    /// Move what waits to the end of `out`.
    pub fn read(&mut self, out: &mut Vec<f32>) {
        if let Ok(chunk) = self.consumer.read_chunk(self.consumer.slots()) {
            let (a, b) = chunk.as_slices();
            out.extend_from_slice(a);
            out.extend_from_slice(b);
            chunk.commit_all();
        }
    }
}

/// The end of the ring for the thread that receives the DJ.
pub struct DjWriter {
    producer: rtrb::Producer<f32>,
}

impl DjWriter {
    /// Add a stereo frame. What does not fit is dropped: this never waits.
    pub fn write(&mut self, left: f32, right: f32) {
        if self.producer.slots() >= 2 {
            let clean = |x: f32| if x.is_finite() { x.clamp(-1.0, 1.0) } else { 0.0 };
            let _ = self.producer.push(clean(left));
            let _ = self.producer.push(clean(right));
        }
    }
}

/// The end of the ring read by the output callback.
pub struct DjFeed {
    consumer: rtrb::Consumer<f32>,
    rate: f64,
    reserve: Reserve,
    /// The last four frames: the output lies between the two in the middle.
    history: [[f32; 2]; 4],
    pos: f64,
    /// Enough audio waits to play; false again when the ring runs dry.
    primed: bool,
    edge: f32,
    /// Smoothed frames waiting in the ring.
    waiting_avg: f64,
    /// Only for a DJ that hears the return.
    ret: Option<ReturnTap>,
}

/// What the callback tells the engine about the DJ, and the engine's answer.
pub(crate) struct DjControls {
    /// The engine wants the DJ on air.
    pub on: AtomicBool,
    /// The fade is over and only the DJ is heard: the music stands still.
    pub alone: AtomicBool,
    /// Output frames since the feed last had audio, and since that audio was not silence.
    dry_frames: AtomicU64,
    silent_frames: AtomicU64,
    peak_bits: AtomicU32,
    buffered_ms: AtomicU32,
    /// Times the ring ran dry or had to drop audio.
    pub gaps: AtomicU32,
}

impl DjControls {
    pub fn new() -> Self {
        Self {
            on: AtomicBool::new(false),
            alone: AtomicBool::new(false),
            dry_frames: AtomicU64::new(u64::MAX / 2),
            silent_frames: AtomicU64::new(u64::MAX / 2),
            peak_bits: AtomicU32::new(0),
            buffered_ms: AtomicU32::new(0),
            gaps: AtomicU32::new(0),
        }
    }

    /// Nothing heard yet, as at the start.
    pub fn forget(&self) {
        self.dry_frames.store(u64::MAX / 2, Ordering::Relaxed);
        self.silent_frames.store(u64::MAX / 2, Ordering::Relaxed);
    }

    pub fn dry_secs(&self, out_rate: u32) -> u64 {
        self.dry_frames.load(Ordering::Relaxed) / u64::from(out_rate.max(1))
    }

    pub fn silent_secs(&self, out_rate: u32) -> u64 {
        self.silent_frames.load(Ordering::Relaxed) / u64::from(out_rate.max(1))
    }

    pub fn buffered_ms(&self) -> u32 {
        self.buffered_ms.load(Ordering::Relaxed)
    }

    /// Loudest level since the previous call.
    pub fn take_level(&self) -> f32 {
        f32::from_bits(self.peak_bits.swap(0, Ordering::Relaxed))
    }
}

impl DjFeed {
    pub(crate) fn wants_return(&self) -> bool {
        self.ret.is_some()
    }

    /// Hand `frames` mono frames of the return to its thread. Real-time safe: what does
    /// not fit is dropped.
    pub(crate) fn push_return(&mut self, out_rate: f64, frames: usize, mut sample: impl FnMut(usize) -> f32) {
        let Some(ret) = self.ret.as_mut() else { return };
        ret.rate.store(out_rate as u32, Ordering::Relaxed);
        let free = ret.producer.slots().min(frames);
        if let Ok(chunk) = ret.producer.write_chunk_uninit(free) {
            // `fill_from_iter` writes and commits only the slots it fills.
            chunk.fill_from_iter((0..free).map(|i| {
                let x = sample(i);
                if x.is_finite() { x.clamp(-1.0, 1.0) } else { 0.0 }
            }));
        }
    }

    /// Fill `out` (stereo, interleaved) with the DJ at the output rate. It runs off air
    /// too, so the engine knows whether there is sound. Real-time safe.
    pub(crate) fn render(&mut self, out: &mut [f32], out_rate: f64, controls: &DjControls) {
        let frames = (out.len() / 2) as u64;
        let waiting = self.consumer.slots() / 2;
        let Reserve { target_secs, prime_secs, max_secs } = self.reserve;
        if waiting as f64 > max_secs * self.rate {
            let surplus = waiting - (target_secs * self.rate) as usize;
            if let Ok(chunk) = self.consumer.read_chunk(surplus * 2) {
                chunk.commit_all();
            }
            self.waiting_avg = target_secs * self.rate;
            controls.gaps.fetch_add(1, Ordering::Relaxed);
        }
        let waiting = (self.consumer.slots() / 2) as f64;
        if !self.primed && waiting >= prime_secs * self.rate {
            self.primed = true;
            self.waiting_avg = waiting;
        }
        let smooth = (frames as f64 / out_rate / 2.0).min(1.0); // about two seconds
        self.waiting_avg += (waiting - self.waiting_avg) * smooth;
        let target = target_secs * self.rate;
        let drift = ((self.waiting_avg - target) / target).clamp(-1.0, 1.0) * MAX_DRIFT;
        let step = self.rate / out_rate * (1.0 + drift);
        let edge_step = (1000.0 / (EDGE_MS * out_rate)) as f32;

        let mut peak = 0.0f32;
        for frame in out.chunks_mut(2) {
            self.pos += step;
            while self.pos >= 1.0 && self.primed {
                self.pos -= 1.0;
                // Both sides or neither, or left and right would swap from here on.
                let next = if self.consumer.slots() >= 2 { self.consumer.pop().ok().zip(self.consumer.pop().ok()) } else { None };
                match next {
                    Some((left, right)) => {
                        self.history.copy_within(1.., 0);
                        self.history[3] = [left, right];
                    }
                    None => {
                        self.primed = false;
                        controls.gaps.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
            if !self.primed {
                self.pos = self.pos.min(1.0); // the last frame, fading out
            }
            let edge_target = if self.primed { 1.0 } else { 0.0 };
            self.edge += (edge_target - self.edge).clamp(-edge_step, edge_step);
            let t = self.pos as f32;
            for (side, value) in frame.iter_mut().enumerate() {
                let [a, b, c, d] = [0, 1, 2, 3].map(|i| self.history[i][side]);
                *value = hermite(a, b, c, d, t) * self.edge;
                peak = peak.max(value.abs());
            }
        }
        if self.primed {
            controls.dry_frames.store(0, Ordering::Relaxed);
        } else {
            controls.dry_frames.fetch_add(frames, Ordering::Relaxed);
        }
        if peak >= SILENCE_LEVEL {
            controls.silent_frames.store(0, Ordering::Relaxed);
        } else {
            controls.silent_frames.fetch_add(frames, Ordering::Relaxed);
        }
        controls.peak_bits.fetch_max(peak.to_bits(), Ordering::Relaxed);
        controls.buffered_ms.store((waiting / self.rate * 1000.0) as u32, Ordering::Relaxed);
    }
}

/// The curve through `b` and `c` at `t` (0 to 1), with `a` before and `d` after.
#[inline]
fn hermite(a: f32, b: f32, c: f32, d: f32, t: f32) -> f32 {
    let c1 = 0.5 * (c - a);
    let c2 = a - 2.5 * b + 2.0 * c - 0.5 * d;
    let c3 = 0.5 * (d - a) + 1.5 * (b - c);
    ((c3 * t + c2) * t + c1) * t + b
}

/// When the DJ goes on and off air.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DjRules {
    /// Shown when the DJ sends no titles, and written in the log.
    pub name: String,
    /// Seconds without audio before the music returns.
    pub return_secs: u32,
    /// Seconds of silence (audio arrives, but nothing is heard) before the music returns.
    pub silence_secs: u32,
}

impl Default for DjRules {
    fn default() -> Self {
        Self { name: "DJ".to_string(), return_secs: 5, silence_secs: 8 }
    }
}

impl DjRules {
    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() || self.name.chars().count() > 100 || self.name.chars().any(char::is_control) {
            return Err("name must have 1 to 100 characters".to_string());
        }
        if !(1..=60).contains(&self.return_secs) {
            return Err("return_secs must be 1 to 60".to_string());
        }
        if !(5..=600).contains(&self.silence_secs) {
            return Err("silence_secs must be 5 to 600".to_string());
        }
        Ok(())
    }
}

/// The way from the receiving thread to the engine (`AudioEngine::dj_link`). The engine
/// takes what is left here on its next `poll`, so receiving never waits for the engine.
#[derive(Clone)]
pub struct DjLink {
    pub(crate) feeds: Sender<Option<Box<DjFeed>>>,
    pub(crate) title: Arc<Mutex<String>>,
    pub(crate) rules: Arc<Mutex<DjRules>>,
}

impl DjLink {
    /// A DJ connected: read them from `feed`. `None` when nobody is expected any more.
    pub fn set_feed(&self, feed: Option<Box<DjFeed>>) {
        // Full only if the engine is not polled; then nothing plays either.
        if self.feeds.try_send(feed).is_err() {
            log::warn!("The engine did not take the DJ's audio");
        }
    }

    pub(crate) fn title(&self) -> String {
        self.title.lock().map(|t| t.clone()).unwrap_or_default()
    }

    pub fn set_title(&self, title: &str) {
        if let Ok(mut current) = self.title.lock() {
            *current = title.to_string();
        }
    }

    pub fn set_rules(&self, rules: DjRules) {
        if let Ok(mut current) = self.rules.lock() {
            *current = rules;
        }
    }
}

/// The remote DJ as the screens show it.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct DjStatus {
    /// On air now.
    pub live: bool,
    /// The operator gave the air back to the station; the DJ stays connected.
    pub held_back: bool,
    pub title: String,
    pub since: Option<chrono::NaiveDateTime>,
    /// Audio waiting, in milliseconds.
    pub buffered_ms: u32,
    /// Loudest level since the previous read (linear, 1 = full scale).
    pub level: f32,
    pub gaps: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 8_000;

    fn run(feed: &mut DjFeed, controls: &DjControls, secs: f64, out_rate: f64) -> Vec<f32> {
        let mut all = Vec::new();
        for _ in 0..(secs * 100.0) as usize {
            let mut block = vec![0.0; (out_rate / 100.0) as usize * 2];
            feed.render(&mut block, out_rate, controls);
            all.extend(block);
        }
        all
    }

    #[test]
    fn waits_for_a_reserve_plays_and_goes_quiet_when_it_runs_dry() {
        let controls = DjControls::new();
        let (mut writer, mut feed) = dj_feed(RATE);
        let fill = |writer: &mut DjWriter, secs: f64| (0..(secs * f64::from(RATE)) as usize).for_each(|_| writer.write(0.5, -0.25));
        fill(&mut writer, 0.5);
        assert!(run(&mut feed, &controls, 0.5, 48_000.0).iter().all(|s| *s == 0.0));
        assert!(controls.dry_secs(48_000) > 5);
        fill(&mut writer, 1.0);
        let heard = run(&mut feed, &controls, 1.0, 48_000.0);
        let end = &heard[heard.len() - 2..];
        assert!((end[0] - 0.5).abs() < 1e-3 && (end[1] + 0.25).abs() < 1e-3, "{end:?}");
        assert_eq!((controls.dry_secs(48_000), controls.silent_secs(48_000)), (0, 0));
        let heard = run(&mut feed, &controls, 4.0, 48_000.0);
        assert_eq!(heard[heard.len() - 1], 0.0);
        assert!(controls.dry_secs(48_000) >= 1 && controls.gaps.load(Ordering::Relaxed) == 1);
    }

    #[test]
    fn follows_a_clock_that_runs_faster_or_slower_without_gaps() {
        for drift in [0.999, 1.001] {
            let controls = DjControls::new();
            let (mut writer, mut feed) = dj_feed(RATE);
            (0..3 * RATE).for_each(|_| writer.write(0.5, 0.5));
            let mut owed = 0.0;
            let mut block = [0.0; 160];
            // Fifty minutes: without following, three seconds of difference.
            for _ in 0..300_000 {
                owed += 80.0 * drift;
                while owed >= 1.0 {
                    writer.write(0.5, 0.5);
                    owed -= 1.0;
                }
                feed.render(&mut block, f64::from(RATE), &controls);
            }
            assert_eq!(controls.gaps.load(Ordering::Relaxed), 0, "{drift}");
            assert!((700..2_300).contains(&controls.buffered_ms()), "{drift}: {}", controls.buffered_ms());
        }
    }

    #[test]
    fn the_link_reserve_is_short_and_takes_frames_of_20_ms_without_gaps() {
        for drift in [0.999, 1.001] {
            let controls = DjControls::new();
            let (mut writer, mut feed) = dj_feed_with(RATE, Reserve::LINK);
            let mut block = [0.0; 160];
            let mut owed = 0.0;
            // 20 ms frames arrive at once; the output takes 10 ms at a time.
            for tick in 0..60_000 {
                if tick % 2 == 0 {
                    owed += 160.0 * drift;
                    while owed >= 1.0 {
                        writer.write(0.5, 0.5);
                        owed -= 1.0;
                    }
                }
                feed.render(&mut block, f64::from(RATE), &controls);
            }
            assert_eq!(controls.gaps.load(Ordering::Relaxed), 0, "{drift}");
            assert!((60..250).contains(&controls.buffered_ms()), "{drift}: {}", controls.buffered_ms());
        }
    }

    #[test]
    fn a_burst_is_cut_down_and_bad_samples_are_cleaned() {
        let controls = DjControls::new();
        let (mut writer, mut feed) = dj_feed(RATE);
        (0..20 * RATE).for_each(|_| writer.write(f32::NAN, 9.0));
        let heard = run(&mut feed, &controls, 0.5, f64::from(RATE));
        assert!(controls.buffered_ms() <= 1_600, "{}", controls.buffered_ms());
        let end = &heard[heard.len() - 2..];
        assert_eq!(end, [0.0, 1.0]);
    }

    #[test]
    fn rules_are_checked() {
        assert!(DjRules::default().validate().is_ok());
        for rules in [
            DjRules { name: " ".into(), ..Default::default() },
            DjRules { return_secs: 0, ..Default::default() },
            DjRules { silence_secs: 1, ..Default::default() },
        ] {
            assert!(rules.validate().is_err());
        }
    }
}
