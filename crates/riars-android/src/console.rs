//! The live console of the app (docs/android-console.md): the microphone plus up to four
//! sounds from twelve buttons, mixed in the thread that records the microphone.
//!
//! Two halves. [`Console`] is for the screen: it sends commands and reads the state, never
//! touching the audio. [`Mixer`] is owned by the recording thread: it holds the voices,
//! the fades and the limiter, and in [`Mixer::mix`] it allocates nothing, waits for
//! nothing and touches no file. Sounds are `Arc<[i16]>` (mono, 48 kHz, decoded whole
//! beforehand); a sound the mixer lets go of goes back to the screen's side through a queue,
//! so its memory is never freed in the recording thread.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

/// Buttons on the screen.
pub const SLOTS: usize = 12;
/// Sounds at the same time; one more is refused, never one taken off.
pub const MAX_VOICES: usize = 4;
/// Volume of a button, in dB.
pub const MIN_GAIN_DB: f32 = -20.0;
pub const MAX_GAIN_DB: f32 = 6.0;

/// A sound ready to play: mono, 48 kHz, 16 bits.
pub type Sound = Arc<[i16]>;

/// How long a stopped sound takes to fade out: 50 ms.
pub(crate) const STOP_FADE_SAMPLES: usize = 2_400;
const STOP_FADE: f32 = STOP_FADE_SAMPLES as f32;
const MIC_FADE: f32 = 960.0; // 20 ms
const BED_DUCK: f32 = 0.251_188_64; // −12 dB
const DUCK_ATTACK: f32 = 7_200.0; // 150 ms
const DUCK_RELEASE: f32 = 19_200.0; // 400 ms
/// Where the limiter starts to bend: −1 dBFS.
const KNEE: f32 = 0.891_250_9;
const COMMANDS: usize = 64;
/// The mixer holds at most `SLOTS + MAX_VOICES` sounds, and gets a new one only through
/// a command, each sent after the screen has emptied this queue: twice that is room enough.
const GARBAGE: usize = 2 * (COMMANDS + MAX_VOICES + SLOTS);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    /// Plays once; another touch stops it.
    Once,
    /// Starts again without a gap until touched again.
    Loop,
    /// Like `Loop`, and 12 dB lower while the microphone is open.
    Bed,
}

enum Command {
    Slot { slot: usize, sound: Option<Sound>, gain: f32, mode: Mode },
    Press(usize),
    Mic(bool),
    StopAll,
}

#[derive(Default)]
struct Shared {
    /// Bit n: button n is sounding.
    playing: AtomicU32,
    /// Touches refused because four sounds were already playing; only grows.
    refused: AtomicU32,
    mic_open: AtomicBool,
    /// Highest level sent on air since the last `status`, as bits of an f32.
    air_peak: AtomicU32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct ConsoleStatus {
    pub playing: u32,
    pub refused: u32,
    pub mic_open: bool,
    pub air_peak: f32,
}

/// The screen's half.
pub struct Console {
    commands: Mutex<rtrb::Producer<Command>>,
    garbage: Mutex<rtrb::Consumer<Sound>>,
    shared: Arc<Shared>,
}

/// The recording thread's half.
pub struct Mixer {
    commands: rtrb::Consumer<Command>,
    garbage: rtrb::Producer<Sound>,
    /// Sounds the queue had no room for yet; never grows past its first capacity.
    waiting: Vec<Sound>,
    slots: [Option<(Sound, f32, Mode)>; SLOTS],
    voices: [Option<Voice>; MAX_VOICES],
    mic_open: bool,
    mic_level: f32,
    shared: Arc<Shared>,
}

struct Voice {
    slot: usize,
    sound: Sound,
    at: usize,
    gain: f32,
    mode: Mode,
    /// 1 while playing; heads to 0 once stopped.
    fade: f32,
    stopping: bool,
    duck: f32,
}

/// A console with the microphone open and every button empty.
pub fn console() -> (Console, Mixer) {
    let (command_tx, command_rx) = rtrb::RingBuffer::new(COMMANDS);
    let (garbage_tx, garbage_rx) = rtrb::RingBuffer::new(GARBAGE);
    let shared = Arc::new(Shared { mic_open: AtomicBool::new(true), ..Shared::default() });
    let console = Console { commands: Mutex::new(command_tx), garbage: Mutex::new(garbage_rx), shared: Arc::clone(&shared) };
    let mixer = Mixer {
        commands: command_rx,
        garbage: garbage_tx,
        waiting: Vec::with_capacity(GARBAGE),
        slots: Default::default(),
        voices: Default::default(),
        mic_open: true,
        mic_level: 1.0,
        shared,
    };
    (console, mixer)
}

impl Console {
    /// Put a sound on a button (or empty it). A sound playing from it fades out.
    pub fn set_slot(&self, slot: usize, sound: Option<Sound>, gain_db: f32, mode: Mode) -> Result<(), String> {
        if slot >= SLOTS {
            return Err(format!("There are only {SLOTS} buttons"));
        }
        if !(MIN_GAIN_DB..=MAX_GAIN_DB).contains(&gain_db) {
            return Err(format!("The volume must be {MIN_GAIN_DB} to {MAX_GAIN_DB} dB"));
        }
        if sound.as_ref().is_some_and(|s| s.is_empty()) {
            return Err("The sound is empty".to_string());
        }
        self.send(Command::Slot { slot, sound, gain: 10f32.powf(gain_db / 20.0), mode })
    }

