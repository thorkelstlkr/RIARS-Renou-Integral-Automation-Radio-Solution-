//! Checking GitHub for a newer published release of RIARS, and fetching its installer.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const REPO: &str = "thorkelstlkr/RIARS-Renou-Integral-Automation-Radio-Solution-";
/// Largest installer accepted, so a wrong asset cannot fill the disk.
pub const MAX_INSTALLER_BYTES: u64 = 500 * 1024 * 1024;
/// Progress is reported no more often than this.
const PROGRESS_STEP: u64 = 256 * 1024;
/// Largest release document read; GitHub's answer is a few KB.
const RELEASE_LIMIT: u64 = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Installer {
    pub name: String,
    pub url: String,
    pub size: u64,
    /// Lowercase hex SHA-256 from the asset's `digest` ("sha256:<hex>"), when GitHub gives one.
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateInfo {
    /// "0.3.0" (tag without a leading 'v').
    pub version: String,
    pub tag: String,
    pub page_url: String,
    pub notes: String,
    /// The installer for this platform, when the release has one.
    pub installer: Option<Installer>,
}

/// Name of the installer asset for the platform this was built for.
pub fn installer_asset_name() -> Option<&'static str> {
    if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        Some("RIARS-windows-x64-setup.exe")
    } else {
        None
    }
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    digest: Option<String>,
}

/// Read a GitHub "latest release" JSON document.
pub fn parse_latest(json: &str, current: &str, asset_name: Option<&str>) -> Result<Option<UpdateInfo>, String> {
    let release: Release = serde_json::from_str(json).map_err(|e| format!("Bad release from GitHub: {e}"))?;
    if release.draft || release.prerelease {
        return Ok(None);
    }
    let version = strip_v(&release.tag_name).to_string();
    if !is_newer(&version, current) {
        return Ok(None);
    }
    let installer = asset_name.and_then(|name| {
        release.assets.into_iter().find(|asset| asset.name == name).map(|asset| Installer {
            name: asset.name,
            url: asset.browser_download_url,
            size: asset.size,
            sha256: asset.digest.as_deref().and_then(parse_digest),
        })
    });
    Ok(Some(UpdateInfo {
        version,
        tag: release.tag_name,
        page_url: release.html_url,
        notes: release.body.unwrap_or_default(),
        installer,
    }))
}

fn parse_digest(digest: &str) -> Option<String> {
    let hex = digest.strip_prefix("sha256:")?;
    // Anything but a full SHA-256 hex is ignored rather than trusted.
    (hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then(|| hex.to_ascii_lowercase())
}

fn strip_v(version: &str) -> &str {
    version.strip_prefix('v').or_else(|| version.strip_prefix('V')).unwrap_or(version)
}

/// True when `latest` is a higher version than `current`.
pub fn is_newer(latest: &str, current: &str) -> bool {
    let (Some(latest), Some(current)) = (Version::parse(latest), Version::parse(current)) else {
        return false;
    };
    latest > current
}

/// major.minor.patch with an optional pre-release, compared as SemVer does.
#[derive(PartialEq, Eq)]
struct Version {
    numbers: [u64; 3],
    pre: String,
}

impl Version {
    fn parse(text: &str) -> Option<Self> {
        let text = strip_v(text.trim());
        let (core, pre) = text.split_once('-').unwrap_or((text, ""));
        if core.is_empty() {
            return None;
        }
        let mut numbers = [0u64; 3];
        let mut parts = core.split('.');
        for (index, slot) in numbers.iter_mut().enumerate() {
            match parts.next() {
                Some(part) => *slot = parse_number(part)?,
                None => break,
            }
            if index == 2 {
                break;
            }
        }
        if parts.next().is_some() {
            return None;
        }
        Some(Self { numbers, pre: pre.to_string() })
    }
}

fn parse_number(text: &str) -> Option<u64> {
    (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())).then(|| text.parse().ok()).flatten()
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.numbers
            .cmp(&other.numbers)
            // A pre-release ranks below the same version without one.
            .then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => std::cmp::Ordering::Equal,
                (true, false) => std::cmp::Ordering::Greater,
                (false, true) => std::cmp::Ordering::Less,
                (false, false) => self.pre.cmp(&other.pre),
            })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

fn check_agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .user_agent(crate::http::USER_AGENT)
            .timeout_global(Some(Duration::from_secs(10)))
            .http_status_as_error(false)
            .build()
            .into()
    })
}

