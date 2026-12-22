//! What each station puts on air, piece by piece, with the listeners it found and left
//! (`docs/riarscast-stats-2.md`). Kept in memory until the piece ends; no network here.

use std::collections::HashMap;

/// The longest text kept of an artist, a title or a DJ's name.
const MAX_TEXT: usize = 200;
/// The furthest into a piece believed: a day.
const MAX_POSITION_MS: u64 = 86_400_000;
/// A piece whose position goes back more than this has started again.
const BACK_MS: u64 = 5_000;
/// Nothing heard of a station for this long closes what it had on air.
const SILENT_FOR: i64 = 300;

/// The role of a piece on air: riars-core's `ItemKind`, or a remote DJ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Music,
    Jingle,
    Bumper,
    StationId,
    Sweeper,
    Promo,
    Spot,
    Program,
    Bed,
    Other,
    Dj,
}

impl Kind {
    /// The name kept in the database.
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Music => "music",
            Kind::Jingle => "jingle",
            Kind::Bumper => "bumper",
            Kind::StationId => "station_id",
            Kind::Sweeper => "sweeper",
            Kind::Promo => "promo",
            Kind::Spot => "spot",
            Kind::Program => "program",
            Kind::Bed => "bed",
            Kind::Other => "other",
            Kind::Dj => "dj",
        }
    }

    /// `ItemKind` as riars-server writes it; anything else is `Other`.
    pub fn from_item_kind(name: &str) -> Kind {
        match name {
            "Music" => Kind::Music,
            "Jingle" => Kind::Jingle,
            "Bumper" => Kind::Bumper,
            "StationId" => Kind::StationId,
            "Sweeper" => Kind::Sweeper,
            "Promo" => Kind::Promo,
            "Spot" => Kind::Spot,
            "Program" => Kind::Program,
            "Bed" => Kind::Bed,
            _ => Kind::Other,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NowPlaying {
    pub kind: Kind,
    pub artist: String,
    pub title: String,
    pub position_ms: u64,
}

/// What a station has on air in one turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Air {
    /// The station did not answer.
    Unknown,
    Silent,
    Playing(NowPlaying),
}

fn text(value: &serde_json::Value) -> String {
    value.as_str().unwrap_or("").trim().chars().take(MAX_TEXT).collect()
}

/// What riars-server's `GET /api/v1/status` says is on air. Never `Unknown`.
pub fn read_status(status: &serde_json::Value) -> Air {
    let engine = &status["engine"];
    let position_ms = engine["position_ms"].as_u64().unwrap_or(0).min(MAX_POSITION_MS);
    // Their name, not the title they send (`remote_dj`): the row is the whole show.
    let mut dj = text(&engine["remote_dj_name"]);
    if dj.is_empty() {
        dj = text(&engine["remote_dj"]);
    }
    if !dj.is_empty() {
        return Air::Playing(NowPlaying { kind: Kind::Dj, artist: String::new(), title: dj, position_ms });
    }
    let item = &engine["on_air"];
    if engine["state"] != "Playing" || !item.is_object() {
        return Air::Silent;
    }
    Air::Playing(NowPlaying {
        kind: Kind::from_item_kind(item["kind"].as_str().unwrap_or("")),
        artist: text(&item["artist"]),
        title: text(&item["title"]),
        position_ms,
    })
}

/// A piece that went on air and came off it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Played {
    pub station: String,
    pub started: i64,
    pub ended: i64,
    pub kind: Kind,
    pub artist: String,
    pub title: String,
    pub listeners_start: i64,
    pub listeners_end: i64,
    pub listeners_peak: i64,
}

struct Open {
    kind: Kind,
    artist: String,
    title: String,
    started: i64,
    last_seen: i64,
    position_ms: u64,
    listeners_start: i64,
    listeners_end: i64,
    listeners_peak: i64,
}