    /// A touch on a button: starts its sound, or stops it if it is playing.
    pub fn press(&self, slot: usize) -> Result<(), String> {
        if slot >= SLOTS {
            return Err(format!("There are only {SLOTS} buttons"));
        }
        self.send(Command::Press(slot))
    }

    pub fn set_mic(&self, open: bool) -> Result<(), String> {
        self.send(Command::Mic(open))?;
        self.shared.mic_open.store(open, Ordering::Relaxed);
        Ok(())
    }

    pub fn stop_all(&self) -> Result<(), String> {
        self.send(Command::StopAll)
    }

    pub fn status(&self) -> ConsoleStatus {
        self.collect();
        ConsoleStatus {
            playing: self.shared.playing.load(Ordering::Relaxed),
            refused: self.shared.refused.load(Ordering::Relaxed),
            mic_open: self.shared.mic_open.load(Ordering::Relaxed),
            air_peak: f32::from_bits(self.shared.air_peak.swap(0, Ordering::Relaxed)),
        }
    }

    fn send(&self, command: Command) -> Result<(), String> {
        self.collect();
        let mut commands = self.commands.lock().unwrap_or_else(|e| e.into_inner());
        commands.push(command).map_err(|_| "Too many touches at once: try again".to_string())
    }

    /// Free here what the mixer let go of.
    fn collect(&self) {
        let mut garbage = self.garbage.lock().unwrap_or_else(|e| e.into_inner());
        while garbage.pop().is_ok() {}
    }
}

impl Mixer {
    /// Mix one block: `mic` in, the same length out to `air` (microphone and sounds) and
    /// to `monitor` (the sounds only, for the DJ's headphones). Real-time safe.
    pub fn mix(&mut self, mic: &[i16], air: &mut [f32], monitor: &mut [f32]) {
        debug_assert!(air.len() == mic.len() && monitor.len() == mic.len());
        self.retry_garbage();
        // A bounded number per block, so a busy screen cannot make one block run long.
        for _ in 0..COMMANDS {
            let Ok(command) = self.commands.pop() else { break };
            self.apply(command);
        }
        let mic_step = 1.0 / MIC_FADE;
        let mic_target = if self.mic_open { 1.0 } else { 0.0 };
        let duck_target = if self.mic_open { BED_DUCK } else { 1.0 };
        let mut peak = 0f32;
        for ((m, a), o) in mic.iter().zip(air.iter_mut()).zip(monitor.iter_mut()) {
            self.mic_level += (mic_target - self.mic_level).clamp(-mic_step, mic_step);
            let mut sounds = 0f32;
            for voice in self.voices.iter_mut().flatten() {
                if voice.at >= voice.sound.len() {
                    if voice.mode == Mode::Once {
                        continue;
                    }
                    voice.at = 0;
                }
                if voice.mode == Mode::Bed {
                    let step = if duck_target < voice.duck { 1.0 / DUCK_ATTACK } else { 1.0 / DUCK_RELEASE };
                    voice.duck += (duck_target - voice.duck).clamp(-step, step);
                }
                if voice.stopping {
                    voice.fade = (voice.fade - 1.0 / STOP_FADE).max(0.0);
                }
                sounds += f32::from(voice.sound[voice.at]) / 32_768.0 * voice.gain * voice.fade * voice.duck;
                voice.at += 1;
            }
            let out = limit(f32::from(*m) / 32_768.0 * self.mic_level + sounds);
            peak = peak.max(out.abs());
            *a = out;
            *o = limit(sounds);
        }
        self.shared.air_peak.fetch_max(peak.to_bits(), Ordering::Relaxed);
        // Voices that ended or faded out.
        for index in 0..MAX_VOICES {
            let done = self.voices[index]
                .as_ref()
                .is_some_and(|v| (v.mode == Mode::Once && v.at >= v.sound.len()) || (v.stopping && v.fade <= 0.0));
            if done {
                if let Some(voice) = self.voices[index].take() {
                    self.bury(voice.sound);
                }
            }
        }
        let playing = self.voices.iter().flatten().filter(|v| !v.stopping).fold(0u32, |bits, v| bits | 1 << v.slot);
        self.shared.playing.store(playing, Ordering::Relaxed);
    }

