//! Lists of destinations a server may connect to when a user chooses them, such as RDS
//! encoders (`riars-server --rds-host`, docs/riarscast-2g.md). No network here: whoever
//! connects resolves the name, asks `address_allowed` about the address and connects to
//! that very address.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::str::FromStr;

/// One destination: `host` or `host:port`; an IPv6 address with a port goes in brackets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllowedHost {
    /// Lower case, without brackets; an address in its usual form.
    host: String,
    /// Any port when missing.
    port: Option<u16>,
}

/// A host as it is compared: lower case, no final dot, and an address in its usual form.
fn normal(host: &str) -> String {
    let host = host.trim();
    let host = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(host);
    match host.parse::<IpAddr>() {
        Ok(ip) => ip.to_canonical().to_string(),
        Err(_) => host.strip_suffix('.').unwrap_or(host).to_ascii_lowercase(),
    }
}

impl FromStr for AllowedHost {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let text = text.trim();
        let bad = || format!("\"{text}\" is not a host or host:port");
        let (host, port) = if text.parse::<Ipv6Addr>().is_ok() {
            (text, None)
        } else if let Some(rest) = text.strip_prefix('[') {
            let (host, after) = rest.split_once(']').ok_or_else(bad)?;
            host.parse::<Ipv6Addr>().map_err(|_| bad())?;
            match after {
                "" => (host, None),
                _ => (host, Some(after.strip_prefix(':').ok_or_else(bad)?)),
            }
        } else {
            match text.split_once(':') {
                Some((host, port)) => (host, Some(port)),
                None => (text, None),
            }
        };
        let port = match port {
            // Digits only: `parse` alone would take "+80".
            Some(p) if p.bytes().all(|b| b.is_ascii_digit()) => {
                Some(p.parse::<u16>().ok().filter(|p| *p != 0).ok_or_else(bad)?)
            }
            Some(_) => return Err(bad()),
            None => None,
        };
        let host = normal(host);
        match host.parse::<IpAddr>() {
            Ok(ip) if never(ip) => return Err(format!("\"{text}\" is this server or a local address")),
            Ok(_) => {}
            Err(_) if is_name(&host) => {}
            Err(_) => return Err(bad()),
        }
        Ok(Self { host, port })
    }
}

impl std::fmt::Display for AllowedHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.port {
            Some(port) if self.host.contains(':') => write!(f, "[{}]:{port}", self.host),
            Some(port) => write!(f, "{}:{port}", self.host),
            None => f.write_str(&self.host),
        }
    }
}

impl AllowedHost {
    pub fn port(&self) -> Option<u16> {
        self.port
    }
}

/// A host name: labels of letters, digits, `-` and `_`. The last one must have a letter,
/// so `127.1` or `0x7f.1`, which some resolvers read as addresses, are not names.
fn is_name(host: &str) -> bool {
    let label = |l: &str| {
        (1..=63).contains(&l.len())
            && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            && !l.starts_with('-')
            && !l.ends_with('-')
    };
    let last = host.rsplit('.').next().unwrap_or("");
    host.len() <= 253 && host.split('.').all(label) && last.bytes().next().is_some_and(|b| b.is_ascii_alphabetic())
}

/// Whether the list has `host:port`.
pub fn is_listed(allowed: &[AllowedHost], host: &str, port: u16) -> bool {
    let host = normal(host);
    allowed.iter().any(|a| a.host == host && a.port.is_none_or(|p| p == port))
}

/// Whether the address `host` resolved to may be used. This server, link-local
/// addresses (the cloud's metadata among them) and groups never; a private network only
/// when the list gives the address itself, because a name can change where it points.
pub fn address_allowed(host: &str, ip: IpAddr) -> bool {
    let ip = ip.to_canonical();
    !never(ip) && (host_is_address(host) || !private(ip))
}

fn host_is_address(host: &str) -> bool {
    normal(host).parse::<IpAddr>().is_ok()
}

fn never(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            ip.octets()[0] == 0 || ip.is_loopback() || ip.is_link_local() || ip.is_multicast() || ip.is_broadcast()
        }
        IpAddr::V6(ip) => {
            ip.is_unspecified()
                || ip.is_loopback()
                || ip.is_multicast()
                || ip.is_unicast_link_local()
                || embedded_v4(ip).is_some_and(|v4| never(IpAddr::V4(v4)))
        }
    }
}

