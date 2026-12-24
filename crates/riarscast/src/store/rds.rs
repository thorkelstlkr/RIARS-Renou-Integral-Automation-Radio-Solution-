//! Where each station may send RDS over the network (docs/riarscast-2g.md). Only an
//! administrator changes it; the station's `riars-server` gets it when it starts.

use riars_source::hosts::AllowedHost;
use rusqlite::{params, OptionalExtension, TransactionBehavior};

use super::Store;

/// Most destinations of one station.
pub const MAX_HOSTS: usize = 16;

/// The list as sent, checked, in one form and without repeats. Every one names its port:
/// a server has more behind an address than an encoder.
pub fn read_hosts(sent: &[String]) -> Result<Vec<String>, String> {
    if sent.len() > MAX_HOSTS {
        return Err(format!("At most {MAX_HOSTS} RDS destinations"));
    }
    let mut hosts = Vec::new();
    for text in sent {
        let host: AllowedHost = text.parse()?;
        if host.port().is_none() {
            return Err(format!("\"{}\" needs a port, as host:port", text.trim()));
        }
        hosts.push(host.to_string());
    }
    hosts.sort();
    hosts.dedup();
    Ok(hosts)
}

impl Store {
    /// `None` when there is no such station.
    pub fn rds_hosts(&self, slug: &str) -> Result<Option<Vec<String>>, String> {
        let failed = |e| format!("Cannot read the RDS destinations of station \"{slug}\": {e}");
        let Some(station) = self.get(slug)? else { return Ok(None) };
        let mut stmt = self
            .conn
            .prepare("SELECT host FROM station_rds_hosts WHERE station_id = ?1 ORDER BY host")
            .map_err(failed)?;
        let rows = stmt.query_map([station.id], |r| r.get(0)).map_err(failed)?;
        rows.collect::<Result<Vec<String>, _>>().map(Some).map_err(failed)
    }

    /// Replace the list with `hosts` (from `read_hosts`). When it changes, the station is
    /// asked to restart: `riars-server` reads it only at its start. Returns whether it
    /// changed; `None` when there is no such station.
    pub fn set_rds_hosts(&mut self, slug: &str, hosts: &[String]) -> Result<Option<bool>, String> {
        let failed = |e| format!("Cannot save the RDS destinations of station \"{slug}\": {e}");
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(failed)?;
        let station: Option<i64> = tx
            .query_row("SELECT id FROM stations WHERE slug = ?1", [slug], |r| r.get(0))
            .optional()
            .map_err(failed)?;
        let Some(station) = station else { return Ok(None) };
        let now: Vec<String> = {
            let mut stmt = tx
                .prepare("SELECT host FROM station_rds_hosts WHERE station_id = ?1 ORDER BY host")
                .map_err(failed)?;
            let rows = stmt.query_map([station], |r| r.get(0)).map_err(failed)?;
            rows.collect::<Result<_, _>>().map_err(failed)?
        };
        if now == hosts {
            return Ok(Some(false));
        }
        tx.execute("DELETE FROM station_rds_hosts WHERE station_id = ?1", [station]).map_err(failed)?;
        for host in hosts {
            tx.execute("INSERT INTO station_rds_hosts (station_id, host) VALUES (?1, ?2)", params![station, host])
                .map_err(failed)?;
        }
        tx.execute("UPDATE stations SET start_request = start_request + 1 WHERE id = ?1", [station]).map_err(failed)?;
        tx.commit().map_err(failed)?;
        Ok(Some(true))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::station::NewStation;

    fn sent(items: &[&str]) -> Vec<String> {
        items.iter().map(|i| i.to_string()).collect()
    }

    #[test]
    fn the_list_is_checked_and_put_in_one_form() {
        let hosts = read_hosts(&sent(&["ENC.example.com:7000", " 192.168.1.20:7000", "enc.example.com.:7000"])).unwrap();
        assert_eq!(hosts, ["192.168.1.20:7000", "enc.example.com:7000"]);
        for bad in ["enc.example.com", "127.0.0.1:7000", "169.254.169.254:80", "a b:1", ""] {
            assert!(read_hosts(&sent(&[bad])).is_err(), "{bad}");
        }
        assert!(read_hosts(&vec!["a.example:1".to_string(); MAX_HOSTS + 1]).is_err());
    }

    #[test]
    fn a_new_list_restarts_the_station_and_goes_with_it() {
        let mut store = Store::open(":memory:").unwrap();
        for slug in ["aa", "bb"] {
            store.add(&NewStation { slug: slug.into(), name: slug.into(), lang: "en".into() }, 10).unwrap();
        }
        assert_eq!(store.rds_hosts("aa").unwrap().unwrap(), Vec::<String>::new());
        let hosts = sent(&["192.168.1.20:7000", "enc.example.com:7000"]);
        assert_eq!(store.set_rds_hosts("aa", &hosts).unwrap(), Some(true));
        assert_eq!(store.rds_hosts("aa").unwrap().unwrap(), hosts);
        assert!(store.rds_hosts("bb").unwrap().unwrap().is_empty());
        assert_eq!(store.get("aa").unwrap().unwrap().start_request, 1);
        // The same list again: no restart.
        assert_eq!(store.set_rds_hosts("aa", &hosts).unwrap(), Some(false));
        assert_eq!(store.get("aa").unwrap().unwrap().start_request, 1);
        assert_eq!(store.set_rds_hosts("zz", &hosts).unwrap(), None);
        assert!(store.rds_hosts("zz").unwrap().is_none());
        store.remove("aa").unwrap();
        let left: i64 = store.conn.query_row("SELECT COUNT(*) FROM station_rds_hosts", [], |r| r.get(0)).unwrap();
        assert_eq!(left, 0);
    }
}
