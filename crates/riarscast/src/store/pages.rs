//! How each station's page for listeners looks (docs/riarscast-listen.md). A station
//! without a row has the look of RIARS.

use std::collections::BTreeMap;

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::Store;

pub const LOGO_MAX: usize = 1024 * 1024;
const LOGO_SIDE: u32 = 1024;
const TEXT_MAX: usize = 160;
/// What a page without a style of its own has.
const THEME: &str = "dark";
const ACCENT: &str = "#e93550";
const SECOND: &str = "#469438";

/// The choices of `src/web/look/style.ts`; a test there and here keeps both the same.
const CHOICES: [(&str, &[&str]); 11] = [
    ("layout", &["center", "side", "poster", "card", "split", "band"]),
    ("pattern", &["plain", "fade", "stripes", "lines", "dots", "grid", "checks", "rays", "rings", "scales", "slope", "blocks"]),
    ("title", FONTS),
    ("text", FONTS),
    ("weight", &["regular", "medium", "heavy"]),
    ("letters", &["normal", "capitals"]),
    ("corners", &["square", "soft", "round", "full"]),
    ("border", &["none", "line", "thick", "shadow"]),
    ("logo", &["plain", "circle", "vinyl", "arch", "tilt"]),
    ("button", &["solid", "outline", "circle"]),
    ("motion", &["still", "spin", "bars"]),
];
const FONTS: &[&str] = &[
    "system", "humanist", "geometric", "grotesque", "condensed", "rounded", "oldstyle", "didone", "slab", "mono", "typewriter",
    "poster", "hand",
];

/// Three colours and a choice from each list (docs/riarscast-templates.md).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Style(BTreeMap<String, String>);

impl Style {
    /// The look of RIARS on `ground`, with another accent: the pages of before the
    /// templates had just those two.
    fn plain(ground: &str, accent: &str) -> Style {
        let first = CHOICES.iter().map(|(key, list)| (*key, list[0]));
        // As in templates/riars.json.
        let own = [("ground", ground), ("accent", accent), ("second", SECOND), ("corners", "soft")];
        Style(first.chain(own).map(|(key, value)| (key.to_string(), value.to_string())).collect())
    }

