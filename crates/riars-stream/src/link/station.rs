//! The station's end of the link: a session offered over the TLS of the direct entrance,
//! then the DJ's Opus frames over UDP, into the engine with a short reserve. Back goes the
//! return: everything on air except the DJ, in Opus too.

use std::io::ErrorKind;
use std::net::{SocketAddr, UdpSocket};
use std::sync::Arc;
use std::time::{Duration, Instant};

use data_encoding::{BASE64, HEXLOWER};
use riars_core::audio::dj::{dj_feed_with_return, DjWriter, Reserve, ReturnReader};
use riars_opus::{Channels, Decoder, Encoder, Purpose, FRAME, MAX_PACKET as MAX_OPUS, RATE};
use serde::{Deserialize, Serialize};

use super::packet::{Key, Kind, Opener, Sealer, Session, MAX_PACKET};
use super::reorder::{Out, Reorder};
use super::resample::Resampler;
use crate::receive::{ReceiveState, ReceiveStatus, Shared, DATA_TIMEOUT};

/// How long a missing frame is waited for.
const HOLD: Duration = Duration::from_millis(60);
/// How often the socket is looked at when nothing arrives, to give up late frames.
const STEP: Duration = Duration::from_millis(10);
/// Frames in a row that cannot be decoded before the session ends.
const MAX_BAD: u32 = 200;
/// The frame number before the Opus frame in an audio packet.
const INDEX: usize = 8;
/// Datagrams left over from before the session are thrown away, up to this many.
const STALE: usize = 4096;
/// Errors of the socket in a row (a second of them) before the session ends. One alone,
/// such as a datagram too big on Windows, is not a reason to stop.
const MAX_ERRORS: u32 = 100;
/// How often the station tells the app it still hears it. Only in answer to a genuine
/// packet, so it is never more than what the app sends.
pub(crate) const ALIVE_EVERY: Duration = Duration::from_secs(1);
/// The return, mono: a monitor for the DJ's ear, music included. Under what the app sends
/// (64 kbit/s from the app), and one frame per frame of the DJ at most.
const RETURN_BITRATE: i32 = 32_000;
/// Return frames that may go: one for each genuine audio packet of the DJ, never more
/// (docs/udp-dj.md), with room for five packets that come in a bunch. Counted in packets,
/// not bytes: in silence the DJ's Opus packets are far smaller than the return's, and a
/// byte count cut the return to pieces while the DJ said nothing.
const MAX_CREDIT: usize = 5;
/// Return audio kept waiting for credit, in frames; older is dropped, to stay on time.
const RETURN_BACKLOG: usize = 3;

/// The return on its way to the DJ.
struct Back {
    reader: ReturnReader,
    resampler: Option<(u32, Resampler)>,
    encoder: Encoder,
    raw: Vec<f32>,
    pending: Vec<f32>,
    index: u64,
    credit: usize,
    opus: [u8; MAX_OPUS],
    payload: Vec<u8>,
    packet: Vec<u8>,
}

impl Back {
    fn new(reader: ReturnReader) -> Result<Self, String> {
        Ok(Self {
            reader,
            resampler: None,
            encoder: Encoder::new(Channels::Mono, Purpose::Music, RETURN_BITRATE).map_err(|e| e.to_string())?,
            raw: Vec::new(),
            pending: Vec::new(),
            index: 0,
            credit: 0,
            opus: [0; MAX_OPUS],
            payload: Vec::with_capacity(INDEX + MAX_OPUS),
            packet: Vec::with_capacity(MAX_PACKET),
        })
    }

    /// Send what is ready, as far as the credit goes.
    fn send(&mut self, udp: &UdpSocket, peer: SocketAddr, sealer: &mut Sealer) {
        self.raw.clear();
        self.reader.read(&mut self.raw);
        let rate = self.reader.rate();
        if rate == 0 {
            return;
        }
        if self.resampler.as_ref().is_none_or(|(r, _)| *r != rate) {
            self.resampler = Some((rate, Resampler::new(rate, RATE)));
        }
        if let Some((_, resampler)) = self.resampler.as_mut() {
            resampler.push(&self.raw, &mut self.pending);
        }
        let keep = FRAME * RETURN_BACKLOG;
        if self.pending.len() > keep {
            let old = self.pending.len() - keep;
            self.pending.drain(..old);
        }
        // Without credit it waits (and soon is dropped) until the DJ has sent more.
        while self.pending.len() >= FRAME && self.credit > 0 {
            let Ok(len) = self.encoder.encode(&self.pending[..FRAME], &mut self.opus) else { break };
            self.payload.clear();
            self.payload.extend_from_slice(&self.index.to_be_bytes());
            self.payload.extend_from_slice(&self.opus[..len]);
            if sealer.seal(Kind::Audio, &self.payload, &mut self.packet).is_err() {
                break;
            }
            self.credit -= 1;
            self.pending.drain(..FRAME);
            self.index += 1;
            let _ = udp.send_to(&self.packet, peer);
        }
    }
}

/// What the station sends the DJ's app, over TLS, to open a session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
    /// 8 bytes, hex.
    pub session: String,
    /// 32 bytes each, base64: the DJ seals with `up`, the station with `down`.
    pub up: String,
    pub down: String,
    /// UDP, on the same address as the direct entrance.
    pub port: u16,
    pub rate: u32,
    pub frame_ms: u32,
}

/// A new session: its number and keys, random, never used again.
pub(crate) struct Offer {
    pub session: Session,
    pub up: Key,
    pub down: Key,
}

