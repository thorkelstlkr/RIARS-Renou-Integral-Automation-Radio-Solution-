//! Runs the scheduler's due events against the engine.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use chrono::NaiveDateTime;

use crate::audio::engine::{insert_ids_next_unlocked, play_index_unlocked, play_over_unlocked, AudioEngine};
use crate::library::db::MediaLibrary;
use crate::library::folders::is_audio;
use crate::playlist::scheduler::{EventAction, IdMode, ScheduledEvent, Scheduler};

/// Actions handled outside riars-core (streaming lives in riars-stream).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamCommand {
    Start,
    Stop,
}

pub struct Fired {
    pub event: ScheduledEvent,
    pub result: Result<(), String>,
}

/// Fire the events due at `now` and run their actions. Blocking (a track may be
/// decoded): call it from a worker thread, about once a second.
pub fn run_due(
    engine: &Mutex<AudioEngine>,
    library: &Mutex<MediaLibrary>,
    scheduler: &Mutex<Scheduler>,
    now: NaiveDateTime,
    stream: &mut dyn FnMut(StreamCommand) -> Result<(), String>,
) -> Vec<Fired> {
    let due = match scheduler.lock() {
        Ok(mut s) => s.take_due(now),
        Err(_) => return Vec::new(),
    };
    due.into_iter()
        .map(|event| {
            let result = match &event.action {
                EventAction::StationId { ids_path, time_folder, mode, duck_db } => {
                    let (hour, minute) = event.trigger.spoken_time(now);
                    let last = scheduler.lock().ok().and_then(|s| s.last_pick(&event.id).map(str::to_string));
                    station_id(engine, Path::new(ids_path), time_folder.as_deref().map(Path::new), (hour, minute), *mode, *duck_db, last.as_deref())
                        .map(|picked| {
                            if let Ok(mut s) = scheduler.lock() {
                                s.set_last_pick(&event.id, picked);
                            }
                        })
                }
                action => run_action(engine, library, action, stream),
            };
            match &result {
                Ok(()) => log::info!("Scheduled event \"{}\" ran", event.name),
                Err(e) => log::warn!("Scheduled event \"{}\" failed: {e}", event.name),
            }
            Fired { event, result }
        })
        .collect()
}

fn run_action(
    engine: &Mutex<AudioEngine>,
    library: &Mutex<MediaLibrary>,
    action: &EventAction,
    stream: &mut dyn FnMut(StreamCommand) -> Result<(), String>,
) -> Result<(), String> {
    let lock = || engine.lock().map_err(|e| e.to_string());
    match action {
        EventAction::PlayTrack { track_path } => {
            // Add it to the playlist and play it now.
            let index = {
                let mut engine = lock()?;
                let title = Path::new(track_path)
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let playlist = engine.playlist_mut();
                playlist.add_item(track_path.clone(), title, String::new(), 0);
                playlist.len() - 1
            };
            play_index_unlocked(engine, index, false)
        }
        EventAction::SetVolume { level } => {
            lock()?.set_volume(*level);
            Ok(())
        }
        EventAction::FadeToVolume { level, duration_ms } => {
            lock()?.fade_to_volume(*level, *duration_ms);
            Ok(())
        }
        EventAction::StartStreaming => stream(StreamCommand::Start),
        EventAction::StopStreaming => stream(StreamCommand::Stop),
        EventAction::PlayPlaylist { playlist_id } => {
            // Id or name of a saved playlist: put it on air and play it from the top.
            let playlist = library.lock().map_err(|e| e.to_string())?.load_playlist(playlist_id)?;
            if playlist.is_empty() {
                return Err(format!("Saved playlist {playlist_id} is empty"));
            }
            lock()?.set_playlist(playlist);
            play_index_unlocked(engine, 0, false)
        }
        EventAction::StationId { .. } => Err("Station IDs run through run_due".to_string()),
    }
}

/// Put a station ID on air, the spoken time first when there is one for `at`.
/// Returns the ID file played, for the rotation.
fn station_id(
    engine: &Mutex<AudioEngine>,
    ids: &Path,
    time_folder: Option<&Path>,
    at: (u32, u32),
    mode: IdMode,
    duck_db: f32,
    last: Option<&str>,
) -> Result<String, String> {
    let id = pick_id(ids, last, random_index)?;
    let mut files = Vec::with_capacity(2);
    if let Some(folder) = time_folder {
        match spoken_time_file(folder, at)? {
            Some(file) => files.push(file),
            None => log::warn!("No spoken time for {:02}:{:02} in {}; the station ID plays alone", at.0, at.1, folder.display()),
        }
    }
    files.push(id.clone());
    match mode {
        IdMode::Over => play_over_unlocked(engine, &files, duck_db)?,
        IdMode::Next => insert_ids_next_unlocked(engine, &files)?,
    }
    Ok(id.to_string_lossy().into_owned())
}

