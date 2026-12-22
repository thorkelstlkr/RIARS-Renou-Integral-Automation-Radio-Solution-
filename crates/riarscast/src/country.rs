//! The country of a listener (docs/riarscast-stats-3.md): DB-IP's free "IP to Country
//! Lite" base, in MaxMind DB format, downloaded once a month into the data folder. Only
//! the two-letter code is kept; the address is thrown away by the caller.

use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Duration;

/// The file in the data folder, and the month it holds ("2026-12") next to it.
pub const FILE: &str = "dbip-country-lite.mmdb";
const MONTH_FILE: &str = "dbip-country-lite.month";
/// Where DB-IP publishes the base each month.
const URL: &str = "https://download.db-ip.com/free/dbip-country-lite-";
const MAX_COMPRESSED: u64 = 32 << 20;
const MAX_BASE: u64 = 128 << 20;
const TIMEOUT: Duration = Duration::from_secs(60);
const DAY: Duration = Duration::from_secs(86_400);

/// An open base.
pub struct Countries {
    reader: maxminddb::Reader<Vec<u8>>,
}

#[derive(serde::Deserialize)]
struct Record<'a> {
    #[serde(borrow)]
    country: Option<Iso<'a>>,
}

#[derive(serde::Deserialize)]
struct Iso<'a> {
    iso_code: Option<&'a str>,
}

impl Countries {
    /// Opens a base from its bytes. Refuses anything that is not a country base.
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Countries, String> {
        let reader = maxminddb::Reader::from_source(bytes).map_err(|e| format!("Not a country base: {e}"))?;
        check(&reader.metadata)?;
        Ok(Countries { reader })
    }

    pub fn open(path: &Path) -> Result<Countries, String> {
        let bytes = read_limited(std::fs::File::open(path).map_err(|e| format!("Cannot open {}: {e}", path.display()))?, MAX_BASE)
            .map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
        Countries::from_bytes(bytes)
    }

    /// The country of `ip`, as two capital letters; `None` for addresses that have none
    /// (private, local, reserved) and for anything the base does not know.
    pub fn lookup(&self, ip: IpAddr) -> Option<[u8; 2]> {
        let ip = public(ip)?;
        let record: Record = self.reader.lookup(ip).ok()?.decode().ok()??;
        iso(record.country?.iso_code?)
    }
}

fn check(metadata: &maxminddb::Metadata) -> Result<(), String> {
    if !metadata.database_type.to_ascii_lowercase().contains("country") {
        return Err(format!("Not a country base: it is {:?}", metadata.database_type));
    }
    Ok(())
}

/// Two ASCII capitals, and not ZZ ("unknown").
pub fn iso(code: &str) -> Option<[u8; 2]> {
    match code.as_bytes() {
        [a, b] if a.is_ascii_uppercase() && b.is_ascii_uppercase() && code != "ZZ" => Some([*a, *b]),
        _ => None,
    }
}

/// The address itself when it can have a country: IPv4 inside IPv6 is looked up as IPv4.
pub fn public(ip: IpAddr) -> Option<IpAddr> {
    match ip {
        IpAddr::V4(v4) => public_v4(v4).then_some(ip),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => public_v4(v4).then_some(IpAddr::V4(v4)),
            None => public_v6(v6).then_some(ip),
        },
    }
}

fn public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_unspecified()
        || ip.is_multicast()
        || a == 0
        || a >= 240
        || (a == 100 && (64..128).contains(&b))
        || (a == 198 && (b == 18 || b == 19))
        || (a == 192 && b == 0 && ip.octets()[2] == 0))
}

fn public_v6(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    !(ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || (s[0] & 0xfe00) == 0xfc00
        || (s[0] & 0xffc0) == 0xfe80
        || (s[0] & 0xffc0) == 0xfec0
        || (s[0] == 0x2001 && s[1] == 0x0db8))
}

/// What the server shares: the base in use, if any.
#[derive(Default)]
pub struct CountryDb(RwLock<Option<Arc<Countries>>>);

impl CountryDb {
    pub fn get(&self) -> Option<Arc<Countries>> {
        self.0.read().ok()?.clone()
    }

    fn set(&self, countries: Countries) {
        if let Ok(mut slot) = self.0.write() {
            *slot = Some(Arc::new(countries));
        }
    }
}

/// Where the base comes from.
#[derive(Debug, Clone)]
pub enum Source {
    /// Downloaded into this folder once a month.
    Download(PathBuf),
    /// A file the operator keeps up to date; never downloaded.
    File(PathBuf),
}

/// "2026-12" for the month of a Unix time, in UTC.
pub fn month_of(unix: i64) -> String {
    let (y, m, _) = civil(unix.div_euclid(86_400));
    format!("{y:04}-{m:02}")
}

