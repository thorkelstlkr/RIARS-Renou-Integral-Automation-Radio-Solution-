//! Song requests from the listeners (docs/riarscast-4a.md): which songs may be asked for,
//! the queue, and the rules. `runner::tick` puts the next one on the playlist. Who may
//! ask, and how often, is up to the host that takes the requests: this knows no listeners.

use std::collections::HashSet;

use chrono::{Duration, NaiveDateTime};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::library::db::{fold, MediaLibrary, Track};
use crate::playlist::playlist::{ItemKind, PlaylistItem};

/// A request nobody attended in this time is forgotten: whoever asked has left.
const EXPIRES_HOURS: i64 = 6;
/// Shorter files are jingles and longer ones programmes, whatever their category.
const MIN_MS: i64 = 60_000;
const MAX_MS: i64 = 20 * 60_000;
const MAX_WORDS: usize = 6;
/// Fewer letters would list half the library.
const MIN_LETTERS: usize = 2;

/// The station's rules. Off until somebody turns it on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RequestConfig {
    pub enabled: bool,
    /// Only songs of these categories; empty for every song that is in no category of
    /// jingles, spots or programmes.
    pub categories: Vec<i64>,
    /// Someone at the station accepts each one before it plays.
    pub approve: bool,
    /// Most requests waiting.
    pub max_waiting: u32,
    /// At least this long between two requests on air (minutes).
    pub gap_minutes: u32,
    /// Not a song that played in this time (minutes).
    pub song_minutes: u32,
    /// Nor one of an artist who did.
    pub artist_minutes: u32,
}

impl Default for RequestConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            categories: Vec::new(),
            approve: false,
            max_waiting: 20,
            gap_minutes: 10,
            song_minutes: 180,
            artist_minutes: 30,
        }
    }
}

impl RequestConfig {
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=100).contains(&self.max_waiting) {
            return Err("max_waiting must be from 1 to 100".to_string());
        }
        if self.gap_minutes > 240 {
            return Err("gap_minutes must be at most 240".to_string());
        }
        if self.song_minutes > 1440 || self.artist_minutes > 1440 {
            return Err("song_minutes and artist_minutes must be at most 1440".to_string());
        }
        if self.categories.len() > 100 {
            return Err("At most 100 categories".to_string());
        }
        Ok(())
    }
}

/// What a request came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestResult {
    /// It will play.
    Queued,
    /// It waits for someone at the station.
    Waiting,
    /// Somebody asked for it before.
    Already,
    /// The song or its artist played a short while ago.
    Recent,
    /// Too many are waiting.
    Full,
    /// The station takes no requests, or not of this song.
    Refused,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SongRequest {
    pub id: i64,
    pub track_id: i64,
    pub title: String,
    pub artist: String,
    pub duration_ms: u64,
    pub asked_at: NaiveDateTime,
    pub approved: bool,
}

/// What a listener sees of a song: never its file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestSong {
    pub id: i64,
    pub title: String,
    pub artist: String,
}

pub(crate) fn init_requests_schema(db: &rusqlite::Connection) -> Result<(), String> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS song_requests (
            id       INTEGER PRIMARY KEY AUTOINCREMENT,
            track_id INTEGER NOT NULL UNIQUE REFERENCES tracks(id) ON DELETE CASCADE,
            asked_at TEXT NOT NULL,
            approved INTEGER NOT NULL
        );",
    )
    .map_err(db_error)
}

fn db_error(e: rusqlite::Error) -> String {
    format!("DB error: {e}")
}

const FORMAT: &str = "%Y-%m-%d %H:%M:%S";

fn time_text(at: NaiveDateTime) -> String {
    at.format(FORMAT).to_string()
}

/// The songs the categories leave.
struct Allowed {
    only: Option<HashSet<i64>>,
    never: HashSet<i64>,
}

impl Allowed {
    fn has(&self, track: i64) -> bool {
        !self.never.contains(&track) && self.only.as_ref().is_none_or(|only| only.contains(&track))
    }
}

impl MediaLibrary {
    pub fn request_config(&self) -> Result<RequestConfig, String> {
        match self.kv_get("requests")? {
            Some(json) => serde_json::from_str(&json).map_err(|e| format!("DB error: {e}")),
            None => Ok(RequestConfig::default()),
        }
    }

