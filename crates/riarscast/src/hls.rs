//! HLS (docs/riarscast-5c.md): what each chosen station streams, in pieces of six seconds
//! kept in memory. RIARSCast hears each of its streams from Icecast, as one more listener,
//! and cuts the MP3 between frames, in the form players know (`ts`): nothing is encoded again.
//!
//! Pieces are cut at the same moments of the clock in every bitrate, and each says its
//! time, so a player can go from one bitrate to another.

mod ts;

use std::collections::{HashMap, HashSet, VecDeque};
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::body::Bytes;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::listeners::Listener;
use crate::store::streams::{mount, Bitrates};

/// The length of a piece, in seconds.
const PIECE: u32 = 6;
/// How many frames go together under one time: about a fifth of a second.
const GROUP: usize = 8;
/// The pieces a list names; a few older ones can still be had.
const LISTED: usize = 6;
const KEPT: usize = LISTED + 4;
/// With fewer, a player would run out at once.
const TO_START: usize = 3;
/// Without a new piece for this long, the stream is over.
const STALE: Duration = Duration::from_secs(25);
/// How long the start of a stream is heard before its place in time is known: Icecast
/// sends its last seconds at once.
const SETTLE: Duration = Duration::from_secs(2);
const RETRY: Duration = Duration::from_secs(3);
const SILENT: Duration = Duration::from_secs(15);
/// Far above what `SETTLE` brings at 320 kbps.
const MAX_SETTLE: usize = 1024 * 1024;
const MAX_HEAD: usize = 8 * 1024;

/// A player asks for the list every few seconds; one that did not for this long is gone.
const GONE: i64 = 25;
/// The most followed for each station and for each address: who asks chooses their agent.
const MAX_ADDRESSES: usize = 20_000;
const MAX_PER_ADDRESS: usize = 16;
const MAX_AGENT: usize = 200;

/// One MP3 frame: its length in bytes, its samples and their rate.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Frame {
    len: usize,
    samples: u32,
    rate: u32,
}