/// GET https://api.github.com/repos/{REPO}/releases/latest.
pub fn check(current: &str) -> Result<Option<UpdateInfo>, String> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let mut response = check_agent()
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("Cannot check for updates: {e}"))?;
    let status = response.status().as_u16();
    if status == 404 {
        return Ok(None);
    }
    if !(200..=299).contains(&status) {
        return Err(format!("GitHub answered HTTP {status}"));
    }
    let body = response
        .body_mut()
        .with_config()
        .limit(RELEASE_LIMIT)
        .read_to_string()
        .map_err(|e| format!("Bad answer from GitHub: {e}"))?;
    parse_latest(&body, current, installer_asset_name())
}

fn download_agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        // No global timeout: a large installer legitimately takes minutes.
        ureq::Agent::config_builder()
            .user_agent(crate::http::USER_AGENT)
            .max_redirects(10)
            .http_status_as_error(false)
            .build()
            .into()
    })
}

/// Download `installer` into `dir` and return the path of the finished file.
pub fn download_installer(
    installer: &Installer,
    dir: &Path,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<PathBuf, String> {
    if !installer.url.starts_with("https://github.com/")
        && !installer.url.starts_with("https://objects.githubusercontent.com/")
    {
        return Err("The installer is not hosted on GitHub".to_string());
    }
    if !is_plain_name(&installer.name) {
        return Err(format!("Not a plain file name: {}", installer.name));
    }
    if installer.size > MAX_INSTALLER_BYTES {
        return Err(format!("The installer is larger than {MAX_INSTALLER_BYTES} bytes"));
    }
    // Without a digest from GitHub there is nothing to verify the download against, so refuse
    // to run it: the user can still install by hand from the release page.
    if installer.sha256.is_none() {
        return Err("The installer has no SHA-256 digest to verify".to_string());
    }

    std::fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
    let part = dir.join(format!("{}.part", installer.name));
    let finished = dir.join(&installer.name);
    match fetch_installer(installer, &part, progress) {
        Ok(()) => {
            if let Err(e) = std::fs::rename(&part, &finished) {
                let _ = std::fs::remove_file(&part);
                return Err(format!("Cannot save {}: {e}", finished.display()));
            }
            Ok(finished)
        }
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            Err(e)
        }
    }
}

fn is_plain_name(name: &str) -> bool {
    !matches!(name, "" | "." | "..") && !name.contains(['/', '\\']) && !name.contains("..")
}

fn fetch_installer(installer: &Installer, part: &Path, progress: &mut dyn FnMut(u64, u64)) -> Result<(), String> {
    let mut response = download_agent()
        .get(&installer.url)
        .call()
        .map_err(|e| format!("Cannot download the installer: {e}"))?;
    let status = response.status().as_u16();
    if !(200..=299).contains(&status) {
        return Err(format!("GitHub answered HTTP {status}"));
    }

    let mut file = std::fs::File::create(part).map_err(|e| format!("Cannot write {}: {e}", part.display()))?;
    let mut hasher = installer.sha256.as_ref().map(|_| Sha256::new());
    let mut reader = response
        .body_mut()
        .with_config()
        // One byte over the cap tells us the server sent too much.
        .limit(MAX_INSTALLER_BYTES + 1)
        .reader();
    let mut buffer = [0u8; 64 * 1024];
    let mut done = 0u64;
    let mut reported = 0u64;
    loop {
        let read = reader.read(&mut buffer).map_err(|e| format!("Cannot download the installer: {e}"))?;
        if read == 0 {
            break;
        }
        done += read as u64;
        if done > MAX_INSTALLER_BYTES {
            return Err(format!("The installer is larger than {MAX_INSTALLER_BYTES} bytes"));
        }
        file.write_all(&buffer[..read]).map_err(|e| format!("Cannot write {}: {e}", part.display()))?;
        if let Some(hasher) = hasher.as_mut() {
            hasher.update(&buffer[..read]);
        }
        if done - reported >= PROGRESS_STEP {
            progress(done, installer.size);
            reported = done;
        }
    }
    file.flush().map_err(|e| format!("Cannot write {}: {e}", part.display()))?;
    drop(file);

    if let (Some(expected), Some(hasher)) = (&installer.sha256, hasher) {
        let actual = hex(hasher.finalize());
        if !actual.eq_ignore_ascii_case(expected) {
            return Err(format!("checksum mismatch: expected {expected}, got {actual}"));
        }
    }
    Ok(())
}

