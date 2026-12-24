//! The bitrates each station streams at (docs/riarscast-5a.md). Only an administrator
//! changes them: each one costs the server an MP3 encoder and its listeners' network.

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::Store;

/// Those `riars-server` encodes, in kbps.
pub const BITRATES: [u32; 7] = [64, 96, 128, 160, 192, 256, 320];
/// The most of them beside the main one.
pub const MAX_MORE: usize = 3;

/// What a station streams: `/<slug>.mp3` at `main` and `/<slug>.<kbps>.mp3` at each of
/// `more`, from the best to the lightest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bitrates {
    pub main: u32,
    pub more: Vec<u32>,
}

impl Default for Bitrates {
    fn default() -> Self {
        Bitrates { main: 128, more: Vec::new() }
    }
}

impl Bitrates {
    /// As sent, checked, in order and without repeats.
    pub fn checked(mut self) -> Result<Bitrates, String> {
        if let Some(bad) = self.more.iter().chain([&self.main]).find(|b| !BITRATES.contains(b)) {
            return Err(format!("There is no {bad} kbps; only {BITRATES:?}"));
        }
        self.more.sort_unstable_by(|a, b| b.cmp(a));
        self.more.dedup();
        self.more.retain(|b| *b != self.main);
        if self.more.len() > MAX_MORE {
            return Err(format!("At most {MAX_MORE} bitrates beside the main one"));
        }
        Ok(self)
    }
}

/// The station and, of one of its other streams, the bitrate that `mount` names. Only the
/// form is checked: a slug has no dots, so the two never mix.
pub fn read_mount(mount: &str) -> Option<(&str, Option<u32>)> {
    let name = mount.strip_prefix('/')?.strip_suffix(".mp3")?;
    match name.split_once('.') {
        None => Some((name, None)),
        Some((slug, kbps)) => BITRATES.into_iter().find(|b| b.to_string() == kbps).map(|b| (slug, Some(b))),
    }
}

/// The mount of a station's stream: the main one, or the one at `kbps`.
pub fn mount(slug: &str, kbps: Option<u32>) -> String {
    match kbps {
        None => format!("/{slug}.mp3"),
        Some(kbps) => format!("/{slug}.{kbps}.mp3"),
    }
}

impl Store {
    /// The usual ones when nobody chose any, or when there is no such station.
    pub fn bitrates(&self, slug: &str) -> Result<Bitrates, String> {
        let failed = |e| format!("Cannot read the bitrates of station \"{slug}\": {e}");
        let row: Option<(u32, String)> = self
            .conn
            .query_row(
                "SELECT main, more FROM station_bitrates JOIN stations ON id = station_id WHERE slug = ?1",
                [slug],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(failed)?;
        let Some((main, more)) = row else { return Ok(Bitrates::default()) };
        Bitrates { main, more: more.split_whitespace().filter_map(|b| b.parse().ok()).collect() }.checked()
    }

    /// Keep `bitrates` (from `checked`); the supervisor sees them on its next pass. Whether
    /// there is such a station.
    pub fn set_bitrates(&self, slug: &str, bitrates: &Bitrates) -> Result<bool, String> {
        let more: Vec<String> = bitrates.more.iter().map(u32::to_string).collect();
        let kept = self
            .conn
            .execute(
                "INSERT INTO station_bitrates (station_id, main, more) SELECT id, ?2, ?3 FROM stations WHERE slug = ?1
                 ON CONFLICT (station_id) DO UPDATE SET main = excluded.main, more = excluded.more",
                params![slug, bitrates.main, more.join(" ")],
            )
            .map_err(|e| format!("Cannot save the bitrates of station \"{slug}\": {e}"))?;
        Ok(kept == 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::station::NewStation;

    #[test]
    fn bitrates_are_checked_and_put_in_order() {
        let read = |main, more: &[u32]| Bitrates { main, more: more.to_vec() }.checked();
        assert_eq!(read(128, &[64, 320, 64, 128]).unwrap(), Bitrates { main: 128, more: vec![320, 64] });
        assert!(read(127, &[]).is_err());
        assert!(read(128, &[0]).is_err());
        assert!(read(128, &[64, 96, 160, 192]).is_err());
    }

    #[test]
    fn a_mount_names_one_stream_of_one_station() {
        assert_eq!(read_mount("/uno.mp3"), Some(("uno", None)));
        assert_eq!(read_mount("/uno.64.mp3"), Some(("uno", Some(64))));
        for (slug, kbps) in [("uno", None), ("a-b", Some(320))] {
            assert_eq!(read_mount(&mount(slug, kbps)), Some((slug, kbps)));
        }
        for bad in ["uno.mp3", "/uno", "/uno.65.mp3", "/uno.064.mp3", "/uno.64.64.mp3", "/uno.+64.mp3", "/uno..mp3"] {
            assert_eq!(read_mount(bad), None, "{bad}");
        }
    }

    #[test]
    fn bitrates_are_kept_and_go_with_the_station() {
        let mut store = Store::open(":memory:").unwrap();
        store.add(&NewStation { slug: "aa".into(), name: "A".into(), lang: "en".into() }, 10).unwrap();
        assert_eq!(store.bitrates("aa").unwrap(), Bitrates::default());
        for wanted in [Bitrates { main: 192, more: vec![96, 64] }, Bitrates { main: 64, more: vec![] }] {
            assert!(store.set_bitrates("aa", &wanted).unwrap());
            assert_eq!(store.bitrates("aa").unwrap(), wanted);
        }
        assert!(!store.set_bitrates("zz", &Bitrates::default()).unwrap());
        store.remove("aa").unwrap();
        let left: i64 = store.conn.query_row("SELECT COUNT(*) FROM station_bitrates", [], |r| r.get(0)).unwrap();
        assert_eq!(left, 0);
    }
}