/// The frame that starts at `b`, if one does (MPEG 1, 2 and 2.5, layer III).
fn frame(b: &[u8]) -> Option<Frame> {
    const V1: [u32; 14] = [32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];
    const V2: [u32; 14] = [8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
    let [first, second, third, ..] = *b else { return None };
    if first != 0xFF || second & 0xE0 != 0xE0 || (second >> 1) & 3 != 1 {
        return None;
    }
    let (halves, table) = match (second >> 3) & 3 {
        3 => (1, V1),
        2 => (2, V2),
        0 => (4, V2),
        _ => return None,
    };
    let kbps = *table.get(usize::from(third >> 4).checked_sub(1)?)?;
    let rate = [44_100, 48_000, 32_000].get(usize::from((third >> 2) & 3))? / halves;
    let samples = if halves == 1 { 1152 } else { 576 };
    let len = samples / 8 * kbps * 1000 / rate + u32::from((third >> 1) & 1);
    Some(Frame { len: len as usize, samples, rate })
}

/// Splits what arrives into whole frames.
#[derive(Default)]
struct Frames {
    data: Vec<u8>,
    at: usize,
    /// The last frame ended where this one starts.
    in_step: bool,
}

impl Frames {
    fn push(&mut self, data: &[u8]) {
        self.data.drain(..self.at);
        self.at = 0;
        self.data.extend_from_slice(data);
    }

    /// The next whole frame. A stream is joined anywhere: until in step, a frame counts
    /// only when another one follows it.
    fn next(&mut self) -> Option<(Frame, &[u8])> {
        loop {
            let left = &self.data[self.at..];
            if left.len() < 4 {
                return None;
            }
            let found = frame(left);
            if let Some(f) = found {
                let need = if self.in_step { f.len } else { f.len + 4 };
                if left.len() < need {
                    return None;
                }
                if self.in_step || frame(&left[f.len..]).is_some() {
                    let from = self.at;
                    self.at += f.len;
                    self.in_step = true;
                    return Some((f, &self.data[from..from + f.len]));
                }
            }
            self.in_step = false;
            self.at += 1;
        }
    }
}

/// One piece as cut: which six seconds of the clock it holds, from the epoch.
#[derive(Debug, PartialEq)]
struct Piece {
    slot: u64,
    secs: f64,
    data: Vec<u8>,
}

/// Cuts one connection's frames into pieces.
struct Cutter {
    /// When its first frame sounded, in seconds from the epoch.
    from: f64,
    rate: u32,
    samples: u64,
    open: Option<Piece>,
    /// The six seconds it was joined in: never whole.
    joined: Option<u64>,
    packer: ts::Packer,
    /// Frames not in the open piece yet, how many, and when they sound.
    group: Vec<u8>,
    grouped: usize,
    group_at: f64,
}

impl Cutter {
    fn new(from: f64, rate: u32) -> Self {
        Cutter { from, rate, samples: 0, open: None, joined: None, packer: ts::Packer::default(), group: Vec::new(), grouped: 0, group_at: 0.0 }
    }

    /// Take a frame; the piece it closes, if any.
    fn push(&mut self, f: Frame, bytes: &[u8]) -> Result<Option<Piece>, String> {
        if f.rate != self.rate {
            return Err("the stream changed its sample rate".into());
        }
        let time = self.from + self.samples as f64 / f64::from(self.rate);
        self.samples += u64::from(f.samples);
        let slot = (time / f64::from(PIECE)) as u64;
        if *self.joined.get_or_insert(slot) == slot {
            return Ok(None);
        }
        let new = self.open.as_ref().is_none_or(|open| open.slot != slot);
        if new || self.grouped == GROUP {
            self.pack();
        }
        let done = self.open.take_if(|_| new);
        let open = self.open.get_or_insert_with(|| {
            let mut data = Vec::new();
            self.packer.tables(f.samples < 1152, &mut data);
            Piece { slot, secs: 0.0, data }
        });
        open.secs += f64::from(f.samples) / f64::from(f.rate);
        if self.grouped == 0 {
            self.group_at = time;
        }
        self.group.extend_from_slice(bytes);
        self.grouped += 1;
        Ok(done)
    }

    /// Put the frames that wait in the open piece.
    fn pack(&mut self) {
        if let (Some(open), true) = (&mut self.open, self.grouped > 0) {
            self.packer.sound(self.group_at, &self.group, &mut open.data);
        }
        self.group.clear();
        self.grouped = 0;
    }
}

struct Kept {
    number: u64,
    slot: u64,
    secs: f64,
    data: Bytes,
    /// The breaks in the sound up to it, and whether one is right before it.
    breaks: u64,
    broken: bool,
}

/// The pieces of one stream.
#[derive(Default)]
struct Pieces {
    kept: VecDeque<Kept>,
    last: Option<Instant>,
    breaks: u64,
}

impl Pieces {
    fn add(&mut self, piece: Piece, now: Instant) {
        let (mut number, mut broken) = (piece.slot, false);
        if let Some(last) = self.kept.back() {
            // After a new connection the same seconds may come again.
            if piece.slot <= last.slot {
                return;
            }
            broken = piece.slot != last.slot + 1;
            if piece.slot - last.slot > LISTED as u64 {
                self.kept.clear();
            } else {
                number = last.number + 1;
            }
        }
        self.breaks += u64::from(broken);
        self.kept.push_back(Kept { number, slot: piece.slot, secs: piece.secs, data: piece.data.into(), breaks: self.breaks, broken });
        while self.kept.len() > KEPT {
            self.kept.pop_front();
        }
        self.last = Some(now);
    }

    fn ready(&self, now: Instant) -> bool {
        self.kept.len() >= TO_START && self.last.is_some_and(|last| now.duration_since(last) < STALE)
    }

    fn list(&self, kbps: u32) -> String {
        use std::fmt::Write;
        let listed = self.kept.iter().skip(self.kept.len().saturating_sub(LISTED));
        let mut text = String::new();
        for (i, piece) in listed.enumerate() {
            if i == 0 {
                let _ = write!(
                    text,
                    "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:{}\n#EXT-X-MEDIA-SEQUENCE:{}\n#EXT-X-DISCONTINUITY-SEQUENCE:{}\n",
                    PIECE,
                    piece.number,
                    piece.breaks - u64::from(piece.broken)
                );
            }
            if piece.broken {
                text.push_str("#EXT-X-DISCONTINUITY\n");
            }
            let _ = write!(text, "#EXTINF:{:.3},\n{kbps}-{}.ts\n", piece.secs, piece.number);
        }
        text
    }
}

/// Someone who asks for a station's list.
struct Ear {
    id: u64,
    agent: String,
    first: i64,
    last: i64,
}

#[derive(Default)]
struct Inner {
    /// The bitrates of each station with HLS, the main one first.
    stations: HashMap<String, Vec<u32>>,
    pieces: HashMap<(String, u32), Pieces>,
    ears: HashMap<String, HashMap<IpAddr, Vec<Ear>>>,
    last_ear: u64,
    /// How many of its own connections Icecast counts as listeners of each station.
    connected: HashMap<String, i64>,
}

/// What the readers cut and the web serves.
#[derive(Clone)]
pub(crate) struct Hls {
    inner: Arc<Mutex<Inner>>,
    /// Its own user agent, which nobody else knows: listeners choose theirs, and one with
    /// this name would not be counted.
    agent: Arc<str>,
}

impl Default for Hls {
    fn default() -> Self {
        Hls { inner: Arc::default(), agent: format!("RIARSCast-HLS/{}", uuid::Uuid::new_v4().simple()).into() }
    }
}

impl Hls {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Serve these stations and no others.
    fn set(&self, stations: HashMap<String, Vec<u32>>) {
        let mut inner = self.lock();
        inner.pieces.retain(|(slug, kbps), _| stations.get(slug).is_some_and(|all| all.contains(kbps)));
        inner.ears.retain(|slug, _| stations.contains_key(slug));
        for (slug, all) in &stations {
            for kbps in all {
                inner.pieces.entry((slug.clone(), *kbps)).or_default();
            }
        }
        inner.stations = stations;
    }

    /// With four pieces, 1 to 4, of one station at 128 kbps.
    #[cfg(test)]
    pub(crate) fn filled(slug: &str) -> Self {
        let hls = Hls::default();
        hls.set(HashMap::from([(slug.to_string(), vec![128])]));
        (1..5).for_each(|slot| hls.add(slug, 128, Piece { slot, secs: 6.0, data: vec![slot as u8] }));
        hls
    }

    fn add(&self, slug: &str, kbps: u32, piece: Piece) {
        if let Some(pieces) = self.lock().pieces.get_mut(&(slug.to_string(), kbps)) {
            pieces.add(piece, Instant::now());
        }
    }

    /// The list of a station's bitrates that can be heard now.
    pub(crate) fn master(&self, slug: &str) -> Option<String> {
        let (inner, now) = (self.lock(), Instant::now());
        let mut text = String::from("#EXTM3U\n#EXT-X-VERSION:3\n");
        let mut any = false;
        for kbps in inner.stations.get(slug)? {
            if inner.pieces.get(&(slug.to_string(), *kbps)).is_some_and(|p| p.ready(now)) {
                any = true;
                // Above the sound, for the packets it goes in.
                text += &format!("#EXT-X-STREAM-INF:BANDWIDTH={},CODECS=\"mp4a.40.34\"\n{kbps}.m3u8\n", kbps * 1150);
            }
        }
        any.then_some(text)
    }

    pub(crate) fn list(&self, slug: &str, kbps: u32) -> Option<String> {
        let inner = self.lock();
        inner.pieces.get(&(slug.to_string(), kbps)).filter(|p| p.ready(Instant::now())).map(|p| p.list(kbps))
    }

    pub(crate) fn piece(&self, slug: &str, kbps: u32, number: u64) -> Option<Bytes> {
        let inner = self.lock();
        let pieces = inner.pieces.get(&(slug.to_string(), kbps))?;
        pieces.kept.iter().find(|p| p.number == number).map(|p| p.data.clone())
    }

    /// Somebody asked for a list at `now`.
    pub(crate) fn heard(&self, slug: &str, ip: IpAddr, agent: &str, now: i64) {
        let inner = &mut *self.lock();
        if !inner.stations.contains_key(slug) {
            return;
        }
        let addresses = inner.ears.entry(slug.to_string()).or_default();
        if !addresses.contains_key(&ip) && addresses.len() >= MAX_ADDRESSES {
            return;
        }
        let ears = addresses.entry(ip).or_default();
        ears.retain(|ear| now - ear.last <= GONE);
        let agent: String = agent.chars().take(MAX_AGENT).collect();
        if let Some(ear) = ears.iter_mut().find(|ear| ear.agent == agent) {
            ear.last = now;
        } else if ears.len() < MAX_PER_ADDRESS {
            inner.last_ear += 1;
            // Far from Icecast's own numbers.
            ears.push(Ear { id: 1 << 62 | inner.last_ear, agent, first: now, last: now });
        }
    }

    /// Who listens to a station by HLS. One that asked only once is not there yet.
    pub(crate) fn listeners(&self, slug: &str, now: i64) -> Vec<Listener> {
        let mut inner = self.lock();
        let Some(addresses) = inner.ears.get_mut(slug) else { return Vec::new() };
        let mut all = Vec::new();
        addresses.retain(|ip, ears| {
            ears.retain(|ear| now - ear.last <= GONE);
            let listening = ears.iter().filter(|ear| ear.last > ear.first);
            all.extend(listening.map(|ear| Listener { id: ear.id, ip: *ip, user_agent: ear.agent.clone(), connected: now - ear.first }));
            !ears.is_empty()
        });
        all
    }

    /// Whether this is one of its own connections to Icecast.
    pub(crate) fn is_own(&self, agent: &str) -> bool {
        agent == &*self.agent
    }

    /// How many of a station's listeners in Icecast are its own connections.
    pub(crate) fn own(&self, slug: &str) -> i64 {
        self.lock().connected.get(slug).copied().unwrap_or(0)
    }
}

/// Counts one connection of its own while it lasts.
struct Connected<'a>(&'a Hls, &'a str);

impl<'a> Connected<'a> {
    fn new(hls: &'a Hls, slug: &'a str) -> Self {
        *hls.lock().connected.entry(slug.to_string()).or_default() += 1;
        Connected(hls, slug)
    }
}

impl Drop for Connected<'_> {
    fn drop(&mut self) {
        let mut inner = self.0.lock();
        if let Some(count) = inner.connected.get_mut(self.1) {
            *count -= 1;
            if *count <= 0 {
                inner.connected.remove(self.1);
            }
        }
    }
}

