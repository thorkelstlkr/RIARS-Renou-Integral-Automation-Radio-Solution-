//! The podcasts of each station, their episodes and how often each was downloaded
//! (docs/riarscast-podcasts.md). The audio is a file of the station's folder
//! (`crate::podcasts`); its name is the episode's `guid`, which never changes.

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::Store;

pub const COVER_MAX: usize = 2 * 1024 * 1024;
/// What the podcast directories ask of a cover.
const COVER_SIDES: std::ops::RangeInclusive<u16> = 1400..=3000;
pub const MAX_PODCASTS: usize = 50;
pub const MAX_EPISODES: usize = 2000;
pub const TITLE_MAX: usize = 150;
const LONG_MAX: usize = 4000;

/// The categories of the podcast directories, by the names they use.
pub const CATEGORIES: &[&str] = &[
    "Arts", "Business", "Comedy", "Education", "Fiction", "Government", "Health & Fitness", "History", "Kids & Family", "Leisure",
    "Music", "News", "Religion & Spirituality", "Science", "Society & Culture", "Sports", "Technology", "True Crime", "TV & Film",
];

/// What a podcast says of itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct About {
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
    /// Public, in the RSS: some directories write to it to know whose the podcast is.
    #[serde(default)]
    pub email: String,
    /// As `es` or `pt-BR`.
    pub lang: String,
    pub category: String,
    #[serde(default)]
    pub explicit: bool,
}

/// `text` is at most `max` characters, and has no control characters; new lines only with
/// `lines`.
fn text_ok(text: &str, max: usize, lines: bool) -> bool {
    // U+FFFE and U+FFFF are in no XML.
    let bad = |c: char| (c.is_control() && !(lines && c == '\n')) || matches!(c, '\u{fffe}' | '\u{ffff}');
    text.chars().count() <= max && !text.chars().any(bad)
}

fn title_ok(title: &str) -> Result<(), String> {
    if title.trim().is_empty() || !text_ok(title, TITLE_MAX, false) {
        return Err(format!("The title must be one line of 1 to {TITLE_MAX} characters"));
    }
    Ok(())
}

fn description_ok(text: &str) -> Result<(), String> {
    if !text_ok(text, LONG_MAX, true) {
        return Err(format!("The description must have at most {LONG_MAX} characters"));
    }
    Ok(())
}

impl About {
    pub fn validate(&self) -> Result<(), String> {
        title_ok(&self.title)?;
        description_ok(&self.description)?;
        if !text_ok(&self.author, TITLE_MAX, false) {
            return Err(format!("The author must be one line of at most {TITLE_MAX} characters"));
        }
        let email_ok = |(name, host): (&str, &str)| !name.is_empty() && host.contains('.') && !host.contains('@');
        let plain = text_ok(&self.email, 200, false) && !self.email.contains(char::is_whitespace);
        if !self.email.is_empty() && !(plain && self.email.split_once('@').is_some_and(email_ok)) {
            return Err("Not an email address".to_string());
        }
        let mut parts = self.lang.split('-');
        let first = parts.next().is_some_and(|p| (2..=3).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_lowercase()));
        if !first || self.lang.len() > 12 || !parts.all(|p| (2..=8).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric())) {
            return Err("The language must be like \"es\" or \"pt-BR\"".to_string());
        }
        if !CATEGORIES.contains(&self.category.as_str()) {
            return Err("Unknown category".to_string());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Podcast {
    #[serde(skip)]
    pub id: i64,
    pub slug: String,
    #[serde(flatten)]
    pub about: About,
    /// When the cover was saved, for its address; `None` without one.
    pub cover: Option<i64>,
}

/// What may be changed of an episode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpisodeText {
    pub title: String,
    #[serde(default)]
    pub description: String,
    /// `None` is a draft; a time to come is an episode that waits for it.
    #[serde(default)]
    pub published_at: Option<i64>,
}

