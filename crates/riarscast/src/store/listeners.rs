//! The listens that ended (docs/riarscast-stats-1.md): when, which station, which kind of
//! player and a keyed hash in place of the address.

use rusqlite::params;

use super::Store;
use crate::listeners::Closed;

/// Seconds of listening history kept: 90 days, as the stations' hours.
const KEEP: i64 = 90 * 86_400;

impl Store {
    /// Save these listens in one transaction. Listens of a station that no longer exists
    /// are left out.
    pub fn record_sessions(&mut self, closed: &[Closed]) -> Result<(), String> {
        if closed.is_empty() {
            return Ok(());
        }
        let why = |e: rusqlite::Error| format!("Cannot save the listening history: {e}");
        let tx = self.conn.transaction().map_err(why)?;
        {
            let mut insert = tx
                .prepare_cached(
                    "INSERT INTO listener_sessions (station_id, started, ended, client, visitor) \
                     SELECT id, ?2, ?3, ?4, ?5 FROM stations WHERE slug = ?1",
                )
                .map_err(why)?;
            for c in closed {
                insert
                    .execute(params![c.station, c.started, c.ended, c.client.as_str(), &c.visitor[..]])
                    .map_err(why)?;
            }
        }
        tx.commit().map_err(why)
    }

    /// Delete the listens that ended more than 90 days before `now`.
    pub fn prune_sessions(&self, now: i64) -> Result<usize, String> {
        self.conn
            .execute("DELETE FROM listener_sessions WHERE ended < ?1", [now - KEEP])
            .map_err(|e| format!("Cannot clean up the listening history: {e}"))
    }

    /// How many listens a station has saved (tests and, later, the statistics page).
    pub fn session_count(&self, slug: &str) -> Result<i64, String> {
        self.conn
            .query_row(
                "SELECT count(*) FROM listener_sessions JOIN stations ON stations.id = station_id WHERE slug = ?1",
                [slug],
                |r| r.get(0),
            )
            .map_err(|e| format!("Cannot read the listening history: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::listeners::Client;
    use crate::store::NewStation;

    fn closed(station: &str, started: i64, ended: i64) -> Closed {
        Closed { station: station.into(), started, ended, client: Client::Player, visitor: [7; 16] }
    }

    #[test]
    fn listens_are_saved_pruned_and_go_with_their_station() {
        let mut store = Store::open(":memory:").unwrap();
        store.add(&NewStation { slug: "uno".into(), name: "Uno".into(), lang: "es".into() }, 9).unwrap();
        let day = 86_400;
        store.record_sessions(&[closed("uno", 10, 70), closed("nadie", 10, 70), closed("uno", 100 * day, 100 * day + 5)]).unwrap();
        assert_eq!(store.session_count("uno").unwrap(), 2);
        assert_eq!(store.prune_sessions(100 * day + 5).unwrap(), 1);
        assert_eq!(store.session_count("uno").unwrap(), 1);
        store.remove("uno").unwrap();
        let left: i64 = store.conn.query_row("SELECT count(*) FROM listener_sessions", [], |r| r.get(0)).unwrap();
        assert_eq!(left, 0);
    }

    #[test]
    fn the_table_refuses_what_the_code_never_writes() {
        let mut store = Store::open(":memory:").unwrap();
        store.add(&NewStation { slug: "uno".into(), name: "Uno".into(), lang: "es".into() }, 9).unwrap();
        let bad = |sql: &str| store.conn.execute(sql, []).is_err();
        assert!(bad("INSERT INTO listener_sessions (station_id, started, ended, client, visitor) SELECT id, 5, 4, 'player', zeroblob(16) FROM stations"));
        assert!(bad("INSERT INTO listener_sessions (station_id, started, ended, client, visitor) SELECT id, 4, 5, 'web', zeroblob(16) FROM stations"));
        assert!(bad("INSERT INTO listener_sessions (station_id, started, ended, client, visitor) SELECT id, 4, 5, 'player', zeroblob(4) FROM stations"));
    }
}
