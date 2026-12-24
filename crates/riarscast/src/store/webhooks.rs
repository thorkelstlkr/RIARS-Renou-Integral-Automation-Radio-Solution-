//! The stations' webhooks (docs/riarscast-4b.md).

use rusqlite::{params, OptionalExtension, Row};

use super::Store;
use crate::webhooks::{About, Hook, Service, MAX_FAILURES, MAX_HOOKS};

const COLUMNS: &str = "w.id, w.service, w.name, w.url, w.secret, w.chat, w.texts, w.gap_minutes, w.enabled, w.last_at, w.last_error, w.failures";

fn hook(row: &Row) -> rusqlite::Result<Hook> {
    let service: String = row.get(1)?;
    let texts: String = row.get(6)?;
    let bad = |column, why: String| rusqlite::Error::FromSqlConversionFailure(column, rusqlite::types::Type::Text, why.into());
    Ok(Hook {
        id: row.get(0)?,
        service: Service::parse(&service).ok_or_else(|| bad(1, format!("unknown service {service:?}")))?,
        name: row.get(2)?,
        url: row.get(3)?,
        secret: row.get(4)?,
        chat: row.get(5)?,
        texts: serde_json::from_str(&texts).map_err(|e| bad(6, e.to_string()))?,
        gap_minutes: row.get(7)?,
        enabled: row.get(8)?,
        last_at: row.get(9)?,
        last_error: row.get(10)?,
        failures: row.get(11)?,
    })
}

/// What saving a webhook came to.
#[derive(Debug, PartialEq, Eq)]
pub enum Saved {
    Id(i64),
    TooMany,
    Missing,
}

impl Store {
    pub fn webhooks(&self, slug: &str) -> Result<Vec<Hook>, String> {
        let failed = |e| format!("Cannot read the webhooks of station \"{slug}\": {e}");
        let sql = format!("SELECT {COLUMNS} FROM webhooks w JOIN stations s ON s.id = w.station_id WHERE s.slug = ?1 ORDER BY w.id");
        let mut stmt = self.conn.prepare(&sql).map_err(failed)?;
        let rows = stmt.query_map([slug], hook).map_err(failed)?;
        rows.collect::<Result<_, _>>().map_err(failed)
    }

    pub fn webhook(&self, slug: &str, id: i64) -> Result<Option<Hook>, String> {
        let sql = format!("SELECT {COLUMNS} FROM webhooks w JOIN stations s ON s.id = w.station_id WHERE s.slug = ?1 AND w.id = ?2");
        self.conn.query_row(&sql, params![slug, id], hook).optional().map_err(|e| format!("Cannot read a webhook: {e}"))
    }

    /// The webhooks that are on, of the stations that are on, with their station's name.
    pub fn active_webhooks(&self) -> Result<Vec<(About, Hook)>, String> {
        let failed = |e| format!("Cannot read the webhooks: {e}");
        let sql = format!(
            "SELECT {COLUMNS}, s.slug, s.name FROM webhooks w JOIN stations s ON s.id = w.station_id \
             WHERE w.enabled = 1 AND s.enabled = 1 ORDER BY w.id"
        );
        let mut stmt = self.conn.prepare(&sql).map_err(failed)?;
        let rows = stmt
            .query_map([], |row| Ok((About { slug: row.get(12)?, name: row.get(13)?, page: String::new() }, hook(row)?)))
            .map_err(failed)?;
        rows.collect::<Result<_, _>>().map_err(failed)
    }

    /// Save a webhook already checked: a new one when `hook.id` is 0. Its failures start
    /// again from none.
    pub fn save_webhook(&mut self, slug: &str, hook: &Hook) -> Result<Saved, String> {
        let failed = |e| format!("Cannot save a webhook of station \"{slug}\": {e}");
        let texts = serde_json::to_string(&hook.texts).map_err(|e| format!("Cannot save a webhook: {e}"))?;
        let tx = self.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(failed)?;
        let station: Option<i64> =
            tx.query_row("SELECT id FROM stations WHERE slug = ?1", [slug], |r| r.get(0)).optional().map_err(failed)?;
        let Some(station) = station else { return Ok(Saved::Missing) };
        let id = if hook.id == 0 {
            let count: usize =
                tx.query_row("SELECT COUNT(*) FROM webhooks WHERE station_id = ?1", [station], |r| r.get(0)).map_err(failed)?;
            if count >= MAX_HOOKS {
                return Ok(Saved::TooMany);
            }
            tx.execute(
                "INSERT INTO webhooks (station_id, service, name, url, secret, chat, texts, gap_minutes, enabled) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![station, hook.service.as_str(), hook.name, hook.url, hook.secret, hook.chat, texts, hook.gap_minutes, hook.enabled],
            )
            .map_err(failed)?;
            tx.last_insert_rowid()
        } else {
            let changed = tx
                .execute(
                    "UPDATE webhooks SET name = ?3, url = ?4, secret = ?5, chat = ?6, texts = ?7, gap_minutes = ?8, enabled = ?9, \
                     failures = 0, last_error = '' WHERE id = ?1 AND station_id = ?2",
                    params![hook.id, station, hook.name, hook.url, hook.secret, hook.chat, texts, hook.gap_minutes, hook.enabled],
                )
                .map_err(failed)?;
            if changed == 0 {
                return Ok(Saved::Missing);
            }
            hook.id
        };
        tx.commit().map_err(failed)?;
        Ok(Saved::Id(id))
    }

