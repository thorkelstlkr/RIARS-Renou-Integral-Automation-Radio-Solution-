//! The connection of a remote DJ: where the app goes on air in the "Remote DJ" mode.
//! They all take a source client: the hints differ, and RIARSCast always uses TLS.

use std::path::Path;

use riars_core::session::write_private;
use riars_core::streaming::icecast::{IcecastConfig, StreamFormat};
use serde::{Deserialize, Serialize};

/// Next to the library database of the DJ mode.
pub const DJ_FILE: &str = "riars_dj.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DjServer {
    Azuracast,
    Riarscast,
    Icecast,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DjConnection {
    pub server: DjServer,
    pub config: IcecastConfig,
}

impl DjConnection {
    /// The saved connection, with its password: never send it to the window as it is.
    pub fn load(path: &Path) -> Result<Option<Self>, String> {
        match std::fs::read_to_string(path) {
            Ok(json) => serde_json::from_str(&json)
                .map(Some)
                .map_err(|e| format!("Invalid file {}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("Cannot read {}: {e}", path.display())),
        }
    }

    /// Write it readable by its owner only.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("json.tmp");
        write_private(&tmp, json.as_bytes()).map_err(|e| format!("Cannot write {}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, path).map_err(|e| format!("Cannot write {}: {e}", path.display()))
    }

    /// Clean what the DJ typed and check it. An empty password keeps the one in `saved`,
    /// only for the same server and account.
    pub fn checked(mut self, saved: Option<&DjConnection>) -> Result<Self, String> {
        // RIARSCast only takes DJs over TLS (docs/riarscast-2c2.md).
        self.config.tls |= self.server == DjServer::Riarscast || asks_for_tls(&self.config.host);
        let (host, port) = split_address(&self.config.host)?;
        self.config.host = host;
        self.config.port = port.unwrap_or(self.config.port);
        if self.config.port == 0 {
            return Err("The port must be between 1 and 65535".to_string());
        }
        self.config.mount = format!("/{}", self.config.mount.trim().trim_start_matches('/'));
        if self.config.mount.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err("The mount cannot contain spaces".to_string());
        }
        if self.server == DjServer::Riarscast && self.config.mount == "/" {
            return Err("Type the mount of the station, as its RIARSCast panel shows it".to_string());
        }
        self.config.username = self.config.username.trim().to_string();
        // A colon would end the user name in HTTP Basic authentication.
        if self.config.username.is_empty() || self.config.username.contains(':') {
            return Err("Type the DJ user name, without ':'".to_string());
        }
        self.config.format = StreamFormat::Mp3;
        crate::bitrate(self.config.bitrate)?;
        self.config = crate::fill_password(saved.map(|s| &s.config), self.config)?;
        Ok(self)
    }

    /// The same connection with the password blanked, for the window.
    pub fn without_password(mut self) -> Self {
        self.config.password.clear();
        self
    }
}

/// Whether an `https://` address was pasted.
pub(crate) fn asks_for_tls(text: &str) -> bool {
    text.trim().get(..8).is_some_and(|start| start.eq_ignore_ascii_case("https://"))
}

/// The host and, if it is there, the port of what was pasted: `radio.example.com`,
/// `radio.example.com:8005` or `http://radio.example.com:8005/`.
pub(crate) fn split_address(text: &str) -> Result<(String, Option<u16>), String> {
    let text = text.trim();
    let rest = text.split_once("://").map_or(text, |(_, rest)| rest);
    let address = rest.split('/').next().unwrap_or("");
    let (host, port) = match address.rsplit_once(':') {
        // More than one colon is an IPv6 address without a port.
        Some((host, port)) if !host.contains(':') => {
            (host, Some(port.parse::<u16>().map_err(|_| format!("Invalid port: {port}"))?))
        }
        _ => (address, None),
    };
    if host.is_empty() || host.chars().any(|c| c.is_whitespace() || c.is_control() || c == '@') {
        return Err("Type the address of the server, for example radio.example.com".to_string());
    }
    Ok((host.to_string(), port))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connection(host: &str, password: &str) -> DjConnection {
        DjConnection {
            server: DjServer::Azuracast,
            config: IcecastConfig {
                host: host.into(),
                port: 8005,
                mount: "/".into(),
                username: "dj".into(),
                password: password.into(),
                ..IcecastConfig::default()
            },
        }
    }

    #[test]
    fn pasted_addresses_are_split() {
        for (text, host, port) in [
            (" radio.example.com ", "radio.example.com", None),
            ("radio.example.com:8010", "radio.example.com", Some(8010)),
            ("http://radio.example.com:8010/live", "radio.example.com", Some(8010)),
            ("::1", "::1", None),
        ] {
            assert_eq!(split_address(text).unwrap(), (host.to_string(), port), "{text}");
        }
        for text in ["", "http://", "two words", "radio.example.com:99999", "user@radio.example.com"] {
            assert!(split_address(text).is_err(), "{text}");
        }
    }

    #[test]
    fn what_is_typed_is_cleaned_and_checked() {
        let mut typed = connection("http://radio.example.com:8010/", "secret");
        typed.config.mount = " live ".into();
        let clean = typed.checked(None).unwrap().config;
        assert_eq!((clean.host.as_str(), clean.port, clean.mount.as_str()), ("radio.example.com", 8010, "/live"));

        let mut empty_mount = connection("radio.example.com", "secret");
        empty_mount.config.mount.clear();
        assert_eq!(empty_mount.checked(None).unwrap().config.mount, "/");

        for user in ["", "a:b"] {
            let mut wrong = connection("radio.example.com", "secret");
            wrong.config.username = user.into();
            assert!(wrong.checked(None).is_err(), "{user}");
        }
    }

    #[test]
    fn riarscast_always_has_tls_and_a_mount() {
        let mut typed = connection("radio.example.com", "secret");
        typed.server = DjServer::Riarscast;
        assert!(typed.clone().checked(None).is_err());
        typed.config.mount = "my-radio-dj".into();
        let clean = typed.checked(None).unwrap().config;
        assert!(clean.tls);
        assert_eq!(clean.mount, "/my-radio-dj");
        assert!(!connection("radio.example.com", "secret").checked(None).unwrap().config.tls);
    }

    #[test]
    fn an_empty_password_is_kept_for_the_same_account_only() {
        let saved = connection("radio.example.com", "secret");
        let same = connection("radio.example.com", "").checked(Some(&saved)).unwrap();
        assert_eq!(same.config.password, "secret");
        assert!(connection("evil.example.com", "").checked(Some(&saved)).is_err());
        assert!(connection("radio.example.com", "").checked(None).is_err());
        assert!(saved.without_password().config.password.is_empty());
    }

    #[test]
    fn saved_and_read_again() {
        let dir = std::env::temp_dir().join(format!("riars-dj-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(DJ_FILE);
        assert!(DjConnection::load(&path).unwrap().is_none());
        connection("radio.example.com", "secret").save(&path).unwrap();
        let back = DjConnection::load(&path).unwrap().unwrap();
        assert_eq!((back.server, back.config.password.as_str()), (DjServer::Azuracast, "secret"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