/// The month before "2026-01": "2025-12".
fn month_before(month: &str) -> Option<String> {
    let (y, m) = month.split_once('-')?;
    if y.len() != 4 || m.len() != 2 {
        return None;
    }
    let (y, m): (i64, u32) = (y.parse().ok()?, m.parse().ok()?);
    if !(1..=12).contains(&m) {
        return None;
    }
    Some(if m <= 1 { format!("{:04}-12", y - 1) } else { format!("{y:04}-{:02}", m - 1) })
}

/// Days since 1970-01-01 to (year, month, day). Howard Hinnant's algorithm.
pub(crate) fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// Whether the folder lacks this month's base.
pub fn stale(folder: &Path, month: &str) -> bool {
    if !folder.join(FILE).is_file() {
        return true;
    }
    std::fs::read_to_string(folder.join(MONTH_FILE)).map(|held| held.trim() != month).unwrap_or(true)
}

fn read_limited(reader: impl Read, limit: u64) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(std::io::Error::other(format!("larger than {} MiB", limit >> 20)));
    }
    Ok(bytes)
}

/// Downloads the base of `month` (or of the month before, when this one is not out yet),
/// checks it and puts it in `folder`. Returns the month it got. Blocking.
pub fn fetch(folder: &Path, month: &str) -> Result<String, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(0)
        .timeout_global(Some(TIMEOUT))
        .http_status_as_error(false)
        .build()
        .into();
    let mut tried = Vec::new();
    for month in [Some(month.to_string()), month_before(month)].into_iter().flatten() {
        let url = format!("{URL}{month}.mmdb.gz");
        let mut response = agent.get(&url).call().map_err(|e| format!("Cannot download {url}: {e}"))?;
        let status = response.status().as_u16();
        if status == 404 {
            tried.push(month);
            continue;
        }
        if status != 200 {
            return Err(format!("Cannot download {url}: HTTP {status}"));
        }
        let compressed = response
            .body_mut()
            .with_config()
            .limit(MAX_COMPRESSED)
            .read_to_vec()
            .map_err(|e| format!("Cannot download {url}: {e}"))?;
        let bytes = read_limited(flate2::read::GzDecoder::new(compressed.as_slice()), MAX_BASE)
            .map_err(|e| format!("The base from {url} is broken: {e}"))?;
        let reader = maxminddb::Reader::from_source(bytes.as_slice()).map_err(|e| format!("Not a country base: {e}"))?;
        check(&reader.metadata)?;
        drop(reader);
        install(folder, &bytes, &month)?;
        return Ok(month);
    }
    Err(format!("DB-IP has no base for {} yet", tried.join(" nor ")))
}

/// Writes the base beside the old one and renames it over, then notes its month.
fn install(folder: &Path, bytes: &[u8], month: &str) -> Result<(), String> {
    use std::io::Write;
    // A new file each time (never through a link left there), then renamed over.
    let put = |name: &str, bytes: &[u8]| -> std::io::Result<()> {
        let part = folder.join(format!("{name}.part"));
        let _ = std::fs::remove_file(&part);
        let result = (|| {
            let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&part)?;
            file.write_all(bytes)?;
            file.sync_all()?;
            std::fs::rename(&part, folder.join(name))
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&part);
        }
        result
    };
    // The base first: a month noted without its base would never be downloaded again.
    put(FILE, bytes)
        .and_then(|()| put(MONTH_FILE, month.as_bytes()))
        .map_err(|e| format!("Cannot save the country base in {}: {e}", folder.display()))
}