fn random_index(len: usize) -> usize {
    (uuid::Uuid::new_v4().as_u128() % len as u128) as usize
}

/// `ids` itself when it is a file; otherwise one of the audio files in that folder, not
/// `last` when there are others.
fn pick_id(ids: &Path, last: Option<&str>, random: impl Fn(usize) -> usize) -> Result<PathBuf, String> {
    if ids.is_file() {
        return Ok(ids.to_path_buf());
    }
    let mut files = audio_files(ids)?;
    if files.is_empty() {
        return Err(format!("No audio files in {}", ids.display()));
    }
    if files.len() > 1 {
        files.retain(|f| Some(f.to_string_lossy().as_ref()) != last);
    }
    Ok(files.swap_remove(random(files.len())))
}

fn audio_files(folder: &Path) -> Result<Vec<PathBuf>, String> {
    let entries = std::fs::read_dir(folder).map_err(|e| format!("Cannot read {}: {e}", folder.display()))?;
    let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_file() && is_audio(p)).collect();
    files.sort();
    Ok(files)
}

/// The recording for `(hour, minute)` in `folder`: named `17` or `17-00` on the hour
/// (`7` and `07` both work), `17-30` otherwise; `_`, `.` and `h` also separate.
fn spoken_time_file(folder: &Path, (hour, minute): (u32, u32)) -> Result<Option<PathBuf>, String> {
    let parse = |stem: &str| -> Option<(u32, u32)> {
        let mut parts = stem.splitn(2, ['-', '_', '.', 'h', 'H']);
        let h = parts.next()?.trim().parse().ok()?;
        let m = match parts.next() {
            Some(m) => m.trim().parse().ok()?,
            None => 0,
        };
        Some((h, m))
    };
    Ok(audio_files(folder)?
        .into_iter()
        .find(|f| f.file_stem().and_then(|s| s.to_str()).and_then(parse) == Some((hour, minute))))
}

/// Fire scheduled events about twice a second, forever, saving the schedule when
/// events fired (one-shots disable themselves). Run it on its own thread.
pub fn scheduler_loop(
    engine: &Mutex<AudioEngine>,
    library: &Mutex<MediaLibrary>,
    scheduler: &Mutex<Scheduler>,
    schedule_path: &Path,
    stream: &mut dyn FnMut(StreamCommand) -> Result<(), String>,
) -> ! {
    loop {
        let now = chrono::Local::now().naive_local();
        if !run_due(engine, library, scheduler, now, stream).is_empty() {
            if let Ok(scheduler) = scheduler.lock() {
                if let Err(e) = scheduler.save(schedule_path) {
                    log::warn!("{e}");
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(tag: &str, files: &[&str]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("riars-ids-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for f in files {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        dir
    }

    #[test]
    fn spoken_times_by_file_name() {
        let dir = folder("times", &["00.mp3", "7.wav", "17-30.flac", "18h15.ogg", "notes.txt", "09.mp3"]);
        let name = |at| spoken_time_file(&dir, at).unwrap().map(|p| p.file_name().unwrap().to_string_lossy().into_owned());
        assert_eq!(name((0, 0)).as_deref(), Some("00.mp3"));
        assert_eq!(name((7, 0)).as_deref(), Some("7.wav"));
        assert_eq!(name((9, 0)).as_deref(), Some("09.mp3"));
        assert_eq!(name((17, 30)).as_deref(), Some("17-30.flac"));
        assert_eq!(name((18, 15)).as_deref(), Some("18h15.ogg"));
        assert_eq!(name((17, 0)), None, "17:00 is not 17:30");
        assert_eq!(name((9, 30)), None, "no 09:30: the 09 file says o'clock");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn ids_take_turns() {
        let dir = folder("rot", &["a.mp3", "b.mp3", "c.mp3", "readme.txt"]);
        let a = dir.join("a.mp3").to_string_lossy().into_owned();
        // Whatever the draw, the last one is never repeated.
        for draw in 0..2 {
            let picked = pick_id(&dir, Some(&a), |_| draw).unwrap();
            assert_ne!(picked.to_string_lossy(), a);
        }
        // A single file, or a folder with one, always plays.
        let one = folder("one", &["only.mp3"]);
        let only = one.join("only.mp3");
        assert_eq!(pick_id(&one, Some(&only.to_string_lossy()), |_| 0).unwrap(), only);
        assert_eq!(pick_id(&only, None, |_| 0).unwrap(), only);
        let none = folder("none", &["x.txt"]);
        assert!(pick_id(&none, None, |_| 0).is_err());
        for d in [dir, one, none] {
            std::fs::remove_dir_all(&d).unwrap();
        }
    }
}
