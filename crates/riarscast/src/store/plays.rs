//! What went on air and the listeners it found and left (docs/riarscast-stats-2.md).

use rusqlite::params;

use super::Store;
use crate::plays::Played;

/// Seconds of history kept: 90 days, as the listens.
const KEEP: i64 = 90 * 86_400;

impl Store {
    /// Save these pieces in one transaction. Those of a station that no longer exists are
    /// left out.
    pub fn record_plays(&mut self, played: &[Played]) -> Result<(), String> {
        if played.is_empty() {
            return Ok(());
        }
        let why = |e: rusqlite::Error| format!("Cannot save what played: {e}");
        let tx = self.conn.transaction().map_err(why)?;
        {
            let mut insert = tx
                .prepare_cached(
                    "INSERT INTO song_plays (station_id, started, ended, kind, artist, title, \
                     listeners_start, listeners_end, listeners_peak) \
                     SELECT id, start, ?3, ?4, ?5, ?6, ?7, ?8, ?9 FROM (SELECT id, max(?2, coalesce((SELECT max(ended) FROM song_plays WHERE station_id = stations.id \
                     AND started >= ?2 - 86400 AND started <= ?3 AND ended <= ?3), ?2)) AS start FROM stations WHERE slug = ?1) \
                     WHERE start <> ?3",
                )
                .map_err(why)?;
            for p in played {
                insert
                    .execute(params![
                        p.station,
                        p.started,
                        p.ended,
                        p.kind.as_str(),
                        p.artist,
                        p.title,
                        p.listeners_start,
                        p.listeners_end,
                        p.listeners_peak
                    ])
                    .map_err(why)?;
            }
        }
        tx.commit().map_err(why)
    }

    /// Delete what ended more than 90 days before `now`.
    pub fn prune_plays(&self, now: i64) -> Result<usize, String> {
        self.conn
            .execute("DELETE FROM song_plays WHERE ended < ?1", [now - KEEP])
            .map_err(|e| format!("Cannot clean up the history of what played: {e}"))
    }

    /// How many pieces a station has saved (tests and, later, the statistics page).
    pub fn play_count(&self, slug: &str) -> Result<i64, String> {
        self.conn
            .query_row(
                "SELECT count(*) FROM song_plays JOIN stations ON stations.id = station_id WHERE slug = ?1",
                [slug],
                |r| r.get(0),
            )
            .map_err(|e| format!("Cannot read the history of what played: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plays::Kind;
    use crate::store::NewStation;

    fn played(station: &str, started: i64, ended: i64) -> Played {
        Played {
            station: station.into(),
            started,
            ended,
            kind: Kind::Music,
            artist: "Artista".into(),
            title: "Canción".into(),
            listeners_start: 3,
            listeners_end: 5,
            listeners_peak: 6,
        }
    }

    #[test]
    fn plays_are_saved_pruned_and_go_with_their_station() {
        let mut store = Store::open(":memory:").unwrap();
        store.add(&NewStation { slug: "uno".into(), name: "Uno".into(), lang: "es".into() }, 9).unwrap();
        let day = 86_400;
        store.record_plays(&[played("uno", 10, 200), played("nadie", 10, 200), played("uno", 100 * day, 100 * day + 180)]).unwrap();
        assert_eq!(store.play_count("uno").unwrap(), 2);
        let kind: String = store.conn.query_row("SELECT kind FROM song_plays LIMIT 1", [], |r| r.get(0)).unwrap();
        assert_eq!(kind, "music");
        assert_eq!(store.prune_plays(100 * day + 5).unwrap(), 1);
        assert_eq!(store.play_count("uno").unwrap(), 1);
        store.remove("uno").unwrap();
        let left: i64 = store.conn.query_row("SELECT count(*) FROM song_plays", [], |r| r.get(0)).unwrap();
        assert_eq!(left, 0);
    }

    #[test]
    fn a_piece_seen_again_after_a_restart_is_not_counted_twice() {
        let mut store = Store::open(":memory:").unwrap();
        for slug in ["uno", "dos"] {
            store.add(&NewStation { slug: slug.into(), name: slug.into(), lang: "es".into() }, 9).unwrap();
        }
        store.record_plays(&[played("uno", 1000, 1100)]).unwrap();
        store.record_plays(&[played("uno", 1000, 1200), played("dos", 1000, 1200)]).unwrap();
        let sql = "SELECT sum(ended - started) FROM song_plays JOIN stations ON stations.id = station_id WHERE slug = ?1";
        let seconds = |slug: &str| -> i64 { store.conn.query_row(sql, [slug], |r| r.get(0)).unwrap() };
        assert_eq!((seconds("uno"), seconds("dos")), (200, 200));
        store.record_plays(&[played("uno", 1000, 1200)]).unwrap();
        assert_eq!(store.play_count("uno").unwrap(), 2, "nothing new to save");
    }

    #[test]
    fn the_table_refuses_what_the_code_never_writes() {
        let mut store = Store::open(":memory:").unwrap();
        store.add(&NewStation { slug: "uno".into(), name: "Uno".into(), lang: "es".into() }, 9).unwrap();
        let mut bad = played("uno", 10, 5);
        assert!(store.record_plays(&[bad.clone()]).is_err());
        bad.ended = 20;
        bad.listeners_end = -1;
        assert!(store.record_plays(&[bad]).is_err());
        assert_eq!(store.play_count("uno").unwrap(), 0);
    }
}