impl Open {
    fn same_piece(&self, now: &NowPlaying) -> bool {
        self.kind == now.kind && self.artist == now.artist && self.title == now.title
    }

    fn close(self, station: &str, ended: i64) -> Option<Played> {
        if ended - self.started < 1 {
            return None;
        }
        Some(Played {
            station: station.to_string(),
            started: self.started,
            ended,
            kind: self.kind,
            artist: self.artist,
            title: self.title,
            listeners_start: self.listeners_start,
            listeners_end: self.listeners_end,
            listeners_peak: self.listeners_peak,
        })
    }
}

/// One station: what it has on air, when it last answered and when its last piece ended.
#[derive(Default)]
struct Station {
    open: Option<Open>,
    answered: i64,
    last_ended: Option<i64>,
}

/// What every station has on air now.
#[derive(Default)]
pub struct Plays {
    stations: HashMap<String, Station>,
}

impl Plays {
    pub fn new() -> Plays {
        Plays::default()
    }

    /// One station in this turn, with its listeners: the piece that ended, if one did.
    pub fn seen(&mut self, station: &str, air: Air, listeners: i64, now: i64) -> Option<Played> {
        let now_playing = match air {
            Air::Unknown => return None,
            Air::Silent => None,
            Air::Playing(mut p) => {
                p.position_ms = p.position_ms.min(MAX_POSITION_MS);
                Some(p)
            }
        };
        let listeners = listeners.max(0);
        let entry = self.stations.entry(station.to_string()).or_default();
        entry.answered = now;
        let Some(p) = now_playing else {
            let open = entry.open.take()?;
            let ended = open.last_seen;
            return finish(entry, station, open, ended);
        };
        let began = now.saturating_sub((p.position_ms / 1000) as i64);
        if let Some(open) = entry.open.as_mut() {
            if open.same_piece(&p) && p.position_ms.saturating_add(BACK_MS) >= open.position_ms {
                open.last_seen = now;
                open.position_ms = p.position_ms;
                open.listeners_end = listeners;
                open.listeners_peak = open.listeners_peak.max(listeners);
                return None;
            }
        }
        let ended = entry.open.as_ref().map(|open| open.last_seen.max(began).min(now));
        let played = match (entry.open.take(), ended) {
            (Some(open), Some(ended)) => finish(entry, station, open, ended),
            _ => None,
        };
        let started = entry.last_ended.map_or(began, |last| began.max(last)).min(now);
        entry.open = Some(Open {
            kind: p.kind,
            artist: p.artist,
            title: p.title,
            started,
            last_seen: now,
            position_ms: p.position_ms,
            listeners_start: listeners,
            listeners_end: listeners,
            listeners_peak: listeners,
        });
        played
    }

    /// The stations whose stream is on air now: what the others had is closed.
    pub fn on_air(&mut self, stations: &[String]) -> Vec<Played> {
        let gone: Vec<String> = self
            .stations
            .iter()
            .filter(|(name, s)| s.open.is_some() && !stations.contains(name))
            .map(|(name, _)| name.clone())
            .collect();
        gone.into_iter().filter_map(|s| self.close(&s)).collect()
    }

    /// What stations unheard of for more than 300 s had on air, closed where last seen.
    pub fn expire(&mut self, now: i64) -> Vec<Played> {
        let quiet: Vec<String> = self
            .stations
            .iter()
            .filter(|(_, s)| s.open.is_some() && now.saturating_sub(s.answered) > SILENT_FOR)
            .map(|(name, _)| name.clone())
            .collect();
        quiet.into_iter().filter_map(|s| self.close(&s)).collect()
    }

