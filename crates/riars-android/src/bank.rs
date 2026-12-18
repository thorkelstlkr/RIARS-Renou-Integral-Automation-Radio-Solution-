//! The twelve buttons of the console and their sounds on disk (docs/android-console.md).
//!
//! A sound the DJ picks is copied into `sounds/` in the app's private folder under a
//! generated name, decoded whole (mono, 48 kHz, 16 bits) and handed to the mixer. The
//! settings, in `riars_dj_console.json`, name only that generated file, and every name read
//! back is checked before it is joined to the folder, so the file can never point outside
//! it. Decoding takes seconds: every call here is for a background thread of the app, never
//! for the recording thread.

use std::collections::hash_map::RandomState;
use std::fs::{self, File, OpenOptions};
use std::hash::{BuildHasher, Hasher};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use riars_core::audio::decode::decode_mono;
use serde::{Deserialize, Serialize};

use crate::console::{Console, Mode, Sound, MAX_GAIN_DB, MIN_GAIN_DB, SLOTS};
use crate::SAMPLE_RATE;

pub const CONSOLE_FILE: &str = "riars_dj_console.json";
const SOUNDS: &str = "sounds";
/// A copied file, before decoding.
pub const MAX_FILE_BYTES: u64 = 100 * 1024 * 1024;
const MAX_SOUND_FRAMES: usize = 5 * 60 * SAMPLE_RATE as usize;
const MAX_TOTAL_FRAMES: usize = 20 * 60 * SAMPLE_RATE as usize;
/// The settings file is small; anything bigger is not ours.
const MAX_SETTINGS_BYTES: u64 = 64 * 1024;
const MAX_NAME: usize = 40;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Button {
    pub slot: usize,
    pub name: String,
    /// `#rrggbb`.
    pub color: String,
    pub gain_db: f32,
    pub mode: Mode,
    /// The generated name of the copy in `sounds/`.
    pub file: String,
}

#[derive(Default, Serialize, Deserialize)]
struct Settings {
    buttons: Vec<Button>,
}

/// How a button looks and plays; the sound comes apart.
#[derive(Debug, Clone, Deserialize)]
pub struct Look {
    pub name: String,
    pub color: String,
    pub gain_db: f32,
    pub mode: Mode,
}

pub struct Bank {
    dir: PathBuf,
    state: Mutex<State>,
    /// Bytes of a copy, frames of one sound and of all of them.
    limits: (u64, usize, usize),
}

#[derive(Default)]
struct State {
    buttons: [Option<(Button, Sound)>; SLOTS],
}

impl State {
    fn frames_without(&self, slot: usize) -> usize {
        self.buttons.iter().enumerate().filter(|(n, _)| *n != slot).flat_map(|(_, b)| b).map(|(_, s)| s.len()).sum()
    }

    fn list(&self) -> Vec<Button> {
        self.buttons.iter().flatten().map(|(b, _)| b.clone()).collect()
    }
}

impl Bank {
    /// `dir` is the app's private folder.
    pub fn new(dir: &Path) -> Self {
        Self { dir: dir.to_path_buf(), state: Mutex::new(State::default()), limits: (MAX_FILE_BYTES, MAX_SOUND_FRAMES, MAX_TOTAL_FRAMES) }
    }

