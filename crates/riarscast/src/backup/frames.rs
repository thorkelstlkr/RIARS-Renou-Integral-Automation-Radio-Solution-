//! What is inside a backup (docs/riarscast-2e.md): entries one after another, each a
//! 4-byte big-endian header length, a JSON header and `size` bytes. The last one is
//! `end`, with the number of entries as its size. `pack-station` and `unpack-station`
//! speak the same over their pipes.

use std::io::{Read, Write};

use serde::{Deserialize, Serialize};

const MAX_HEADER: u32 = 1024;
const END: &str = "end";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Header {
    /// The station's slug, or nothing for RIARSCast's own entries.
    pub station: Option<String>,
    pub name: String,
    pub size: u64,
}

pub struct Writer<W: Write> {
    out: W,
    entries: u64,
}

impl<W: Write> Writer<W> {
    pub fn new(out: W) -> Self {
        Self { out, entries: 0 }
    }

    /// One entry of exactly `size` bytes of `content`.
    pub fn entry(&mut self, station: Option<&str>, name: &str, size: u64, content: &mut impl Read) -> Result<(), String> {
        self.header(&Header { station: station.map(str::to_string), name: name.to_string(), size })?;
        let copied = std::io::copy(&mut content.take(size), &mut self.out).map_err(|e| format!("Cannot copy {name}: {e}"))?;
        if copied != size {
            return Err(format!("{name} ended after {copied} of {size} bytes"));
        }
        self.entries += 1;
        Ok(())
    }

    /// Write `end` and give the output back.
    pub fn finish(mut self) -> Result<W, String> {
        self.header(&Header { station: None, name: END.to_string(), size: self.entries })?;
        self.out.flush().map_err(|e| format!("Cannot write: {e}"))?;
        Ok(self.out)
    }

    fn header(&mut self, header: &Header) -> Result<(), String> {
        let text = serde_json::to_vec(header).map_err(|e| format!("Cannot write a header: {e}"))?;
        let len = u32::try_from(text.len()).ok().filter(|len| *len <= MAX_HEADER).ok_or("A header is too long")?;
        self.out
            .write_all(&len.to_be_bytes())
            .and_then(|()| self.out.write_all(&text))
            .map_err(|e| format!("Cannot write: {e}"))
    }
}

pub struct Reader<R: Read> {
    input: R,
    /// Bytes of the current entry not read yet.
    left: u64,
    entries: u64,
}

impl<R: Read> Reader<R> {
    pub fn new(input: R) -> Self {
        Self { input, left: 0, entries: 0 }
    }

    /// The next entry, or `None` after `end`, once nothing follows it. The content of
    /// the one before must have been read whole.
    pub fn next_entry(&mut self) -> Result<Option<Header>, String> {
        if self.left != 0 {
            return Err("An entry was not read to its end".to_string());
        }
        let mut len = [0u8; 4];
        self.input.read_exact(&mut len).map_err(read_error)?;
        let len = u32::from_be_bytes(len);
        if len > MAX_HEADER {
            return Err("A header is too long".to_string());
        }
        let mut text = vec![0u8; len as usize];
        self.input.read_exact(&mut text).map_err(read_error)?;
        let header: Header = serde_json::from_slice(&text).map_err(|_| "A header is not valid".to_string())?;
        if header.name == END {
            if header.station.is_some() || header.size != self.entries {
                return Err("The number of entries does not match".to_string());
            }
            // Reading to the end also lets age check its last block.
            if self.input.read(&mut [0u8; 1]).map_err(read_error)? != 0 {
                return Err("There is something after the end".to_string());
            }
            return Ok(None);
        }
        self.entries += 1;
        self.left = header.size;
        Ok(Some(header))
    }

    /// The content of the current entry.
    pub fn content(&mut self) -> Content<'_, R> {
        Content { reader: self }
    }
}

pub struct Content<'a, R: Read> {
    reader: &'a mut Reader<R>,
}

impl<R: Read> Read for Content<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let max = usize::try_from(self.reader.left).unwrap_or(usize::MAX).min(buf.len());
        if max == 0 {
            return Ok(0);
        }
        let read = self.reader.input.read(&mut buf[..max])?;
        if read == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        self.reader.left -= read as u64;
        Ok(read)
    }
}

fn read_error(e: std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::UnexpectedEof {
        "It ends too soon".to_string()
    } else {
        format!("Cannot read it: {e}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<u8> {
        let mut writer = Writer::new(Vec::new());
        writer.entry(None, "a", 3, &mut &b"one"[..]).unwrap();
        writer.entry(Some("uno"), "b", 0, &mut &b""[..]).unwrap();
        writer.finish().unwrap()
    }

    fn read_all(bytes: &[u8]) -> Result<Vec<(Header, Vec<u8>)>, String> {
        let mut reader = Reader::new(bytes);
        let mut all = Vec::new();
        while let Some(header) = reader.next_entry()? {
            let mut content = Vec::new();
            reader.content().read_to_end(&mut content).map_err(|e| e.to_string())?;
            all.push((header, content));
        }
        Ok(all)
    }

    #[test]
    fn entries_come_back_as_written() {
        let all = read_all(&sample()).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0], (Header { station: None, name: "a".into(), size: 3 }, b"one".to_vec()));
        assert_eq!(all[1].0.station.as_deref(), Some("uno"));
    }

    #[test]
    fn every_cut_and_anything_after_the_end_is_an_error() {
        let bytes = sample();
        for cut in 0..bytes.len() {
            assert!(read_all(&bytes[..cut]).is_err(), "cut at {cut}");
        }
        let mut longer = bytes;
        longer.push(0);
        assert!(read_all(&longer).is_err());
    }

    #[test]
    fn bad_headers_are_refused() {
        assert!(read_all(&u32::MAX.to_be_bytes()).is_err());
        for text in ["{}", r#"{"station":null,"name":"end","size":7}"#, r#"{"station":null,"name":"a","size":-1}"#, "x"] {
            let mut bytes = (text.len() as u32).to_be_bytes().to_vec();
            bytes.extend_from_slice(text.as_bytes());
            assert!(read_all(&bytes).is_err(), "{text}");
        }
    }

    #[test]
    fn an_entry_must_be_read_whole_and_have_its_size() {
        let bytes = sample();
        let mut reader = Reader::new(bytes.as_slice());
        reader.next_entry().unwrap();
        assert!(reader.next_entry().is_err());
        assert!(Writer::new(Vec::new()).entry(None, "a", 4, &mut &b"one"[..]).is_err());
    }
}
