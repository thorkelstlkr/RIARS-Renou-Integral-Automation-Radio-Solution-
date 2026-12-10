//! A station as RIARSCast sees it: its name, language and the port and mount
//! that `riars-server` runs on.

/// Languages riars-server accepts for `--lang`.
/// The same list as `riars_core::SUPPORTED_LANGUAGES` (riarscast does not link riars-core).
pub const LANGUAGES: &[&str] = &[
    "id", "ms", "bg", "ca", "cs", "da", "de", "el", "en", "es", "fr", "hr", "it", "lv", "lt", "hu", "nl", "nb", "pl",
    "pt", "pt-BR", "ru", "ro", "sk", "sl", "sr", "fi", "sv", "vi", "tr", "uk", "zh-CN", "zh-TW", "ja", "ko", "th", "he",
    "ar", "fa",
];

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct NewStation {
    pub slug: String,
    pub name: String,
    pub lang: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Station {
    pub id: i64,
    pub slug: String,
    pub name: String,
    pub lang: String,
    pub port: u16,
    pub enabled: bool,
    /// Unix seconds.
    pub created_at: i64,
    /// Bumped by every `enable`: the supervisor starts the station afresh, even one
    /// it had left stopped for failing too often.
    pub start_request: i64,
}

/// 2 to 32 characters: ASCII lowercase letters, digits and '-'; starts with a letter,
/// does not end with '-', no "--". It names a folder and an Icecast mount, so nothing else.
pub fn validate_slug(slug: &str) -> Result<(), String> {
    let bytes = slug.as_bytes();
    if !(2..=32).contains(&bytes.len()) {
        return Err(format!("A slug must be 2 to 32 characters, got \"{slug}\""));
    }
    if !bytes[0].is_ascii_lowercase() {
        return Err(format!("A slug must start with a lowercase letter, got \"{slug}\""));
    }
    if bytes[bytes.len() - 1] == b'-' {
        return Err(format!("A slug must not end with '-', got \"{slug}\""));
    }
    if slug.contains("--") {
        return Err(format!("A slug must not contain \"--\", got \"{slug}\""));
    }
    for &byte in bytes {
        if !(byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-') {
            return Err(format!(
                "A slug may only contain lowercase letters, digits and '-', got \"{slug}\""
            ));
        }
    }
    Ok(())
}

/// Trimmed length 1 to 64 characters (chars, not bytes); no control characters.
pub fn validate_name(name: &str) -> Result<(), String> {
    let trimmed = name.trim();
    let chars = trimmed.chars().count();
    if chars == 0 || chars > 64 {
        return Err(format!("A station name must be 1 to 64 characters, got \"{name}\""));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(format!("A station name must not contain control characters, got \"{name}\""));
    }
    Ok(())
}

/// One of LANGUAGES.
pub fn validate_lang(lang: &str) -> Result<(), String> {
    if LANGUAGES.contains(&lang) {
        Ok(())
    } else {
        Err(format!(
            "Unknown language \"{lang}\", expected one of {}",
            LANGUAGES.join(", ")
        ))
    }
}

impl NewStation {
    /// All three checks. The name is stored trimmed (see Store::add).
    pub fn validate(&self) -> Result<(), String> {
        validate_slug(&self.slug)?;
        validate_name(&self.name)?;
        validate_lang(&self.lang)
    }
}

impl Station {
    /// The listeners' mount on Icecast: "/<slug>.mp3".
    pub fn mount(&self) -> String {
        format!("/{}.mp3", self.slug)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_slugs() {
        for slug in ["radio-1", "ab", "a1", "r2d2", "radio-renou-24"] {
            assert!(validate_slug(slug).is_ok(), "{slug}");
        }
        let thirty_two = "a".repeat(32);
        assert!(validate_slug(&thirty_two).is_ok());
    }

    #[test]
    fn invalid_slugs() {
        let too_long = "a".repeat(33);
        for slug in [
            "",
            "a",
            too_long.as_str(),
            "Radio",
            "1radio",
            "-x",
            "x-",
            "a--b",
            "a_b",
            "a/b",
            "..",
            "é",
        ] {
            assert!(validate_slug(slug).is_err(), "{slug}");
        }
    }

    #[test]
    fn valid_names() {
        assert!(validate_name("Renou").is_ok());
        assert!(validate_name("Ràdio Renou").is_ok());
        assert!(validate_name(&"a".repeat(64)).is_ok());
    }

    #[test]
    fn invalid_names() {
        let too_long = "a".repeat(65);
        for name in ["", "   ", too_long.as_str(), "a\nb", "a\tb"] {
            assert!(validate_name(name).is_err(), "{name:?}");
        }
    }

    #[test]
    fn languages() {
        for lang in LANGUAGES {
            assert!(validate_lang(lang).is_ok(), "{lang}");
        }
        for lang in ["", "EN", "pt-br", "english", "xx"] {
            assert!(validate_lang(lang).is_err(), "{lang}");
        }
    }

    #[test]
    fn new_station_checks_all_three() {
        let ok = NewStation {
            slug: "radio-1".to_string(),
            name: "Ràdio Renou".to_string(),
            lang: "ca".to_string(),
        };
        assert!(ok.validate().is_ok());

        let bad_slug = NewStation { slug: "Radio".to_string(), ..ok.clone() };
        assert!(bad_slug.validate().is_err());

        let bad_name = NewStation { name: "  ".to_string(), ..ok.clone() };
        assert!(bad_name.validate().is_err());

        let bad_lang = NewStation { lang: "xx".to_string(), ..ok };
        assert!(bad_lang.validate().is_err());
    }

    #[test]
    fn the_mount_is_the_slug_with_mp3() {
        let station = Station {
            id: 1,
            slug: "radio-1".to_string(),
            name: "Renou".to_string(),
            lang: "ca".to_string(),
            port: 31100,
            enabled: true,
            created_at: 0,
            start_request: 0,
        };
        assert_eq!(station.mount(), "/radio-1.mp3");
    }
}