    fn sounds(&self) -> PathBuf {
        self.dir.join(SOUNDS)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn buttons(&self) -> Vec<Button> {
        self.lock().list()
    }

    /// Read the settings, decode every sound and hand them to the mixer. A button whose
    /// sound is missing or unreadable is left empty; the warnings say which. Copies no
    /// button uses (and copies left half done) are deleted.
    pub fn load(&self, console: &Console) -> Vec<String> {
        let mut warnings = Vec::new();
        let mut state = self.lock();
        let settings = match read_settings(&self.dir.join(CONSOLE_FILE)) {
            Ok(s) => s,
            Err(e) => {
                warnings.push(e);
                Settings::default()
            }
        };
        let mut total = 0;
        for button in settings.buttons {
            let slot = button.slot;
            if let Err(e) = check(&button).and_then(|_| {
                if slot < SLOTS && state.buttons[slot].is_some() {
                    return Err("The same button twice".to_string());
                }
                Ok(())
            }) {
                warnings.push(format!("Button {}: {e}", slot + 1));
                continue;
            }
            let path = self.sounds().join(&button.file);
            let loaded = regular(&path).and_then(|_| decode_mono(&path, SAMPLE_RATE, self.limits.1));
            match loaded {
                Ok(samples) if total + samples.len() <= self.limits.2 => {
                    total += samples.len();
                    let sound: Sound = samples.into();
                    if console.set_slot(slot, Some(sound.clone()), button.gain_db, button.mode).is_ok() {
                        state.buttons[slot] = Some((button, sound));
                    }
                }
                Ok(_) => warnings.push(format!("Button {}: {}", slot + 1, TOO_MUCH)),
                Err(e) => warnings.push(format!("Button {}: {e}", slot + 1)),
            }
        }
        self.tidy(&state);
        warnings
    }

    /// Put a new sound on a button, read from `source` (what the DJ picked; `display` is
    /// its name, only for the extension). The button's old copy is deleted.
    pub fn import(&self, console: &Console, slot: usize, source: &mut impl Read, display: &str, look: Look) -> Result<Button, String> {
        let mut button = Button { slot, name: look.name, color: look.color, gain_db: look.gain_db, mode: look.mode, file: String::new() };
        button.file = generated_name(extension(display));
        check(&button)?;
        let mut state = self.lock();
        fs::create_dir_all(self.sounds()).map_err(|e| format!("Cannot make the sounds folder: {e}"))?;
        let path = self.sounds().join(&button.file);
        copy_in(source, &path, self.limits.0)?;
        let samples = match decode_mono(&path, SAMPLE_RATE, self.limits.1) {
            Ok(s) if state.frames_without(slot) + s.len() <= self.limits.2 => s,
            Ok(_) => {
                let _ = fs::remove_file(&path);
                return Err(TOO_MUCH.to_string());
            }
            Err(e) => {
                let _ = fs::remove_file(&path);
                return Err(format!("This sound cannot be played: {e}"));
            }
        };
        let sound: Sound = samples.into();
        let old = state.buttons[slot].replace((button.clone(), sound.clone()));
        if let Err(e) = self.save(&state).and_then(|_| console.set_slot(slot, Some(sound), button.gain_db, button.mode)) {
            state.buttons[slot] = old;
            let _ = fs::remove_file(&path);
            return Err(e);
        }
        if let Some((old, _)) = old {
            let _ = fs::remove_file(self.sounds().join(old.file));
        }
        Ok(button)
    }

    /// Change how a button looks and plays, keeping its sound.
    pub fn edit(&self, console: &Console, slot: usize, look: Look) -> Result<Button, String> {
        let mut state = self.lock();
        let Some((button, sound)) = state.buttons.get(slot).cloned().flatten() else {
            return Err("The button is empty".to_string());
        };
        let new = Button { name: look.name, color: look.color, gain_db: look.gain_db, mode: look.mode, ..button.clone() };
        check(&new)?;
        state.buttons[slot] = Some((new.clone(), sound.clone()));
        if let Err(e) = self.save(&state).and_then(|_| console.set_slot(slot, Some(sound.clone()), new.gain_db, new.mode)) {
            state.buttons[slot] = Some((button, sound));
            return Err(e);
        }
        Ok(new)
    }

    /// Empty a button and delete its copy.
    pub fn clear(&self, console: &Console, slot: usize) -> Result<(), String> {
        if slot >= SLOTS {
            return Err(format!("There are only {SLOTS} buttons"));
        }
        let mut state = self.lock();
        let Some(old) = state.buttons[slot].take() else { return Ok(()) };
        if let Err(e) = self.save(&state).and_then(|_| console.set_slot(slot, None, 0.0, Mode::Once)) {
            state.buttons[slot] = Some(old);
            return Err(e);
        }
        let _ = fs::remove_file(self.sounds().join(&old.0.file));
        Ok(())
    }

    fn save(&self, state: &State) -> Result<(), String> {
        let text = serde_json::to_vec_pretty(&Settings { buttons: state.list() }).map_err(|e| e.to_string())?;
        let path = self.dir.join(CONSOLE_FILE);
        let part = path.with_extension("json.part");
        let written = (|| {
            let mut file = File::create(&part)?;
            file.write_all(&text)?;
            file.sync_all()?;
            fs::rename(&part, &path)
        })();
        written.map_err(|e| {
            let _ = fs::remove_file(&part);
            format!("Cannot save the buttons: {e}")
        })
    }

    /// Delete what is in `sounds/` and no button uses.
    fn tidy(&self, state: &State) {
        let Ok(entries) = fs::read_dir(self.sounds()) else { return };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let used = name.to_str().is_some_and(|n| state.buttons.iter().flatten().any(|(b, _)| b.file == n));
            if !used {
                let path = entry.path();
                // Only plain files of ours; anything else is left alone.
                if fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
                    let _ = fs::remove_file(path);
                }
            }
        }
    }
}

