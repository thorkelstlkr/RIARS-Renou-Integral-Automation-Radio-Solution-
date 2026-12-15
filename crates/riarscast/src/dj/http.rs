//! Parsing of an Icecast source client request head, plus a decoder for
//! "Transfer-Encoding: chunked". Both are fed bytes from hostile clients, so
//! nothing here panics, indexes out of bounds, or grows without a limit.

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

/// Longest line with the size of a chunk.
const MAX_SIZE_LINE: usize = 128;

enum Step {
    /// The line with the size; what has arrived of it.
    Size(Vec<u8>),
    /// Bytes of data still to come.
    Data(u32),
    /// The line break after the data; true once its '\r' has arrived.
    End(bool),
    Done,
    Failed,
}

/// Decoder of "Transfer-Encoding: chunked", fed with whatever pieces arrive. It keeps
/// nothing but the size line: a chunk may claim any size without taking memory.
pub struct Chunked {
    step: Step,
}

impl Default for Chunked {
    fn default() -> Self {
        Self { step: Step::Size(Vec::new()) }
    }
}

impl Chunked {
    /// Append the decoded data of `input` to `out`. Ok(true) once the last chunk (size 0)
    /// has been seen; everything after it is ignored.
    pub fn decode(&mut self, input: &[u8], out: &mut Vec<u8>) -> Result<bool, &'static str> {
        let result = self.advance(input, out);
        if result.is_err() {
            self.step = Step::Failed;
        }
        result
    }

    fn advance(&mut self, mut input: &[u8], out: &mut Vec<u8>) -> Result<bool, &'static str> {
        while let Some((&byte, rest)) = input.split_first() {
            match &mut self.step {
                Step::Size(line) if byte == b'\n' => {
                    input = rest;
                    let size = chunk_size(line.strip_suffix(b"\r").ok_or("bad chunk size")?)?;
                    self.step = if size == 0 { Step::Done } else { Step::Data(size) };
                }
                Step::Size(line) => {
                    input = rest;
                    // One more for the '\r' of the line break.
                    if line.len() > MAX_SIZE_LINE {
                        return Err("chunk line too long");
                    }
                    line.push(byte);
                }
                Step::Data(left) => {
                    let take = input.len().min(*left as usize);
                    out.extend_from_slice(&input[..take]);
                    input = &input[take..];
                    *left -= take as u32;
                    if *left == 0 {
                        self.step = Step::End(false);
                    }
                }
                Step::End(false) if byte == b'\r' => {
                    input = rest;
                    self.step = Step::End(true);
                }
                Step::End(true) if byte == b'\n' => {
                    input = rest;
                    self.step = Step::Size(Vec::new());
                }
                Step::End(_) => return Err("missing chunk terminator"),
                Step::Done | Step::Failed => break,
            }
        }
        match self.step {
            Step::Failed => Err("chunked stream already failed"),
            Step::Done => Ok(true),
            _ => Ok(false),
        }
    }
}

/// 1 to 8 hex digits, and maybe an extension after ';'.
fn chunk_size(line: &[u8]) -> Result<u32, &'static str> {
    let hex = line.split(|&b| b == b';').next().unwrap_or_default();
    // from_str_radix alone would take "+5".
    if hex.is_empty() || hex.len() > 8 || !hex.iter().all(u8::is_ascii_hexdigit) {
        return Err("bad chunk size");
    }
    std::str::from_utf8(hex).ok().and_then(|h| u32::from_str_radix(h, 16).ok()).ok_or("bad chunk size")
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
    fn chunked_simple() {
        let mut d = Chunked::default();
        let mut out = Vec::new();
        let done = d.decode(b"5\r\nhello\r\n0\r\n\r\n", &mut out).unwrap();
        assert!(done);
        assert_eq!(out, b"hello");
    }

    #[test]
    fn chunked_split_everywhere() {
        let stream = b"4\r\nWiki\r\n5\r\npedia\r\n0\r\n\r\n";
        for split in 0..=stream.len() {
            let mut d = Chunked::default();
            let mut out = Vec::new();
            let a = d.decode(&stream[..split], &mut out).unwrap();
            let b = d.decode(&stream[split..], &mut out).unwrap();
            assert_eq!(out, b"Wikipedia", "split at {split}");
            assert!(a || b, "split at {split}");
        }
    }

    #[test]
    fn chunked_extension() {
        let mut d = Chunked::default();
        let mut out = Vec::new();
        let done = d.decode(b"5;name=value\r\nhello\r\n0\r\n\r\n", &mut out).unwrap();
        assert!(done);
        assert_eq!(out, b"hello");
    }

    #[test]
    fn chunked_bad_hex() {
        let mut d = Chunked::default();
        let mut out = Vec::new();
        assert!(d.decode(b"zz\r\n", &mut out).is_err());
    }

    #[test]
    fn chunked_plus_is_not_a_size() {
        let mut d = Chunked::default();
        let mut out = Vec::new();
        assert!(d.decode(b"+5\r\nhello\r\n", &mut out).is_err());
    }

    #[test]
    fn chunked_line_too_long() {
        let mut d = Chunked::default();
        let mut out = Vec::new();
        let mut line = vec![b'a'; 200];
        line.extend_from_slice(b"\r\n");
        assert!(d.decode(&line, &mut out).is_err());

        let mut d2 = Chunked::default();
        let mut out2 = Vec::new();
        assert!(d2.decode(&[b'a'; 200], &mut out2).is_err());
    }

    #[test]
    fn chunked_missing_terminator() {
        let mut d = Chunked::default();
        let mut out = Vec::new();
        assert!(d.decode(b"5\r\nhello\rX", &mut out).is_err());

        let mut d2 = Chunked::default();
        let mut out2 = Vec::new();
        assert!(d2.decode(b"5\r\nhelloX\n", &mut out2).is_err());
    }

    #[test]
    fn chunked_error_is_sticky() {
        let mut d = Chunked::default();
        let mut out = Vec::new();
        assert!(d.decode(b"zz\r\n", &mut out).is_err());
        assert!(d.decode(b"", &mut out).is_err());
    }

    #[test]
    fn a_huge_chunk_is_handed_over_as_it_comes() {
        let mut c = Chunked::default();
        let mut out = Vec::new();
        assert_eq!(c.decode(b"ffffffff\r\nabc", &mut out), Ok(false));
        assert_eq!(out, b"abc");
        assert_eq!(c.decode(b"def", &mut out), Ok(false));
        assert_eq!(out, b"abcdef");
    }
}
