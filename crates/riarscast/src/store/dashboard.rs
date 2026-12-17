//! What the panel's front page shows (docs/riarscast-dashboard.md): the hours each station
//! was on air and its listeners, who is signed in, and each user's arrangement of it.

use rusqlite::{params, OptionalExtension};
use serde::Serialize;

use super::Store;

/// Hours of history kept: 90 days.
const KEEP: i64 = 90 * 24;
/// Signed in and seen in this many seconds: the panel asks every 15.
const ONLINE: i64 = 180;
pub const LAYOUT_MAX: usize = 4096;

/// A stretch of `step` hours from `from`, `count` times. Hours are of the Unix time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span {
    pub from: i64,
    pub step: i64,
    pub count: usize,
}

impl Span {
    /// Only what the page asks for: hours, quarters of a day or days, a month at most.
    pub fn new(from: i64, step: i64, now: i64) -> Option<Span> {
        let hours = (now / 3600).checked_sub(from)?.checked_add(1)?;
        if !matches!(step, 1 | 6 | 24) || hours < 1 || hours > 32 * step {
            return None;
        }
        Some(Span { from, step, count: ((hours + step - 1) / step) as usize })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct History {
    /// Minutes on air in each stretch.
    pub minutes: Vec<i64>,
    /// Mean of the listeners while on air.
    pub listeners: Vec<f64>,
    pub peak: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Online {
    pub username: String,
    pub last_seen: i64,
}

impl Store {
    /// One minute on air of each of these stations, with its listeners. Names that are no
    /// station are left out.
    pub fn record_minute(&mut self, live: &[(String, i64)], now: i64) -> Result<(), String> {
        let why = |e: rusqlite::Error| format!("Cannot save the stations' history: {e}");
        let tx = self.conn.transaction().map_err(why)?;
        for (slug, listeners) in live {
            tx.execute(
                "INSERT INTO station_hours (station_id, hour, minutes, listeners, peak) \
                 SELECT id, ?2, 1, ?3, ?3 FROM stations WHERE slug = ?1 \
                 ON CONFLICT (station_id, hour) DO UPDATE SET minutes = minutes + 1, \
                 listeners = listeners + excluded.listeners, peak = max(peak, excluded.peak) WHERE minutes < 60",
                params![slug, now / 3600, listeners],
            )
            .map_err(why)?;
        }
        tx.commit().map_err(why)
    }

    pub fn prune_hours(&self, now: i64) -> Result<usize, String> {
        self.conn
            .execute("DELETE FROM station_hours WHERE hour < ?1", [now / 3600 - KEEP])
            .map_err(|e| format!("Cannot clean up the stations' history: {e}"))
    }

    /// The first hour with any history.
    pub fn first_hour(&self) -> Result<Option<i64>, String> {
        self.conn
            .query_row("SELECT min(hour) FROM station_hours", [], |r| r.get(0))
            .map_err(|e| format!("Cannot read the stations' history: {e}"))
    }

    pub fn history(&self, station_id: i64, span: Span) -> Result<History, String> {
        let why = |e: rusqlite::Error| format!("Cannot read the history of station {station_id}: {e}");
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT (hour - ?2) / ?3, sum(minutes), sum(listeners), max(peak) FROM station_hours \
                 WHERE station_id = ?1 AND hour >= ?2 GROUP BY 1",
            )
            .map_err(why)?;
        let rows = stmt
            .query_map(params![station_id, span.from, span.step], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?))
            })
            .map_err(why)?;
        let mut out = History { minutes: vec![0; span.count], listeners: vec![0.0; span.count], peak: 0 };
        for row in rows {
            let (at, minutes, listeners, peak) = row.map_err(why)?;
            let at = at as usize;
            if at < span.count && minutes > 0 {
                out.minutes[at] = minutes;
                out.listeners[at] = (listeners as f64 / minutes as f64 * 10.0).round() / 10.0;
                out.peak = out.peak.max(peak);
            }
        }
        Ok(out)
    }

    /// Who uses the panel now, the last seen first.
    pub fn online(&self, now: i64) -> Result<Vec<Online>, String> {
        let why = |e: rusqlite::Error| format!("Cannot read who is signed in: {e}");
        let mut stmt = self
            .conn
            .prepare(
                "SELECT u.username, max(s.last_seen) AS seen FROM sessions s JOIN users u ON u.id = s.user_id \
                 WHERE s.pending_totp = 0 AND s.last_seen > ?1 GROUP BY u.id ORDER BY seen DESC, u.username LIMIT 50",
            )
            .map_err(why)?;
        let rows = stmt.query_map([now - ONLINE], |r| Ok(Online { username: r.get(0)?, last_seen: r.get(1)? })).map_err(why)?;
        rows.collect::<Result<_, _>>().map_err(why)
    }

    /// The user's arrangement of the page, as the page wrote it.
    pub fn layout(&self, user_id: i64) -> Result<Option<String>, String> {
        self.conn
            .query_row("SELECT layout FROM dashboards WHERE user_id = ?1", [user_id], |r| r.get(0))
            .optional()
            .map_err(|e| format!("Cannot read a dashboard: {e}"))
    }

    pub fn set_layout(&self, user_id: i64, layout: &str) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO dashboards (user_id, layout) VALUES (?1, ?2) \
                 ON CONFLICT (user_id) DO UPDATE SET layout = excluded.layout",
                params![user_id, layout],
            )
            .map(drop)
            .map_err(|e| format!("Cannot save a dashboard: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::station::NewStation;

    #[test]
    fn minutes_on_air_add_up_by_stretches() {
        let mut store = Store::open(":memory:").unwrap();
        let id = store.add(&NewStation { slug: "uno".into(), name: "Uno".into(), lang: "es".into() }, 9).unwrap().id;
        assert_eq!(store.first_hour().unwrap(), None);
        let hour = 500_000;
        let live = |n| vec![("uno".to_string(), n), ("nadie".to_string(), 9)];
        for minute in 0..70 {
            // A clock that repeats an hour never gives it more than 60 minutes.
            store.record_minute(&live(if minute < 30 { 2 } else { 4 }), hour * 3600 + minute % 60).unwrap();
        }
        store.record_minute(&live(7), (hour + 2) * 3600).unwrap();
        let now = (hour + 2) * 3600 + 5;
        let hours = store.history(id, Span::new(hour - 1, 1, now).unwrap()).unwrap();
        assert_eq!(hours, History { minutes: vec![0, 60, 0, 1], listeners: vec![0.0, 3.0, 0.0, 7.0], peak: 7 });
        let days = store.history(id, Span::new(hour, 24, now).unwrap()).unwrap();
        assert_eq!((days.minutes, days.listeners), (vec![61], vec![3.1]));
        assert_eq!(store.first_hour().unwrap(), Some(hour));
        store.prune_hours((hour + KEEP + 1) * 3600).unwrap();
        assert_eq!(store.first_hour().unwrap(), Some(hour + 2));
        store.remove("uno").unwrap();
        assert_eq!(store.first_hour().unwrap(), None);
    }

    #[test]
    fn only_the_spans_of_the_page() {
        let now = 500_000 * 3600;
        assert_eq!(Span::new(500_000 - 23, 1, now), Some(Span { from: 499_977, step: 1, count: 24 }));
        assert_eq!(Span::new(500_000 - 24, 24, now).unwrap().count, 2);
        for (from, step) in [(500_000 - 40, 1), (500_001, 1), (500_000, 2), (0, 24), (i64::MIN + 5_000_000, 24), (500_000, 0)] {
            assert_eq!(Span::new(from, step, now), None, "{from} {step}");
        }
    }
}
