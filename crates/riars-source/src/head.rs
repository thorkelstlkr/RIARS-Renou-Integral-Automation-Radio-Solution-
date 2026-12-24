//! Parsing of an Icecast source client request: its head, its user and its title updates.
//! It is fed bytes from hostile clients, so nothing here panics, indexes out of bounds, or
//! grows without a limit.

const MAX_TITLE: usize = 200;

/// The request head of a source client (PUT, SOURCE) or a title update (GET).
pub struct Head {
    pub method: String,
    pub path: String,
    pub query: Option<String>,
    pub headers: Vec<(String, String)>,
}

/// Remove one trailing carriage return, if present.
fn strip_cr(line: &[u8]) -> &[u8] {
    if line.last() == Some(&b'\r') {
        &line[..line.len() - 1]
    } else {
        line
    }
}

/// Parse a request head that ends with a blank line. Lines end in \r\n or \n.
pub fn parse_head(head: &[u8]) -> Result<Head, &'static str> {
    if head.contains(&0) {
        return Err("NUL byte in head");
    }

    let mut lines = head.split(|&b| b == b'\n');
    let first = match lines.next() {
        Some(line) => strip_cr(line),
        None => return Err("empty head"),
    };
    if first.is_empty() {
        return Err("empty request line");
    }

    let mut parts = first.split(|&b| b == b' ');
    let method = match parts.next() {
        Some(p) => p,
        None => return Err("bad request line"),
    };
    let target = match parts.next() {
        Some(p) => p,
        None => return Err("bad request line"),
    };
    let version = match parts.next() {
        Some(p) => p,
        None => return Err("bad request line"),
    };
    if parts.next().is_some() {
        return Err("bad request line");
    }

    if method.is_empty() || method.len() > 16 || !method.iter().all(|b| b.is_ascii_uppercase()) {
        return Err("bad method");
    }

    if target.first() != Some(&b'/') || !target.iter().all(|&b| (0x21..=0x7e).contains(&b)) {
        return Err("bad target");
    }

    if version != b"HTTP/1.0" && version != b"HTTP/1.1" && version != b"ICE/1.0" {
        return Err("bad version");
    }

    let (path_bytes, query_bytes) = match target.iter().position(|&b| b == b'?') {
        Some(i) => (&target[..i], Some(&target[i + 1..])),
        None => (target, None),
    };
    let path = std::str::from_utf8(path_bytes).map_err(|_| "bad target")?.to_string();
    let query = match query_bytes {
        Some(q) => Some(std::str::from_utf8(q).map_err(|_| "bad target")?.to_string()),
        None => None,
    };

    let mut headers: Vec<(String, String)> = Vec::new();
    for raw in lines {
        let line = strip_cr(raw);
        if line.is_empty() {
            break;
        }
        if line[0] == b' ' || line[0] == b'\t' {
            return Err("folded header");
        }
        let colon = match line.iter().position(|&b| b == b':') {
            Some(i) => i,
            None => return Err("header without colon"),
        };
        let name = &line[..colon];
        if name.is_empty()
            || !name
                .iter()
                .all(|&b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err("bad header name");
        }
        let raw_value = &line[colon + 1..];
        if raw_value
            .iter()
            .any(|&b| (b < 0x20 && b != b'\t') || b == 0x7f)
        {
            return Err("bad header value");
        }
        let mut start = 0usize;
        while start < raw_value.len() && (raw_value[start] == b' ' || raw_value[start] == b'\t') {
            start += 1;
        }
        let mut end = raw_value.len();
        while end > start && (raw_value[end - 1] == b' ' || raw_value[end - 1] == b'\t') {
            end -= 1;
        }
        let value = &raw_value[start..end];

        if headers.len() >= 64 {
            return Err("too many headers");
        }
        let name_lower =
            String::from_utf8(name.to_ascii_lowercase()).map_err(|_| "bad header name")?;
        let value_str = match std::str::from_utf8(value) {
            Ok(s) => s.to_string(),
            Err(_) => value.iter().map(|&b| b as char).collect(),
        };
        headers.push((name_lower, value_str));
    }

    Ok(Head {
        method: String::from_utf8(method.to_vec()).map_err(|_| "bad method")?,
        path,
        query,
        headers,
    })
}

