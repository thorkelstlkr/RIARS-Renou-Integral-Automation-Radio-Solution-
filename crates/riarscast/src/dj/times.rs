//! When each DJ may be live (docs/riarscast-3a.md). A DJ without times may be live at
//! any hour; with times, only then. The times are by the clock of the station's zone, so
//! a programme at eight stays at eight all year.

use std::collections::BTreeMap;

use chrono::{Datelike, TimeZone, Timelike};
use chrono_tz::Tz;
use rusqlite::{params, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};

use crate::authz::{allows, Permission, Rule};
use crate::store::Store;

const DAY: u16 = 24 * 60;
const WEEK: u16 = 7 * DAY;
/// Most times of one DJ in one station.
pub const MAX_SLOTS: usize = 28;
/// A DJ who is live when their time ends has this long to say goodbye.
pub const GRACE: i64 = 5 * 60;

/// One time of the week, in minutes from midnight. An `end` at or before `start` is on the
/// next day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Slot {
    /// 0 is Monday.
    pub day: u8,
    pub start: u16,
    pub end: u16,
}

impl Slot {
    fn check(&self) -> Result<(), String> {
        if self.day > 6 || self.start >= DAY || self.end >= DAY {
            return Err("Bad time in the DJ schedule".to_string());
        }
        if self.start == self.end {
            return Err("A time in the DJ schedule must end at another minute than it starts".to_string());
        }
        Ok(())
    }

    /// `minute` counts from Monday at midnight.
    fn holds(&self, minute: u16) -> bool {
        let start = u16::from(self.day) * DAY + self.start;
        let length = (self.end + DAY - self.start) % DAY;
        (minute + WEEK - start) % WEEK < length
    }
}

pub fn read_zone(name: &str) -> Result<Tz, String> {
    name.parse().map_err(|_| "Unknown time zone".to_string())
}

/// Whether one of `slots` holds the instant `at` (Unix seconds). No slots: always.
fn open(slots: &[Slot], zone: Tz, at: i64) -> bool {
    if slots.is_empty() {
        return true;
    }
    let Some(local) = zone.timestamp_opt(at, 0).single() else { return false };
    let minute = local.weekday().num_days_from_monday() as u16 * DAY + (local.hour() * 60 + local.minute()) as u16;
    slots.iter().any(|slot| slot.holds(minute))
}

/// The schedule of a station: its zone (none until it is first saved) and every DJ's times.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Schedule {
    pub zone: Option<String>,
    /// Everyone whose role there has `Dj`, with or without times.
    pub djs: BTreeMap<String, Vec<Slot>>,
}

/// What `set_dj_schedule` did.
#[derive(Debug, PartialEq, Eq)]
pub enum Saved {
    Done,
    NoStation,
    /// Someone in the list is not a DJ of the station.
    NotADj(String),
}

fn db(e: rusqlite::Error) -> String {
    format!("Cannot use the DJ schedule: {e}")
}

/// `slots` checked, in order and without repeats.
pub fn read_slots(slots: &[Slot]) -> Result<Vec<Slot>, String> {
    if slots.len() > MAX_SLOTS {
        return Err(format!("At most {MAX_SLOTS} times for one DJ"));
    }
    slots.iter().try_for_each(Slot::check)?;
    let mut slots = slots.to_vec();
    slots.sort();
    slots.dedup();
    Ok(slots)
}

impl Store {
    fn dj_zone(&self, station: i64) -> Result<Option<String>, String> {
        self.conn
            .query_row("SELECT zone FROM dj_zones WHERE station_id = ?1", [station], |r| r.get(0))
            .optional()
            .map_err(db)
    }