    fn apply(&mut self, command: Command) {
        match command {
            Command::Slot { slot, sound, gain, mode } => {
                for voice in self.voices.iter_mut().flatten().filter(|v| v.slot == slot) {
                    voice.stopping = true;
                }
                let old = std::mem::replace(&mut self.slots[slot], sound.map(|s| (s, gain, mode)));
                if let Some((sound, _, _)) = old {
                    self.bury(sound);
                }
            }
            Command::Press(slot) => {
                if let Some(voice) = self.voices.iter_mut().flatten().find(|v| v.slot == slot && !v.stopping) {
                    voice.stopping = true;
                    return;
                }
                let Some((sound, gain, mode)) = &self.slots[slot] else { return };
                match self.voices.iter_mut().find(|v| v.is_none()) {
                    Some(free) => {
                        // A bed started under an open microphone starts low, not loud.
                        let duck = if *mode == Mode::Bed && self.mic_open { BED_DUCK } else { 1.0 };
                        *free = Some(Voice {
                            slot,
                            sound: Arc::clone(sound),
                            at: 0,
                            gain: *gain,
                            mode: *mode,
                            fade: 1.0,
                            stopping: false,
                            duck,
                        });
                    }
                    None => {
                        self.shared.refused.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
            Command::Mic(open) => self.mic_open = open,
            Command::StopAll => {
                for voice in self.voices.iter_mut().flatten() {
                    voice.stopping = true;
                }
            }
        }
    }

    /// Hand a sound back to be freed outside this thread.
    fn bury(&mut self, sound: Sound) {
        if let Err(rtrb::PushError::Full(sound)) = self.garbage.push(sound) {
            if self.waiting.len() < self.waiting.capacity() {
                self.waiting.push(sound);
            }
            // Never reached: commands and voices bound what can be let go of at once.
            // Dropping here would only free memory in this thread, not lose anything.
        }
    }

    fn retry_garbage(&mut self) {
        while let Some(sound) = self.waiting.pop() {
            if let Err(rtrb::PushError::Full(sound)) = self.garbage.push(sound) {
                self.waiting.push(sound);
                break;
            }
        }
    }
}

/// Soft limiter: untouched up to −1 dBFS, never past full scale. Not a number is silence.
pub(crate) fn limit(x: f32) -> f32 {
    if !x.is_finite() {
        return 0.0;
    }
    let a = x.abs();
    if a <= KNEE {
        return x;
    }
    let room = 1.0 - KNEE;
    (KNEE + room * ((a - KNEE) / room).tanh()).min(1.0).copysign(x)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;

    /// Counts the allocations of the thread that asks, to prove `mix` makes none.
    struct Counting;
    thread_local! {
        static WATCH: Cell<bool> = const { Cell::new(false) };
        static ALLOCATED: Cell<usize> = const { Cell::new(0) };
    }
    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            if WATCH.with(Cell::get) {
                ALLOCATED.with(|n| n.set(n.get() + 1));
            }
            // SAFETY: the same layout, handed on to the system allocator.
            unsafe { System.alloc(layout) }
        }
        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            if WATCH.with(Cell::get) {
                ALLOCATED.with(|n| n.set(n.get() + 1));
            }
            // SAFETY: allocated above with this layout.
            unsafe { System.dealloc(ptr, layout) }
        }
    }
    #[global_allocator]
    static ALLOCATOR: Counting = Counting;