/// The readers, one for each stream. They end with it.
pub(crate) struct Readers {
    hls: Hls,
    icecast: String,
    tasks: HashMap<(String, u32, String), tokio::task::AbortHandle>,
}

impl Readers {
    pub(crate) fn new(hls: Hls, icecast: String) -> Self {
        Readers { hls, icecast, tasks: HashMap::new() }
    }

    /// Hear the streams of these stations, and stop hearing any other.
    pub(crate) fn set(&mut self, stations: Vec<(String, Bitrates)>) {
        let mut wanted = HashSet::new();
        let mut served = HashMap::new();
        for (slug, Bitrates { main, more, .. }) in stations {
            wanted.insert((slug.clone(), main, mount(&slug, None)));
            wanted.extend(more.iter().map(|kbps| (slug.clone(), *kbps, mount(&slug, Some(*kbps)))));
            served.insert(slug, [vec![main], more].concat());
        }
        self.hls.set(served);
        self.tasks.retain(|key, task| {
            let keep = wanted.contains(key);
            if !keep {
                task.abort();
            }
            keep
        });
        for key in wanted {
            self.tasks.entry(key.clone()).or_insert_with(|| {
                let (hls, icecast) = (self.hls.clone(), self.icecast.clone());
                tokio::spawn(async move {
                    let (slug, kbps, mount) = key;
                    loop {
                        if let Err(e) = follow(&hls, &icecast, &slug, kbps, &mount).await {
                            log::debug!("HLS of {mount}: {e}");
                        }
                        tokio::time::sleep(RETRY).await;
                    }
                })
                .abort_handle()
            });
        }
    }
}