impl Head {
    /// The single value of `name` (lowercase). Err when it appears more than once.
    pub fn one(&self, name: &str) -> Result<Option<&str>, &'static str> {
        let mut found: Option<&str> = None;
        for (header_name, value) in &self.headers {
            if header_name == name {
                if found.is_some() {
                    return Err("duplicate header");
                }
                found = Some(value.as_str());
            }
        }
        Ok(found)
    }
}

/// The position after the blank line that ends the head, looking from `from`.
pub fn head_end(bytes: &[u8], from: usize) -> Option<usize> {
    (from..bytes.len()).find_map(|i| {
        let rest = &bytes[i..];
        if rest.starts_with(b"\n\r\n") {
            Some(i + 3)
        } else if rest.starts_with(b"\n\n") {
            Some(i + 2)
        } else {
            None
        }
    })
}

/// User and password of the one `Authorization: Basic` header.
pub fn basic_auth(head: &Head) -> Option<(String, String)> {
    let value = head.one("authorization").ok()??;
    let (scheme, encoded) = value.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("basic") {
        return None;
    }
    let decoded = data_encoding::BASE64.decode(encoded.trim().as_bytes()).ok()?;
    let text = String::from_utf8(decoded).ok()?;
    text.split_once(':').map(|(user, pass)| (user.to_string(), pass.to_string()))
}

/// The mount and the title of `GET /admin/metadata?mount=...&mode=updinfo&song=...`.
pub fn title_update(query: &str) -> Result<(String, String), &'static str> {
    let (mut mount, mut mode, mut song) = (None, None, None);
    for pair in query.split('&') {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        let slot = match name {
            "mount" => &mut mount,
            "mode" => &mut mode,
            "song" => &mut song,
            _ => continue,
        };
        if slot.replace(percent_bytes(value).ok_or("bad parameter")?).is_some() {
            return Err("a parameter comes twice");
        }
    }
    if mode.as_deref() != Some(b"updinfo".as_slice()) {
        return Err("only mode=updinfo");
    }
    let mount = String::from_utf8(mount.ok_or("no mount")?).map_err(|_| "not a DJ mount")?;
    Ok((mount, clean_title(&song.ok_or("no song")?)))
}

/// UTF-8 or else Latin-1, short, without control characters nor the end mark of a title.
pub fn clean_title(bytes: &[u8]) -> String {
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => text.to_string(),
        Err(_) => bytes.iter().map(|&b| b as char).collect(),
    };
    let text: String = text.chars().filter(|c| !c.is_control()).take(MAX_TITLE).collect();
    text.trim().replace("';", "' ;")
}

