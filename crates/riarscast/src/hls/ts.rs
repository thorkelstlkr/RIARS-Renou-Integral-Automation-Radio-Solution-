//! Just enough MPEG-TS (ISO 13818-1) to carry MP3 frames: the form of HLS that every
//! player knows. Chrome does not play pieces of plain MP3.

const PACKET: usize = 188;
const PMT: u16 = 0x1000;
const SOUND: u16 = 0x100;
/// 33 bits, at 90 kHz.
const CLOCK: u64 = 0x1_FFFF_FFFF;
/// How long before its time a frame arrives, by the stream's own clock.
const AHEAD: u64 = 9_000;

/// The packets of one stream: each kind goes on counting from piece to piece.
#[derive(Default)]
pub(super) struct Packer {
    counts: [u8; 3],
}

impl Packer {
    /// What a piece starts with: what is in it. `half` for MPEG 2 sound, under 32 kHz.
    pub(super) fn tables(&mut self, half: bool, out: &mut Vec<u8>) {
        let pat = [0x00, 0xB0, 13, 0, 1, 0xC1, 0, 0, 0, 1, 0xE0 | (PMT >> 8) as u8, PMT as u8];
        let sound = [0xE0 | (SOUND >> 8) as u8, SOUND as u8];
        let pmt = [0x02, 0xB0, 18, 0, 1, 0xC1, 0, 0, sound[0], sound[1], 0xF0, 0, if half { 4 } else { 3 }, sound[0], sound[1], 0xF0, 0];
        for (pid, kind, table) in [(0, 0, &pat[..]), (PMT, 1, &pmt[..])] {
            let mut section = vec![0];
            section.extend_from_slice(table);
            section.extend_from_slice(&crc(table).to_be_bytes());
            section.resize(PACKET - 4, 0xFF);
            self.packet(pid, kind, true, &[], &section, out);
        }
    }

    /// Whole frames that sound from `time`, in seconds from the epoch.
    pub(super) fn sound(&mut self, time: f64, frames: &[u8], out: &mut Vec<u8>) {
        let at = (time * 90_000.0) as u64;
        let pts = at & CLOCK;
        let mut data = vec![0, 0, 1, 0xC0];
        data.extend_from_slice(&((frames.len() + 8) as u16).to_be_bytes());
        data.extend_from_slice(&[0x84, 0x80, 5]);
        data.extend_from_slice(&[0x21 | (pts >> 29) as u8 & 0x0E, (pts >> 22) as u8, 1 | (pts >> 14) as u8, (pts >> 7) as u8, 1 | (pts << 1) as u8]);
        data.extend_from_slice(frames);

        let pcr = at.saturating_sub(AHEAD) & CLOCK;
        let clock = [0x10, (pcr >> 25) as u8, (pcr >> 17) as u8, (pcr >> 9) as u8, (pcr >> 1) as u8, 0x7E | (pcr << 7) as u8, 0];
        let (mut rest, mut field) = (&data[..], &clock[..]);
        while !rest.is_empty() {
            let room = PACKET - 4 - if field.is_empty() { 0 } else { field.len() + 1 };
            let (now, later) = rest.split_at(rest.len().min(room));
            self.packet(SOUND, 2, !field.is_empty(), field, now, out);
            (rest, field) = (later, &[]);
        }
    }

    /// One packet, filled up when `data` is short of it. `field` is the adaptation field.
    fn packet(&mut self, pid: u16, kind: usize, start: bool, field: &[u8], data: &[u8], out: &mut Vec<u8>) {
        let count = &mut self.counts[kind];
        // What the adaptation field takes, with its own length.
        let extra = PACKET - 4 - data.len();
        out.extend_from_slice(&[0x47, u8::from(start) << 6 | (pid >> 8) as u8, pid as u8, if extra > 0 { 0x30 } else { 0x10 } | *count]);
        *count = (*count + 1) & 15;
        if extra > 0 {
            let end = out.len() + extra;
            out.push(extra as u8 - 1);
            out.extend_from_slice(field);
            if field.is_empty() && extra > 1 {
                out.push(0);
            }
            out.resize(end, 0xFF);
        }
        out.extend_from_slice(data);
    }
}

/// The CRC-32 of MPEG tables.
fn crc(data: &[u8]) -> u32 {
    data.iter().fold(u32::MAX, |crc, byte| {
        (0..8).fold(crc ^ u32::from(*byte) << 24, |crc, _| (crc << 1) ^ if crc >> 31 == 1 { 0x04C1_1DB7 } else { 0 })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sound in `ts` and the time of each group of frames.
    fn read(ts: &[u8]) -> (Vec<u8>, Vec<u64>) {
        assert_eq!(ts.len() % PACKET, 0);
        let (mut sound, mut times, mut next) = (Vec::new(), Vec::new(), None);
        for p in ts.chunks(PACKET) {
            assert_eq!(p[0], 0x47);
            if u16::from(p[1] & 0x1F) << 8 | u16::from(p[2]) != SOUND {
                continue;
            }
            assert!(next.is_none_or(|n| n == p[3] & 15));
            next = Some((p[3] + 1) & 15);
            let mut data = &p[4..];
            if p[3] & 0x20 != 0 {
                data = &data[1 + usize::from(data[0])..];
            }
            if p[1] & 0x40 != 0 {
                assert_eq!(data[..4], [0, 0, 1, 0xC0]);
                let t: Vec<u64> = data[9..14].iter().map(|b| u64::from(*b)).collect();
                times.push((t[0] >> 1 & 7) << 30 | t[1] << 22 | (t[2] >> 1) << 15 | t[3] << 7 | t[4] >> 1);
                data = &data[14..];
            }
            sound.extend_from_slice(data);
        }
        (sound, times)
    }

    #[test]
    fn sound_of_any_length_comes_out_as_it_went_in() {
        let mut packer = Packer::default();
        for len in (1..600).chain([3336]) {
            let frames: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
            let mut ts = Vec::new();
            packer.sound(10.5, &frames, &mut ts);
            assert_eq!(read(&ts), (frames, vec![945_000]), "{len} bytes");
        }
    }

    #[test]
    fn the_time_fits_in_33_bits_whatever_the_year() {
        let mut ts = Vec::new();
        Packer::default().sound(1_800_000_000.0, &[1], &mut ts);
        assert_eq!(read(&ts).1, [162_000_000_000_000 & CLOCK]);
    }

    #[test]
    fn a_piece_starts_with_its_tables() {
        let mut ts = Vec::new();
        Packer::default().tables(false, &mut ts);
        assert_eq!(ts.len(), 2 * PACKET);
        // The well-known PAT that ffmpeg also writes for a programme at 0x1000.
        assert_eq!(ts[..21], [0x47, 0x40, 0, 0x10, 0, 0, 0xB0, 0x0D, 0, 1, 0xC1, 0, 0, 0, 1, 0xF0, 0, 0x2A, 0xB1, 0x04, 0xB2]);
        // A table with its own CRC gives zero.
        assert_eq!(crc(&ts[PACKET + 5..PACKET + 5 + 21]), 0);
    }
}