impl Drop for Readers {
    fn drop(&mut self) {
        self.tasks.values().for_each(|task| task.abort());
    }
}

fn clock() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64()
}

/// Hear one stream until it ends, cutting it.
async fn follow(hls: &Hls, icecast: &str, slug: &str, kbps: u32, mount: &str) -> Result<(), String> {
    let mut stream = tokio::time::timeout(SILENT, TcpStream::connect(icecast)).await.map_err(|_| "no answer")?.map_err(|e| e.to_string())?;
    let ask = format!("GET {mount} HTTP/1.0\r\nHost: {icecast}\r\nUser-Agent: {}\r\n\r\n", hls.agent);
    stream.write_all(ask.as_bytes()).await.map_err(|e| e.to_string())?;
    let mut buffer = vec![0; 16 * 1024];
    let mut head = Vec::new();
    let body = loop {
        let n = read(&mut stream, &mut buffer).await?;
        head.extend_from_slice(&buffer[..n]);
        if let Some(end) = head.windows(4).position(|w| w == b"\r\n\r\n") {
            break end + 4;
        }
        if head.len() > MAX_HEAD {
            return Err("the answer has no end of headers".into());
        }
    };
    if head.split(|b| *b == b' ').nth(1) != Some(b"200") {
        return Err("it is not on air".into());
    }
    let _connected = Connected::new(hls, slug);
    let mut frames = Frames::default();

    // Its place in time: what comes at once is of before, and nothing comes ahead of time,
    // so the frame that came soonest for its place says when the first one sounded.
    let begun = Instant::now();
    let mut early = head.split_off(body);
    let (mut from, mut samples, mut rate) = (f64::INFINITY, 0u64, 0);
    let mut measure = Frames::default();
    measure.push(&early);
    while begun.elapsed() < SETTLE || rate == 0 {
        let n = read(&mut stream, &mut buffer).await?;
        early.extend_from_slice(&buffer[..n]);
        if early.len() > MAX_SETTLE {
            return Err("it is not an MP3 stream".into());
        }
        measure.push(&buffer[..n]);
        let now = clock();
        while let Some((f, _)) = measure.next() {
            rate = f.rate;
            samples += u64::from(f.samples);
            from = from.min(now - samples as f64 / f64::from(rate));
        }
    }

    let mut cutter = Cutter::new(from, rate);
    frames.push(&early);
    drop(early);
    loop {
        while let Some((f, bytes)) = frames.next() {
            if let Some(piece) = cutter.push(f, bytes)? {
                hls.add(slug, kbps, piece);
            }
        }
        let n = read(&mut stream, &mut buffer).await?;
        frames.push(&buffer[..n]);
    }
}