impl Offer {
    pub fn new() -> Result<Self, String> {
        let mut bytes = [0u8; 8 + 32 + 32];
        getrandom::getrandom(&mut bytes).map_err(|e| format!("No randomness for the session: {e}"))?;
        let mut offer = Self { session: [0; 8], up: [0; 32], down: [0; 32] };
        offer.session.copy_from_slice(&bytes[..8]);
        offer.up.copy_from_slice(&bytes[8..40]);
        offer.down.copy_from_slice(&bytes[40..]);
        Ok(offer)
    }

    pub fn info(&self, port: u16) -> SessionInfo {
        SessionInfo {
            session: HEXLOWER.encode(&self.session),
            up: BASE64.encode(&self.up),
            down: BASE64.encode(&self.down),
            port,
            rate: RATE,
            frame_ms: 20,
        }
    }
}

/// Receive the session's frames until `stop`, or until nothing genuine arrives for
/// `DATA_TIMEOUT`. `heard` is called for every genuine packet.
pub(crate) fn receive(udp: &UdpSocket, offer: &Offer, shared: &Arc<Shared>, stop: impl Fn() -> bool, heard: impl Fn()) -> Result<(), String> {
    // Whatever waits is from before: a stranger's, or an old session's.
    udp.set_nonblocking(true).map_err(|e| e.to_string())?;
    let mut buf = [0u8; MAX_PACKET + 1];
    for _ in 0..STALE {
        if matches!(udp.recv_from(&mut buf), Err(e) if e.kind() == ErrorKind::WouldBlock) {
            break;
        }
    }
    udp.set_nonblocking(false).map_err(|e| e.to_string())?;
    udp.set_read_timeout(Some(STEP)).map_err(|e| e.to_string())?;
    let mut opener = Opener::new(&offer.up, offer.session);
    let mut sealer = Sealer::new(&offer.down, offer.session);
    let (mut alive, mut answer) = (None::<Instant>, Vec::new());
    let mut reorder = Reorder::new(HOLD);
    let mut decoder = Decoder::new(Channels::Mono).map_err(|e| e.to_string())?;
    let mut writer: Option<DjWriter> = None;
    let mut back: Option<Back> = None;
    let mut peer: Option<SocketAddr> = None;
    let mut last = Instant::now();
    let (mut bad, mut errors) = (0, 0);
    // One byte more than a packet may have: a longer one is seen as such and refused.
    let mut pcm = [0f32; FRAME];
    let mut out = Vec::new();
    loop {
        if stop() {
            return Ok(());
        }
        if last.elapsed() >= DATA_TIMEOUT {
            return Err(if writer.is_some() { "The DJ's connection was lost: nothing arrived in time" } else { "The DJ's app sent no audio" }.to_string());
        }
        match udp.recv_from(&mut buf) {
            Ok((n, from)) => {
                errors = 0;
                if let Ok(opened) = opener.open(&mut buf[..n]) {
                    last = Instant::now();
                    heard();
                    if opened.newest && peer != Some(from) {
                        log::info!("The remote DJ sends from {from}");
                        peer = Some(from);
                    }
                    if let Some(peer) = peer.filter(|_| alive.is_none_or(|at| at.elapsed() >= ALIVE_EVERY)) {
                        alive = Some(last);
                        // Lost or refused, the next one goes a second later.
                        if sealer.seal(Kind::Alive, b"", &mut answer).is_ok() {
                            let _ = udp.send_to(&answer, peer);
                        }
                    }
                    if opened.kind == Kind::End {
                        return Ok(());
                    }
                    if opened.kind == Kind::Audio {
                        match opened.payload.split_first_chunk::<INDEX>() {
                            Some((index, frame)) if !frame.is_empty() => {
                                if let Some(back) = back.as_mut() {
                                    back.credit = (back.credit + 1).min(MAX_CREDIT);
                                }
                                reorder.push(u64::from_be_bytes(*index), frame.to_vec(), last, &mut out);
                            }
                            _ => bad += 1,
                        }
                    }
                }
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => errors = 0,
            // On Windows an ICMP "unreachable" for an earlier datagram comes back as a reset,
            // and a datagram too big as an error of its own.
            Err(e) => {
                errors += 1;
                if errors > MAX_ERRORS {
                    return Err(format!("The DJ's link failed: {e}"));
                }
            }
        }
        reorder.poll(Instant::now(), &mut out);
        for frame in out.drain(..) {
            let packet = match &frame {
                Out::Frame(bytes) => Some(bytes.as_slice()),
                Out::Lost => None,
            };
            let Ok(frames) = decoder.decode(packet, &mut pcm) else {
                bad += 1;
                continue;
            };
            bad = 0;
            if writer.is_none() {
                let (fresh, feed, reader) = dj_feed_with_return(RATE, Reserve::LINK);
                back = Back::new(reader).map_err(|e| log::warn!("No return for the DJ: {e}")).ok();
                writer = Some(fresh);
                shared.link.set_feed(Some(feed));
                let text = format!("Opus over UDP, {RATE} Hz");
                log::info!("Receiving a remote DJ: {text}");
                shared.set_status(|s| *s = ReceiveStatus { state: ReceiveState::Receiving, last_error: None, format: Some(text) });
            }
            let Some(writer) = writer.as_mut() else { continue };
            for &sample in &pcm[..frames] {
                writer.write(sample, sample);
            }
        }
        if bad > MAX_BAD {
            return Err("The DJ's audio cannot be read".to_string());
        }
        if let (Some(back), Some(peer)) = (back.as_mut(), peer) {
            back.send(udp, peer, &mut sealer);
        }
    }
}