    /// Returns its name; `None` when the station has no such webhook.
    pub fn delete_webhook(&self, slug: &str, id: i64) -> Result<Option<String>, String> {
        self.conn
            .query_row(
                "DELETE FROM webhooks WHERE id = ?2 AND station_id = (SELECT id FROM stations WHERE slug = ?1) RETURNING name",
                params![slug, id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| format!("Cannot delete a webhook of station \"{slug}\": {e}"))
    }

    /// Keep how a message went; `error` is empty when it arrived. Too many failures in a
    /// row turn the webhook off; returns whether this one did.
    pub fn webhook_sent(&self, id: i64, at: i64, error: &str) -> Result<bool, String> {
        self.conn
            .query_row(
                "UPDATE webhooks SET last_at = ?2, last_error = ?3, \
                 failures = CASE ?3 WHEN '' THEN 0 ELSE failures + 1 END, \
                 enabled = CASE WHEN ?3 <> '' AND failures + 1 >= ?4 THEN 0 ELSE enabled END \
                 WHERE id = ?1 RETURNING enabled = 0 AND failures >= ?4",
                params![id, at, error, MAX_FAILURES],
                |r| r.get(0),
            )
            .optional()
            .map(|off| off.unwrap_or(false))
            .map_err(|e| format!("Cannot save how a webhook went: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::station::NewStation;
    use crate::webhooks::tests::hook;

    #[test]
    fn webhooks_are_kept_per_station_and_turned_off_when_they_keep_failing() {
        let mut store = Store::open(":memory:").unwrap();
        for slug in ["aa", "bb"] {
            store.add(&NewStation { slug: slug.into(), name: slug.into(), lang: "en".into() }, 5).unwrap();
        }
        let mut one = Hook { id: 0, ..hook(Service::Generic, "https://a.example/x", "k") };
        let Saved::Id(id) = store.save_webhook("aa", &one).unwrap() else { panic!() };
        one.id = id;
        assert!(store.webhook("aa", id).unwrap() == Some(one.clone()));
        assert!(store.webhook("bb", id).unwrap().is_none() && store.webhooks("bb").unwrap().is_empty());
        assert_eq!(store.save_webhook("bb", &one).unwrap(), Saved::Missing, "not another station's");
        assert_eq!(store.delete_webhook("bb", id).unwrap(), None);
        assert_eq!(store.save_webhook("zz", &one).unwrap(), Saved::Missing);

        for n in 1..=MAX_FAILURES {
            assert_eq!(store.active_webhooks().unwrap().len(), 1);
            assert_eq!(store.webhook_sent(id, 5, "timeout").unwrap(), n == MAX_FAILURES);
        }
        assert!(store.active_webhooks().unwrap().is_empty());
        assert_eq!(store.save_webhook("aa", &one).unwrap(), Saved::Id(id), "saving it turns it on again");
        assert_eq!(store.active_webhooks().unwrap()[0].0.slug, "aa");
        assert!(!store.webhook_sent(id, 6, "").unwrap());
        store.set_enabled("aa", false).unwrap();
        assert!(store.active_webhooks().unwrap().is_empty());

        one.id = 0;
        for _ in 1..MAX_HOOKS {
            assert!(matches!(store.save_webhook("aa", &one).unwrap(), Saved::Id(_)));
        }
        assert_eq!(store.save_webhook("aa", &one).unwrap(), Saved::TooMany);
        assert_eq!(store.delete_webhook("aa", id).unwrap().as_deref(), Some("Avisos"));
        store.remove("aa").unwrap();
        let left: i64 = store.conn.query_row("SELECT COUNT(*) FROM webhooks", [], |r| r.get(0)).unwrap();
        assert_eq!(left, 0);
    }
}