/// Decode `%XX` and `+`; `None` for a bad escape.
pub fn percent_bytes(text: &str) -> Option<Vec<u8>> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                let hex = bytes.get(i + 1..i + 3)?;
                // from_str_radix alone would take "+5".
                if !hex.iter().all(u8::is_ascii_hexdigit) {
                    return None;
                }
                out.push(u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_put() {
        let raw = b"PUT /stream HTTP/1.1\r\nHost: example\r\nContent-Type: audio/mpeg\r\n\r\n";
        let head = parse_head(raw).unwrap();
        assert_eq!(head.method, "PUT");
        assert_eq!(head.path, "/stream");
        assert_eq!(head.query, None);
        assert_eq!(head.one("host").unwrap(), Some("example"));
        assert_eq!(head.one("content-type").unwrap(), Some("audio/mpeg"));
        assert_eq!(head.one("missing").unwrap(), None);
    }

    #[test]
    fn normal_source_ice() {
        let raw = b"SOURCE /mount ICE/1.0\r\nAuthorization: Basic abc\r\n\r\n";
        let head = parse_head(raw).unwrap();
        assert_eq!(head.method, "SOURCE");
        assert_eq!(head.path, "/mount");
        assert_eq!(head.one("authorization").unwrap(), Some("Basic abc"));
    }

    #[test]
    fn query_split() {
        let raw = b"GET /status?x=1&y=2 HTTP/1.1\r\n\r\n";
        let head = parse_head(raw).unwrap();
        assert_eq!(head.path, "/status");
        assert_eq!(head.query.as_deref(), Some("x=1&y=2"));
    }

    #[test]
    fn lf_only_lines() {
        let raw = b"GET / HTTP/1.0\nHost: a\n\n";
        let head = parse_head(raw).unwrap();
        assert_eq!(head.one("host").unwrap(), Some("a"));
    }

    #[test]
    fn bad_first_lines() {
        assert!(parse_head(b"GET /\r\n\r\n").is_err());
        assert!(parse_head(b"GET / HTTP/1.1 extra\r\n\r\n").is_err());
        assert!(parse_head(b"get / HTTP/1.1\r\n\r\n").is_err());
        assert!(parse_head(b"GET  / HTTP/1.1\r\n\r\n").is_err());
        assert!(parse_head(b"GET / HTTP/2.0\r\n\r\n").is_err());
        assert!(parse_head(b"GET /x HTTP/1.1\r\n\r\n").is_ok());
        assert!(parse_head(b"\r\n\r\n").is_err());
    }

    #[test]
    fn method_too_long() {
        let raw = b"ABCDEFGHIJKLMNOPQ / HTTP/1.1\r\n\r\n";
        assert!(parse_head(raw).is_err());
    }

    #[test]
    fn folding_is_error() {
        assert!(parse_head(b"GET / HTTP/1.1\r\n X: y\r\n\r\n").is_err());
        assert!(parse_head(b"GET / HTTP/1.1\r\n\tX: y\r\n\r\n").is_err());
    }

    #[test]
    fn nul_is_error() {
        assert!(parse_head(b"GET / HTTP/1.1\r\nX: a\0b\r\n\r\n").is_err());
    }

    #[test]
    fn duplicate_header() {
        let head = parse_head(b"GET / HTTP/1.1\r\nHost: a\r\nHost: b\r\n\r\n").unwrap();
        assert!(head.one("host").is_err());
    }

    #[test]
    fn latin1_value() {
        let raw = b"GET / HTTP/1.1\r\nX: caf\xe9\r\n\r\n";
        let head = parse_head(raw).unwrap();
        assert_eq!(head.one("x").unwrap(), Some("caf\u{e9}"));
    }

    #[test]
    fn header_count_limit() {
        let mut ok = String::from("GET / HTTP/1.1\r\n");
        for i in 0..64 {
            ok.push_str(&format!("X-{i}: v\r\n"));
        }
        ok.push_str("\r\n");
        assert!(parse_head(ok.as_bytes()).is_ok());

        let mut too_many = String::from("GET / HTTP/1.1\r\n");
        for i in 0..65 {
            too_many.push_str(&format!("X-{i}: v\r\n"));
        }
        too_many.push_str("\r\n");
        assert!(parse_head(too_many.as_bytes()).is_err());
    }

    #[test]
    fn titles_are_cleaned() {
        let long = "x".repeat(500);
        for (raw, clean) in [("  A - B \r\n", "A - B"), ("a';StreamUrl='x", "a' ;StreamUrl='x"), ("\u{0}\u{7}", ""), (long.as_str(), &long[..200])] {
            assert_eq!(clean_title(raw.as_bytes()), clean);
        }
    }

    #[test]
    fn title_updates_are_read_once() {
        assert_eq!(
            title_update("mount=%2Fdj&mode=updinfo&song=Ana+-+Uno"),
            Ok(("/dj".to_string(), "Ana - Uno".to_string()))
        );
        for wrong in [
            "",
            "mount=/dj&mode=updinfo",
            "mount=/dj&song=a",
            "mount=/dj&mount=/dj&mode=updinfo&song=a",
            "mount=/dj&mode=updinfo&song=%+5",
        ] {
            assert!(title_update(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn the_password_may_have_colons() {
        let with = |value: &str| {
            parse_head(format!("PUT /dj HTTP/1.1\r\nAuthorization: {value}\r\n\r\n").as_bytes()).unwrap()
        };
        assert_eq!(basic_auth(&with("Basic YTpiOmM=")), Some(("a".to_string(), "b:c".to_string())));
        for wrong in ["Basic", "Basic ???", "Bearer YTpi", "Basic YWI="] {
            assert_eq!(basic_auth(&with(wrong)), None, "{wrong}");
        }
    }
}