fn hex(bytes: impl AsRef<[u8]>) -> String {
    bytes.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOWS_ASSET: &str = "RIARS-windows-x64-setup.exe";
    const DIGEST: &str = "sha256:ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789";

    fn sample(tag: &str, draft: bool, prerelease: bool, body: &str, digest: Option<&str>) -> String {
        let digest = match digest {
            Some(digest) => format!("\"digest\": \"{digest}\""),
            None => "\"digest\": null".to_string(),
        };
        format!(
            r#"{{
                "tag_name": "{tag}",
                "html_url": "https://github.com/thorkelstlkr/RIARS-Renou-Integral-Automation-Radio-Solution-/releases/tag/{tag}",
                "body": {body},
                "draft": {draft},
                "prerelease": {prerelease},
                "assets": [
                    {{
                        "name": "{WINDOWS_ASSET}",
                        "browser_download_url": "https://github.com/thorkelstlkr/RIARS-Renou-Integral-Automation-Radio-Solution-/releases/download/{tag}/{WINDOWS_ASSET}",
                        "size": 12345678,
                        {digest}
                    }}
                ]
            }}"#
        )
    }

    #[test]
    fn newer_versions_are_recognised() {
        assert!(is_newer("0.3.0", "0.2.0"));
        assert!(is_newer("v0.2.1", "0.2.0"));
        assert!(!is_newer("0.2.0", "0.2.0"));
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(!is_newer("0.3.0-beta.1", "0.3.0"));
        assert!(is_newer("0.3.0", "0.3.0-beta.1"));
        assert!(!is_newer("0.3", "0.3.0"));
        assert!(!is_newer("0.3.0", "0.3"));
        assert!(!is_newer("garbage", "0.2.0"));
        assert!(!is_newer("0.3.0", "not a version"));
    }

    #[test]
    fn a_latest_release_is_read() {
        let json = sample("v0.3.0", false, false, "\"Notes\"", Some(DIGEST));
        let info = parse_latest(&json, "0.2.0", Some(WINDOWS_ASSET)).unwrap().unwrap();
        assert_eq!(info.version, "0.3.0");
        assert_eq!(info.tag, "v0.3.0");
        assert_eq!(info.notes, "Notes");
        assert!(info.page_url.ends_with("/tag/v0.3.0"));
        let installer = info.installer.expect("the Windows asset");
        assert_eq!(installer.name, WINDOWS_ASSET);
        assert_eq!(installer.size, 12_345_678);
        assert!(installer.url.starts_with("https://github.com/"));
        assert_eq!(
            installer.sha256.as_deref(),
            Some("abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789")
        );

        assert!(parse_latest(&json, "0.3.0", Some(WINDOWS_ASSET)).unwrap().is_none());
        assert!(parse_latest(&sample("v0.4.0", true, false, "null", None), "0.2.0", Some(WINDOWS_ASSET))
            .unwrap()
            .is_none());
        assert!(parse_latest(&sample("v0.4.0", false, true, "null", None), "0.2.0", Some(WINDOWS_ASSET))
            .unwrap()
            .is_none());

        let other = parse_latest(&json, "0.2.0", Some("other.exe")).unwrap().unwrap();
        assert!(other.installer.is_none());
        assert!(parse_latest(&json, "0.2.0", None).unwrap().unwrap().installer.is_none());

        let no_digest = sample("v0.3.0", false, false, "null", None);
        let info = parse_latest(&no_digest, "0.2.0", Some(WINDOWS_ASSET)).unwrap().unwrap();
        assert_eq!(info.installer.unwrap().sha256, None);
        assert_eq!(info.notes, "");
    }

    #[test]
    fn downloads_are_checked_before_touching_the_network() {
        let dir = std::env::temp_dir().join(format!("riars-meta-updates-{}", std::process::id()));
        let mut progress = |_: u64, _: u64| {};
        let mut installer = Installer {
            name: WINDOWS_ASSET.to_string(),
            url: "https://example.com/x.exe".to_string(),
            size: 10,
            sha256: None,
        };
        assert!(download_installer(&installer, &dir, &mut progress).is_err());

        installer.url = "https://github.com/o/r/releases/download/v1/x.exe".to_string();
        installer.name = "../evil.exe".to_string();
        assert!(download_installer(&installer, &dir, &mut progress).is_err());

        installer.name = WINDOWS_ASSET.to_string();
        installer.size = MAX_INSTALLER_BYTES + 1;
        assert!(download_installer(&installer, &dir, &mut progress).is_err());

        // A GitHub installer with no digest to verify is refused before downloading.
        installer.size = 10;
        assert!(installer.sha256.is_none());
        assert!(download_installer(&installer, &dir, &mut progress).is_err());
    }
}
