//! How each station's page for listeners looks (docs/riarscast-listen.md). A station
//! without a row has the look of RIARS.

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::Store;

pub const LOGO_MAX: usize = 1024 * 1024;
const LOGO_SIDE: u32 = 1024;
const TEXT_MAX: usize = 160;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Look {
    /// `dark` or `light`.
    pub theme: String,
    /// `#rrggbb`.
    pub accent: String,
    /// A line under the station's name.
    pub text: String,
    /// When the logo was saved, for its address; `None` without one.
    #[serde(skip_deserializing)]
    pub logo: Option<i64>,
}

impl Default for Look {
    fn default() -> Self {
        Look { theme: "dark".into(), accent: "#e93550".into(), text: String::new(), logo: None }
    }
}

impl Look {
    pub fn validate(&self) -> Result<(), String> {
        if !matches!(self.theme.as_str(), "dark" | "light") {
            return Err("The theme must be dark or light".into());
        }
        let hex = self.accent.strip_prefix('#').unwrap_or("");
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("The colour must be like #e93550".into());
        }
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
                "SELECT theme, accent, text, logo_at FROM station_pages p JOIN stations s ON s.id = p.station_id WHERE s.slug = ?1",
                [slug],
                |row| Ok(Look { theme: row.get(0)?, accent: row.get(1)?, text: row.get(2)?, logo: row.get(3)? }),
            )
            .optional()
            .map_err(|e| format!("Cannot read the page of \"{slug}\": {e}"))?;
        Ok(found.unwrap_or_default())
    }

    /// Save everything but the logo.
    pub fn set_look(&self, slug: &str, look: &Look) -> Result<(), String> {
        look.validate()?;
        self.save_page(
            slug,
            "INSERT INTO station_pages (station_id, theme, accent, text) SELECT id, ?2, ?3, ?4 FROM stations WHERE slug = ?1 \
             ON CONFLICT (station_id) DO UPDATE SET theme = excluded.theme, accent = excluded.accent, text = excluded.text",
            params![slug, look.theme, look.accent, look.text],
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
        let new = Look::default();
        self.save_page(
            slug,
            "INSERT INTO station_pages (station_id, theme, accent, text, logo, logo_at) \
             SELECT id, ?2, ?3, '', ?4, ?5 FROM stations WHERE slug = ?1 \
             ON CONFLICT (station_id) DO UPDATE SET logo = excluded.logo, logo_at = excluded.logo_at",
            params![slug, new.theme, new.accent, png, png.map(|_| now)],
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
        let look = Look { theme: "light".into(), accent: "#00ff00".into(), text: "Hola".into(), logo: None };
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
    fn looks_and_logos_are_checked() {
        let good = Look::default();
        good.validate().unwrap();
        for bad in [
            Look { theme: "blue".into(), ..good.clone() },
            Look { accent: "red".into(), ..good.clone() },
            Look { accent: "#12345é".into(), ..good.clone() },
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
