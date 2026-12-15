//! Takes the song titles Icecast mixes into the audio (ICY metadata) out of it.

use std::io::{self, Read};

pub struct IcyReader<R> {
    inner: R,
    interval: usize,
    on_title: Box<dyn FnMut(String) + Send + Sync>,
    audio_left: usize,
    reading_meta: bool,
    meta_buf: Vec<u8>,
    meta_pos: usize,
}

impl<R: Read> IcyReader<R> {
    /// `interval`: value of the `icy-metaint` header; 0 = the stream has no metadata (plain pass-through).
    pub fn new(inner: R, interval: usize, on_title: Box<dyn FnMut(String) + Send + Sync>) -> Self {
        Self {
            inner,
            interval,
            on_title,
            audio_left: interval,
            reading_meta: false,
            meta_buf: Vec::new(),
            meta_pos: 0,
        }
    }
}

impl<R: Read> Read for IcyReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if self.interval == 0 {
            return self.inner.read(buf);
        }

        loop {
            if self.reading_meta {
                while self.meta_pos < self.meta_buf.len() {
                    let n = self.inner.read(&mut self.meta_buf[self.meta_pos..])?;
                    if n == 0 {
                        return Ok(0);
                    }
                    self.meta_pos += n;
                }
                if let Some(title) = stream_title(&self.meta_buf) {
                    (self.on_title)(title);
                }
                self.reading_meta = false;
                self.audio_left = self.interval;
                continue;
            }

            if self.audio_left == 0 {
                let mut len_byte = [0u8; 1];
                let n = self.inner.read(&mut len_byte)?;
                if n == 0 {
                    return Ok(0);
                }
                if len_byte[0] == 0 {
                    self.audio_left = self.interval;
                } else {
                    let len = len_byte[0] as usize * 16;
                    self.meta_buf.clear();
                    self.meta_buf.resize(len, 0);
                    self.meta_pos = 0;
                    self.reading_meta = true;
                }
                continue;
            }

            // What has arrived, without waiting for more: this is live audio.
            let want = buf.len().min(self.audio_left);
            let n = self.inner.read(&mut buf[..want])?;
            self.audio_left -= n;
            return Ok(n);
        }
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// The text between `StreamTitle='` and the next `';` (or the last `'` when there is no `';`). None when missing. Titles may contain apostrophes.
/// Bytes that are not UTF-8 are read as Latin-1 (each byte one char). Control characters removed, trimmed, at most 200 chars.
pub fn stream_title(block: &[u8]) -> Option<String> {
    const PREFIX: &[u8] = b"StreamTitle='";
    let start = find_subslice(block, PREFIX)? + PREFIX.len();
    let rest = &block[start..];

    let end = match find_subslice(rest, b"';") {
        Some(pos) => pos,
        None => rest
            .iter()
            .rposition(|&b| b == b'\'')
            .unwrap_or(rest.len()),
    };

    let raw = &rest[..end];
    let decoded: String = match std::str::from_utf8(raw) {
        Ok(s) => s.chars().filter(|c| !c.is_control()).collect(),
        Err(_) => raw
            .iter()
            .map(|&b| b as char)
            .filter(|c| !c.is_control())
            .collect(),
    };
    let trimmed = decoded.trim();
    Some(trimmed.chars().take(200).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::sync::{Arc, Mutex};

    struct OneByteReader<R> {
        inner: R,
    }

    impl<R: Read> Read for OneByteReader<R> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if buf.is_empty() {
                return Ok(0);
            }
            let mut b = [0u8; 1];
            let n = self.inner.read(&mut b)?;
            if n == 0 {
                return Ok(0);
            }
            buf[0] = b[0];
            Ok(1)
        }
    }

    fn encode_metadata(text: &str) -> Vec<u8> {
        let mut block = text.as_bytes().to_vec();
        while !block.len().is_multiple_of(16) {
            block.push(0);
        }
        let l = (block.len() / 16) as u8;
        let mut out = Vec::with_capacity(1 + block.len());
        out.push(l);
        out.extend_from_slice(&block);
        out
    }

    fn build_stream(audio: &[u8], interval: usize, titles: &[&str]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut pos = 0;
        let mut ti = 0;
        while pos < audio.len() {
            let end = (pos + interval).min(audio.len());
            out.extend_from_slice(&audio[pos..end]);
            let chunk_len = end - pos;
            pos = end;
            if chunk_len == interval {
                if let Some(t) = titles.get(ti) {
                    let text = format!("StreamTitle='{}';StreamUrl='';", t);
                    out.extend_from_slice(&encode_metadata(&text));
                } else {
                    out.push(0);
                }
                ti += 1;
            }
        }
        out
    }

    fn read_all<R: Read>(mut reader: R, buf_size: usize) -> Vec<u8> {
        let mut got = Vec::new();
        let mut buf = vec![0u8; buf_size];
        loop {
            let n = reader.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            got.extend_from_slice(&buf[..n]);
        }
        got
    }

    #[test]
    fn audio_matches_with_various_buffer_sizes() {
        let audio: Vec<u8> = (0..200u32).map(|i| (i * 7 % 251) as u8).collect();
        let titles = [
            "Artist - Song", "Second", "Third", "Fourth", "Fifth", "Sixth", "Seventh",
            "Eighth", "Ninth", "Tenth", "Eleventh", "Twelfth",
        ];
        let stream = build_stream(&audio, 16, &titles);

        for &buf_size in &[1usize, 7, 4096] {
            let reader = IcyReader::new(Cursor::new(stream.clone()), 16, Box::new(|_| {}));
            assert_eq!(read_all(reader, buf_size), audio);
        }
    }

    #[test]
    fn works_with_one_byte_inner_reads() {
        let audio: Vec<u8> = (0..100u32).map(|i| (i * 3 + 1) as u8).collect();
        let stream = build_stream(&audio, 10, &["A", "B", "C", "D", "E", "F", "G", "H", "I", "J"]);
        let titles = Arc::new(Mutex::new(Vec::new()));
        let titles_cb = Arc::clone(&titles);
        let reader = IcyReader::new(
            OneByteReader {
                inner: Cursor::new(stream),
            },
            10,
            Box::new(move |t| titles_cb.lock().unwrap().push(t)),
        );
        assert_eq!(read_all(reader, 5), audio);
        assert_eq!(
            *titles.lock().unwrap(),
            vec!["A", "B", "C", "D", "E", "F", "G", "H", "I", "J"]
        );
    }

    #[test]
    fn titles_with_apostrophes() {
        assert_eq!(
            stream_title(b"StreamTitle='It's a test';StreamUrl='';"),
            Some("It's a test".to_string())
        );
        assert_eq!(
            stream_title(b"StreamTitle='Don't Stop';StreamUrl='';"),
            Some("Don't Stop".to_string())
        );
        assert_eq!(
            stream_title(b"StreamTitle='Rock 'n' Roll';StreamUrl='';"),
            Some("Rock 'n' Roll".to_string())
        );
        assert_eq!(
            stream_title(b"StreamTitle='Only One'"),
            Some("Only One".to_string())
        );
    }

    #[test]
    fn latin1_decoding() {
        assert_eq!(
            stream_title(b"StreamTitle='Caf\xe9';StreamUrl='';"),
            Some("Café".to_string())
        );
    }

    #[test]
    fn missing_title_and_sanitizing() {
        assert_eq!(stream_title(b"StreamUrl='http://x';"), None);
        assert_eq!(
            stream_title(b"StreamTitle='  A\x01B  ';"),
            Some("AB".to_string())
        );
        let long = format!("StreamTitle='{}';", "x".repeat(250));
        assert_eq!(stream_title(long.as_bytes()).unwrap().len(), 200);
        assert_eq!(
            stream_title(b"StreamTitle='';StreamUrl='';"),
            Some(String::new())
        );
    }

    #[test]
    fn empty_title_triggers_callback() {
        let audio = vec![9u8; 4];
        let stream = build_stream(&audio, 4, &[""]);
        let titles = Arc::new(Mutex::new(Vec::new()));
        let titles_cb = Arc::clone(&titles);
        let reader = IcyReader::new(
            Cursor::new(stream),
            4,
            Box::new(move |t| titles_cb.lock().unwrap().push(t)),
        );
        assert_eq!(read_all(reader, 3), audio);
        assert_eq!(*titles.lock().unwrap(), vec![""]);
    }

    #[test]
    fn interval_zero_is_passthrough() {
        let data = b"plain audio bytes \x00 StreamTitle='x';".to_vec();
        let titles = Arc::new(Mutex::new(Vec::new()));
        let titles_cb = Arc::clone(&titles);
        let reader = IcyReader::new(
            Cursor::new(data.clone()),
            0,
            Box::new(move |t| titles_cb.lock().unwrap().push(t)),
        );
        assert_eq!(read_all(reader, 3), data);
        assert!(titles.lock().unwrap().is_empty());
    }

    #[test]
    fn end_of_stream_inside_metadata() {
        let mut data = vec![1u8, 2, 3, 4];
        data.push(2);
        data.extend_from_slice(b"abc");
        let titles = Arc::new(Mutex::new(Vec::new()));
        let titles_cb = Arc::clone(&titles);
        let reader = IcyReader::new(
            Cursor::new(data),
            4,
            Box::new(move |t| titles_cb.lock().unwrap().push(t)),
        );
        assert_eq!(read_all(reader, 128), vec![1u8, 2, 3, 4]);
        assert!(titles.lock().unwrap().is_empty());
    }

    #[test]
    fn empty_buffer_returns_zero() {
        let reader = IcyReader::new(Cursor::new(vec![1u8, 2, 3]), 2, Box::new(|_| {}));
        let mut reader = reader;
        let mut empty: [u8; 0] = [];
        assert_eq!(reader.read(&mut empty).unwrap(), 0);
    }
}