const TOO_MUCH: &str = "The buttons can hold 20 minutes of sound in all";

/// Copy at most `max` bytes to `path`, through a half-done file that is removed if
/// anything goes wrong.
fn copy_in(source: &mut impl Read, path: &Path, max: u64) -> Result<(), String> {
    let part = path.with_extension("part");
    let result = (|| -> Result<(), String> {
        let mut file = OpenOptions::new().write(true).create_new(true).open(&part).map_err(|e| format!("Cannot copy the sound: {e}"))?;
        let copied = std::io::copy(&mut source.take(max + 1), &mut file).map_err(|e| format!("Cannot copy the sound: {e}"))?;
        if copied > max {
            return Err(format!("The file is bigger than {} MB", max.div_ceil(1024 * 1024)));
        }
        if copied == 0 {
            return Err("The file is empty".to_string());
        }
        file.sync_all().map_err(|e| format!("Cannot copy the sound: {e}"))?;
        fs::rename(&part, path).map_err(|e| format!("Cannot copy the sound: {e}"))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

fn read_settings(path: &Path) -> Result<Settings, String> {
    let file = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Settings::default()),
        Err(e) => return Err(format!("Cannot read the buttons: {e}")),
    };
    let mut text = Vec::new();
    file.take(MAX_SETTINGS_BYTES + 1).read_to_end(&mut text).map_err(|e| format!("Cannot read the buttons: {e}"))?;
    if text.len() as u64 > MAX_SETTINGS_BYTES {
        return Err("The buttons file is too big".to_string());
    }
    serde_json::from_slice(&text).map_err(|e| format!("The buttons file is damaged: {e}"))
}

/// Everything a button may hold, checked the same when saved and when read back.
fn check(button: &Button) -> Result<(), String> {
    if button.slot >= SLOTS {
        return Err(format!("There are only {SLOTS} buttons"));
    }
    let name = button.name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
        return Err(format!("The name must have 1 to {MAX_NAME} characters"));
    }
    let color = button.color.as_bytes();
    if color.len() != 7 || color[0] != b'#' || !color[1..].iter().all(u8::is_ascii_hexdigit) {
        return Err("The colour must look like #1a2b3c".to_string());
    }
    if !(MIN_GAIN_DB..=MAX_GAIN_DB).contains(&button.gain_db) {
        return Err(format!("The volume must be {MIN_GAIN_DB} to {MAX_GAIN_DB} dB"));
    }
    if !valid_file(&button.file) {
        return Err("The sound's file name is not valid".to_string());
    }
    Ok(())
}

