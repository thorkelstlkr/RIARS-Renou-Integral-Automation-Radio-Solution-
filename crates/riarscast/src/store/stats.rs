//! What the statistics page shows (docs/riarscast-stats-4.md): sums of the listens and of
//! the pieces played of one station, and their rows for the CSV files.

use rusqlite::{params, OptionalExtension};
use serde::Serialize;

use super::Store;

/// The longest span asked for, in seconds: 92 days (90 are kept).
pub const MAX_SPAN: i64 = 92 * 86_400;
/// The countries and songs listed by name.
const TOP: usize = 20;

#[derive(Debug, Serialize, PartialEq)]
pub struct Stats {
    pub totals: Totals,
    pub days: Vec<Day>,
    pub clients: Clients,
    pub countries: Vec<CountryRow>,
    pub songs: Vec<SongRow>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Totals {
    pub listens: i64,
    /// Distinct listeners of each day, added up.
    pub visitors: i64,
    pub seconds: i64,
    /// Seconds of the average listen; 0 without listens.
    pub average: i64,
    /// The most listeners at once during a piece; 0 without pieces.
    pub peak: i64,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Day {
    /// "2026-12-21", in the time zone asked for.
    pub day: String,
    pub listens: i64,
    pub visitors: i64,
    pub seconds: i64,
}

#[derive(Debug, Serialize, PartialEq, Default)]
pub struct Clients {
    pub browser: i64,
    pub player: i64,
    pub bot: i64,
    pub other: i64,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct CountryRow {
    /// Two capital letters; `None` for the listens of no known country.
    pub code: Option<String>,
    pub listens: i64,
    pub seconds: i64,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct SongRow {
    pub artist: String,
    pub title: String,
    pub plays: i64,
    /// The average of listeners at the end minus listeners at the start, one decimal.
    pub change: f64,
    pub peak: i64,
}

/// One listen, for listens.csv.
#[derive(Debug, PartialEq)]
pub struct ListenRow {
    pub started: i64,
    pub ended: i64,
    pub client: String,
    pub country: Option<String>,
}

/// One piece played, for plays.csv.
#[derive(Debug, PartialEq)]
pub struct PlayRow {
    pub started: i64,
    pub ended: i64,
    pub kind: String,
    pub artist: String,
    pub title: String,
    pub listeners_start: i64,
    pub listeners_end: i64,
    pub listeners_peak: i64,
}

/// "2026-12-21" for a day number since 1970-01-01.
pub fn date_of(day: i64) -> String {
    let (y, m, d) = crate::country::civil(day);
    format!("{y:04}-{m:02}-{d:02}")
}

/// The listens counted: of the station, started in [from, to), robots apart.
const LISTENS: &str = "FROM listener_sessions s JOIN stations st ON st.id = s.station_id \
     WHERE st.slug = ?1 AND s.started >= ?2 AND s.started < ?3";
const PLAYS: &str = "FROM song_plays p JOIN stations st ON st.id = p.station_id \
     WHERE st.slug = ?1 AND p.started >= ?2 AND p.started < ?3";

/// The local time to split the days with, in seconds from UTC.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Zone {
    pub offset: i64,
    /// The clocks changed at this time; before it the offset was the second one.
    pub before: Option<(i64, i64)>,
}

impl Zone {
    fn day(&self, at: i64) -> i64 {
        let offset = self.before.filter(|(change, _)| at < *change).map_or(self.offset, |(_, old)| old);
        (at + offset).div_euclid(86_400)
    }
}

impl Store {
    /// The sums of `slug` for listens that started in [from, to). The caller checks the
    /// span.
    pub fn station_stats(&self, slug: &str, from: i64, to: i64, tz: Zone) -> Result<Stats, String> {
        let why = |e: rusqlite::Error| format!("Cannot read the statistics: {e}");
        let conn = &self.conn;

        let mut days: Vec<Day> = Vec::new();
        let (first, last) = (tz.day(from), tz.day(to - 1));
        for day in first..=last {
            days.push(Day { day: date_of(day), listens: 0, visitors: 0, seconds: 0 });
        }
        let mut by_day = conn
            .prepare_cached(&format!(
                "SELECT (s.started + CASE WHEN s.started < ?5 THEN ?6 ELSE ?4 END) / 86400, count(*), count(DISTINCT s.visitor), total(s.ended - s.started) \
                 {LISTENS} AND s.client != 'bot' GROUP BY 1"
            ))
            .map_err(why)?;
        let (change, old) = tz.before.unwrap_or((from, tz.offset));
        let rows = by_day
            .query_map(params![slug, from, to, tz.offset, change, old], |r| Ok((r.get::<_, i64>(0)?, r.get(1)?, r.get(2)?, r.get::<_, f64>(3)? as i64)))
            .map_err(why)?;
        for row in rows {
            let (day, listens, visitors, seconds) = row.map_err(why)?;
            if let Some(slot) = usize::try_from(day - first).ok().and_then(|i| days.get_mut(i)) {
                *slot = Day { day: slot.day.clone(), listens, visitors, seconds };
            }
        }

        let mut clients = Clients::default();
        let mut by_client = conn.prepare_cached(&format!("SELECT s.client, count(*) {LISTENS} GROUP BY 1")).map_err(why)?;
        let rows = by_client.query_map(params![slug, from, to], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))).map_err(why)?;
        for row in rows {
            let (client, n) = row.map_err(why)?;
            match client.as_str() {
                "browser" => clients.browser = n,
                "player" => clients.player = n,
                "bot" => clients.bot = n,
                _ => clients.other += n,
            }
        }

        let mut by_country = conn
            .prepare_cached(&format!(
                "SELECT s.country, count(*), total(s.ended - s.started) {LISTENS} AND s.client != 'bot' \
                 GROUP BY 1 ORDER BY 2 DESC, 1"
            ))
            .map_err(why)?;
        let rows = by_country
            .query_map(params![slug, from, to], |r| {
                Ok(CountryRow { code: r.get(0)?, listens: r.get(1)?, seconds: r.get::<_, f64>(2)? as i64 })
            })
            .map_err(why)?;
        let (mut countries, mut unknown) = (Vec::new(), None);
        for row in rows {
            let row = row.map_err(why)?;
            if row.code.is_none() {
                unknown = Some(row);
            } else if countries.len() < TOP {
                countries.push(row);
            }
        }
        countries.extend(unknown);

        let mut songs = conn
            .prepare_cached(&format!(
                "SELECT p.artist, p.title, count(*), avg(p.listeners_end - p.listeners_start), max(p.listeners_peak) \
                 {PLAYS} AND p.kind = 'music' GROUP BY p.artist, p.title ORDER BY 3 DESC, 5 DESC, 2, 1 LIMIT {TOP}"
            ))
            .map_err(why)?;
        let songs = songs
            .query_map(params![slug, from, to], |r| {
                Ok(SongRow {
                    artist: r.get(0)?,
                    title: r.get(1)?,
                    plays: r.get(2)?,
                    change: (r.get::<_, f64>(3)? * 10.0).round() / 10.0,
                    peak: r.get(4)?,
                })
            })
            .map_err(why)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(why)?;

        let peak: i64 = conn
            .query_row(&format!("SELECT coalesce(max(p.listeners_peak), 0) {PLAYS}"), params![slug, from, to], |r| r.get(0))
            .map_err(why)?;
        let listens: i64 = days.iter().map(|d| d.listens).sum();
        let seconds: i64 = days.iter().map(|d| d.seconds).sum();
        let totals = Totals {
            listens,
            visitors: days.iter().map(|d| d.visitors).sum(),
            seconds,
            average: if listens > 0 { seconds / listens } else { 0 },
            peak,
        };
        Ok(Stats { totals, days, clients, countries, songs })
    }

    /// The listens of `slug` that started in [from, to), oldest first; `None` when there
    /// are more than `max`.
    pub fn listen_rows(&self, slug: &str, from: i64, to: i64, max: usize) -> Result<Option<Vec<ListenRow>>, String> {
        let why = |e: rusqlite::Error| format!("Cannot read the listening history: {e}");
        let mut query = self
            .conn
            .prepare_cached(&format!("SELECT s.started, s.ended, s.client, s.country {LISTENS} ORDER BY s.started, s.id LIMIT ?4"))
            .map_err(why)?;
        let rows = query
            .query_map(params![slug, from, to, max as i64 + 1], |r| {
                Ok(ListenRow { started: r.get(0)?, ended: r.get(1)?, client: r.get(2)?, country: r.get(3)? })
            })
            .map_err(why)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(why)?;
        Ok((rows.len() <= max).then_some(rows))
    }

    /// The pieces `slug` played that started in [from, to), oldest first; `None` when
    /// there are more than `max`.
    pub fn play_rows(&self, slug: &str, from: i64, to: i64, max: usize) -> Result<Option<Vec<PlayRow>>, String> {
        let why = |e: rusqlite::Error| format!("Cannot read what was played: {e}");
        let mut query = self
            .conn
            .prepare_cached(&format!(
                "SELECT p.started, p.ended, p.kind, p.artist, p.title, p.listeners_start, p.listeners_end, p.listeners_peak \
                 {PLAYS} ORDER BY p.started, p.id LIMIT ?4"
            ))
            .map_err(why)?;
        let rows = query
            .query_map(params![slug, from, to, max as i64 + 1], |r| {
                Ok(PlayRow {
                    started: r.get(0)?,
                    ended: r.get(1)?,
                    kind: r.get(2)?,
                    artist: r.get(3)?,
                    title: r.get(4)?,
                    listeners_start: r.get(5)?,
                    listeners_end: r.get(6)?,
                    listeners_peak: r.get(7)?,
                })
            })
            .map_err(why)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(why)?;
        Ok((rows.len() <= max).then_some(rows))
    }

    /// Whether the station exists (a 404 rather than empty statistics).
    pub fn has_station(&self, slug: &str) -> Result<bool, String> {
        self.conn
            .query_row("SELECT 1 FROM stations WHERE slug = ?1", [slug], |_| Ok(()))
            .optional()
            .map(|found| found.is_some())
            .map_err(|e| format!("Cannot read the stations: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::listeners::{Client, Closed};
    use crate::plays::{Kind, Played};
    use crate::store::NewStation;

    const DAY: i64 = 86_400;
    /// 2026-12-20 00:00 UTC.
    const T0: i64 = 1_797_724_800;

    fn store() -> Store {
        let mut store = Store::open(":memory:").unwrap();
        store.add(&NewStation { slug: "uno".into(), name: "Uno".into(), lang: "es".into() }, 9).unwrap();
        store.add(&NewStation { slug: "dos".into(), name: "Dos".into(), lang: "es".into() }, 9).unwrap();
        store
    }

    fn listen(station: &str, started: i64, secs: i64, client: Client, visitor: u8, country: Option<&[u8; 2]>) -> Closed {
        Closed { station: station.into(), started, ended: started + secs, client, visitor: [visitor; 16], country: country.copied() }
    }

    fn played(station: &str, started: i64, kind: Kind, title: &str, start: i64, end: i64, peak: i64) -> Played {
        Played {
            station: station.into(),
            started,
            ended: started + 180,
            kind,
            artist: "A".into(),
            title: title.into(),
            listeners_start: start,
            listeners_end: end,
            listeners_peak: peak,
        }
    }

    fn zone(offset: i64) -> Zone {
        Zone { offset, before: None }
    }

    #[test]
    fn sums_by_day_without_robots() {
        let mut s = store();
        s.record_sessions(&[
            listen("uno", T0 + 10, 100, Client::Player, 1, Some(b"ES")),
            listen("uno", T0 + 20, 300, Client::Browser, 1, Some(b"ES")),
            listen("uno", T0 + DAY + 5, 60, Client::Player, 2, None),
            listen("uno", T0 + 30, 999, Client::Bot, 3, Some(b"US")),
            listen("dos", T0 + 40, 500, Client::Player, 4, Some(b"FR")),
            // Outside [from, to).
            listen("uno", T0 - 1, 50, Client::Player, 5, Some(b"ES")),
            listen("uno", T0 + 3 * DAY, 50, Client::Player, 5, Some(b"ES")),
        ])
        .unwrap();
        let stats = s.station_stats("uno", T0, T0 + 3 * DAY, zone(0)).unwrap();
        assert_eq!(stats.totals, Totals { listens: 3, visitors: 2, seconds: 460, average: 153, peak: 0 });
        let days: Vec<(&str, i64, i64, i64)> = stats.days.iter().map(|d| (d.day.as_str(), d.listens, d.visitors, d.seconds)).collect();
        assert_eq!(days, vec![("2026-12-20", 2, 1, 400), ("2026-12-21", 1, 1, 60), ("2026-12-22", 0, 0, 0)]);
        assert_eq!(stats.clients, Clients { browser: 1, player: 2, bot: 1, other: 0 });
        assert_eq!(
            stats.countries,
            vec![
                CountryRow { code: Some("ES".into()), listens: 2, seconds: 400 },
                CountryRow { code: None, listens: 1, seconds: 60 },
            ]
        );
    }

    #[test]
    fn the_time_zone_moves_the_days() {
        let mut s = store();
        // 23:30 UTC is the next day an hour east.
        s.record_sessions(&[listen("uno", T0 + DAY - 1800, 60, Client::Player, 1, None)]).unwrap();
        let utc = s.station_stats("uno", T0, T0 + 2 * DAY, zone(0)).unwrap();
        assert_eq!(utc.days.iter().map(|d| d.listens).collect::<Vec<_>>(), vec![1, 0]);
        let east = s.station_stats("uno", T0, T0 + 2 * DAY, zone(3600)).unwrap();
        assert_eq!(east.days[0].day, "2026-12-20");
        assert_eq!(east.days.iter().map(|d| d.listens).collect::<Vec<_>>(), vec![0, 1, 0]);
    }

    #[test]
    fn a_clock_change_keeps_the_days_before_it() {
        let mut s = store();
        // 22:30 UTC on both days; the clocks go back an hour between them.
        let late = T0 + DAY - 5400;
        s.record_sessions(&[
            listen("uno", late, 60, Client::Player, 1, None),
            listen("uno", late + DAY, 60, Client::Player, 1, None),
        ])
        .unwrap();
        let zone = Zone { offset: 3600, before: Some((T0 + DAY + 3600, 7200)) };
        let stats = s.station_stats("uno", T0, T0 + 2 * DAY, zone).unwrap();
        // The first at 00:30 of the 21st, the second at 23:30 of the same day.
        let days: Vec<_> = stats.days.iter().map(|d| (d.day.as_str(), d.listens)).collect();
        assert_eq!(days, vec![("2026-12-20", 0), ("2026-12-21", 2), ("2026-12-22", 0)]);
    }

    #[test]
    fn twenty_countries_and_the_unknown() {
        let mut s = store();
        let mut closed = Vec::new();
        for i in 0..25u8 {
            let code = [b'A' + i, b'A'];
            for n in 0..=i {
                closed.push(listen("uno", T0 + i64::from(n), 10, Client::Player, n, Some(&code)));
            }
        }
        closed.push(listen("uno", T0, 10, Client::Player, 0, None));
        s.record_sessions(&closed).unwrap();
        let stats = s.station_stats("uno", T0, T0 + DAY, zone(0)).unwrap();
        assert_eq!(stats.countries.len(), 21);
        assert_eq!(stats.countries[0].code.as_deref(), Some("YA"));
        assert_eq!(stats.countries[19].code.as_deref(), Some("FA"));
        assert_eq!(stats.countries[20], CountryRow { code: None, listens: 1, seconds: 10 });
    }

    #[test]
    fn songs_are_music_only_with_their_average_change() {
        let mut s = store();
        s.record_plays(&[
            played("uno", T0, Kind::Music, "Uno", 10, 12, 14),
            played("uno", T0 + 200, Kind::Music, "Uno", 10, 9, 11),
            played("uno", T0 + 400, Kind::Music, "Uno", 10, 10, 10),
            played("uno", T0 + 600, Kind::Music, "Dos", 5, 2, 6),
            played("uno", T0 + 800, Kind::Jingle, "Jingle", 1, 1, 40),
            played("dos", T0, Kind::Music, "Otra", 1, 1, 1),
        ])
        .unwrap();
        let stats = s.station_stats("uno", T0, T0 + DAY, zone(0)).unwrap();
        assert_eq!(
            stats.songs,
            vec![
                SongRow { artist: "A".into(), title: "Uno".into(), plays: 3, change: 0.3, peak: 14 },
                SongRow { artist: "A".into(), title: "Dos".into(), plays: 1, change: -3.0, peak: 6 },
            ]
        );
        // The peak counts every piece, the jingle too.
        assert_eq!(stats.totals.peak, 40);
    }

    #[test]
    fn rows_stop_at_the_limit() {
        let mut s = store();
        s.record_sessions(&[
            listen("uno", T0 + 1, 10, Client::Bot, 1, Some(b"ES")),
            listen("uno", T0, 10, Client::Player, 1, None),
        ])
        .unwrap();
        s.record_plays(&[played("uno", T0, Kind::Music, "Uno", 1, 2, 3)]).unwrap();
        let rows = s.listen_rows("uno", T0, T0 + DAY, 2).unwrap().unwrap();
        assert_eq!(rows[0], ListenRow { started: T0, ended: T0 + 10, client: "player".into(), country: None });
        assert_eq!(rows[1].country.as_deref(), Some("ES"));
        assert_eq!(s.listen_rows("uno", T0, T0 + DAY, 1).unwrap(), None);
        assert_eq!(s.play_rows("uno", T0, T0 + DAY, 1).unwrap().unwrap()[0].title, "Uno");
        assert!(s.play_rows("dos", T0, T0 + DAY, 1).unwrap().unwrap().is_empty());
        assert!(s.has_station("uno").unwrap());
        assert!(!s.has_station("tres").unwrap());
    }
}