    /// Stations with a piece on air.
    pub fn len(&self) -> usize {
        self.stations.values().filter(|s| s.open.is_some()).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Close the station's piece where last seen. The station stays, with when that piece
    /// ended, so a piece it starts later does not begin before.
    fn close(&mut self, station: &str) -> Option<Played> {
        let entry = self.stations.get_mut(station)?;
        let open = entry.open.take()?;
        let ended = open.last_seen;
        finish(entry, station, open, ended)
    }
}

fn finish(entry: &mut Station, station: &str, open: Open, ended: i64) -> Option<Played> {
    let played = open.close(station, ended)?;
    entry.last_ended = Some(played.ended);
    Some(played)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn song(artist: &str, title: &str, position_ms: u64) -> Air {
        Air::Playing(NowPlaying { kind: Kind::Music, artist: artist.into(), title: title.into(), position_ms })
    }

    #[test]
    fn the_status_says_what_is_on_air() {
        let status = |engine: serde_json::Value| read_status(&json!({ "engine": engine }));
        let playing = status(json!({
            "state": "Playing", "position_ms": 61_500, "remote_dj": null,
            "on_air": { "artist": " Rosalía ", "title": "Malamente", "kind": "Music" }
        }));
        assert_eq!(playing, song("Rosalía", "Malamente", 61_500));
        for (name, kind) in [
            ("Music", Kind::Music),
            ("Jingle", Kind::Jingle),
            ("Bumper", Kind::Bumper),
            ("StationId", Kind::StationId),
            ("Sweeper", Kind::Sweeper),
            ("Promo", Kind::Promo),
            ("Spot", Kind::Spot),
            ("Program", Kind::Program),
            ("Bed", Kind::Bed),
            ("Other", Kind::Other),
            ("Hologram", Kind::Other),
        ] {
            let air = status(json!({ "state": "Playing", "on_air": { "artist": "", "title": "x", "kind": name } }));
            let Air::Playing(p) = air else { panic!("{name}") };
            assert_eq!(p.kind, kind, "{name}");
        }
        assert_eq!(Kind::StationId.as_str(), "station_id");
        let dj = status(json!({ "state": "Paused", "remote_dj": "Marta", "on_air": null, "position_ms": 3000 }));
        assert_eq!(
            dj,
            Air::Playing(NowPlaying { kind: Kind::Dj, artist: String::new(), title: "Marta".into(), position_ms: 3000 })
        );
        let show = status(json!({ "remote_dj": "Ana - Uno", "remote_dj_name": "Marta", "position_ms": 3000 }));
        assert_eq!(show, dj, "the title the DJ sends does not split the show");
        assert_eq!(status(json!({ "state": "Stopped", "on_air": null })), Air::Silent);
        assert_eq!(status(json!({ "state": "Paused", "on_air": { "title": "x", "kind": "Music" } })), Air::Silent);
        assert_eq!(status(json!({ "state": "Playing", "on_air": null })), Air::Silent);
        assert_eq!(status(json!({ "state": "Playing", "remote_dj": "  ", "on_air": null })), Air::Silent);
        assert_eq!(read_status(&json!({})), Air::Silent);
        let long = status(json!({
            "state": "Playing", "position_ms": u64::MAX,
            "on_air": { "artist": "ñ".repeat(300), "title": "t", "kind": "Music" }
        }));
        let Air::Playing(p) = long else { panic!() };
        assert_eq!((p.artist.chars().count(), p.position_ms), (200, MAX_POSITION_MS));
    }

    #[test]
    fn a_piece_opens_follows_and_closes_with_its_listeners() {
        let mut plays = Plays::new();
        assert_eq!(plays.seen("uno", song("A", "a", 10_000), 4, 1000), None);
        assert_eq!(plays.seen("uno", song("A", "a", 25_000), 9, 1015), None);
        assert_eq!(plays.seen("uno", song("A", "a", 40_000), -3, 1030), None);
        assert_eq!(plays.len(), 1);
        // The next piece began 5 s ago: the first ended then.
        let played = plays.seen("uno", song("B", "b", 5_000), 2, 1045).unwrap();
        assert_eq!(
            played,
            Played {
                station: "uno".into(),
                started: 990,
                ended: 1040,
                kind: Kind::Music,
                artist: "A".into(),
                title: "a".into(),
                listeners_start: 4,
                listeners_end: 0,
                listeners_peak: 9,
            }
        );
        let next = plays.seen("uno", Air::Silent, 0, 1060).unwrap();
        assert_eq!((next.started, next.ended, next.title.as_str()), (1040, 1045, "b"));
        assert!(plays.is_empty());
    }

    #[test]
    fn the_same_piece_again_from_the_start_is_a_new_play() {
        let mut plays = Plays::new();
        plays.seen("uno", song("A", "a", 0), 1, 1000);
        plays.seen("uno", song("A", "a", 120_000), 1, 1120);
        // Back by more than 5 s.
        let played = plays.seen("uno", song("A", "a", 2_000), 1, 1135).unwrap();
        assert_eq!((played.started, played.ended), (1000, 1133));
        // A little back is the same play (a late answer).
        assert_eq!(plays.seen("uno", song("A", "a", 1_000), 1, 1150), None);
    }

    #[test]
    fn not_knowing_closes_nothing_until_it_lasts() {
        let mut plays = Plays::new();
        plays.seen("uno", song("A", "a", 0), 1, 1000);
        plays.seen("uno", song("A", "a", 15_000), 1, 1015);
        assert_eq!(plays.seen("uno", Air::Unknown, 1, 1030), None);
        assert!(plays.expire(1315).is_empty());
        let played = plays.expire(1316);
        assert_eq!(played.len(), 1);
        assert_eq!((played[0].started, played[0].ended), (1000, 1015));
        assert!(plays.is_empty());
    }

    #[test]
    fn a_stream_that_goes_closes_its_piece() {
        let mut plays = Plays::new();
        plays.seen("uno", song("A", "a", 0), 1, 1000);
        plays.seen("dos", song("B", "b", 0), 1, 1000);
        plays.seen("uno", song("A", "a", 15_000), 1, 1015);
        plays.seen("dos", song("B", "b", 15_000), 1, 1015);
        let played = plays.on_air(&["dos".to_string()]);
        assert_eq!(played.len(), 1);
        assert_eq!(played[0].station, "uno");
        assert_eq!(plays.len(), 1);
    }

    #[test]
    fn a_stream_that_comes_back_does_not_begin_before_its_last_piece_ended() {
        let mut plays = Plays::new();
        plays.seen("uno", song("A", "a", 0), 1, 1000);
        plays.seen("uno", song("A", "a", 15_000), 1, 1015);
        assert_eq!(plays.on_air(&[]).len(), 1);
        plays.seen("uno", song("B", "b", 30_000), 1, 1030);
        let played = plays.seen("uno", Air::Silent, 1, 1045).unwrap();
        assert_eq!((played.started, played.ended), (1015, 1030));
        // An absurd position is cut to a day and overflows nothing.
        let huge = Air::Playing(NowPlaying { kind: Kind::Music, artist: "C".into(), title: "c".into(), position_ms: u64::MAX });
        assert_eq!(plays.seen("uno", huge.clone(), 1, 200_000), None);
        assert_eq!(plays.seen("uno", huge, 1, 200_015), None);
    }

    #[test]
    fn a_piece_shorter_than_a_second_is_dropped() {
        let mut plays = Plays::new();
        plays.seen("uno", song("A", "a", 0), 1, 1000);
        assert_eq!(plays.seen("uno", Air::Silent, 1, 1000), None);
        // Nor does a new piece start before the last one ended.
        plays.seen("uno", song("A", "a", 0), 1, 1000);
        plays.seen("uno", song("A", "a", 10_000), 1, 1010);
        plays.seen("uno", Air::Silent, 1, 1015);
        plays.seen("uno", song("B", "b", 60_000), 1, 1020);
        let played = plays.seen("uno", Air::Silent, 1, 1030).unwrap();
        assert_eq!((played.started, played.ended), (1010, 1020));
    }
}