impl EpisodeText {
    pub fn validate(&self) -> Result<(), String> {
        title_ok(&self.title)?;
        description_ok(&self.description)?;
        // Up to the year 2200.
        if self.published_at.is_some_and(|at| !(0..=7_258_118_400).contains(&at)) {
            return Err("Not a date".to_string());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Episode {
    pub guid: String,
    pub ext: String,
    pub size: u64,
    pub duration_ms: u64,
    #[serde(flatten)]
    pub text: EpisodeText,
}

impl Episode {
    pub fn file(&self) -> String {
        format!("{}.{}", self.guid, self.ext)
    }

    pub fn public(&self, now: i64) -> bool {
        self.text.published_at.is_some_and(|at| at <= now)
    }
}

/// Whether `bytes` are a square JPEG of a size a cover may have. The panel turns any
/// picture into one.
pub fn is_cover(bytes: &[u8]) -> bool {
    if bytes.len() > COVER_MAX || !bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        return false;
    }
    let mut at = 2;
    while let Some(&[0xff, marker, high, low]) = bytes.get(at..at + 4) {
        // The start of a frame, which has the size; C4, C8 and CC are other things.
        if (0xc0..=0xcf).contains(&marker) && !matches!(marker, 0xc4 | 0xc8 | 0xcc) {
            let side = |from: usize| bytes.get(from..from + 2).map(|b| u16::from_be_bytes([b[0], b[1]]));
            return match (side(at + 5), side(at + 7)) {
                (Some(height), Some(width)) => height == width && COVER_SIDES.contains(&width),
                _ => false,
            };
        }
        at += 2 + usize::from(u16::from_be_bytes([high, low]));
    }
    false
}

const PODCAST: &str = "p.id, p.slug, p.title, p.description, p.author, p.email, p.lang, p.category, p.explicit, p.cover_at";
const EPISODE: &str = "guid, ext, size, duration_ms, title, description, published_at";

fn podcast(row: &rusqlite::Row) -> rusqlite::Result<Podcast> {
    Ok(Podcast {
        id: row.get(0)?,
        slug: row.get(1)?,
        about: About {
            title: row.get(2)?,
            description: row.get(3)?,
            author: row.get(4)?,
            email: row.get(5)?,
            lang: row.get(6)?,
            category: row.get(7)?,
            explicit: row.get(8)?,
        },
        cover: row.get(9)?,
    })
}

fn episode(row: &rusqlite::Row) -> rusqlite::Result<Episode> {
    Ok(Episode {
        guid: row.get(0)?,
        ext: row.get(1)?,
        size: row.get::<_, i64>(2)?.max(0) as u64,
        duration_ms: row.get::<_, i64>(3)?.max(0) as u64,
        text: EpisodeText { title: row.get(4)?, description: row.get(5)?, published_at: row.get(6)? },
    })
}

fn failed(e: rusqlite::Error) -> String {
    format!("Cannot use the podcasts: {e}")
}

impl Store {
    pub fn podcasts(&self, station: &str) -> Result<Vec<Podcast>, String> {
        let sql = format!("SELECT {PODCAST} FROM podcasts p JOIN stations s ON s.id = p.station_id WHERE s.slug = ?1 ORDER BY p.id");
        let mut query = self.conn.prepare(&sql).map_err(failed)?;
        let rows = query.query_map([station], podcast).map_err(failed)?;
        rows.collect::<Result<_, _>>().map_err(failed)
    }

    pub fn podcast(&self, station: &str, slug: &str) -> Result<Option<Podcast>, String> {
        let sql = format!("SELECT {PODCAST} FROM podcasts p JOIN stations s ON s.id = p.station_id WHERE s.slug = ?1 AND p.slug = ?2");
        self.conn.query_row(&sql, [station, slug], podcast).optional().map_err(failed)
    }

    /// `Ok(Err(…))` is why it is refused.
    pub fn add_podcast(&self, station: &str, slug: &str, about: &About, now: i64) -> Result<Result<(), String>, String> {
        if let Err(why) = about.validate() {
            return Ok(Err(why));
        }
        let list = self.podcasts(station)?;
        if list.len() >= MAX_PODCASTS {
            return Ok(Err(format!("At most {MAX_PODCASTS} podcasts")));
        }
        if list.iter().any(|p| p.slug == slug) {
            return Ok(Err("There is a podcast with that address".to_string()));
        }
        let done = self
            .conn
            .execute(
                "INSERT INTO podcasts (station_id, slug, title, description, author, email, lang, category, explicit, created_at) \
                 SELECT id, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10 FROM stations WHERE slug = ?1",
                params![station, slug, about.title, about.description, about.author, about.email, about.lang, about.category, about.explicit, now],
            )
            .map_err(failed)?;
        if done == 0 {
            return Err(format!("No station \"{station}\""));
        }
        Ok(Ok(()))
    }

    pub fn set_podcast(&self, id: i64, about: &About) -> Result<(), String> {
        about.validate()?;
        self.conn
            .execute(
                "UPDATE podcasts SET title = ?2, description = ?3, author = ?4, email = ?5, lang = ?6, category = ?7, explicit = ?8 WHERE id = ?1",
                params![id, about.title, about.description, about.author, about.email, about.lang, about.category, about.explicit],
            )
            .map(|_| ())
            .map_err(failed)
    }

    /// `false` while it has episodes: their files would be left behind.
    pub fn remove_podcast(&self, id: i64) -> Result<bool, String> {
        self.conn
            .execute("DELETE FROM podcasts WHERE id = ?1 AND NOT EXISTS (SELECT 1 FROM episodes WHERE podcast_id = ?1)", [id])
            .map(|n| n > 0)
            .map_err(failed)
    }

    pub fn cover(&self, id: i64) -> Result<Option<Vec<u8>>, String> {
        self.conn.query_row("SELECT cover FROM podcasts WHERE id = ?1", [id], |r| r.get(0)).optional().map(Option::flatten).map_err(failed)
    }

    pub fn set_cover(&self, id: i64, jpeg: Option<&[u8]>, now: i64) -> Result<(), String> {
        self.conn
            .execute("UPDATE podcasts SET cover = ?2, cover_at = ?3 WHERE id = ?1", params![id, jpeg, jpeg.map(|_| now)])
            .map(|_| ())
            .map_err(failed)
    }

    /// Newest first, the drafts before them all.
    pub fn episodes(&self, podcast: i64) -> Result<Vec<Episode>, String> {
        let sql = format!("SELECT {EPISODE} FROM episodes WHERE podcast_id = ?1 ORDER BY published_at IS NOT NULL, published_at DESC, id DESC");
        let mut query = self.conn.prepare(&sql).map_err(failed)?;
        let rows = query.query_map([podcast], episode).map_err(failed)?;
        rows.collect::<Result<_, _>>().map_err(failed)
    }

    pub fn episode(&self, podcast: i64, guid: &str) -> Result<Option<Episode>, String> {
        let sql = format!("SELECT {EPISODE} FROM episodes WHERE podcast_id = ?1 AND guid = ?2");
        self.conn.query_row(&sql, params![podcast, guid], episode).optional().map_err(failed)
    }

    /// `false` when the podcast is full.
    pub fn add_episode(&self, podcast: i64, episode: &Episode, now: i64) -> Result<bool, String> {
        episode.text.validate()?;
        self.conn
            .execute(
                "INSERT INTO episodes (podcast_id, guid, ext, size, duration_ms, title, description, published_at, created_at) \
                 SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9 WHERE (SELECT COUNT(*) FROM episodes WHERE podcast_id = ?1) < ?10",
                params![
                    podcast, episode.guid, episode.ext, episode.size as i64, episode.duration_ms as i64, episode.text.title,
                    episode.text.description, episode.text.published_at, now, MAX_EPISODES as i64
                ],
            )
            .map(|n| n > 0)
            .map_err(failed)
    }

    /// `false` when there is no such episode.
    pub fn set_episode(&self, podcast: i64, guid: &str, text: &EpisodeText) -> Result<bool, String> {
        text.validate()?;
        self.conn
            .execute(
                "UPDATE episodes SET title = ?3, description = ?4, published_at = ?5 WHERE podcast_id = ?1 AND guid = ?2",
                params![podcast, guid, text.title, text.description, text.published_at],
            )
            .map(|n| n > 0)
            .map_err(failed)
    }

    pub fn remove_episode(&self, podcast: i64, guid: &str) -> Result<bool, String> {
        self.conn.execute("DELETE FROM episodes WHERE podcast_id = ?1 AND guid = ?2", params![podcast, guid]).map(|n| n > 0).map_err(failed)
    }

    /// Whether the station has anything for its listeners' podcasts page.
    pub fn has_podcasts(&self, station: &str, now: i64) -> Result<bool, String> {
        self.conn
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM episodes e JOIN podcasts p ON p.id = e.podcast_id JOIN stations s ON s.id = p.station_id \
                 WHERE s.slug = ?1 AND e.published_at <= ?2)",
                params![station, now],
                |r| r.get(0),
            )
            .map_err(failed)
    }