/// Keeps `db` filled: at start and once a day, downloads a new base when the month
/// changed (`Source::Download`) and reads the file again when it changed. Failures are
/// logged once until something works again; the old base stays in use.
pub async fn keep(db: Arc<CountryDb>, source: Source, now: impl Fn() -> i64 + Send + 'static) {
    let path = match &source {
        Source::Download(folder) => folder.join(FILE),
        Source::File(path) => path.clone(),
    };
    // The file's time when it was last read, well or not: an unchanged file is not read again.
    let mut loaded: Option<std::time::SystemTime> = None;
    let mut failing = false;
    loop {
        if let Source::Download(folder) = &source {
            let month = month_of(now());
            if stale(folder, &month) {
                let folder = folder.clone();
                match tokio::task::spawn_blocking(move || fetch(&folder, &month)).await {
                    Ok(Ok(got)) => {
                        log::info!("Downloaded the country base of {got} (IP Geolocation by DB-IP)");
                        failing = false;
                    }
                    Ok(Err(e)) => {
                        if !failing {
                            log::warn!("{e}; trying again tomorrow");
                        }
                        failing = true;
                    }
                    Err(e) => log::warn!("The country base download stopped: {e}"),
                }
            }
        }
        let modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        if modified.is_some() && modified != loaded {
            let open = path.clone();
            match tokio::task::spawn_blocking(move || Countries::open(&open)).await {
                Ok(Ok(countries)) => db.set(countries),
                Ok(Err(e)) => log::warn!("{e}; the base in use stays"),
                Err(e) => log::warn!("Reading the country base stopped: {e}"),
            }
            loaded = modified;
        } else if modified.is_none() && matches!(source, Source::File(_)) && loaded.is_none() && !failing {
            failing = true;
            log::warn!("There is no country base at {}", path.display());
        }
        tokio::time::sleep(DAY).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_two_capitals_are_a_country() {
        assert_eq!(iso("ES"), Some(*b"ES"));
        for bad in ["e5", "es", "EUR", "", "E", "ZZ", "É1"] {
            assert_eq!(iso(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn private_and_reserved_addresses_have_no_country() {
        for ip in [
            "10.1.2.3", "172.16.0.1", "192.168.1.1", "127.0.0.1", "169.254.1.1", "100.64.0.1", "100.127.255.255",
            "0.1.2.3", "240.0.0.1", "255.255.255.255", "224.0.0.1", "203.0.113.9", "198.51.100.1", "192.0.2.1",
            "198.18.0.1", "198.19.255.1", "192.0.0.9", "fec0::1",
            "::1", "::", "fd00::1", "fe80::1", "2001:db8::1", "ff02::1", "::ffff:10.0.0.1",
        ] {
            assert_eq!(public(ip.parse().unwrap()), None, "{ip}");
        }
        assert_eq!(public("8.8.8.8".parse().unwrap()), Some("8.8.8.8".parse().unwrap()));
        assert_eq!(public("100.128.0.1".parse().unwrap()), Some("100.128.0.1".parse().unwrap()));
        assert_eq!(public("2a00:1450::1".parse().unwrap()), Some("2a00:1450::1".parse().unwrap()));
        // IPv4 inside IPv6 is looked up as IPv4.
        assert_eq!(public("::ffff:8.8.8.8".parse().unwrap()), Some("8.8.8.8".parse().unwrap()));
    }

    #[test]
    fn months() {
        assert_eq!(month_of(0), "1970-01");
        assert_eq!(month_of(1_798_761_600 - 1), "2026-12"); // 2026-12-31 23:59:59
        assert_eq!(month_of(1_798_761_600), "2027-01");
        assert_eq!(month_of(1_709_164_800), "2024-02"); // 2024-02-29
        assert_eq!(month_before("2027-01").as_deref(), Some("2026-12"));
        assert_eq!(month_before("2026-12").as_deref(), Some("2026-11"));
        for junk in ["junk", "2026-13", "2026-00", "2026-1", "26-12"] {
            assert_eq!(month_before(junk), None, "{junk}");
        }
    }

    #[test]
    fn a_folder_without_this_months_base_is_stale() {
        let dir = std::env::temp_dir().join(format!("riarscast-country-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(stale(&dir, "2026-12"));
        std::fs::write(dir.join(FILE), b"x").unwrap();
        assert!(stale(&dir, "2026-12"));
        std::fs::write(dir.join(MONTH_FILE), "2026-11").unwrap();
        assert!(stale(&dir, "2026-12"));
        std::fs::write(dir.join(MONTH_FILE), "2026-12\n").unwrap();
        assert!(!stale(&dir, "2026-12"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn junk_is_not_a_base() {
        assert!(Countries::from_bytes(b"not a base".to_vec()).is_err());
        assert!(read_limited(&[0u8; 11][..], 10).is_err());
        assert_eq!(read_limited(&[0u8; 10][..], 10).unwrap().len(), 10);
    }

    /// Downloads from DB-IP: `cargo test -p riarscast -- --ignored downloads`.
    #[test]
    #[ignore]
    fn downloads_this_months_base() {
        let dir = std::env::temp_dir().join(format!("riarscast-dbip-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
        let month = month_of(now);
        let got = fetch(&dir, &month).unwrap();
        assert!(got == month || Some(got.clone()) == month_before(&month), "{got}");
        assert_eq!(stale(&dir, &month), got != month);
        let countries = Countries::open(&dir.join(FILE)).unwrap();
        assert_eq!(countries.lookup("8.8.8.8".parse().unwrap()), Some(*b"US"));
        assert!(!dir.join(format!("{FILE}.part")).exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// With the real base: `RIARSCAST_TEST_MMDB=path/to/dbip-country-lite.mmdb`.
    #[test]
    fn the_real_base_knows_public_addresses() {
        let Ok(path) = std::env::var("RIARSCAST_TEST_MMDB") else { return };
        let countries = Countries::open(Path::new(&path)).unwrap();
        assert_eq!(countries.lookup("8.8.8.8".parse().unwrap()), Some(*b"US"));
        assert_eq!(countries.lookup("::ffff:8.8.8.8".parse().unwrap()), Some(*b"US"));
        assert_eq!(countries.lookup("192.168.1.1".parse().unwrap()), None);
    }
}
