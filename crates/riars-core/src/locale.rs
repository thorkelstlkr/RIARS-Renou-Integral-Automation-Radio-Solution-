//! Messages of riars-core and the servers in the user's language. The texts live in
//! `crates/riars-core/locales/<code>.json` (one flat object per language) and are built
//! into the binary; a key missing in a language falls back to English.

use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

/// Every language of RIARS, by code; the same list as `src/i18n/languages.ts`.
pub const SUPPORTED_LANGUAGES: &[&str] = &[
    "id", "ms", "bg", "ca", "cs", "da", "de", "el", "en", "es", "fr", "hr", "it", "lv", "lt", "hu", "nl", "nb", "pl",
    "pt", "pt-BR", "ru", "ro", "sk", "sl", "sr", "fi", "sv", "vi", "tr", "uk", "zh-CN", "zh-TW", "ja", "ko", "th", "he",
    "ar", "fa",
];

macro_rules! files {
    ($($code:literal),* $(,)?) => {
        &[$(($code, include_str!(concat!("../locales/", $code, ".json")))),*]
    };
}

/// The built-in files, in the order of `SUPPORTED_LANGUAGES`.
const FILES: &[(&str, &str)] = files![
    "id", "ms", "bg", "ca", "cs", "da", "de", "el", "en", "es", "fr", "hr", "it", "lv", "lt", "hu", "nl", "nb", "pl",
    "pt", "pt-BR", "ru", "ro", "sk", "sl", "sr", "fi", "sv", "vi", "tr", "uk", "zh-CN", "zh-TW", "ja", "ko", "th", "he",
    "ar", "fa",
];

static CURRENT_LANG: RwLock<&str> = RwLock::new("en");

type Translations = HashMap<&'static str, HashMap<String, String>>;

fn translations() -> &'static Translations {
    static ALL: OnceLock<Translations> = OnceLock::new();
    ALL.get_or_init(|| {
        FILES
            .iter()
            .map(|(code, text)| {
                // A broken file is caught by the tests; at run time it only loses its texts.
                (*code, serde_json::from_str(text).unwrap_or_default())
            })
            .collect()
    })
}

/// Use `lang` for messages; an unknown code means English.
pub fn set_language(lang: &str) {
    let lang = SUPPORTED_LANGUAGES.iter().find(|code| **code == lang).copied().unwrap_or("en");
    if let Ok(mut w) = CURRENT_LANG.write() {
        *w = lang;
    }
}

pub fn current_language() -> &'static str {
    CURRENT_LANG.read().map(|r| *r).unwrap_or("en")
}

pub fn t(key: &str) -> String {
    let all = translations();
    all.get(current_language())
        .and_then(|m| m.get(key))
        .or_else(|| all.get("en").and_then(|m| m.get(key)))
        .cloned()
        .unwrap_or_else(|| key.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_has_a_valid_file_with_only_english_keys() {
        assert_eq!(FILES.len(), SUPPORTED_LANGUAGES.len());
        let english: HashMap<String, String> = serde_json::from_str(FILES.iter().find(|f| f.0 == "en").unwrap().1).unwrap();
        for ((code, text), listed) in FILES.iter().zip(SUPPORTED_LANGUAGES) {
            assert_eq!(code, listed);
            let map: HashMap<String, String> =
                serde_json::from_str(text).unwrap_or_else(|e| panic!("locales/{code}.json: {e}"));
            for key in map.keys() {
                assert!(english.contains_key(key), "locales/{code}.json: unknown key {key}");
            }
        }
    }

    #[test]
    fn unknown_languages_and_keys_fall_back() {
        assert_eq!(translations()["en"]["playback_started"], "Playback started");
        assert!(translations()["es"].contains_key("playback_started"));
        set_language("xx");
        assert_eq!(current_language(), "en");
        assert_eq!(t("no_such_key"), "no_such_key");
    }
}
