//! The audio of one DJ, from their connection to the station's (docs/riarscast-2c2.md).
//! The DJ never waits for the station: the oldest audio is dropped, and a station that
//! falls behind loses its connection and comes back.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

use bytes::Bytes;
use tokio::sync::watch;

use super::ogg::Pages;

/// Most audio kept, and most pieces of it (a DJ may send it byte by byte).
const MAX_BYTES: usize = 512 * 1024;
const MAX_CHUNKS: usize = 8192;
/// What a station gets at once when it connects, as Icecast's burst.
const BURST: usize = 64 * 1024;
/// Most bytes of Ogg headers: the comments may carry a picture.
const MAX_HEADERS: usize = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Mp3,
    Ogg,
}

impl Kind {
    pub fn parse(content_type: &str) -> Option<Kind> {
        match content_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase().as_str() {
            "audio/mpeg" | "audio/mp3" => Some(Kind::Mp3),
            "application/ogg" | "audio/ogg" | "audio/vorbis" => Some(Kind::Ogg),
            _ => None,
        }
    }

    pub fn content_type(self) -> &'static str {
        match self {
            Kind::Mp3 => "audio/mpeg",
            Kind::Ogg => "application/ogg",
        }
    }
}

#[derive(Default)]
struct Buffer {
    /// Pieces of audio, or whole pages for Ogg; `first` is the number of the oldest.
    chunks: VecDeque<Bytes>,
    first: u64,
    bytes: usize,
    title: String,
    /// The headers of the Ogg stream now playing, which starts at chunk `chain`: whoever
    /// comes later needs them. `audio` is the number of the first chunk after them.
    headers: Vec<Bytes>,
    header_bytes: usize,
    chain: u64,
    audio: Option<u64>,
}

impl Buffer {
    fn end(&self) -> u64 {
        self.first + self.chunks.len() as u64
    }

    fn push(&mut self, chunk: Bytes) {
        self.bytes += chunk.len();
        self.chunks.push_back(chunk);
        while self.bytes > MAX_BYTES || self.chunks.len() > MAX_CHUNKS {
            let Some(old) = self.chunks.pop_front() else { break };
            self.bytes -= old.len();
            self.first += 1;
        }
    }
}

pub struct Relay {
    pub kind: Kind,
    buffer: Mutex<Buffer>,
    /// Changes with every push; closed when the DJ leaves.
    news: Mutex<Option<watch::Sender<()>>>,
}

impl Relay {
    pub fn new(kind: Kind) -> (Arc<Relay>, Writer) {
        let relay = Arc::new(Relay { kind, buffer: Mutex::new(Buffer::default()), news: Mutex::new(Some(watch::channel(()).0)) });
        let writer = Writer { relay: Arc::clone(&relay), pages: Pages::default() };
        (relay, writer)
    }

    fn buffer(&self) -> MutexGuard<'_, Buffer> {
        self.buffer.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn news(&self) -> MutexGuard<'_, Option<watch::Sender<()>>> {
        self.news.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_title(&self, title: &str) {
        self.buffer().title = title.to_string();
    }

    pub fn title(&self) -> String {
        self.buffer().title.clone()
    }

    /// From the last audio; `None` when the DJ has left.
    pub fn reader(self: &Arc<Self>) -> Option<Reader> {
        let news = self.news().as_ref()?.subscribe();
        let buffer = self.buffer();
        let mut next = buffer.end();
        let mut size = 0;
        for chunk in buffer.chunks.iter().rev() {
            size += chunk.len();
            if size > BURST {
                break;
            }
            next -= 1;
        }
        let mut headers = VecDeque::new();
        if self.kind == Kind::Ogg {
            if next <= buffer.chain {
                next = buffer.chain;
            } else {
                headers.extend(buffer.headers.iter().cloned());
                next = next.max(buffer.audio.unwrap_or(buffer.end()));
            }
        }
        drop(buffer);
        Some(Reader { relay: Arc::clone(self), news, headers, next })
    }
}

/// The DJ's side. Dropping it ends every reader once it has read what is left.
pub struct Writer {
    relay: Arc<Relay>,
    pages: Pages,
}

impl Writer {
    /// Add what arrived. `Err` when it is not audio a station can play.
    pub fn push(&mut self, data: &[u8]) -> Result<(), &'static str> {
        if data.is_empty() {
            return Ok(());
        }
        match self.relay.kind {
            Kind::Mp3 => self.relay.buffer().push(Bytes::copy_from_slice(data)),
            Kind::Ogg => {
                let pages = self.pages.push(data)?;
                let mut buffer = self.relay.buffer();
                for page in pages {
                    let vorbis = page.is_vorbis_start();
                    let (bos, granule, bytes) = (page.bos, page.granule, Bytes::from(page.bytes));
                    if bos {
                        // Every song starts a new stream. Two at once are not Vorbis alone.
                        if !vorbis || (buffer.audio.is_none() && !buffer.headers.is_empty()) {
                            return Err("only MP3 and Ogg Vorbis can go on air");
                        }
                        buffer.chain = buffer.end();
                        buffer.audio = None;
                        buffer.headers.clear();
                        buffer.header_bytes = 0;
                    } else if buffer.headers.is_empty() {
                        return Err("the Ogg stream has no headers");
                    }
                    if buffer.audio.is_none() {
                        if bos || granule <= 0 {
                            buffer.header_bytes += bytes.len();
                            if buffer.header_bytes > MAX_HEADERS {
                                return Err("the Ogg headers are too long");
                            }
                            buffer.headers.push(bytes.clone());
                        } else {
                            buffer.audio = Some(buffer.end());
                        }
                    }
                    buffer.push(bytes);
                }
            }
        }
        if let Some(news) = self.relay.news().as_ref() {
            news.send_replace(());
        }
        Ok(())
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        *self.relay.news() = None;
    }
}

