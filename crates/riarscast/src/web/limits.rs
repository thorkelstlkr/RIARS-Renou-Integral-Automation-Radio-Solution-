//! Limits kept in memory (docs/riarscast-1e.md): sign-in attempts per client and role
//! changes per user. A sliding window per key, in a map of bounded size that forgets the
//! key used longest ago.

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;

/// The client a limit counts: an IPv4 address, or the /64 of an IPv6 one. An IPv4
/// address written as IPv6 (`::ffff:1.2.3.4`) counts as IPv4.
pub fn client_key(ip: IpAddr) -> String {
    match ip.to_canonical() {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => {
            let s = v6.segments();
            format!("{:x}:{:x}:{:x}:{:x}::/64", s[0], s[1], s[2], s[3])
        }
    }
}

pub struct Window {
    max: usize,
    window: i64,
    capacity: usize,
    entries: HashMap<String, Entry>,
    clock: u64,
}

struct Entry {
    hits: VecDeque<i64>,
    used: u64,
}

impl Window {
    /// At most `max` hits per key in `window` seconds, for at most `capacity` keys.
    pub fn new(max: usize, window: i64, capacity: usize) -> Self {
        Self { max, window, capacity, entries: HashMap::new(), clock: 0 }
    }

    /// Whether `key` is over its limit, without counting anything: for limits that count
    /// only failures.
    pub fn full(&self, key: &str, now: i64) -> bool {
        self.entries.get(key).is_some_and(|e| e.hits.iter().filter(|&&t| t > now - self.window).count() >= self.max)
    }

    /// Count a hit. `Err(seconds)` when the key is over its limit: the time until its
    /// oldest hit leaves the window. A refused hit is not counted.
    pub fn hit(&mut self, key: &str, now: i64) -> Result<(), i64> {
        self.clock += 1;
        if !self.entries.contains_key(key) && self.entries.len() >= self.capacity {
            let oldest = self.entries.iter().min_by_key(|(_, e)| e.used).map(|(k, _)| k.clone());
            if let Some(oldest) = oldest {
                self.entries.remove(&oldest);
            }
        }
        let entry = self
            .entries
            .entry(key.to_string())
            .or_insert_with(|| Entry { hits: VecDeque::new(), used: 0 });
        entry.used = self.clock;
        while entry.hits.front().is_some_and(|&t| t <= now - self.window) {
            entry.hits.pop_front();
        }
        if entry.hits.len() >= self.max {
            let oldest = *entry.hits.front().unwrap_or(&now);
            return Err((oldest + self.window - now).max(1));
        }
        entry.hits.push_back(now);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clients_are_ipv4_or_an_ipv6_slash_64() {
        let key = |s: &str| client_key(s.parse().unwrap());
        assert_eq!(key("1.2.3.4"), "1.2.3.4");
        assert_eq!(key("::ffff:1.2.3.4"), "1.2.3.4");
        assert_eq!(key("2001:db8:1:2:aaaa::1"), key("2001:db8:1:2:bbbb::9"));
        assert_ne!(key("2001:db8:1:2::1"), key("2001:db8:1:3::1"));
    }

    #[test]
    fn the_eleventh_hit_in_a_minute_waits_for_the_oldest() {
        let mut w = Window::new(10, 60, 100);
        for i in 0..10 {
            assert_eq!(w.hit("a", 100 + i), Ok(()));
        }
        assert!(w.full("a", 115) && !w.full("b", 115) && !w.full("a", 160));
        assert_eq!(w.hit("a", 115), Err(45));
        assert_eq!(w.hit("b", 115), Ok(()));
        assert_eq!(w.hit("a", 160), Ok(()), "the first hit has left the window");
    }

    #[test]
    fn a_full_map_forgets_the_key_used_longest_ago() {
        let mut w = Window::new(1, 60, 2);
        w.hit("a", 0).unwrap();
        w.hit("b", 0).unwrap();
        assert!(w.hit("a", 1).is_err(), "a was used again, so b is the oldest");
        w.hit("c", 1).unwrap();
        assert_eq!(w.hit("b", 1), Ok(()), "b was forgotten");
        assert_eq!(w.hit("a", 1), Ok(()), "and then a, used before c");
        assert_eq!(w.entries.len(), 2);
    }
}
