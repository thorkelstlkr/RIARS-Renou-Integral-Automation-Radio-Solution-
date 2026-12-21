//! Generates `icecast.xml` for the shared Icecast 2.5 (`docs/riarscast.md` §3): one
//! default mount whose sources and title updates are checked by URL authentication
//! against RIARSCast; the global source password is random and never given out.

use std::fmt::Write as _;
use std::path::Path;

use crate::paths::{write_private, DataDir};

/// The path Icecast calls on RIARSCast for every source; the auth secret follows it.
pub const AUTH_PATH_PREFIX: &str = "/icecast/auth/";

/// The `action` Icecast sends when a source connects.
pub const ACTION_SOURCE: &str = "stream_auth";
/// The `action` Icecast sends for a title update (`/admin/metadata`) with credentials;
/// its `mount` field is then the whole request URI.
pub const ACTION_METADATA: &str = "metadata_auth";

/// The shared Icecast's passwords and the secret in the URL its sources authenticate with.
#[derive(Debug, Clone)]
pub struct Secrets {
    pub admin_password: String,
    pub source_password: String,
    pub relay_password: String,
    pub auth_secret: String,
}

impl Secrets {
    /// Read `data.icecast_secrets()`: lines `key=value` with keys admin, source, relay, auth
    /// (unknown lines ignored, blank lines ignored). Any key missing or shorter than 32 chars
    /// gets a fresh 64-hex value; if anything was generated, write the whole file back with
    /// `crate::paths::write_private` (keys in that order, one per line).
    pub fn load_or_create(data: &DataDir) -> Result<Self, String> {
        let path = data.icecast_secrets();
        let mut admin_password = None;
        let mut source_password = None;
        let mut relay_password = None;
        let mut auth_secret = None;
        if let Ok(contents) = std::fs::read_to_string(&path) {
            for line in contents.lines() {
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }
                let Some((key, value)) = line.split_once('=') else {
                    continue;
                };
                let value = value.trim();
                if value.len() < 32 {
                    continue;
                }
                let slot = match key.trim() {
                    "admin" => &mut admin_password,
                    "source" => &mut source_password,
                    "relay" => &mut relay_password,
                    "auth" => &mut auth_secret,
                    _ => continue,
                };
                *slot = Some(value.to_string());
            }
        }
        let mut generated = false;
        let secrets = Self {
            admin_password: fill(admin_password, &mut generated),
            source_password: fill(source_password, &mut generated),
            relay_password: fill(relay_password, &mut generated),
            auth_secret: fill(auth_secret, &mut generated),
        };
        if generated {
            let contents = format!(
                "admin={}\nsource={}\nrelay={}\nauth={}\n",
                secrets.admin_password, secrets.source_password, secrets.relay_password, secrets.auth_secret
            );
            write_private(&path, contents.as_bytes())?;
        }
        Ok(secrets)
    }
}

/// The settings written into `icecast.xml`.
#[derive(Debug, Clone)]
pub struct Options {
    /// Public host name shown by Icecast (e.g. radio.example.com).
    pub hostname: String,
    /// Address Icecast listens on (e.g. 0.0.0.0 in Docker, 127.0.0.1 by default).
    pub bind_address: String,
    pub port: u16,
    /// Base URL where Icecast reaches RIARSCast's auth listener, e.g. http://127.0.0.1:31090
    pub auth_base: String,
    pub max_listeners: u32,
    pub max_sources: u32,
    /// Icecast's share folder (web/ and admin/ inside), e.g. /usr/share/icecast2
    pub share_dir: String,
    /// Where Icecast writes error.log and access.log, e.g. /var/log/icecast2
    pub log_dir: String,
    /// The proxy in front of the listeners (Caddy): Icecast takes their address from its
    /// `X-Forwarded-For` (docs/riarscast-stats-1.md). `None` trusts no proxy.
    pub trusted_proxy: Option<std::net::IpAddr>,
}

impl Options {
    /// Errors (each its own message): hostname, bind_address, share_dir or log_dir empty or
    /// containing control characters; port 0; auth_base not starting with "http://" or
    /// containing whitespace, '?', '#', or control chars; max_listeners 0 or > 100000;
    /// max_sources 0 or > 1000.
    pub fn validate(&self) -> Result<(), String> {
        check_text("hostname", &self.hostname)?;
        check_text("bind_address", &self.bind_address)?;
        check_text("share_dir", &self.share_dir)?;
        check_text("log_dir", &self.log_dir)?;
        if self.port == 0 {
            return Err("port must not be 0".to_string());
        }
        if !self.auth_base.starts_with("http://") {
            return Err("auth_base must start with \"http://\"".to_string());
        }
        if self.auth_base.chars().any(|c| c.is_whitespace() || c == '?' || c == '#' || c.is_control()) {
            return Err("auth_base must not contain whitespace, '?', '#' or control characters".to_string());
        }
        if self.max_listeners == 0 || self.max_listeners > 100_000 {
            return Err("max_listeners must be 1 to 100000".to_string());
        }
        if self.max_sources == 0 || self.max_sources > 1000 {
            return Err("max_sources must be 1 to 1000".to_string());
        }
        Ok(())
    }
}