/// `s`, 16 hexadecimal digits, `.` and 1 to 5 lowercase letters or digits: nothing that
/// can leave the folder.
fn valid_file(name: &str) -> bool {
    let Some((stem, ext)) = name.split_once('.') else { return false };
    stem.len() == 17
        && stem.starts_with('s')
        && stem[1..].bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && (1..=5).contains(&ext.len())
        && ext.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

/// The extension of the picked file, if it is a plain one; it only helps the decoder guess.
fn extension(display: &str) -> &str {
    let ext = display.rsplit_once('.').map_or("", |(_, e)| e);
    if (1..=5).contains(&ext.len()) && ext.bytes().all(|b| b.is_ascii_alphanumeric()) {
        ext
    } else {
        "audio"
    }
}

fn generated_name(ext: &str) -> String {
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
    format!("s{:016x}.{}", hasher.finish(), ext.to_ascii_lowercase())
}

/// A plain file, not a link or anything else.
fn regular(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() => Ok(()),
        Ok(_) => Err("The sound is not a plain file".to_string()),
        Err(e) => Err(format!("The sound is missing: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::console;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("riars-bank-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A mono 48 kHz 16-bit WAV of `frames` samples of `value`.
    fn wav(frames: usize, value: i16) -> Vec<u8> {
        let data = (frames * 2) as u32;
        let mut w = Vec::new();
        w.extend_from_slice(b"RIFF");
        w.extend_from_slice(&(36 + data).to_le_bytes());
        w.extend_from_slice(b"WAVEfmt ");
        for v in [16u32, 1 | (1 << 16), 48_000, 96_000, 2 | (16 << 16)] {
            w.extend_from_slice(&v.to_le_bytes());
        }
        w.extend_from_slice(b"data");
        w.extend_from_slice(&data.to_le_bytes());
        for _ in 0..frames {
            w.extend_from_slice(&value.to_le_bytes());
        }
        w
    }

    fn look(name: &str) -> Look {
        Look { name: name.to_string(), color: "#1a2b3c".to_string(), gain_db: 0.0, mode: Mode::Once }
    }

    fn files(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir.join(SOUNDS))
            .map(|e| e.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
            .unwrap_or_default();
        names.sort();
        names
    }

    #[test]
    fn a_picked_sound_is_copied_played_saved_and_comes_back() {
        let dir = folder("import");
        let bank = Bank::new(&dir);
        let (console, mut mixer) = console::console();
        let button = bank.import(&console, 2, &mut wav(4_800, 8_000).as_slice(), "Sintonía.WAV", look("Sintonía")).unwrap();
        assert!(valid_file(&button.file) && button.file.ends_with(".wav"), "{}", button.file);
        assert_eq!(files(&dir), vec![button.file.clone()]);
        console.press(2).unwrap();
        let (mut air, mut heard) = ([0f32; 960], [0f32; 960]);
        mixer.mix(&[0; 960], &mut air, &mut heard);
        assert!((heard[0] - 8_000.0 / 32_768.0).abs() < 1e-4);

        let again = Bank::new(&dir);
        let (console, _mixer) = console::console();
        assert!(again.load(&console).is_empty());
        assert_eq!(again.buttons(), vec![button]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn replacing_or_emptying_a_button_deletes_its_copy() {
        let dir = folder("replace");
        let bank = Bank::new(&dir);
        let (console, _mixer) = console::console();
        let first = bank.import(&console, 0, &mut wav(100, 1).as_slice(), "a.wav", look("A")).unwrap();
        let second = bank.import(&console, 0, &mut wav(100, 2).as_slice(), "b.wav", look("B")).unwrap();
        assert_ne!(first.file, second.file);
        assert_eq!(files(&dir), vec![second.file]);
        let edited = bank.edit(&console, 0, Look { gain_db: -6.0, mode: Mode::Bed, ..look("B2") }).unwrap();
        assert_eq!((edited.name.as_str(), edited.mode), ("B2", Mode::Bed));
        bank.clear(&console, 0).unwrap();
        assert!(files(&dir).is_empty() && bank.buttons().is_empty());
        assert!(bank.edit(&console, 0, look("X")).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_cannot_be_played_or_is_too_big_leaves_nothing_behind() {
        let dir = folder("bad");
        let mut bank = Bank::new(&dir);
        bank.limits = (10_000, 48_000, 60_000);
        let (console, _mixer) = console::console();
        assert!(bank.import(&console, 0, &mut vec![0x5Au8; 5_000].as_slice(), "x.mp3", look("X")).is_err());
        assert!(bank.import(&console, 0, &mut [].as_slice(), "x.wav", look("X")).is_err());
        assert!(bank.import(&console, 0, &mut std::io::repeat(1).take(20_000), "x.wav", look("X")).is_err());
        // Over one sound's length, and over all of them together.
        let big = Bank { limits: (10_000_000, 48_000, 60_000), ..Bank::new(&dir) };
        assert!(big.import(&console, 0, &mut wav(48_001, 1).as_slice(), "x.wav", look("X")).is_err());
        big.import(&console, 0, &mut wav(40_000, 1).as_slice(), "x.wav", look("X")).unwrap();
        assert!(big.import(&console, 1, &mut wav(30_000, 1).as_slice(), "x.wav", look("X")).is_err());
        // Replacing a button counts without its old sound.
        big.import(&console, 0, &mut wav(48_000, 1).as_slice(), "x.wav", look("X")).unwrap();
        assert_eq!(files(&dir).len(), 1, "{:?}", files(&dir));
        for bad in [Look { color: "red".into(), ..look("X") }, look(" "), Look { gain_db: 7.0, ..look("X") }] {
            assert!(big.import(&console, 1, &mut wav(10, 1).as_slice(), "x.wav", bad).is_err());
        }
        assert!(big.import(&console, SLOTS, &mut wav(10, 1).as_slice(), "x.wav", look("X")).is_err());
        assert_eq!(files(&dir).len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_tampered_settings_file_cannot_reach_outside_the_folder() {
        let dir = folder("tampered");
        let outside = dir.join("secret.wav");
        fs::write(&outside, wav(100, 1)).unwrap();
        fs::create_dir_all(dir.join(SOUNDS)).unwrap();
        fs::write(dir.join(SOUNDS).join("s0123456789abcdef.part"), b"half").unwrap();
        fs::write(dir.join(SOUNDS).join("leftover.wav"), wav(10, 1)).unwrap();
        let good = "s00000000000000aa.wav";
        fs::write(dir.join(SOUNDS).join(good), wav(100, 1)).unwrap();
        let entry = |slot: usize, file: &str| {
            format!(r##"{{"slot":{slot},"name":"N","color":"#000000","gain_db":0.0,"mode":"Once","file":"{file}"}}"##)
        };
        let settings = format!(
            r#"{{"buttons":[{},{},{},{},{},{}]}}"#,
            entry(0, "../secret.wav"),
            entry(1, "s0000000000000000/../../secret.wav"),
            entry(2, "S00000000000000AA.WAV"),
            entry(3, good),
            entry(3, good),
            entry(40, good)
        );
        fs::write(dir.join(CONSOLE_FILE), settings).unwrap();
        let bank = Bank::new(&dir);
        let (console, _mixer) = console::console();
        let warnings = bank.load(&console);
        assert_eq!(warnings.len(), 5, "{warnings:?}");
        assert_eq!(bank.buttons().iter().map(|b| b.slot).collect::<Vec<_>>(), vec![3]);
        assert_eq!(files(&dir), vec![good.to_string()], "leftovers deleted");
        assert!(outside.exists(), "nothing outside touched");
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_the_sounds_folder_is_not_followed() {
        let dir = folder("link");
        fs::create_dir_all(dir.join(SOUNDS)).unwrap();
        let outside = dir.join("outside.wav");
        fs::write(&outside, wav(100, 1)).unwrap();
        let name = "s00000000000000bb.wav";
        std::os::unix::fs::symlink(&outside, dir.join(SOUNDS).join(name)).unwrap();
        fs::write(dir.join(CONSOLE_FILE), format!(r##"{{"buttons":[{{"slot":0,"name":"N","color":"#000000","gain_db":0.0,"mode":"Once","file":"{name}"}}]}}"##)).unwrap();
        let bank = Bank::new(&dir);
        let (console, _mixer) = console::console();
        assert_eq!(bank.load(&console).len(), 1);
        assert!(bank.buttons().is_empty() && outside.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_or_huge_settings_file_gives_an_empty_console() {
        let dir = folder("damaged");
        fs::write(dir.join(CONSOLE_FILE), b"{not json").unwrap();
        let (console, _mixer) = console::console();
        assert_eq!(Bank::new(&dir).load(&console).len(), 1);
        fs::write(dir.join(CONSOLE_FILE), vec![b' '; MAX_SETTINGS_BYTES as usize + 1]).unwrap();
        assert_eq!(Bank::new(&dir).load(&console).len(), 1);
        fs::remove_file(dir.join(CONSOLE_FILE)).unwrap();
        assert!(Bank::new(&dir).load(&console).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn extensions_and_names_are_cleaned() {
        assert_eq!(extension("a.MP3"), "MP3");
        assert_eq!(extension("a"), "audio");
        assert_eq!(extension("a.tar/../x"), "audio");
        assert_eq!(extension("a.toolongext"), "audio");
        assert!(valid_file(&generated_name("MP3")));
        assert!(!valid_file("s0123456789abcdef"));
        assert!(!valid_file("s0123456789abcdef.wav/x"));
        assert!(!valid_file("s0123456789abcdeg.wav"));
        assert!(!valid_file("s0123456789abcdef.WAV"));
        assert_ne!(generated_name("wav"), generated_name("wav"));
    }
}
