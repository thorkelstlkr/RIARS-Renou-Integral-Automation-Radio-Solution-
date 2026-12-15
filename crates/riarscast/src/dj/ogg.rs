//! Splits a byte stream into whole Ogg pages without checking their CRC.
//! Input comes from hostile clients: nothing panics and no more than one
//! incomplete page is buffered.

/// One whole Ogg page.
pub struct Page {
    pub bytes: Vec<u8>,
    pub bos: bool,
    pub granule: i64,
}

impl Page {
    /// True when the page body starts with the Vorbis identification header.
    pub fn is_vorbis_start(&self) -> bool {
        let count = match self.bytes.get(26) {
            Some(&n) => n as usize,
            None => return false,
        };
        let start = 27 + count;
        let body = match self.bytes.get(start..) {
            Some(b) => b,
            None => return false,
        };
        body.starts_with(&[0x01, b'v', b'o', b'r', b'b', b'i', b's'])
    }
}

/// Buffers partial pages and yields every whole one.
#[derive(Default)]
pub struct Pages {
    buf: Vec<u8>,
}

impl Pages {
    /// Add `input` and take out every whole page. Errors as soon as a page
    /// start is not "OggS" plus version 0; there is no resynchronising.
    pub fn push(&mut self, input: &[u8]) -> Result<Vec<Page>, &'static str> {
        self.buf.extend_from_slice(input);

        let mut pages = Vec::new();
        loop {
            if self.buf.iter().zip(b"OggS\0").any(|(byte, magic)| byte != magic) {
                return Err("Not an Ogg stream");
            }

            if self.buf.len() < 27 {
                break;
            }

            let count = self.buf[26] as usize;
            let header_len = 27 + count;
            if self.buf.len() < header_len {
                break;
            }

            let mut body_len = 0usize;
            for i in 0..count {
                body_len += self.buf[27 + i] as usize;
            }
            let total = header_len + body_len;
            if self.buf.len() < total {
                break;
            }

            let bytes = self.buf[..total].to_vec();
            let flags = self.buf[5];
            let mut granule_bytes = [0u8; 8];
            granule_bytes.copy_from_slice(&self.buf[6..14]);
            let granule = i64::from_le_bytes(granule_bytes);

            pages.push(Page {
                bytes,
                bos: flags & 0x02 != 0,
                granule,
            });
            self.buf.drain(..total);
        }

        Ok(pages)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(flags: u8, granule: i64, serial: u32, seq: u32, segments: &[u8], body: &[u8]) -> Vec<u8> {
        let mut p = Vec::new();
        p.extend_from_slice(b"OggS");
        p.push(0);
        p.push(flags);
        p.extend_from_slice(&granule.to_le_bytes());
        p.extend_from_slice(&serial.to_le_bytes());
        p.extend_from_slice(&seq.to_le_bytes());
        p.extend_from_slice(&[0u8; 4]);
        p.push(segments.len() as u8);
        p.extend_from_slice(segments);
        p.extend_from_slice(body);
        p
    }

    #[test]
    fn one_page() {
        let raw = page(0x02, 42, 7, 0, &[3], b"abc");
        let mut pages = Pages::default();
        let got = pages.push(&raw).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].bytes, raw);
        assert!(got[0].bos);
        assert_eq!(got[0].granule, 42);
    }

    #[test]
    fn several_in_one_push() {
        let a = page(0x02, 1, 1, 0, &[2], b"aa");
        let b = page(0x00, 2, 1, 1, &[2], b"bb");
        let c = page(0x04, 3, 1, 2, &[2], b"cc");
        let mut all = Vec::new();
        all.extend_from_slice(&a);
        all.extend_from_slice(&b);
        all.extend_from_slice(&c);

        let mut pages = Pages::default();
        let got = pages.push(&all).unwrap();
        assert_eq!(got.len(), 3);
        assert_eq!(got[0].bytes, a);
        assert_eq!(got[1].bytes, b);
        assert_eq!(got[2].bytes, c);
        assert!(!got[1].bos);
        assert_eq!(got[2].granule, 3);
    }

    #[test]
    fn split_at_every_byte() {
        let a = page(0x02, 10, 3, 0, &[4], b"abcd");
        let b = page(0x00, 20, 3, 1, &[3], b"efg");
        let mut all = Vec::new();
        all.extend_from_slice(&a);
        all.extend_from_slice(&b);

        for split in 0..=all.len() {
            let mut pages = Pages::default();
            let mut got = pages.push(&all[..split]).unwrap();
            got.extend(pages.push(&all[split..]).unwrap());
            assert_eq!(got.len(), 2, "split at {split}");
            assert_eq!(got[0].bytes, a, "split at {split}");
            assert_eq!(got[1].bytes, b, "split at {split}");
        }
    }

    #[test]
    fn max_page_255_segments() {
        let segments = vec![255u8; 255];
        let body = vec![0u8; 255 * 255];
        let raw = page(0x02, 0, 1, 0, &segments, &body);
        assert_eq!(raw.len(), 65307);

        let mut pages = Pages::default();
        let got = pages.push(&raw).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].bytes.len(), 65307);
    }

    #[test]
    fn zero_segments() {
        let raw = page(0x00, 0, 1, 0, &[], b"");
        assert_eq!(raw.len(), 27);
        let mut pages = Pages::default();
        let got = pages.push(&raw).unwrap();
        assert_eq!(got.len(), 1);
        assert!(!got[0].is_vorbis_start());
    }

    #[test]
    fn garbage_is_error() {
        let mut pages = Pages::default();
        assert!(pages.push(b"garbage").is_err());
    }

    #[test]
    fn wrong_version_is_error() {
        let mut pages = Pages::default();
        assert!(pages.push(b"OggS\x01").is_err());
    }

    #[test]
    fn partial_magic_is_checked_early() {
        let mut pages = Pages::default();
        assert!(pages.push(b"O").unwrap().is_empty());
        assert!(pages.push(b"g").unwrap().is_empty());
        assert!(pages.push(b"g").unwrap().is_empty());
        assert!(pages.push(b"S").unwrap().is_empty());
        assert!(pages.push(b"\x00").unwrap().is_empty());
    }

    #[test]
    fn bos_and_granule() {
        let raw = page(0x06, -123456789, 9, 4, &[0], b"");
        let mut pages = Pages::default();
        let got = pages.push(&raw).unwrap();
        assert!(got[0].bos);
        assert_eq!(got[0].granule, -123456789);
    }

    #[test]
    fn vorbis_start_detection() {
        let yes = page(0x02, 0, 1, 0, &[7], b"\x01vorbis");
        let no = page(0x02, 0, 1, 0, &[7], b"\x02vorbis");
        let empty = page(0x02, 0, 1, 0, &[], b"");

        let mut pages = Pages::default();
        let got = pages.push(&yes).unwrap();
        assert!(got[0].is_vorbis_start());

        let mut pages = Pages::default();
        let got = pages.push(&no).unwrap();
        assert!(!got[0].is_vorbis_start());

        let mut pages = Pages::default();
        let got = pages.push(&empty).unwrap();
        assert!(!got[0].is_vorbis_start());
    }
}
