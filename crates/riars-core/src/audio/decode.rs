//! A whole file decoded into memory as mono 16-bit samples at one rate, with a hard cap
//! on its length (docs/android-console.md). For short sounds that must loop without a gap
//! and must not trust the file: the length the header gives is never used to reserve
//! memory, the buffer grows packet by packet with `try_reserve`, and decoding stops with
//! an error as soon as the cap is passed.

use std::path::Path;

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

/// Source rates outside this range are not audio anyone would load as a jingle.
const MIN_RATE: u32 = 8_000;
const MAX_RATE: u32 = 384_000;
/// Undecodable packets tolerated in a row before the file is given up.
const MAX_BAD_PACKETS: u32 = 100;
/// Packets in a row that bring no sound (other tracks, empty frames) before it is given up.
const MAX_EMPTY_PACKETS: u32 = 10_000;

/// Decode `path` to mono at `rate` Hz, as 16-bit samples. Stereo and more channels are
/// averaged. Fails if the result would be longer than `max_frames`, if the file holds no
/// sound, or if it cannot be read.
pub fn decode_mono(path: &Path, rate: u32, max_frames: usize) -> Result<Vec<i16>, String> {
    if !(MIN_RATE..=MAX_RATE).contains(&rate) {
        return Err(format!("Unsupported output rate {rate}"));
    }
    let file = std::fs::File::open(path).map_err(|e| format!("Cannot open file: {e}"))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe()
        // Without the silence an MP3 encoder adds at both ends: a loop would let it be heard.
        .format(&hint, mss, &FormatOptions { enable_gapless: true, ..Default::default() }, &MetadataOptions::default())
        .map_err(|e| format!("Unsupported format: {e}"))?;
    let mut reader = probed.format;
    let track = reader.default_track().ok_or("No audio track found")?;
    let track_id = track.id;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| format!("Unsupported codec: {e}"))?;

    let mut out: Vec<i16> = Vec::new();
    let mut resampler: Option<(u32, Resampler)> = None;
    let mut buffer: Option<(symphonia::core::audio::SignalSpec, SampleBuffer<f32>)> = None;
    let mut mono: Vec<f32> = Vec::new();
    let (mut bad, mut empty) = (0u32, 0u32);
    loop {
        let packet = match reader.next_packet() {
            Ok(p) => p,
            Err(SymphoniaError::IoError(ref e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(format!("Decode error: {e}")),
        };
        if packet.track_id() != track_id {
            empty += 1;
            if empty > MAX_EMPTY_PACKETS {
                return Err("The file holds no sound".to_string());
            }
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(SymphoniaError::DecodeError(_)) => {
                bad += 1;
                if bad > MAX_BAD_PACKETS {
                    return Err("The file is damaged".to_string());
                }
                continue;
            }
            Err(e) => return Err(format!("Decode error: {e}")),
        };
        bad = 0;
        // What the decoder says, never the container's header.
        let spec = *decoded.spec();
        let channels = spec.channels.count();
        if channels == 0 || !(MIN_RATE..=MAX_RATE).contains(&spec.rate) {
            return Err("Unsupported audio format".to_string());
        }
        match &resampler {
            Some((from, _)) if *from != spec.rate => return Err("The sample rate changes inside the file".to_string()),
            Some(_) => {}
            None => resampler = Some((spec.rate, Resampler::new(spec.rate, rate))),
        }
        let frames = decoded.frames();
        if frames == 0 {
            empty += 1;
            if empty > MAX_EMPTY_PACKETS {
                return Err("The file holds no sound".to_string());
            }
            continue;
        }
        empty = 0;
        // A new buffer when the layout changes (an MP3 can switch between mono and stereo).
        if buffer.as_ref().is_none_or(|(old, b)| *old != spec || b.capacity() < frames * channels) {
            buffer = Some((spec, SampleBuffer::<f32>::new(decoded.capacity().max(frames) as u64, spec)));
        }
        let Some((_, samples)) = buffer.as_mut() else { continue };
        samples.copy_interleaved_ref(decoded);
        mono.clear();
        let scale = 1.0 / channels as f32;
        mono.extend(samples.samples().chunks_exact(channels).map(|frame| frame.iter().sum::<f32>() * scale));
        if let Some((_, r)) = resampler.as_mut() {
            r.push(&mono, &mut out, max_frames)?;
        }
    }
    if let Some((_, r)) = resampler.as_mut() {
        r.finish(&mut out, max_frames)?;
    }
    if out.is_empty() {
        return Err("The file holds no sound".to_string());
    }
    Ok(out)
}

/// Streaming Catmull-Rom resampler: smooth enough for jingles, and exact when both rates
/// are the same.
struct Resampler {
    /// Input samples per output sample.
    step: f64,
    same: bool,
    /// `history[k]` is input sample `base + k - 1`.
    history: Vec<f32>,
    base: u64,
    /// Position of the next output sample, in input samples.
    at: f64,
    /// Input samples seen.
    seen: u64,
}

impl Resampler {
    fn new(from: u32, to: u32) -> Self {
        Self { step: f64::from(from) / f64::from(to), same: from == to, history: vec![0.0], base: 0, at: 0.0, seen: 0 }
    }

    fn push(&mut self, input: &[f32], out: &mut Vec<i16>, max: usize) -> Result<(), String> {
        if self.same {
            return append(out, input.iter().copied(), input.len(), max);
        }
        self.seen += input.len() as u64;
        self.history.try_reserve(input.len()).map_err(|_| NO_MEMORY.to_string())?;
        self.history.extend_from_slice(input);
        self.run(out, max, false)
    }

    fn finish(&mut self, out: &mut Vec<i16>, max: usize) -> Result<(), String> {
        if self.same {
            return Ok(());
        }
        // Two silent samples after the end let the last ones be interpolated.
        self.history.extend_from_slice(&[0.0, 0.0]);
        self.run(out, max, true)
    }

    fn run(&mut self, out: &mut Vec<i16>, max: usize, last: bool) -> Result<(), String> {
        // About how many come out of what is waiting, reserved once, never past the cap.
        let ahead = ((self.history.len() as f64 / self.step) as usize + 2).min(max.saturating_sub(out.len()).saturating_add(1));
        out.try_reserve(ahead).map_err(|_| NO_MEMORY.to_string())?;
        loop {
            let i = self.at.floor() as u64;
            if last && i >= self.seen {
                break;
            }
            // history[k..=k + 3] is x[i - 1..=i + 2].
            let k = (i - self.base) as usize;
            if k + 3 >= self.history.len() {
                break;
            }
            if out.len() >= max {
                return Err(too_long(max));
            }
            let (x0, x1, x2, x3) = (self.history[k], self.history[k + 1], self.history[k + 2], self.history[k + 3]);
            let t = (self.at - i as f64) as f32;
            let value = x1 + 0.5 * t * (x2 - x0 + t * (2.0 * x0 - 5.0 * x1 + 4.0 * x2 - x3 + t * (3.0 * (x1 - x2) + x3 - x0)));
            out.push(to_i16(value));
            self.at += self.step;
        }
        // Keep from x[floor(at) - 1] on.
        let drop = (self.at.floor() as u64).saturating_sub(self.base).min(self.history.len() as u64) as usize;
        self.history.drain(..drop);
        self.base += drop as u64;
        Ok(())
    }
}

const NO_MEMORY: &str = "Not enough memory for the sound";

fn too_long(max: usize) -> String {
    format!("The sound is longer than the limit ({max} samples)")
}

/// The inverse of symphonia's i16 to f32 (divided by 32768), so 16-bit input comes back
/// exactly.
fn to_i16(sample: f32) -> i16 {
    (sample * 32_768.0).round().clamp(-32_768.0, 32_767.0) as i16
}

fn append(out: &mut Vec<i16>, samples: impl Iterator<Item = f32>, count: usize, max: usize) -> Result<(), String> {
    if out.len() + count > max {
        return Err(too_long(max));
    }
    out.try_reserve(count).map_err(|_| NO_MEMORY.to_string())?;
    out.extend(samples.map(to_i16));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// A 16-bit PCM WAV; `declared` overrides the sizes written in the header.
    fn wav(name: &str, rate: u32, channels: u16, samples: &[i16], declared: Option<u32>) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("riars-decode-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        let data = (samples.len() * 2) as u32;
        let mut w = Vec::new();
        w.extend_from_slice(b"RIFF");
        w.extend_from_slice(&declared.map_or(36 + data, |d| d.saturating_add(36)).to_le_bytes());
        w.extend_from_slice(b"WAVEfmt ");
        w.extend_from_slice(&16u32.to_le_bytes());
        w.extend_from_slice(&1u16.to_le_bytes());
        w.extend_from_slice(&channels.to_le_bytes());
        w.extend_from_slice(&rate.to_le_bytes());
        w.extend_from_slice(&(rate * u32::from(channels) * 2).to_le_bytes());
        w.extend_from_slice(&(channels * 2).to_le_bytes());
        w.extend_from_slice(&16u16.to_le_bytes());
        w.extend_from_slice(b"data");
        w.extend_from_slice(&declared.unwrap_or(data).to_le_bytes());
        for s in samples {
            w.extend_from_slice(&s.to_le_bytes());
        }
        std::fs::write(&path, w).unwrap();
        path
    }

    fn tone(rate: u32, freq: f32, frames: usize) -> Vec<i16> {
        (0..frames).map(|n| ((n as f32 * freq * std::f32::consts::TAU / rate as f32).sin() * 16_000.0) as i16).collect()
    }

    #[test]
    fn mono_at_the_same_rate_comes_back_unchanged() {
        let mut samples: Vec<i16> = tone(48_000, 440.0, 4_800).iter().map(|s| s.saturating_mul(2)).collect();
        samples.extend_from_slice(&[i16::MIN, i16::MAX, -1, 0, 1]);
        let path = wav("same.wav", 48_000, 1, &samples, None);
        assert_eq!(decode_mono(&path, 48_000, 48_000).unwrap(), samples);
    }

    #[test]
    fn stereo_is_averaged_not_cut_to_the_left() {
        let frames: Vec<i16> = (0..2_000).flat_map(|_| [8_000i16, -2_000]).collect();
        let path = wav("stereo.wav", 48_000, 2, &frames, None);
        let out = decode_mono(&path, 48_000, 48_000).unwrap();
        assert_eq!(out.len(), 2_000);
        assert!(out.iter().all(|&s| (s - 3_000).abs() <= 1), "{:?}", &out[..4]);
    }

    #[test]
    fn a_44100_tone_keeps_its_length_pitch_and_level_at_48000() {
        let path = wav("cd.wav", 44_100, 1, &tone(44_100, 1_000.0, 44_100), None);
        let out = decode_mono(&path, 48_000, 96_000).unwrap();
        assert!((out.len() as i64 - 48_000).abs() <= 2, "{}", out.len());
        // Against an ideal 1 kHz tone at 48 kHz, away from the edges.
        let ideal = tone(48_000, 1_000.0, 48_000);
        let worst = out[100..47_900].iter().zip(&ideal[100..47_900]).map(|(a, b)| (a - b).abs()).max().unwrap();
        assert!(worst < 400, "worst error {worst} of 16000");
    }

    #[test]
    fn longer_than_the_limit_is_refused() {
        let path = wav("long.wav", 48_000, 1, &tone(48_000, 440.0, 10_000), None);
        assert!(decode_mono(&path, 48_000, 9_999).is_err());
        assert_eq!(decode_mono(&path, 48_000, 10_000).unwrap().len(), 10_000);
        let path = wav("long44.wav", 44_100, 1, &tone(44_100, 440.0, 44_100), None);
        assert!(decode_mono(&path, 48_000, 40_000).is_err());
    }

    #[test]
    fn a_header_that_lies_about_the_length_reserves_nothing_for_it() {
        let samples = tone(48_000, 440.0, 1_000);
        let path = wav("liar.wav", 48_000, 1, &samples, Some(0x7FFF_0000));
        let out = decode_mono(&path, 48_000, 48_000).unwrap();
        assert_eq!(out.len(), 1_000);
        assert!(out.capacity() < 4_000, "capacity {}", out.capacity());
    }

    #[test]
    fn the_resampler_gives_the_same_whether_fed_whole_or_in_pieces() {
        let input: Vec<f32> = (0..10_000).map(|n| (n as f32 * 0.013).sin() * 0.8).collect();
        let run = |pieces: &[usize]| {
            let mut r = Resampler::new(44_100, 48_000);
            let (mut out, mut at) = (Vec::new(), 0);
            for &len in pieces.iter().cycle() {
                let end = (at + len).min(input.len());
                r.push(&input[at..end], &mut out, usize::MAX).unwrap();
                at = end;
                if at == input.len() {
                    break;
                }
            }
            r.finish(&mut out, usize::MAX).unwrap();
            out
        };
        let whole = run(&[10_000]);
        assert_eq!(whole.len(), (10_000.0f64 * 48_000.0 / 44_100.0).ceil() as usize);
        assert_eq!(run(&[1]), whole);
        assert_eq!(run(&[1_152, 7, 333]), whole);
        // The cap is exact on this path too.
        let mut r = Resampler::new(44_100, 48_000);
        let mut out = Vec::new();
        assert!(r.push(&input, &mut out, whole.len() - 1).and_then(|_| r.finish(&mut out, whole.len() - 1)).is_err());
        let mut r = Resampler::new(44_100, 48_000);
        let mut out = Vec::new();
        r.push(&input, &mut out, whole.len()).unwrap();
        r.finish(&mut out, whole.len()).unwrap();
        assert_eq!(out, whole);
    }

    #[test]
    fn a_cut_file_gives_what_it_has() {
        let path = wav("cut.wav", 48_000, 1, &tone(48_000, 440.0, 4_800), None);
        let bytes = std::fs::read(&path).unwrap();
        std::fs::write(&path, &bytes[..bytes.len() - 3_001]).unwrap();
        let out = decode_mono(&path, 48_000, 48_000).unwrap();
        assert!(out.len() > 3_000 && out.len() < 4_800, "{}", out.len());
    }

    #[test]
    fn garbage_empty_and_missing_files_are_errors() {
        let dir = std::env::temp_dir().join(format!("riars-decode-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let junk = dir.join("junk.mp3");
        std::fs::write(&junk, vec![0x5Au8; 10_000]).unwrap();
        assert!(decode_mono(&junk, 48_000, 48_000).is_err());
        assert!(decode_mono(&wav("empty.wav", 48_000, 1, &[], None), 48_000, 48_000).is_err());
        assert!(decode_mono(&dir.join("missing.wav"), 48_000, 48_000).is_err());
        assert!(decode_mono(&wav("rate.wav", 48_000, 1, &[1, 2], None), 1_000, 48_000).is_err());
    }
}