    /// One more listener of the episode in the day of `now` (UTC).
    pub fn count_download(&self, guid: &str, now: i64) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO episode_downloads (episode_id, day, count) SELECT id, ?2, 1 FROM episodes WHERE guid = ?1 \
                 ON CONFLICT (episode_id, day) DO UPDATE SET count = count + 1",
                params![guid, now.div_euclid(86_400)],
            )
            .map(|_| ())
            .map_err(failed)
    }

    /// Of each episode of the podcast: all its downloads, and those since the day of `since`.
    pub fn downloads(&self, podcast: i64, since: i64) -> Result<std::collections::HashMap<String, (i64, i64)>, String> {
        let mut query = self
            .conn
            .prepare(
                "SELECT e.guid, SUM(d.count), SUM(CASE WHEN d.day >= ?2 THEN d.count ELSE 0 END) \
                 FROM episode_downloads d JOIN episodes e ON e.id = d.episode_id WHERE e.podcast_id = ?1 GROUP BY e.id",
            )
            .map_err(failed)?;
        let rows = query
            .query_map(params![podcast, since.div_euclid(86_400)], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))
            .map_err(failed)?;
        rows.collect::<Result<_, _>>().map_err(failed)
    }

    /// The downloads of the podcast in each day since that of `since`, as `(day, count)`
    /// with the days counted from 1970.
    pub fn downloads_by_day(&self, podcast: i64, since: i64) -> Result<Vec<(i64, i64)>, String> {
        let mut query = self
            .conn
            .prepare(
                "SELECT d.day, SUM(d.count) FROM episode_downloads d JOIN episodes e ON e.id = d.episode_id \
                 WHERE e.podcast_id = ?1 AND d.day >= ?2 GROUP BY d.day ORDER BY d.day",
            )
            .map_err(failed)?;
        let rows = query.query_map(params![podcast, since.div_euclid(86_400)], |r| Ok((r.get(0)?, r.get(1)?))).map_err(failed)?;
        rows.collect::<Result<_, _>>().map_err(failed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::station::NewStation;

    pub(crate) fn about(title: &str) -> About {
        About {
            title: title.into(), description: "Un\ndos".into(), author: "Ana".into(), email: String::new(), lang: "es".into(),
            category: "Music".into(), explicit: false,
        }
    }

    fn new_episode(guid: &str, at: Option<i64>) -> Episode {
        let text = EpisodeText { title: guid.into(), description: String::new(), published_at: at };
        Episode { guid: guid.into(), ext: "mp3".into(), size: 10, duration_ms: 1000, text }
    }

    fn jpeg(width: u16, height: u16) -> Vec<u8> {
        let mut bytes = vec![0xff, 0xd8, 0xff, 0xe0, 0, 4, 1, 2, 0xff, 0xc0, 0, 11, 8];
        bytes.extend(height.to_be_bytes());
        bytes.extend(width.to_be_bytes());
        bytes
    }

    #[test]
    fn podcasts_and_episodes_are_kept_and_go_with_the_station() {
        let mut store = Store::open(":memory:").unwrap();
        for slug in ["uno", "dos"] {
            store.add(&NewStation { slug: slug.into(), name: slug.into(), lang: "es".into() }, 9).unwrap();
        }
        store.add_podcast("uno", "noche", &about("Noche"), 5).unwrap().unwrap();
        store.add_podcast("dos", "noche", &about("Otra"), 5).unwrap().unwrap();
        assert!(store.add_podcast("uno", "noche", &about("Noche"), 5).unwrap().is_err(), "the address is taken");
        assert!(store.add_podcast("uno", "x", &about(" "), 5).unwrap().is_err());
        assert!(store.add_podcast("no", "x", &about("X"), 5).is_err());
        let podcast = store.podcast("uno", "noche").unwrap().unwrap();
        assert_eq!((podcast.about.clone(), podcast.cover), (about("Noche"), None));
        store.set_podcast(podcast.id, &about("Noches")).unwrap();
        store.set_cover(podcast.id, Some(&jpeg(1400, 1400)), 7).unwrap();
        let podcast = store.podcast("uno", "noche").unwrap().unwrap();
        assert_eq!((podcast.about.title.as_str(), podcast.cover), ("Noches", Some(7)));
        assert_eq!(store.cover(podcast.id).unwrap(), Some(jpeg(1400, 1400)));

        for (guid, at) in [("a", Some(100)), ("b", None), ("c", Some(300)), ("d", Some(200))] {
            assert!(store.add_episode(podcast.id, &new_episode(guid, at), 5).unwrap());
        }
        let order: Vec<_> = store.episodes(podcast.id).unwrap().into_iter().map(|e| e.guid).collect();
        assert_eq!(order, ["b", "c", "d", "a"]);
        let public = |now| store.episodes(podcast.id).unwrap().iter().filter(|e| e.public(now)).count();
        assert_eq!((public(99), public(100), public(250), public(999)), (0, 1, 2, 3));
        assert!(!store.has_podcasts("uno", 99).unwrap() && store.has_podcasts("uno", 100).unwrap());
        assert!(!store.has_podcasts("dos", 999).unwrap());
        let other = store.podcast("dos", "noche").unwrap().unwrap().id;
        assert_eq!(store.episode(other, "a").unwrap(), None, "of another podcast");
        assert!(!store.set_episode(other, "a", &new_episode("a", None).text).unwrap() && !store.remove_episode(other, "a").unwrap());

        let day = 86_400;
        for at in [0, 5, 3 * day] {
            store.count_download("a", at).unwrap();
        }
        store.count_download("c", 3 * day).unwrap();
        store.count_download("nope", 3 * day).unwrap();
        let counts = store.downloads(podcast.id, 2 * day).unwrap();
        assert_eq!((counts["a"], counts["c"], counts.len()), ((3, 1), (1, 1), 2));
        assert_eq!(store.downloads_by_day(podcast.id, 0).unwrap(), [(0, 2), (3, 2)]);

        assert!(!store.remove_podcast(podcast.id).unwrap(), "it has episodes");
        assert!(store.remove_episode(podcast.id, "a").unwrap());
        assert!(store.remove_podcast(other).unwrap());
        store.remove("uno").unwrap();
        for table in ["podcasts", "episodes", "episode_downloads"] {
            let left: i64 = store.conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0)).unwrap();
            assert_eq!(left, 0, "{table}");
        }
    }

    #[test]
    fn what_a_podcast_says_is_checked() {
        let good = about("Noche");
        good.validate().unwrap();
        About { email: "ana@example.com".into(), lang: "zh-Hant-TW".into(), ..good.clone() }.validate().unwrap();
        for bad in [
            About { title: "a\nb".into(), ..good.clone() },
            About { title: "a".repeat(151), ..good.clone() },
            About { description: "\u{1}".into(), ..good.clone() },
            About { author: "a\u{ffff}".into(), ..good.clone() },
            About { email: "ana".into(), ..good.clone() },
            About { email: "ana@localhost".into(), ..good.clone() },
            About { email: "a b@example.com".into(), ..good.clone() },
            About { lang: "español".into(), ..good.clone() },
            About { lang: "es-".into(), ..good.clone() },
            About { lang: String::new(), ..good.clone() },
            About { category: "Musica".into(), ..good.clone() },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
        assert!(is_cover(&jpeg(1400, 1400)) && is_cover(&jpeg(3000, 3000)));
        for bad in [jpeg(1399, 1399), jpeg(3001, 3001), jpeg(1400, 1500), jpeg(1400, 1400)[..15].to_vec(), b"\x89PNG".to_vec(), vec![]] {
            assert!(!is_cover(&bad), "{bad:?}");
        }
        assert!(!is_cover(&[0xff, 0xd8, 0xff, 0xe0, 0, 0, 0xff, 0xe0]), "and it ends");
    }
}