    pub fn save_request_config(&mut self, config: &RequestConfig) -> Result<(), String> {
        config.validate()?;
        let known: HashSet<i64> = self.list_categories()?.into_iter().map(|c| c.id).collect();
        if let Some(id) = config.categories.iter().find(|id| !known.contains(id)) {
            return Err(format!("No category {id}"));
        }
        self.kv_set("requests", &serde_json::to_string(config).map_err(|e| e.to_string())?)
    }

    fn requests_allowed(&self, config: &RequestConfig) -> Result<Allowed, String> {
        let mut allowed = Allowed { only: None, never: HashSet::new() };
        if config.categories.is_empty() {
            for category in self.list_categories()? {
                if category.kind != ItemKind::Music {
                    allowed.never.extend(self.category_candidates(category.id)?.into_iter().map(|c| c.track_id));
                }
            }
            return Ok(allowed);
        }
        let mut only = HashSet::new();
        for &id in &config.categories {
            only.extend(self.category_candidates(id)?.into_iter().map(|c| c.track_id));
        }
        allowed.only = Some(only);
        Ok(allowed)
    }

    /// The songs a listener may ask for with every word of `search` in their title or
    /// artist, at most `limit`. Nothing when requests are off or the search is too short.
    pub fn request_songs(&self, search: &str, limit: usize) -> Result<Vec<RequestSong>, String> {
        let config = self.request_config()?;
        let search = fold(search);
        let words: Vec<&str> = search.split_whitespace().take(MAX_WORDS).collect();
        if !config.enabled || words.iter().map(|w| w.chars().count()).sum::<usize>() < MIN_LETTERS {
            return Ok(Vec::new());
        }
        let allowed = self.requests_allowed(&config)?;
        // The key also has the album and the genre: narrowed here, decided below.
        let patterns = words.iter().map(|w| format!("%{}%", w.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")));
        let terms: String = (1..=words.len()).map(|i| format!(" AND search_key LIKE ?{i} ESCAPE '\\'")).collect();
        let mut stmt = self
            .conn()
            .prepare(&format!(
                "SELECT id, title, artist FROM tracks
                 WHERE enabled = 1 AND title <> '' AND duration_ms BETWEEN {MIN_MS} AND {MAX_MS}{terms}
                 ORDER BY artist, title"
            ))
            .map_err(db_error)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(patterns), |r| {
                Ok(RequestSong { id: r.get(0)?, title: r.get(1)?, artist: r.get(2)? })
            })
            .map_err(db_error)?;
        let mut found = Vec::new();
        for row in rows {
            let song = row.map_err(db_error)?;
            let text = fold(&format!("{} {}", song.title, song.artist));
            if allowed.has(song.id) && words.iter().all(|w| text.contains(w)) {
                found.push(song);
                if found.len() >= limit {
                    break;
                }
            }
        }
        Ok(found)
    }

    /// The track, if it may be asked for at all.
    fn request_track(&self, config: &RequestConfig, id: i64) -> Result<Option<Track>, String> {
        let sql = format!("SELECT 1 FROM tracks WHERE id = ?1 AND enabled = 1 AND title <> '' AND duration_ms BETWEEN {MIN_MS} AND {MAX_MS}");
        let good = self.conn().query_row(&sql, [id], |_| Ok(())).optional().map_err(db_error)?.is_some();
        if !good || !self.requests_allowed(config)?.has(id) {
            return Ok(None);
        }
        self.get_track(id)
    }

    /// A listener asks for a song.
    pub fn request_song(&mut self, track_id: i64, now: NaiveDateTime) -> Result<RequestResult, String> {
        let config = self.request_config()?;
        if !config.enabled {
            return Ok(RequestResult::Refused);
        }
        self.expire_requests(now)?;
        let Some(track) = self.request_track(&config, track_id)? else { return Ok(RequestResult::Refused) };
        let waiting = self.song_requests()?;
        if waiting.iter().any(|r| r.track_id == track_id) {
            return Ok(RequestResult::Already);
        }
        let artist = fold(&track.artist);
        if self.played_since(now, config.song_minutes, |id, _| id == Some(track_id))?
            || (!artist.is_empty()
                && config.artist_minutes > 0
                && (waiting.iter().any(|r| fold(&r.artist) == artist)
                    || self.played_since(now, config.artist_minutes, |_, name| fold(name) == artist)?))
        {
            return Ok(RequestResult::Recent);
        }
        if waiting.len() >= config.max_waiting as usize {
            return Ok(RequestResult::Full);
        }
        self.conn()
            .execute(
                "INSERT INTO song_requests (track_id, asked_at, approved) VALUES (?1, ?2, ?3)",
                params![track_id, time_text(now), !config.approve],
            )
            .map_err(db_error)?;
        Ok(if config.approve { RequestResult::Waiting } else { RequestResult::Queued })
    }

    /// Whether something that aired in the last `minutes` fits.
    fn played_since(&self, now: NaiveDateTime, minutes: u32, fits: impl Fn(Option<i64>, &str) -> bool) -> Result<bool, String> {
        if minutes == 0 {
            return Ok(false);
        }
        let mut stmt = self.conn().prepare("SELECT track_id, artist FROM play_log WHERE aired_at >= ?1").map_err(db_error)?;
        let mut rows = stmt.query([time_text(now - Duration::minutes(i64::from(minutes)))]).map_err(db_error)?;
        while let Some(row) = rows.next().map_err(db_error)? {
            if fits(row.get(0).map_err(db_error)?, &row.get::<_, String>(1).map_err(db_error)?) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Those waiting, in the order they will play.
    pub fn song_requests(&self) -> Result<Vec<SongRequest>, String> {
        let mut stmt = self
            .conn()
            .prepare(
                "SELECT r.id, r.track_id, t.title, t.artist, t.duration_ms, r.asked_at, r.approved
                 FROM song_requests r JOIN tracks t ON t.id = r.track_id ORDER BY r.id",
            )
            .map_err(db_error)?;
        let rows = stmt
            .query_map([], |r| {
                let at: String = r.get(5)?;
                Ok(SongRequest {
                    id: r.get(0)?,
                    track_id: r.get(1)?,
                    title: r.get(2)?,
                    artist: r.get(3)?,
                    duration_ms: r.get::<_, i64>(4)?.max(0) as u64,
                    asked_at: NaiveDateTime::parse_from_str(&at, FORMAT).unwrap_or_default(),
                    approved: r.get(6)?,
                })
            })
            .map_err(db_error)?;
        rows.collect::<Result<_, _>>().map_err(db_error)
    }

    /// `false` when there is no such request.
    pub fn approve_request(&mut self, id: i64) -> Result<bool, String> {
        self.conn().execute("UPDATE song_requests SET approved = 1 WHERE id = ?1", [id]).map(|n| n > 0).map_err(db_error)
    }

    /// `false` when there is no such request.
    pub fn remove_request(&mut self, id: i64) -> Result<bool, String> {
        self.conn().execute("DELETE FROM song_requests WHERE id = ?1", [id]).map(|n| n > 0).map_err(db_error)
    }

    fn expire_requests(&mut self, now: NaiveDateTime) -> Result<(), String> {
        let before = time_text(now - Duration::hours(EXPIRES_HOURS));
        self.conn().execute("DELETE FROM song_requests WHERE asked_at < ?1", [before]).map(|_| ()).map_err(db_error)
    }

    /// Take the next request due on air, as an item for the playlist. `ahead` are the
    /// files already on the playlist and not played yet.
    pub(crate) fn take_request(&mut self, now: NaiveDateTime, ahead: &[String]) -> Result<Option<PlaylistItem>, String> {
        let config = self.request_config()?;
        if !config.enabled {
            return Ok(None);
        }
        self.expire_requests(now)?;
        if let Some(last) = self.kv_get("requests_placed")?.and_then(|t| NaiveDateTime::parse_from_str(&t, FORMAT).ok()) {
            // A clock set back must not hold them for long.
            if last <= now && now - last < Duration::minutes(i64::from(config.gap_minutes)) {
                return Ok(None);
            }
        }
        for request in self.song_requests()?.into_iter().filter(|r| r.approved) {
            // It may have changed since it was asked for; if it is coming anyway, it is done.
            let track = self.request_track(&config, request.track_id)?;
            self.remove_request(request.id)?;
            let Some(track) = track.filter(|t| !ahead.contains(&t.file_path) && std::path::Path::new(&t.file_path).is_file()) else {
                continue;
            };
            self.kv_set("requests_placed", &time_text(now))?;
            let mut item = PlaylistItem::new(track.file_path, track.title, track.artist, request.duration_ms);
            item.track_id = Some(track.id);
            return Ok(Some(item));
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::model::Category;

    fn at(minute: i64) -> NaiveDateTime {
        chrono::NaiveDate::from_ymd_opt(2027, 1, 15).unwrap().and_hms_opt(20, 0, 0).unwrap() + Duration::minutes(minute)
    }

    fn add(library: &MediaLibrary, title: &str, artist: &str, seconds: i64, path: &str) -> i64 {
        library
            .conn()
            .execute(
                "INSERT INTO tracks (title, artist, album, genre, duration_ms, file_path, search_key) VALUES (?1, ?2, 'Disc', 'Pop', ?3, ?4, ?5)",
                params![title, artist, seconds * 1000, path, fold(&format!("{title} {artist} Disc Pop"))],
            )
            .unwrap();
        library.conn().last_insert_rowid()
    }

    fn aired(library: &MediaLibrary, id: i64, artist: &str, when: NaiveDateTime) {
        library
            .conn()
            .execute(
                "INSERT INTO play_log (aired_at, ended_at, track_id, file_path, artist, kind, played_ms, reason, complete)
                 VALUES (?1, ?1, ?2, '', ?3, 'Music', 1, 'Finished', 1)",
                params![time_text(when), id, artist],
            )
            .unwrap();
    }

    fn open(config: RequestConfig) -> MediaLibrary {
        let mut library = MediaLibrary::open(":memory:").unwrap();
        library.save_request_config(&RequestConfig { enabled: true, ..config }).unwrap();
        library
    }

    fn category(name: &str, kind: ItemKind) -> Category {
        Category { id: 0, name: name.into(), kind, color: String::new(), parent_id: None, filter: None, separation: None }
    }

    #[test]
    fn listeners_find_songs_and_nothing_else() {
        let mut library = open(RequestConfig::default());
        let song = add(&library, "Camí de Mar", "Àngela", 200, "a.mp3");
        let other = add(&library, "Nit", "Bru", 200, "b.mp3");
        add(&library, "Careta de mar", "", 5, "c.mp3");
        add(&library, "Programa del mar", "", 3600, "d.mp3");
        let spot = add(&library, "Oferta mar", "Botiga", 90, "e.mp3");
        let spots = library.create_category(&category("Falques", ItemKind::Spot)).unwrap();
        library.add_tracks_to_category(spots, &[spot], 1.0).unwrap();
        let ids = |l: &MediaLibrary, q: &str| l.request_songs(q, 10).unwrap().iter().map(|s| s.id).collect::<Vec<_>>();
        assert_eq!(ids(&library, "mar"), [song]);
        assert_eq!(ids(&library, "CAMI angela"), [song]);
        assert_eq!(library.request_songs("nit", 10).unwrap(), [RequestSong { id: other, title: "Nit".into(), artist: "Bru".into() }]);
        for none in ["", " ", "m", "%", "%%", "__", "pop", "disc"] {
            assert!(ids(&library, none).is_empty(), "{none:?}");
        }
        assert_eq!(library.request_song(spot, at(0)).unwrap(), RequestResult::Refused);
        assert_eq!(library.request_song(999, at(0)).unwrap(), RequestResult::Refused);

        // Only the chosen categories.
        let hits = library.create_category(&category("Èxits", ItemKind::Music)).unwrap();
        library.add_tracks_to_category(hits, &[other], 1.0).unwrap();
        library.save_request_config(&RequestConfig { enabled: true, categories: vec![hits], ..Default::default() }).unwrap();
        assert!(ids(&library, "mar").is_empty());
        assert_eq!(library.request_song(song, at(0)).unwrap(), RequestResult::Refused);
        assert_eq!(library.request_song(other, at(0)).unwrap(), RequestResult::Queued);
        library.set_track_enabled(other, false).unwrap();
        assert!(ids(&library, "nit").is_empty());

        library.save_request_config(&RequestConfig::default()).unwrap();
        assert!(ids(&library, "mar").is_empty(), "off");
        assert_eq!(library.request_song(song, at(0)).unwrap(), RequestResult::Refused);
    }

    #[test]
    fn a_request_follows_the_rules() {
        let mut library = open(RequestConfig { max_waiting: 2, ..Default::default() });
        let songs: Vec<i64> = (0..5).map(|i| add(&library, &format!("Song {i}"), &format!("Artist {}", i.max(1)), 200, &format!("{i}.mp3"))).collect();
        let ask = |library: &mut MediaLibrary, i: usize, minute: i64| library.request_song(songs[i], at(minute)).unwrap();
        aired(&library, songs[2], "ARTIST 2", at(-60));
        assert_eq!(ask(&mut library, 2, 0), RequestResult::Recent, "it played an hour ago");
        aired(&library, 0, "artist 3", at(-20));
        assert_eq!(ask(&mut library, 3, 0), RequestResult::Recent, "its artist did, 20 minutes ago");
        assert_eq!(ask(&mut library, 3, 15), RequestResult::Queued);
        assert_eq!(ask(&mut library, 3, 16), RequestResult::Already);
        assert_eq!(ask(&mut library, 1, 16), RequestResult::Queued);
        assert_eq!(ask(&mut library, 0, 16), RequestResult::Recent, "the same artist is waiting");
        assert_eq!(ask(&mut library, 4, 16), RequestResult::Full);
        assert_eq!(ask(&mut library, 4, 15 + 6 * 60 + 5), RequestResult::Queued, "the old ones are forgotten");
        assert_eq!(library.song_requests().unwrap().len(), 1);
    }

    #[test]
    fn they_are_taken_in_order_and_apart() {
        let dir = std::env::temp_dir().join(format!("riars-requests-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut library = open(RequestConfig { approve: true, ..Default::default() });
        let songs: Vec<i64> = (0..4)
            .map(|i| {
                let path = dir.join(format!("{i}.mp3"));
                if i != 1 {
                    std::fs::write(&path, "x").unwrap();
                }
                add(&library, &format!("Song {i}"), &format!("Artist {i}"), 200, path.to_str().unwrap())
            })
            .collect();
        for &song in &songs {
            assert_eq!(library.request_song(song, at(0)).unwrap(), RequestResult::Waiting);
        }
        assert!(library.take_request(at(0), &[]).unwrap().is_none(), "nobody has accepted any");
        let ids: Vec<i64> = library.song_requests().unwrap().iter().map(|r| r.id).collect();
        for &id in &ids[..3] {
            assert!(library.approve_request(id).unwrap());
        }
        assert!(!library.approve_request(999).unwrap());
        // The first is on the playlist already, and the second has no file.
        let item = library.take_request(at(1), &[dir.join("0.mp3").to_string_lossy().into_owned()]).unwrap().unwrap();
        assert_eq!((item.track_id, item.title.as_str(), item.duration_ms, item.kind), (Some(songs[2]), "Song 2", 200_000, ItemKind::Music));
        assert_eq!(library.song_requests().unwrap().len(), 1);
        library.approve_request(ids[3]).unwrap();
        assert!(library.take_request(at(10), &[]).unwrap().is_none(), "too soon after the other");
        assert_eq!(library.take_request(at(11), &[]).unwrap().unwrap().track_id, Some(songs[3]));
        assert!(library.take_request(at(60), &[]).unwrap().is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn bad_settings_are_refused() {
        let mut library = MediaLibrary::open(":memory:").unwrap();
        for bad in [
            RequestConfig { max_waiting: 0, ..Default::default() },
            RequestConfig { max_waiting: 101, ..Default::default() },
            RequestConfig { gap_minutes: 241, ..Default::default() },
            RequestConfig { song_minutes: 1441, ..Default::default() },
            RequestConfig { artist_minutes: 1441, ..Default::default() },
            RequestConfig { categories: vec![7], ..Default::default() },
        ] {
            assert!(library.save_request_config(&bad).is_err(), "{bad:?}");
        }
        assert_eq!(library.request_config().unwrap(), RequestConfig::default());
    }
}