/// The URL Icecast calls for every source: auth_base without trailing '/' + AUTH_PATH_PREFIX + auth_secret.
pub fn auth_url(options: &Options, secrets: &Secrets) -> String {
    format!(
        "{}{}{}",
        options.auth_base.trim_end_matches('/'),
        AUTH_PATH_PREFIX,
        secrets.auth_secret
    )
}

/// Validate, then the whole icecast.xml. EVERY value inserted is XML-escaped (& < > " ').
pub fn render(options: &Options, secrets: &Secrets) -> Result<String, String> {
    options.validate()?;
    let share_dir = options.share_dir.strip_suffix('/').unwrap_or(&options.share_dir);
    let hostname = xml_escape(&options.hostname);
    let bind_address = xml_escape(&options.bind_address);
    let share_dir = xml_escape(share_dir);
    let log_dir = xml_escape(&options.log_dir);
    let source_password = xml_escape(&secrets.source_password);
    let relay_password = xml_escape(&secrets.relay_password);
    let admin_password = xml_escape(&secrets.admin_password);
    let auth_url = xml_escape(&auth_url(options, secrets));
    let port = options.port;
    let max_listeners = options.max_listeners;
    let max_sources = options.max_sources;

    let mut xml = String::new();
    xml.push_str("<?xml version=\"1.0\"?>\n");
    xml.push_str("<!-- Generated by riarscast icecast-config; edits are lost on the next run. -->\n");
    xml.push_str("<icecast>\n");
    xml.push_str("  <location>RIARSCast</location>\n");
    xml.push_str("  <admin>icemaster@localhost</admin>\n");
    let _ = writeln!(xml, "  <hostname>{hostname}</hostname>");
    xml.push_str("  <limits>\n");
    let _ = writeln!(xml, "    <clients>{max_listeners}</clients>");
    let _ = writeln!(xml, "    <sources>{max_sources}</sources>");
    xml.push_str("    <queue-size>524288</queue-size>\n");
    xml.push_str("    <client-timeout>30</client-timeout>\n");
    xml.push_str("    <header-timeout>15</header-timeout>\n");
    xml.push_str("    <source-timeout>10</source-timeout>\n");
    // What a new listener gets at once: 2 s at 128 kbps. It starts the sound at once, but
    // puts every listener this far behind the live sound.
    xml.push_str("    <burst-size>32768</burst-size>\n");
    xml.push_str("  </limits>\n");
    xml.push_str("  <authentication>\n");
    let _ = writeln!(xml, "    <source-password>{source_password}</source-password>");
    let _ = writeln!(xml, "    <relay-password>{relay_password}</relay-password>");
    xml.push_str("    <admin-user>admin</admin-user>\n");
    let _ = writeln!(xml, "    <admin-password>{admin_password}</admin-password>");
    xml.push_str("  </authentication>\n");
    xml.push_str("  <listen-socket>\n");
    let _ = writeln!(xml, "    <port>{port}</port>");
    let _ = writeln!(xml, "    <bind-address>{bind_address}</bind-address>");
    // Icecast 2.5 takes the listener's address from X-Forwarded-For only when the
    // connection comes from a trusted proxy, a virtual socket with its address (tested
    // with 2.5.0, docs/riarscast-stats-1.md). Of a list it keeps the last untrusted one.
    if options.trusted_proxy.is_some() {
        xml.push_str("    <trusted-proxy>#proxy</trusted-proxy>\n");
    }
    xml.push_str("  </listen-socket>\n");
    if let Some(proxy) = options.trusted_proxy {
        xml.push_str("  <listen-socket type=\"virtual\" id=\"proxy\">\n");
        let _ = writeln!(xml, "    <client-address>{proxy}</client-address>");
        xml.push_str("  </listen-socket>\n");
    }
    // Icecast 2.5 roles, tried in order (tested with 2.5.0, docs/riarscast.md §3):
    // sources (PUT, SOURCE) and title updates (/admin/metadata) are checked by
    // RIARSCast; anyone may listen; everything else is refused.
    xml.push_str("  <mount type=\"default\">\n");
    xml.push_str("    <authentication>\n");
    xml.push_str("      <role type=\"url\" match-method=\"source,put\" allow-method=\"source,put\" allow-web=\"*\" deny-admin=\"*\">\n");
    let _ = writeln!(xml, "        <option name=\"client_add\" value=\"{auth_url}\"/>");
    let _ = writeln!(xml, "        <option name=\"action_add\" value=\"{ACTION_SOURCE}\"/>");
    xml.push_str("      </role>\n");
    xml.push_str("      <role type=\"url\" match-method=\"get\" nomatch-web=\"*\" match-admin=\"metadata\" nomatch-admin=\"*\" allow-method=\"get,put\" deny-web=\"*\" allow-admin=\"metadata\" deny-admin=\"*\">\n");
    let _ = writeln!(xml, "        <option name=\"client_add\" value=\"{auth_url}\"/>");
    let _ = writeln!(xml, "        <option name=\"action_add\" value=\"{ACTION_METADATA}\"/>");
    xml.push_str("      </role>\n");
    xml.push_str("      <role type=\"anonymous\" match-method=\"get,head,options\" allow-method=\"get,head,options\" allow-web=\"*\" deny-admin=\"*\"/>\n");
    xml.push_str("      <role type=\"anonymous\" deny-all=\"*\"/>\n");
    xml.push_str("    </authentication>\n");
    xml.push_str("  </mount>\n");
    xml.push_str("  <fileserve>1</fileserve>\n");
    xml.push_str("  <paths>\n");
    let _ = writeln!(xml, "    <basedir>{share_dir}</basedir>");
    let _ = writeln!(xml, "    <logdir>{log_dir}</logdir>");
    let _ = writeln!(xml, "    <webroot>{share_dir}/web</webroot>");
    let _ = writeln!(xml, "    <adminroot>{share_dir}/admin</adminroot>");
    xml.push_str("    <alias source=\"/\" destination=\"/status.xsl\"/>\n");
    xml.push_str("  </paths>\n");
    xml.push_str("  <logging>\n");
    xml.push_str("    <accesslog>access.log</accesslog>\n");
    xml.push_str("    <errorlog>error.log</errorlog>\n");
    // 2 = warnings: at 3 Icecast logs the auth URL, secret included, on every check.
    xml.push_str("    <loglevel>2</loglevel>\n");
    xml.push_str("    <logsize>10000</logsize>\n");
    xml.push_str("  </logging>\n");
    xml.push_str("  <security>\n");
    xml.push_str("    <chroot>0</chroot>\n");
    xml.push_str("  </security>\n");
    xml.push_str("</icecast>\n");
    Ok(xml)
}