    /// The times of one DJ in a station, and its zone.
    pub fn dj_slots(&self, user_id: i64, station: i64) -> Result<(Option<String>, Vec<Slot>), String> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT day, start, end FROM dj_slots WHERE user_id = ?1 AND station_id = ?2 ORDER BY day, start, end")
            .map_err(db)?;
        let rows = stmt
            .query_map([user_id, station], |r| Ok(Slot { day: r.get(0)?, start: r.get(1)?, end: r.get(2)? }))
            .map_err(db)?;
        let slots = rows.collect::<Result<Vec<_>, _>>().map_err(db)?;
        Ok((self.dj_zone(station)?, slots))
    }

    /// Whether the DJ's times hold the instant `at`.
    pub(super) fn dj_time(&self, user_id: i64, station: i64, at: i64) -> Result<bool, String> {
        let (zone, slots) = self.dj_slots(user_id, station)?;
        if slots.is_empty() {
            return Ok(true);
        }
        Ok(open(&slots, read_zone(&zone.ok_or("The DJ schedule has no time zone")?)?, at))
    }

    /// The station's DJs with their user ids, in order of name.
    fn djs_of(&self, slug: &str) -> Result<BTreeMap<String, i64>, String> {
        let mut djs = BTreeMap::new();
        for (username, _, _) in self.station_roles(Some(slug))? {
            let Some(user) = self.get_user(&username)? else { continue };
            if self.station_access(user.id, slug)?.is_some_and(|(_, access)| allows(access, Rule::Perm(Permission::Dj))) {
                djs.insert(username, user.id);
            }
        }
        Ok(djs)
    }

    /// How many days the station keeps its DJs' shows (0: until deleted); `None` when it
    /// does not record them.
    pub fn dj_recording(&self, slug: &str) -> Result<Option<u16>, String> {
        let sql = "SELECT keep_days FROM dj_recording r JOIN stations s ON s.id = r.station_id WHERE s.slug = ?1";
        self.conn.query_row(sql, [slug], |r| r.get(0)).optional().map_err(db)
    }

    /// `false` when there is no such station.
    pub fn set_dj_recording(&self, slug: &str, keep_days: Option<u16>) -> Result<bool, String> {
        let Some(station) = self.get(slug)? else { return Ok(false) };
        match keep_days {
            Some(days) => self.conn.execute(
                "INSERT INTO dj_recording (station_id, keep_days) VALUES (?1, ?2) \
                 ON CONFLICT (station_id) DO UPDATE SET keep_days = excluded.keep_days",
                params![station.id, days],
            ),
            None => self.conn.execute("DELETE FROM dj_recording WHERE station_id = ?1", [station.id]),
        }
        .map_err(db)?;
        Ok(true)
    }

    /// `None` when there is no such station.
    pub fn dj_schedule(&self, slug: &str) -> Result<Option<Schedule>, String> {
        let Some(station) = self.get(slug)? else { return Ok(None) };
        let mut djs = BTreeMap::new();
        for (username, id) in self.djs_of(slug)? {
            djs.insert(username, self.dj_slots(id, station.id)?.1);
        }
        Ok(Some(Schedule { zone: self.dj_zone(station.id)?, djs }))
    }

    /// Set the zone and the times of the DJs named (checked by `read_slots`); the others
    /// keep theirs.
    pub fn set_dj_schedule(&mut self, slug: &str, zone: Tz, djs: &BTreeMap<String, Vec<Slot>>) -> Result<Saved, String> {
        let Some(station) = self.get(slug)? else { return Ok(Saved::NoStation) };
        let known = self.djs_of(slug)?;
        if let Some(stranger) = djs.keys().find(|name| !known.contains_key(*name)) {
            return Ok(Saved::NotADj(stranger.clone()));
        }
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(db)?;
        tx.execute(
            "INSERT INTO dj_zones (station_id, zone) VALUES (?1, ?2) ON CONFLICT (station_id) DO UPDATE SET zone = excluded.zone",
            params![station.id, zone.name()],
        )
        .map_err(db)?;
        for (username, slots) in djs {
            let user = known[username];
            tx.execute("DELETE FROM dj_slots WHERE user_id = ?1 AND station_id = ?2", [user, station.id]).map_err(db)?;
            for slot in slots {
                tx.execute(
                    "INSERT INTO dj_slots (user_id, station_id, day, start, end) VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![user, station.id, slot.day, slot.start, slot.end],
                )
                .map_err(db)?;
            }
        }
        tx.commit().map_err(db)?;
        Ok(Saved::Done)
    }
}

#[cfg(test)]
mod tests {
    use super::super::accounts::tests::{id, store};
    use super::*;

    fn slot(day: u8, start: u16, end: u16) -> Slot {
        Slot { day, start, end }
    }

    /// Unix seconds of a UTC date and time.
    fn utc(text: &str) -> i64 {
        chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").unwrap().and_utc().timestamp()
    }

