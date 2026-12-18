//! Opus for the low-latency link of a DJ (docs/udp-dj.md): libopus 1.5.2 from
//! `libopus/`, and a small safe wrapper. All the unsafe code of RIARS's Opus is here.
//!
//! Always 48 kHz and 20 ms frames. The decoder only gets packets that passed the
//! link's authentication, but it is still treated as getting hostile bytes: every length
//! is checked here before libopus sees it.

use std::ffi::{c_char, c_int, CStr};
use std::fmt;
use std::ptr::NonNull;

pub const RATE: u32 = 48_000;
/// Samples per channel in a 20 ms frame.
pub const FRAME: usize = 960;
/// The longest Opus packet: 120 ms at 48 kHz.
const MAX_FRAME: usize = 5760;
/// The longest packet of one frame: 1275 bytes of frame and the TOC byte (opus.h). Only
/// 20 ms frames travel, so anything longer is refused.
pub const MAX_PACKET: usize = 1276;

#[repr(C)]
struct OpusEncoder {
    _private: [u8; 0],
}

#[repr(C)]
struct OpusDecoder {
    _private: [u8; 0],
}

const OPUS_OK: c_int = 0;
const OPUS_APPLICATION_VOIP: c_int = 2048;
const OPUS_APPLICATION_AUDIO: c_int = 2049;
const OPUS_SET_BITRATE_REQUEST: c_int = 4002;
const OPUS_SET_INBAND_FEC_REQUEST: c_int = 4012;
const OPUS_SET_PACKET_LOSS_PERC_REQUEST: c_int = 4014;

extern "C" {
    fn opus_encoder_create(fs: i32, channels: c_int, application: c_int, error: *mut c_int) -> *mut OpusEncoder;
    fn opus_encode_float(st: *mut OpusEncoder, pcm: *const f32, frame_size: c_int, data: *mut u8, max_data_bytes: i32) -> i32;
    fn opus_encoder_ctl(st: *mut OpusEncoder, request: c_int, ...) -> c_int;
    fn opus_encoder_destroy(st: *mut OpusEncoder);
    fn opus_decoder_create(fs: i32, channels: c_int, error: *mut c_int) -> *mut OpusDecoder;
    fn opus_decode_float(st: *mut OpusDecoder, data: *const u8, len: i32, pcm: *mut f32, frame_size: c_int, decode_fec: c_int) -> c_int;
    fn opus_decoder_destroy(st: *mut OpusDecoder);
    fn opus_strerror(error: c_int) -> *const c_char;
    fn opus_get_version_string() -> *const c_char;
}

/// An error from libopus, or a length refused before calling it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Error(i32);

/// Our own refusals, below every libopus code (they go down to -7).
const WRONG_LENGTH: i32 = -100;
const WRONG_BITRATE: i32 = -101;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            WRONG_LENGTH => return f.write_str("Opus: wrong length"),
            WRONG_BITRATE => return f.write_str("Opus: the bitrate must be 6 to 510 kbps"),
            _ => {}
        }
        // SAFETY: opus_strerror returns a static string for any code.
        let text = unsafe { CStr::from_ptr(opus_strerror(self.0)) };
        write!(f, "Opus: {}", text.to_string_lossy())
    }
}

impl std::error::Error for Error {}

fn check(code: c_int) -> Result<(), Error> {
    if code == OPUS_OK {
        Ok(())
    } else {
        Err(Error(code))
    }
}