/// Write the file owner-only (write_private).
pub fn write_config(path: &Path, contents: &str) -> Result<(), String> {
    write_private(path, contents.as_bytes())
}

/// A fresh 64-hex value: two v4 UUIDs, 244 random bits.
fn new_secret() -> String {
    format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple())
}

fn fill(value: Option<String>, generated: &mut bool) -> String {
    match value {
        Some(value) => value,
        None => {
            *generated = true;
            new_secret()
        }
    }
}

fn check_text(name: &str, value: &str) -> Result<(), String> {
    if value.is_empty() {
        return Err(format!("{name} must not be empty"));
    }
    if value.chars().any(char::is_control) {
        return Err(format!("{name} must not contain control characters"));
    }
    Ok(())
}

fn xml_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_root(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("riarscast-icecast-{name}-{}", std::process::id()))
    }

    fn options() -> Options {
        Options {
            hostname: "radio.example.com".to_string(),
            bind_address: "0.0.0.0".to_string(),
            port: 8000,
            auth_base: "http://127.0.0.1:31090".to_string(),
            max_listeners: 100,
            max_sources: 5,
            share_dir: "/usr/share/icecast2".to_string(),
            log_dir: "/var/log/icecast2".to_string(),
            trusted_proxy: None,
        }
    }

    fn secrets() -> Secrets {
        Secrets {
            admin_password: "a".repeat(64),
            source_password: "b".repeat(64),
            relay_password: "c".repeat(64),
            auth_secret: "d".repeat(64),
        }
    }

    #[test]
    fn render_has_url_auth_and_the_secret() {
        let options = options();
        let secrets = secrets();
        let xml = render(&options, &secrets).unwrap();
        assert!(xml.starts_with("<?xml version=\"1.0\"?>\n"));
        assert!(xml.contains("type=\"default\""));
        let url = auth_url(&options, &secrets);
        assert!(url.contains(&secrets.auth_secret));
        assert!(xml.contains(&url));
    }

    #[test]
    fn the_trusted_proxy_is_written_only_when_given() {
        let secrets = secrets();
        let mut options = options();
        let xml = render(&options, &secrets).unwrap();
        assert!(!xml.contains("trusted-proxy") && !xml.contains("virtual"));
        options.trusted_proxy = Some("172.30.53.10".parse().unwrap());
        let xml = render(&options, &secrets).unwrap();
        assert!(xml.contains("    <trusted-proxy>#proxy</trusted-proxy>\n  </listen-socket>\n"));
        assert!(xml.contains(
            "  <listen-socket type=\"virtual\" id=\"proxy\">\n    <client-address>172.30.53.10</client-address>\n  </listen-socket>\n"
        ));
    }

    #[test]
    fn render_escapes_the_hostname() {
        let mut options = options();
        options.hostname = "a<b&\"c'".to_string();
        let xml = render(&options, &secrets()).unwrap();
        assert!(xml.contains("a&lt;b&amp;&quot;c&apos;"));
        assert!(!xml.contains("a<b"));
    }

    #[test]
    fn auth_url_strips_a_trailing_slash() {
        let mut options = options();
        let secrets = secrets();
        let plain = auth_url(&options, &secrets);
        options.auth_base.push('/');
        assert_eq!(auth_url(&options, &secrets), plain);
    }

    #[test]
    fn validation_rejects_each_bad_value() {
        assert!(options().validate().is_ok());

        let mut bad = options();
        bad.hostname.clear();
        assert!(bad.validate().is_err());

        let mut bad = options();
        bad.bind_address = "a\u{7}".to_string();
        assert!(bad.validate().is_err());

        let mut bad = options();
        bad.share_dir.clear();
        assert!(bad.validate().is_err());

        let mut bad = options();
        bad.log_dir = "a\nb".to_string();
        assert!(bad.validate().is_err());

        let mut bad = options();
        bad.port = 0;
        assert!(bad.validate().is_err());

        let mut bad = options();
        bad.auth_base = "https://127.0.0.1:31090".to_string();
        assert!(bad.validate().is_err());

        let mut bad = options();
        bad.auth_base = "http://127.0.0.1:31090/?x".to_string();
        assert!(bad.validate().is_err());

        let mut bad = options();
        bad.max_listeners = 0;
        assert!(bad.validate().is_err());

        let mut bad = options();
        bad.max_listeners = 100_001;
        assert!(bad.validate().is_err());

        let mut bad = options();
        bad.max_sources = 0;
        assert!(bad.validate().is_err());

        let mut bad = options();
        bad.max_sources = 1001;
        assert!(bad.validate().is_err());
    }

    #[test]
    fn secrets_are_created_and_kept() {
        let root = temp_root("secrets");
        let data = DataDir::open(&root).unwrap();
        let first = Secrets::load_or_create(&data).unwrap();
        for value in [
            &first.admin_password,
            &first.source_password,
            &first.relay_password,
            &first.auth_secret,
        ] {
            assert_eq!(value.len(), 64);
        }
        let second = Secrets::load_or_create(&data).unwrap();
        assert_eq!(second.admin_password, first.admin_password);
        assert_eq!(second.source_password, first.source_password);
        assert_eq!(second.relay_password, first.relay_password);
        assert_eq!(second.auth_secret, first.auth_secret);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(data.icecast_secrets()).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn only_a_missing_key_is_regenerated() {
        let root = temp_root("regenerate");
        let data = DataDir::open(&root).unwrap();
        let first = Secrets::load_or_create(&data).unwrap();
        let path = data.icecast_secrets();
        let contents = std::fs::read_to_string(&path).unwrap();
        let kept: String = contents
            .lines()
            .filter(|line| !line.starts_with("source="))
            .map(|line| format!("{line}\n"))
            .collect();
        std::fs::write(&path, kept).unwrap();

        let second = Secrets::load_or_create(&data).unwrap();
        assert_ne!(second.source_password, first.source_password);
        assert_eq!(second.admin_password, first.admin_password);
        assert_eq!(second.relay_password, first.relay_password);
        assert_eq!(second.auth_secret, first.auth_secret);

        let contents = std::fs::read_to_string(&path).unwrap();
        let expected = format!("source={}", second.source_password);
        assert!(contents.lines().any(|line| line == expected.as_str()));
        let _ = std::fs::remove_dir_all(root);
    }
}