    #[test]
    fn a_time_may_go_past_midnight_and_past_sunday() {
        let night = slot(6, 23 * 60, 60); // Sunday 23:00 to Monday 01:00
        let minute = |day: u16, h: u16, m: u16| day * DAY + h * 60 + m;
        assert!(night.holds(minute(6, 23, 0)) && night.holds(minute(6, 23, 59)) && night.holds(minute(0, 0, 59)));
        assert!(!night.holds(minute(6, 22, 59)) && !night.holds(minute(0, 1, 0)) && !night.holds(minute(1, 0, 30)));
        let evening = slot(2, 0, 90);
        assert!(evening.holds(minute(2, 0, 0)) && !evening.holds(minute(2, 1, 30)) && !evening.holds(minute(1, 23, 59)));
        let until_midnight = slot(4, 22 * 60, 0);
        assert!(until_midnight.holds(minute(4, 23, 59)) && !until_midnight.holds(minute(5, 0, 0)));
    }

    #[test]
    fn the_times_follow_the_clock_of_the_zone() {
        let madrid = read_zone("Europe/Madrid").unwrap();
        let slots = [slot(4, 20 * 60, 22 * 60)]; // Fridays at 20:00
        assert!(open(&slots, madrid, utc("2027-01-15 19:00")), "winter: UTC+1");
        assert!(!open(&slots, madrid, utc("2027-01-15 18:59")));
        assert!(open(&slots, madrid, utc("2027-07-16 18:00")), "summer: UTC+2");
        assert!(!open(&slots, madrid, utc("2027-07-16 20:00")));
        assert!(!open(&slots, madrid, utc("2027-01-14 19:00")), "Thursday");
        assert!(open(&[], madrid, 0));
        for bad in ["", "Madrid", "Europe/Madrid ", "../etc"] {
            assert!(read_zone(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn bad_times_are_refused_and_the_rest_put_in_order() {
        for bad in [slot(7, 0, 1), slot(0, 1440, 1), slot(0, 1, 1440), slot(0, 60, 60)] {
            assert!(read_slots(&[bad]).is_err(), "{bad:?}");
        }
        assert!(read_slots(&[slot(0, 0, 1); MAX_SLOTS + 1]).is_err());
        let (a, b) = (slot(0, 0, 1), slot(3, 5, 1));
        assert_eq!(read_slots(&[b, a, b]).unwrap(), [a, b]);
    }

    #[test]
    fn the_schedule_belongs_to_the_station_and_to_the_role() {
        let mut store = store();
        let utc_zone = read_zone("UTC").unwrap();
        let of = |name: &str, slots: Vec<Slot>| BTreeMap::from([(name.to_string(), slots)]);
        assert_eq!(store.dj_schedule("nope").unwrap(), None);
        assert_eq!(store.set_dj_schedule("nope", utc_zone, &of("ana", vec![])).unwrap(), Saved::NoStation);
        assert_eq!(store.set_dj_schedule("uno", utc_zone, &of("bob", vec![])).unwrap(), Saved::NotADj("bob".into()));
        assert_eq!(store.dj_schedule("uno").unwrap().unwrap(), Schedule { zone: None, djs: of("ana", vec![]) });

        let slots = vec![slot(3, 0, 10), slot(5, 30, 20)];
        assert_eq!(store.set_dj_schedule("uno", utc_zone, &of("ana", slots.clone())).unwrap(), Saved::Done);
        let saved = store.dj_schedule("uno").unwrap().unwrap();
        assert_eq!(saved, Schedule { zone: Some("UTC".into()), djs: of("ana", slots) });
        let (ana, uno, dos) = (id(&store, "ana"), store.get("uno").unwrap().unwrap().id, store.get("dos").unwrap().unwrap().id);
        // The epoch was a Thursday.
        assert!(store.dj_time(ana, uno, 0).unwrap() && !store.dj_time(ana, uno, 600).unwrap());
        assert!(store.dj_time(ana, dos, 600).unwrap(), "only in that station");
        // Those not named keep theirs.
        store.set_dj_schedule("uno", utc_zone, &BTreeMap::new()).unwrap();
        assert_eq!(store.dj_schedule("uno").unwrap().unwrap(), saved);
        // The role changes and the times stay; without a role there is nothing to keep.
        store.set_station_role("ana", "uno", "manager").unwrap();
        assert!(!store.dj_time(ana, uno, 600).unwrap());
        store.remove_station_role("ana", "uno").unwrap();
        assert!(store.dj_slots(ana, uno).unwrap().1.is_empty());
    }
}
