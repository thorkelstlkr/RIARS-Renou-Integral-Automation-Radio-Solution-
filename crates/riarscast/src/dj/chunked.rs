//! Decoder for "Transfer-Encoding: chunked". It is fed bytes from hostile clients, so
//! nothing here panics, indexes out of bounds, or grows without a limit.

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