/// Some bytes; an error at the end of the stream or when nothing comes.
async fn read(stream: &mut TcpStream, buffer: &mut [u8]) -> Result<usize, String> {
    match tokio::time::timeout(SILENT, stream.read(buffer)).await {
        Ok(Ok(0)) => Err("it ended".into()),
        Ok(Ok(n)) => Ok(n),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err("nothing comes".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 128 kbps at 44.1 kHz, without padding: 417 bytes.
    const HEAD: [u8; 4] = [0xFF, 0xFB, 0x90, 0x00];

    fn mp3(frames: usize) -> Vec<u8> {
        let mut one = vec![0; 417];
        one[..4].copy_from_slice(&HEAD);
        one.repeat(frames)
    }

    #[test]
    fn a_frame_says_its_length() {
        let of = |b2| frame(&[0xFF, 0xFB, b2, 0]);
        assert_eq!(of(0x90), Some(Frame { len: 417, samples: 1152, rate: 44_100 }));
        assert_eq!(of(0x92).unwrap().len, 418);
        assert_eq!(of(0xE4), Some(Frame { len: 960, samples: 1152, rate: 48_000 }));
        // MPEG 2, 64 kbps at 22.05 kHz.
        assert_eq!(frame(&[0xFF, 0xF3, 0x80, 0]), Some(Frame { len: 208, samples: 576, rate: 22_050 }));
        for bad in [[0xFF, 0xFB, 0x00, 0], [0xFF, 0xFB, 0xF0, 0], [0xFF, 0xFB, 0x9C, 0], [0xFF, 0xEB, 0x90, 0], [0xFF, 0xFD, 0x90, 0], [0xFE, 0xFB, 0x90, 0]] {
            assert_eq!(frame(&bad), None, "{bad:?}");
        }
        assert_eq!(frame(&[0xFF, 0xFB]), None);
    }

    #[test]
    fn frames_are_found_whatever_the_pieces_they_come_in() {
        // Joined in the middle of a frame, with something in it that looks like one.
        let mut data = vec![7; 100];
        data[40..44].copy_from_slice(&HEAD);
        data.extend(mp3(20));
        for size in [1, 3, 416, 417, 5000, data.len()] {
            let (mut frames, mut got) = (Frames::default(), 0);
            for part in data.chunks(size) {
                frames.push(part);
                while let Some((_, bytes)) = frames.next() {
                    assert_eq!(bytes.len(), 417);
                    assert_eq!(bytes[..4], HEAD);
                    got += 1;
                }
            }
            assert_eq!(got, 20, "in parts of {size}");
        }
    }

    fn cut(from: f64, frames: usize) -> Vec<Piece> {
        let f = frame(&HEAD).unwrap();
        let mut cutter = Cutter::new(from, f.rate);
        (0..frames).filter_map(|_| cutter.push(f, &mp3(1)).unwrap()).collect()
    }

    #[test]
    fn pieces_are_cut_at_the_same_moments_whenever_one_joins() {
        let slots = |from| cut(from, 1000).iter().map(|p| p.slot).collect::<Vec<_>>();
        assert_eq!(slots(6001.0), [1001, 1002, 1003]);
        assert_eq!(slots(6004.9), [1001, 1002, 1003, 1004]);
        for piece in cut(6001.0, 1000) {
            assert!((piece.secs - 6.0).abs() < 0.03, "{}", piece.secs);
            assert_eq!(piece.data.len() % 188, 0);
            // Little more than the sound itself.
            let sound = (piece.secs * 44_100.0 / 1152.0).round() * 417.0;
            assert!((1.0..1.15).contains(&(piece.data.len() as f64 / sound)));
        }
    }

    fn piece(slot: u64) -> Piece {
        Piece { slot, secs: 6.0, data: vec![slot as u8] }
    }

    #[test]
    fn a_list_names_the_last_pieces_and_tells_the_breaks() {
        let (mut pieces, now) = (Pieces::default(), Instant::now());
        for slot in [100, 101] {
            pieces.add(piece(slot), now);
        }
        assert!(!pieces.ready(now));
        for slot in [102, 102, 101, 105, 106, 107] {
            pieces.add(piece(slot), now);
        }
        assert!(pieces.ready(now) && !pieces.ready(now + STALE));
        assert_eq!(
            pieces.list(128),
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:6\n#EXT-X-MEDIA-SEQUENCE:100\n#EXT-X-DISCONTINUITY-SEQUENCE:0\n\
             #EXTINF:6.000,\n128-100.ts\n#EXTINF:6.000,\n128-101.ts\n#EXTINF:6.000,\n128-102.ts\n#EXT-X-DISCONTINUITY\n\
             #EXTINF:6.000,\n128-103.ts\n#EXTINF:6.000,\n128-104.ts\n#EXTINF:6.000,\n128-105.ts\n"
        );
        for slot in 108..120 {
            pieces.add(piece(slot), now);
        }
        assert!(pieces.list(128).contains("SEQUENCE:112\n#EXT-X-DISCONTINUITY-SEQUENCE:1\n#EXTINF"));
        assert_eq!(pieces.kept.len(), KEPT);
        // Much later nothing of before is left, and the numbers still go up.
        pieces.add(piece(500), now);
        assert!(pieces.kept.len() == 1 && pieces.kept[0].number == 500 && !pieces.ready(now));
    }

    #[test]
    fn only_the_chosen_stations_are_served() {
        let hls = Hls::default();
        let stations = |all: &[u32]| HashMap::from([("uno".to_string(), all.to_vec())]);
        hls.set(stations(&[128, 64]));
        assert_eq!(hls.master("uno"), None);
        for slot in 1..5 {
            hls.add("uno", 128, piece(slot));
            hls.add("dos", 128, piece(slot));
        }
        assert_eq!(hls.master("uno").unwrap().lines().last(), Some("128.m3u8"));
        assert!(!hls.master("uno").unwrap().contains("64.m3u8"));
        assert!(hls.list("uno", 128).is_some() && hls.list("uno", 64).is_none() && hls.master("dos").is_none());
        assert_eq!(hls.piece("uno", 128, 2).as_deref(), Some(&[2][..]));
        assert_eq!(hls.piece("uno", 128, 9), None);
        hls.set(stations(&[64]));
        assert!(hls.list("uno", 128).is_none() && hls.piece("uno", 128, 2).is_none());
    }

    #[test]
    fn who_asks_again_is_a_listener() {
        let (hls, ip) = (Hls::default(), |n| IpAddr::from([192, 0, 2, n]));
        hls.heard("uno", ip(1), "VLC/3", 100);
        assert!(hls.lock().ears.is_empty());
        hls.set(HashMap::from([("uno".to_string(), vec![128])]));
        hls.heard("uno", ip(1), "VLC/3", 100);
        assert!(hls.listeners("uno", 101).is_empty());
        hls.heard("uno", ip(1), "VLC/3", 106);
        hls.heard("uno", ip(1), "Firefox", 106);
        hls.heard("uno", ip(1), "Firefox", 112);
        hls.heard("uno", ip(2), "Firefox", 112);
        let now = hls.listeners("uno", 112);
        assert_eq!(now.iter().map(|l| (l.connected, &*l.user_agent)).collect::<Vec<_>>(), [(12, "VLC/3"), (6, "Firefox")]);
        assert!(now[0].id != now[1].id);
        assert!(hls.listeners("uno", 200).is_empty() && hls.lock().ears["uno"].is_empty());
        for n in 0..50 {
            hls.heard("uno", ip(3), &n.to_string(), 300);
            hls.heard("uno", ip(3), &n.to_string(), 301);
        }
        assert_eq!(hls.listeners("uno", 301).len(), MAX_PER_ADDRESS);
    }
}
