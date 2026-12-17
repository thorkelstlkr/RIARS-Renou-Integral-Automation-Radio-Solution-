//! Analysing new tracks by themselves: whatever enters the library, by any way, gets its
//! marks and loudness in the background. Tracks from before this existed are left to the
//! batch the operator starts.

use std::sync::Arc;
use std::time::Duration;

use super::batch::{BatchAnalyzer, BatchScope, CueDetector, LibraryAccess};
use crate::library::db::MediaLibrary;

/// Last track id from before: only later ones are analysed by themselves.
const AFTER_KEY: &str = "auto_analysis_after";
/// Tracks of one run, the most a [`BatchScope::Tracks`] takes.
const RUN: usize = 10_000;

/// The new tracks handed to the analyser so far. One that failed, or was cancelled, is
/// not tried again until the next start.
#[derive(Default)]
struct NewTracks {
    after: Option<i64>,
}

impl NewTracks {
    /// Start analysing the tracks that arrived, unless an analysis runs already.
    fn tick(&mut self, library: &Arc<dyn LibraryAccess>, analyzer: &BatchAnalyzer) -> Result<(), String> {
        if analyzer.status().running {
            return Ok(());
        }
        let mut found = (0, Vec::new(), CueDetector::Builtin);
        library.with_library(&mut |lib| {
            let after = match self.after {
                Some(after) => after,
                None => first_new(lib)?,
            };
            found = (after, lib.tracks_to_analyze_after(after, RUN)?, CueDetector::stored(lib)?);
            Ok(())
        })?;
        let (after, track_ids, detector) = found;
        self.after = Some(after);
        let Some(last) = track_ids.last().copied() else { return Ok(()) };
        match analyzer.start(Arc::clone(library), BatchScope::Tracks { track_ids }, false, detector) {
            Ok(()) => self.after = Some(last),
            // Another one started in between: these wait for it.
            Err(_) if analyzer.status().running => {}
            Err(e) => return Err(e),
        }
        Ok(())
    }
}

/// The stored mark; the first time, every track there is counts as old.
fn first_new(library: &mut MediaLibrary) -> Result<i64, String> {
    if let Some(after) = library.kv_get(AFTER_KEY)?.and_then(|v| v.parse().ok()) {
        return Ok(after);
    }
    let last = library.last_track_id()?;
    library.kv_set(AFTER_KEY, &last.to_string())?;
    Ok(last)
}

/// Look for new tracks every few seconds, forever. Run it on its own thread.
pub fn auto_analysis_loop(library: Arc<dyn LibraryAccess>, analyzer: &BatchAnalyzer) -> ! {
    let mut new = NewTracks::default();
    let mut last_error = None;
    loop {
        let error = new.tick(&library, analyzer).err();
        if let Some(e) = error.as_ref().filter(|_| error != last_error) {
            log::warn!("Cannot analyse the new tracks: {e}");
        }
        last_error = error;
        std::thread::sleep(Duration::from_secs(5));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::folders::ScannedFile;
    use std::sync::Mutex;

    fn add(library: &Mutex<MediaLibrary>, name: &str) {
        let file = ScannedFile { path: format!("/none/{name}.mp3"), title: name.into(), ..Default::default() };
        library.lock().unwrap().insert_scanned(&[file]).unwrap();
    }

    fn finished(analyzer: &BatchAnalyzer) -> usize {
        for _ in 0..200 {
            if !analyzer.status().running {
                return analyzer.status().total;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("the analysis does not end");
    }

    #[test]
    fn only_new_tracks_and_each_once() {
        let library = Arc::new(Mutex::new(MediaLibrary::open(":memory:").unwrap()));
        let access: Arc<dyn LibraryAccess> = Arc::new(Arc::clone(&library));
        let analyzer = BatchAnalyzer::new();
        add(&library, "old");
        let mut new = NewTracks::default();
        new.tick(&access, &analyzer).unwrap();
        assert_eq!(finished(&analyzer), 0, "a track from before is left alone");

        add(&library, "one");
        add(&library, "two");
        new.tick(&access, &analyzer).unwrap();
        assert_eq!(finished(&analyzer), 2);

        // They failed (no such file), and are not tried over and over.
        add(&library, "three");
        new.tick(&access, &analyzer).unwrap();
        assert_eq!(finished(&analyzer), 1);
        new.tick(&access, &analyzer).unwrap();
        assert!(!analyzer.status().running);

        // After a restart, what was left unfinished is taken up again, and only that.
        let restarted = BatchAnalyzer::new();
        NewTracks::default().tick(&access, &restarted).unwrap();
        assert_eq!(finished(&restarted), 3);
    }
}