fn private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            // 100.64.0.0/10 is shared by carriers and private networks such as Tailscale's.
            ip.is_private() || (a == 100 && b & 0xC0 == 64) || (a == 192 && b == 0 && c == 0)
        }
        IpAddr::V6(ip) => {
            ip.is_unique_local()
                || ip.segments()[0] & 0xFFC0 == 0xFEC0
                || embedded_v4(ip).is_some_and(|v4| private(IpAddr::V4(v4)))
        }
    }
}

/// The IPv4 address inside a NAT64 (`64:ff9b::/96`), 6to4 (`2002::/16`) or old
/// IPv4-compatible (`::/96`) address: a gateway would deliver to it.
fn embedded_v4(ip: Ipv6Addr) -> Option<Ipv4Addr> {
    let s = ip.segments();
    let v4 = |high: u16, low: u16| Some(Ipv4Addr::from((u32::from(high) << 16) | u32::from(low)));
    match s {
        [0x64, 0xFF9B, 0, 0, 0, 0, high, low] | [0, 0, 0, 0, 0, 0, high, low] => v4(high, low),
        [0x2002, high, low, ..] => v4(high, low),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(items: &[&str]) -> Vec<AllowedHost> {
        items.iter().map(|i| i.parse().unwrap()).collect()
    }

    #[test]
    fn hosts_are_read_and_written_back() {
        for (text, back) in [
            ("Encoder.Example.com", "encoder.example.com"),
            ("encoder.example.com.:7000", "encoder.example.com:7000"),
            ("192.168.1.20:7000", "192.168.1.20:7000"),
            ("2001:db8::0:1", "2001:db8::1"),
            ("[2001:db8::1]:7000", "[2001:db8::1]:7000"),
            ("[2001:db8::1]", "2001:db8::1"),
            ("::ffff:192.168.1.20", "192.168.1.20"),
        ] {
            assert_eq!(text.parse::<AllowedHost>().unwrap().to_string(), back, "{text}");
        }
    }

    #[test]
    fn bad_hosts_and_this_server_are_refused() {
        for text in [
            "", ":7000", "host:", "host:0", "host:+80", "host:70000", "host:1:2", "a b", "http://host", "host/path",
            "127.1", "2130706433", "0x7f.0.0.1", "0x7f.1", "-host", "a..b", "[::1", "[host]:1", "user@host",
            "127.0.0.1", "127.9.9.9:80", "0.0.0.0", "::1", "[::]:80", "::ffff:127.0.0.1", "169.254.169.254", "fe80::1",
            "224.0.0.1", "255.255.255.255", "64:ff9b::7f00:1", "2002:7f00:1::",
        ] {
            assert!(text.parse::<AllowedHost>().is_err(), "{text}");
        }
    }

    #[test]
    fn the_list_matches_host_and_port() {
        let allowed = list(&["enc.example.com:7000", "192.168.1.20", "[2001:db8::1]:7000"]);
        assert!(is_listed(&allowed, " ENC.example.com. ", 7000));
        assert!(!is_listed(&allowed, "enc.example.com", 7001));
        assert!(!is_listed(&allowed, "other.example.com", 7000));
        assert!(is_listed(&allowed, "192.168.1.20", 1));
        assert!(is_listed(&allowed, "[2001:DB8:0::1]", 7000));
        assert!(!is_listed(&[], "192.168.1.20", 1));
    }

    #[test]
    fn a_name_cannot_lead_inside() {
        let ip = |t: &str| t.parse::<IpAddr>().unwrap();
        for inside in [
            "192.168.1.20", "10.0.0.1", "172.18.0.2", "100.100.1.1", "fd00::1", "::ffff:10.0.0.1", "64:ff9b::a00:1",
            "2002:a00:1::",
        ] {
            assert!(!address_allowed("enc.example.com", ip(inside)), "{inside}");
        }
        for never in ["127.0.0.1", "169.254.169.254", "::1", "0.0.0.0", "::ffff:127.0.0.1", "fe80::1"] {
            assert!(!address_allowed("enc.example.com", ip(never)), "{never}");
            assert!(!address_allowed(never, ip(never)), "{never}");
        }
        assert!(address_allowed("enc.example.com", ip("203.0.113.5")));
        assert!(address_allowed("enc.example.com", ip("2001:db8::1")));
        // The administrator wrote the private address itself.
        assert!(address_allowed("192.168.1.20", ip("192.168.1.20")));
    }
}