/// The station's side.
pub struct Reader {
    relay: Arc<Relay>,
    news: watch::Receiver<()>,
    headers: VecDeque<Bytes>,
    next: u64,
}

impl Reader {
    pub fn kind(&self) -> Kind {
        self.relay.kind
    }

    /// Whether audio was lost because this reader was too slow.
    pub fn behind(&self) -> bool {
        self.next < self.relay.buffer().first
    }

    /// The next piece; `None` when the DJ left or this reader fell behind.
    pub async fn next(&mut self) -> Option<Bytes> {
        if let Some(header) = self.headers.pop_front() {
            return Some(header);
        }
        let mut left = false;
        loop {
            {
                let buffer = self.relay.buffer();
                if self.next < buffer.first {
                    return None;
                }
                if let Some(chunk) = buffer.chunks.get((self.next - buffer.first) as usize) {
                    self.next += 1;
                    return Some(chunk.clone());
                }
            }
            if left {
                return None;
            }
            // After the DJ leaves, look once more: the last push may have come in between.
            left = self.news.changed().await.is_err();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One Ogg page with `body` (under 255 bytes).
    fn page(bos: bool, granule: i64, body: &[u8]) -> Vec<u8> {
        let mut out = b"OggS\0".to_vec();
        out.push(if bos { 2 } else { 0 });
        out.extend(granule.to_le_bytes());
        out.extend([0; 12]);
        out.extend([1, body.len() as u8]);
        out.extend(body);
        out
    }

    fn start(tag: &[u8]) -> Vec<u8> {
        page(true, 0, &[b"\x01vorbis", tag].concat())
    }

    /// Everything there is now, without waiting.
    async fn now(reader: &mut Reader) -> Vec<u8> {
        let mut out = Vec::new();
        while let Ok(Some(chunk)) = tokio::time::timeout(std::time::Duration::from_millis(20), reader.next()).await {
            out.extend(chunk);
        }
        out
    }

    #[tokio::test]
    async fn the_station_gets_everything_and_then_the_end() {
        let (relay, mut writer) = Relay::new(Kind::Mp3);
        let mut reader = relay.reader().unwrap();
        writer.push(b"one").unwrap();
        writer.push(b"two").unwrap();
        assert_eq!(now(&mut reader).await, b"onetwo");
        writer.push(b"end").unwrap();
        drop(writer);
        assert_eq!(reader.next().await.unwrap(), "end");
        assert!(reader.next().await.is_none());
        assert!(relay.reader().is_none(), "nobody can join a DJ who left");
    }

    #[tokio::test]
    async fn a_late_station_gets_a_short_burst_and_a_slow_one_is_cut() {
        let (relay, mut writer) = Relay::new(Kind::Mp3);
        let mut slow = relay.reader().unwrap();
        for _ in 0..1000 {
            writer.push(&[7; 1024]).unwrap();
        }
        assert!(relay.buffer().bytes <= MAX_BYTES);
        assert!(slow.next().await.is_none());
        assert_eq!(now(&mut relay.reader().unwrap()).await.len(), BURST);
    }

    #[test]
    fn tiny_pieces_do_not_grow_without_limit() {
        let (relay, mut writer) = Relay::new(Kind::Mp3);
        for _ in 0..MAX_CHUNKS * 2 {
            writer.push(&[7]).unwrap();
        }
        assert_eq!(relay.buffer().chunks.len(), MAX_CHUNKS);
    }

    #[tokio::test]
    async fn whoever_joins_an_ogg_stream_gets_its_headers_once() {
        let (relay, mut writer) = Relay::new(Kind::Ogg);
        let head = [start(b"a"), page(false, 0, b"comments")].concat();
        writer.push(&head).unwrap();
        let mut early = relay.reader().unwrap();
        writer.push(&page(false, 100, b"x")).unwrap();
        assert_eq!(now(&mut early).await, [head.clone(), page(false, 100, b"x")].concat());
        assert_eq!(now(&mut relay.reader().unwrap()).await, [head.clone(), page(false, 100, b"x")].concat());
        // Long after, when the headers have left the buffer.
        let audio = page(false, 200, &[1; 200]);
        for _ in 0..4000 {
            writer.push(&audio).unwrap();
        }
        let got = now(&mut relay.reader().unwrap()).await;
        assert!(got.starts_with(&[head, audio.clone()].concat()));
        // A new song: its own headers, not the old ones.
        let second = [start(b"b"), page(false, 0, b"other"), page(false, 9, b"y")].concat();
        writer.push(&second).unwrap();
        assert_eq!(now(&mut relay.reader().unwrap()).await, second);
    }

    #[test]
    fn what_is_not_vorbis_is_refused() {
        let push = |data: &[u8]| Relay::new(Kind::Ogg).1.push(data);
        assert!(push(&page(true, 0, b"OpusHead")).is_err());
        assert!(push(b"\xff\xfb\x90\x00 an mp3").is_err());
        assert!(push(&page(false, 5, b"x")).is_err(), "audio without headers");
        assert!(push(&[start(b"a"), start(b"b")].concat()).is_err(), "two streams at once");
        let (_relay, mut writer) = Relay::new(Kind::Ogg);
        writer.push(&start(b"a")).unwrap();
        assert!((0..2000).any(|_| writer.push(&page(false, 0, &[0; 250])).is_err()), "endless headers");
    }
}