    fn sound(len: usize, value: impl Fn(usize) -> i16) -> Sound {
        (0..len).map(value).collect::<Vec<_>>().into()
    }

    /// Mix `frames` of `mic` (a constant) in blocks of `block`; air and monitor.
    fn run(mixer: &mut Mixer, frames: usize, block: usize, mic: i16) -> (Vec<f32>, Vec<f32>) {
        let (mut air, mut monitor) = (Vec::new(), Vec::new());
        let input = vec![mic; block];
        let (mut a, mut m) = (vec![0.0; block], vec![0.0; block]);
        let mut left = frames;
        while left > 0 {
            let n = left.min(block);
            mixer.mix(&input[..n], &mut a[..n], &mut m[..n]);
            air.extend_from_slice(&a[..n]);
            monitor.extend_from_slice(&m[..n]);
            left -= n;
        }
        (air, monitor)
    }

    #[test]
    fn with_nothing_playing_the_microphone_goes_on_air_as_it_is() {
        let (_console, mut mixer) = console();
        let (air, monitor) = run(&mut mixer, 2_000, 960, 16_384);
        assert!(air.iter().all(|&s| s == 0.5));
        assert!(monitor.iter().all(|&s| s == 0.0));
    }

    #[test]
    fn a_loop_starts_again_without_a_gap() {
        let (console, mut mixer) = console();
        let pattern = sound(100, |n| (n as i16 + 1) * 100);
        console.set_slot(0, Some(Arc::clone(&pattern)), 0.0, Mode::Loop).unwrap();
        console.press(0).unwrap();
        let (air, monitor) = run(&mut mixer, 1_000, 37, 0);
        for (n, (&a, &m)) in air.iter().zip(&monitor).enumerate() {
            let want = f32::from(pattern[n % 100]) / 32_768.0;
            assert!((a - want).abs() < 1e-6 && (m - want).abs() < 1e-6, "sample {n}: {a} {m} {want}");
        }
        assert_eq!(console.status().playing, 1);
    }

    #[test]
    fn once_plays_to_the_end_and_a_second_touch_fades_out() {
        let (console, mut mixer) = console();
        console.set_slot(3, Some(sound(500, |_| 10_000)), 0.0, Mode::Once).unwrap();
        console.press(3).unwrap();
        let (air, _) = run(&mut mixer, 1_000, 960, 0);
        assert!(air[..500].iter().all(|&s| s > 0.3) && air[500..].iter().all(|&s| s == 0.0));
        assert_eq!(console.status().playing, 0);

        console.set_slot(4, Some(sound(48_000, |_| 10_000)), 0.0, Mode::Once).unwrap();
        console.press(4).unwrap();
        run(&mut mixer, 960, 960, 0);
        console.press(4).unwrap();
        let (air, _) = run(&mut mixer, 4_800, 960, 0);
        assert!(air[0] > 0.29 && air[1_200] < air[0] * 0.6, "a fade, not a cut");
        assert!(air[2_400..].iter().all(|&s| s == 0.0), "gone after 50 ms");
        assert_eq!(console.status().playing, 0);
    }

    #[test]
    fn a_bed_goes_down_12_db_while_the_microphone_is_open() {
        let (console, mut mixer) = console();
        console.set_mic(false).unwrap();
        console.set_slot(0, Some(sound(1_000, |_| 16_384)), 0.0, Mode::Bed).unwrap();
        console.press(0).unwrap();
        let (closed, _) = run(&mut mixer, 2_000, 960, 0);
        assert!((closed[1_999] - 0.5).abs() < 1e-6);
        console.set_mic(true).unwrap();
        let (open, _) = run(&mut mixer, 9_600, 960, 0);
        assert!((open[9_599] - 0.5 * BED_DUCK).abs() < 1e-4, "{}", open[9_599]);
        assert!(open[1_000] > open[9_599], "it slides down, it does not jump");
        console.set_mic(false).unwrap();
        let (back, _) = run(&mut mixer, 24_000, 960, 0);
        assert!((back[23_999] - 0.5).abs() < 1e-4);
    }