/// The libopus version, as "libopus 1.5.2".
pub fn version() -> String {
    // SAFETY: a static, NUL-terminated string.
    unsafe { CStr::from_ptr(opus_get_version_string()) }.to_string_lossy().into_owned()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channels {
    Mono = 1,
    Stereo = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// A voice: the DJ's microphone.
    Voice,
    /// Anything: the programme in the return.
    Music,
}

pub struct Encoder {
    state: NonNull<OpusEncoder>,
    channels: usize,
}

// SAFETY: the state is owned and only used through &mut self.
unsafe impl Send for Encoder {}

impl Encoder {
    /// `bitrate` in bits per second, 6 000 to 510 000. Packets carry their own redundancy
    /// (in-band FEC), so a lost one is partly recovered from the next.
    pub fn new(channels: Channels, purpose: Purpose, bitrate: i32) -> Result<Self, Error> {
        if !(6_000..=510_000).contains(&bitrate) {
            return Err(Error(WRONG_BITRATE));
        }
        let application = match purpose {
            Purpose::Voice => OPUS_APPLICATION_VOIP,
            Purpose::Music => OPUS_APPLICATION_AUDIO,
        };
        let mut error = OPUS_OK;
        // SAFETY: valid arguments; the result is checked for null and for the error code.
        let state = unsafe { opus_encoder_create(RATE as i32, channels as c_int, application, &mut error) };
        let state = NonNull::new(state).ok_or(Error(error))?;
        let encoder = Self { state, channels: channels as usize };
        check(error)?;
        for (request, value) in [(OPUS_SET_BITRATE_REQUEST, bitrate), (OPUS_SET_INBAND_FEC_REQUEST, 1), (OPUS_SET_PACKET_LOSS_PERC_REQUEST, 10)] {
            // SAFETY: each of these requests takes one opus_int32.
            check(unsafe { opus_encoder_ctl(encoder.state.as_ptr(), request, value) })?;
        }
        Ok(encoder)
    }

    /// Encodes one 20 ms frame (`FRAME` samples per channel, interleaved) into `out`;
    /// returns the bytes written.
    pub fn encode(&mut self, pcm: &[f32], out: &mut [u8]) -> Result<usize, Error> {
        if pcm.len() != FRAME * self.channels || out.is_empty() {
            return Err(Error(WRONG_LENGTH));
        }
        let room = out.len().min(MAX_PACKET) as i32;
        // SAFETY: pcm holds exactly FRAME frames and out at least `room` bytes.
        let written = unsafe { opus_encode_float(self.state.as_ptr(), pcm.as_ptr(), FRAME as c_int, out.as_mut_ptr(), room) };
        if written < 0 {
            return Err(Error(written));
        }
        Ok(written as usize)
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: created by opus_encoder_create and destroyed once.
        unsafe { opus_encoder_destroy(self.state.as_ptr()) }
    }
}

pub struct Decoder {
    state: NonNull<OpusDecoder>,
    channels: usize,
}

// SAFETY: as for the encoder.
unsafe impl Send for Decoder {}

impl Decoder {
    pub fn new(channels: Channels) -> Result<Self, Error> {
        let mut error = OPUS_OK;
        // SAFETY: valid arguments; the result is checked.
        let state = unsafe { opus_decoder_create(RATE as i32, channels as c_int, &mut error) };
        let state = NonNull::new(state).ok_or(Error(error))?;
        let decoder = Self { state, channels: channels as usize };
        check(error)?;
        Ok(decoder)
    }

    /// Decodes `packet` into `pcm` (interleaved) and returns the samples per channel.
    /// `None` is a lost packet: libopus makes up a frame (`FRAME` samples) to hide it.
    /// `pcm` must hold `FRAME` frames for a lost packet, and up to 120 ms otherwise:
    /// a packet longer than `pcm` is refused, not cut.
    pub fn decode(&mut self, packet: Option<&[u8]>, pcm: &mut [f32]) -> Result<usize, Error> {
        if !pcm.len().is_multiple_of(self.channels) {
            return Err(Error(WRONG_LENGTH));
        }
        let room = (pcm.len() / self.channels).min(MAX_FRAME);
        let (data, len, frames) = match packet {
            Some([]) => return Err(Error(WRONG_LENGTH)),
            Some(packet) if packet.len() > MAX_PACKET => return Err(Error(WRONG_LENGTH)),
            Some(packet) => (packet.as_ptr(), packet.len() as i32, room),
            None if room < FRAME => return Err(Error(WRONG_LENGTH)),
            None => (std::ptr::null(), 0, FRAME),
        };
        // SAFETY: `data` is null or `len` readable bytes; `pcm` holds `frames` frames.
        let decoded = unsafe { opus_decode_float(self.state.as_ptr(), data, len, pcm.as_mut_ptr(), frames as c_int, 0) };
        if decoded < 0 {
            return Err(Error(decoded));
        }
        Ok(decoded as usize)
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: created by opus_decoder_create and destroyed once.
        unsafe { opus_decoder_destroy(self.state.as_ptr()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 440 Hz tone, `frames` long, at -6 dBFS.
    fn tone(channels: usize, frames: usize, start: usize) -> Vec<f32> {
        (0..frames)
            .flat_map(|i| {
                let s = 0.5 * (2.0 * std::f32::consts::PI * 440.0 * (start + i) as f32 / RATE as f32).sin();
                std::iter::repeat_n(s, channels)
            })
            .collect()
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|s| s * s).sum::<f32>() / x.len() as f32).sqrt()
    }

    #[test]
    fn the_built_library_is_1_5_2() {
        assert_eq!(version(), "libopus 1.5.2");
    }

    #[test]
    fn a_voice_goes_through_and_a_lost_frame_is_hidden() {
        let mut encoder = Encoder::new(Channels::Mono, Purpose::Voice, 32_000).unwrap();
        let mut decoder = Decoder::new(Channels::Mono).unwrap();
        let mut packet = [0u8; MAX_PACKET];
        let mut pcm = vec![0.0; MAX_FRAME];
        let mut heard = Vec::new();
        for n in 0..50 {
            let len = encoder.encode(&tone(1, FRAME, n * FRAME), &mut packet).unwrap();
            assert!(len > 0 && len <= 200, "32 kbps is 80 bytes a frame: {len}");
            let lost = n == 30;
            let frames = decoder.decode((!lost).then_some(&packet[..len]), &mut pcm).unwrap();
            assert_eq!(frames, FRAME);
            heard.push(rms(&pcm[..frames]));
        }
        // After the start the tone is there at its level (0.35 RMS). The lost frame and the
        // one after it are made up and fade, but are not silence.
        let fine = |r: &f32| (0.25..0.45).contains(r);
        assert!(heard[5..30].iter().all(fine) && heard[32..].iter().all(fine), "{heard:?}");
        assert!(heard[30] > 0.05 && heard[31] > 0.05, "{heard:?}");
    }

    #[test]
    fn the_programme_in_stereo() {
        let mut encoder = Encoder::new(Channels::Stereo, Purpose::Music, 96_000).unwrap();
        let mut decoder = Decoder::new(Channels::Stereo).unwrap();
        let mut packet = [0u8; MAX_PACKET];
        let mut pcm = vec![0.0; MAX_FRAME * 2];
        for n in 0..10 {
            let len = encoder.encode(&tone(2, FRAME, n * FRAME), &mut packet).unwrap();
            assert_eq!(decoder.decode(Some(&packet[..len]), &mut pcm).unwrap(), FRAME);
        }
        assert!(rms(&pcm[..FRAME * 2]) > 0.25);
    }

    #[test]
    fn wrong_lengths_and_garbage_are_refused_without_harm() {
        let mut encoder = Encoder::new(Channels::Mono, Purpose::Voice, 32_000).unwrap();
        let mut decoder = Decoder::new(Channels::Mono).unwrap();
        let mut packet = [0u8; MAX_PACKET];
        assert!(encoder.encode(&[0.0; FRAME - 1], &mut packet).is_err());
        assert!(encoder.encode(&[0.0; FRAME], &mut []).is_err());
        assert_eq!(Encoder::new(Channels::Mono, Purpose::Voice, 1_000).err(), Some(Error(WRONG_BITRATE)));
        let mut pcm = vec![0.0; MAX_FRAME];
        assert!(decoder.decode(Some(&[]), &mut pcm).is_err());
        assert!(decoder.decode(Some(&[0; MAX_PACKET + 1]), &mut pcm).is_err());
        assert!(decoder.decode(None, &mut pcm[..FRAME - 1]).is_err());
        // A packet saying 120 ms does not fit in 20 ms of room: refused, nothing written past.
        let long = [0b1111_1011, 0x06];
        let mut small = vec![7.0; FRAME + 1];
        assert!(decoder.decode(Some(&long), &mut small[..FRAME]).is_err());
        assert_eq!(small[FRAME], 7.0);
        // Random bytes: an error or some sound, never a crash or a write past the end.
        let mut seed = 0x2545_f491_u32;
        for _ in 0..2_000 {
            let len = 1 + (seed as usize % 300);
            let junk: Vec<u8> = (0..len)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    seed as u8
                })
                .collect();
            let mut guarded = vec![9.0; MAX_FRAME + 1];
            if let Ok(frames) = decoder.decode(Some(&junk), &mut guarded[..MAX_FRAME]) {
                assert!(frames <= MAX_FRAME);
            }
            assert_eq!(guarded[MAX_FRAME], 9.0);
        }
        assert!(Error(-4).to_string().contains("corrupted"));
    }
}