    fn validate(&self) -> Result<(), String> {
        for key in ["ground", "accent", "second"] {
            let hex = self.0.get(key).and_then(|c| c.strip_prefix('#')).unwrap_or("");
            if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(format!("The colour \"{key}\" must be like #e93550"));
            }
        }
        for (key, list) in CHOICES {
            if !self.0.get(key).is_some_and(|value| list.contains(&value.as_str())) {
                return Err(format!("\"{key}\" must be one of {list:?}"));
            }
        }
        if self.0.len() != CHOICES.len() + 3 {
            return Err("The style has something no style has".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Look {
    pub style: Style,
    /// A line under the station's name.
    pub text: String,
    /// When the logo was saved, for its address; `None` without one.
    #[serde(skip_deserializing)]
    pub logo: Option<i64>,
}

impl Default for Look {
    fn default() -> Self {
        Look { style: Style::plain("#141416", ACCENT), text: String::new(), logo: None }
    }
}

impl Look {
    pub fn validate(&self) -> Result<(), String> {
        self.style.validate()?;
        if self.text.chars().count() > TEXT_MAX || self.text.chars().any(char::is_control) {
            return Err(format!("The text must be one line of at most {TEXT_MAX} characters"));
        }
        Ok(())
    }
}

/// Whether `bytes` start as a PNG of a size a logo may have. Only PNG: an SVG can hold
/// code, and the console turns any other picture into a PNG before it sends it.
pub fn is_logo(bytes: &[u8]) -> bool {
    let side = |at: usize| bytes.get(at..at + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
    let fits = |side: Option<u32>| side.is_some_and(|s| (1..=LOGO_SIDE).contains(&s));
    bytes.len() <= LOGO_MAX
        && bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        && bytes.get(12..16) == Some(b"IHDR")
        && fits(side(16))
        && fits(side(20))
}

impl Store {
    pub fn look(&self, slug: &str) -> Result<Look, String> {
        let found = self
            .conn
            .query_row(
                "SELECT theme, accent, text, logo_at, style FROM station_pages p JOIN stations s ON s.id = p.station_id WHERE s.slug = ?1",
                [slug],
                |row| {
                    let saved: Option<String> = row.get(4)?;
                    let style = saved.and_then(|json| serde_json::from_str(&json).ok()).map_or_else(
                        || Ok(Style::plain(if row.get::<_, String>(0)? == "light" { "#f5f5f4" } else { "#141416" }, &row.get::<_, String>(1)?)),
                        Ok::<_, rusqlite::Error>,
                    )?;
                    Ok(Look { style, text: row.get(2)?, logo: row.get(3)? })
                },
            )
            .optional()
            .map_err(|e| format!("Cannot read the page of \"{slug}\": {e}"))?;
        Ok(found.unwrap_or_default())
    }

    /// Save everything but the logo.
    pub fn set_look(&self, slug: &str, look: &Look) -> Result<(), String> {
        look.validate()?;
        let style = serde_json::to_string(&look.style).map_err(|e| e.to_string())?;
        self.save_page(
            slug,
            "INSERT INTO station_pages (station_id, theme, accent, text, style) SELECT id, ?2, ?3, ?4, ?5 FROM stations WHERE slug = ?1 \
             ON CONFLICT (station_id) DO UPDATE SET text = excluded.text, style = excluded.style",
            params![slug, THEME, ACCENT, look.text, style],
        )
    }

    pub fn logo(&self, slug: &str) -> Result<Option<Vec<u8>>, String> {
        self.conn
            .query_row(
                "SELECT logo FROM station_pages p JOIN stations s ON s.id = p.station_id WHERE s.slug = ?1 AND s.enabled = 1",
                [slug],
                |row| row.get(0),
            )
            .optional()
            .map(Option::flatten)
            .map_err(|e| format!("Cannot read the logo of \"{slug}\": {e}"))
    }

    /// Save the logo, or remove it.
    pub fn set_logo(&self, slug: &str, png: Option<&[u8]>, now: i64) -> Result<(), String> {
        self.save_page(
            slug,
            "INSERT INTO station_pages (station_id, theme, accent, text, logo, logo_at) \
             SELECT id, ?2, ?3, '', ?4, ?5 FROM stations WHERE slug = ?1 \
             ON CONFLICT (station_id) DO UPDATE SET logo = excluded.logo, logo_at = excluded.logo_at",
            params![slug, THEME, ACCENT, png, png.map(|_| now)],
        )
    }

    fn save_page(&self, slug: &str, sql: &str, values: &[&dyn rusqlite::ToSql]) -> Result<(), String> {
        match self.conn.execute(sql, values) {
            Ok(0) => Err(format!("No station \"{slug}\"")),
            Ok(_) => Ok(()),
            Err(e) => Err(format!("Cannot save the page of \"{slug}\": {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::station::NewStation;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        bytes.extend(width.to_be_bytes());
        bytes.extend(height.to_be_bytes());
        bytes
    }

    #[test]
    fn a_page_is_kept_and_goes_with_its_station() {
        let mut store = Store::open(":memory:").unwrap();
        store.add(&NewStation { slug: "uno".into(), name: "Uno".into(), lang: "es".into() }, 9).unwrap();
        assert_eq!(store.look("uno").unwrap(), Look::default());
        store.set_logo("uno", Some(&png(9, 9)), 7).unwrap();
        let look = Look { style: Style::plain("#ffffff", "#00ff00"), text: "Hola".into(), logo: None };
        store.set_look("uno", &look).unwrap();
        assert_eq!(store.look("uno").unwrap(), Look { logo: Some(7), ..look.clone() });
        assert_eq!(store.logo("uno").unwrap(), Some(png(9, 9)));
        store.set_logo("uno", None, 8).unwrap();
        assert_eq!(store.look("uno").unwrap(), look);
        assert_eq!(store.logo("uno").unwrap(), None);
        assert!(store.set_look("no", &look).is_err());
        store.remove("uno").unwrap();
        let left: i64 = store.conn.query_row("SELECT COUNT(*) FROM station_pages", [], |r| r.get(0)).unwrap();
        assert_eq!(left, 0);
    }

    #[test]
    fn a_page_of_before_the_templates_keeps_its_colours() {
        let mut store = Store::open(":memory:").unwrap();
        store.add(&NewStation { slug: "uno".into(), name: "Uno".into(), lang: "es".into() }, 9).unwrap();
        store.conn.execute("INSERT INTO station_pages (station_id, theme, accent, text) SELECT id, 'light', '#112233', 'Hola' FROM stations", []).unwrap();
        let look = store.look("uno").unwrap();
        look.validate().unwrap();
        assert_eq!((look.style, look.text.as_str()), (Style::plain("#f5f5f4", "#112233"), "Hola"));
    }

    #[test]
    fn every_template_is_a_style() {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../riarscast-web/templates");
        for file in std::fs::read_dir(folder).unwrap() {
            let path = file.unwrap().path();
            let mut style: Style = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert!(style.0.remove("name").is_some(), "{path:?}");
            style.validate().unwrap_or_else(|e| panic!("{path:?}: {e}"));
            if path.ends_with("riars.json") {
                assert_eq!(style, Look::default().style);
            }
        }
        // The same lists as in the page.
        let page = include_str!("../../../../src/web/look/style.ts");
        for (key, list) in CHOICES {
            let line = format!("{key}: {}", serde_json::to_string(list).unwrap().replace(',', ", "));
            assert!(page.contains(&line), "style.ts has no {line}");
        }
    }

    #[test]
    fn looks_and_logos_are_checked() {
        let with = |key: &str, value: &str| {
            let mut style = Look::default().style;
            style.0.insert(key.into(), value.into());
            style
        };
        let good = Look::default();
        good.validate().unwrap();
        for bad in [
            Look { style: Style::plain("red", ACCENT), ..good.clone() },
            Look { style: Style::plain("#141416", "#12345é"), ..good.clone() },
            Look { style: with("layout", "url(x)"), ..good.clone() },
            Look { style: with("more", "x"), ..good.clone() },
            Look { style: Style(BTreeMap::new()), ..good.clone() },
            Look { text: "a\nb".into(), ..good.clone() },
            Look { text: "a".repeat(161), ..good.clone() },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
        assert!(is_logo(&png(1024, 1)));
        for bad in [png(1025, 5), png(5, 0), b"<svg onload='x'/>".to_vec(), vec![], png(5, 5)[..20].to_vec()] {
            assert!(!is_logo(&bad));
        }
    }
}