    #[test]
    fn a_fifth_sound_is_refused_and_none_is_taken_off() {
        let (console, mut mixer) = console();
        for slot in 0..5 {
            console.set_slot(slot, Some(sound(10_000, |_| 1_000)), 0.0, Mode::Loop).unwrap();
            console.press(slot).unwrap();
        }
        run(&mut mixer, 960, 960, 0);
        let status = console.status();
        assert_eq!((status.playing, status.refused), (0b1111, 1));
    }

    #[test]
    fn nothing_goes_past_full_scale_and_the_monitor_never_has_the_microphone() {
        let (console, mut mixer) = console();
        for slot in 0..4 {
            console.set_slot(slot, Some(sound(5_000, |n| if n % 2 == 0 { i16::MAX } else { i16::MIN })), 6.0, Mode::Loop).unwrap();
            console.press(slot).unwrap();
        }
        let (air, monitor) = run(&mut mixer, 5_000, 960, i16::MAX);
        assert!(air.iter().chain(&monitor).all(|s| s.abs() <= 1.0));
        assert!(air.iter().any(|s| s.abs() > 0.99));
        console.stop_all().unwrap();
        run(&mut mixer, 4_800, 960, 0);
        let (air, monitor) = run(&mut mixer, 960, 960, 16_384);
        assert!(air.iter().all(|&s| s == 0.5) && monitor.iter().all(|&s| s == 0.0));
        assert_eq!(limit(f32::NAN), 0.0);
        assert_eq!(limit(0.5), 0.5);
        assert!(limit(100.0) <= 1.0 && limit(-100.0) >= -1.0);
    }

    #[test]
    fn a_closed_microphone_fades_out_and_buttons_go_on() {
        let (console, mut mixer) = console();
        console.set_slot(0, Some(sound(100, |_| 3_277)), 0.0, Mode::Loop).unwrap();
        console.press(0).unwrap();
        console.set_mic(false).unwrap();
        let (air, _) = run(&mut mixer, 2_000, 960, 16_384);
        assert!(air[0] > 0.5 && air[480] < air[0], "fades over 20 ms");
        assert!(air[1_000..].iter().all(|&s| (s - 0.1).abs() < 1e-3), "only the button");
        assert!(!console.status().mic_open);
    }

    #[test]
    fn sounds_are_freed_by_the_screen_never_by_the_mixer() {
        let (console, mut mixer) = console();
        let first = sound(100, |_| 1);
        console.set_slot(0, Some(Arc::clone(&first)), 0.0, Mode::Loop).unwrap();
        console.press(0).unwrap();
        run(&mut mixer, 960, 960, 0);
        assert_eq!(Arc::strong_count(&first), 3, "the test, the button and the voice");
        console.set_slot(0, None, 0.0, Mode::Loop).unwrap();
        run(&mut mixer, 4_800, 960, 0);
        assert_eq!(Arc::strong_count(&first), 3, "still queued for the screen");
        console.status();
        assert_eq!(Arc::strong_count(&first), 1);
    }

    #[test]
    fn mixing_allocates_and_frees_nothing() {
        let (console, mut mixer) = console();
        for slot in 0..SLOTS {
            console.set_slot(slot, Some(sound(300, |n| n as i16)), 0.0, Mode::Once).unwrap();
        }
        let (mic, mut air, mut monitor) = ([100i16; 960], [0f32; 960], [0f32; 960]);
        for round in 0..20 {
            console.press(round % SLOTS).unwrap();
            if round == 10 {
                console.set_slot(0, None, 0.0, Mode::Once).unwrap();
                console.set_mic(false).unwrap();
            }
            WATCH.with(|w| w.set(true));
            mixer.mix(&mic, &mut air, &mut monitor);
            WATCH.with(|w| w.set(false));
        }
        assert_eq!(ALLOCATED.with(Cell::get), 0);
    }

    #[test]
    fn bad_buttons_and_volumes_are_refused() {
        let (console, _mixer) = console();
        assert!(console.set_slot(SLOTS, None, 0.0, Mode::Once).is_err());
        assert!(console.set_slot(0, None, 6.5, Mode::Once).is_err());
        assert!(console.set_slot(0, None, -21.0, Mode::Once).is_err());
        assert!(console.set_slot(0, Some(Vec::<i16>::new().into()), 0.0, Mode::Once).is_err());
        assert!(console.press(SLOTS).is_err());
        assert!(console.set_slot(0, None, f32::NAN, Mode::Once).is_err());
    }
}
