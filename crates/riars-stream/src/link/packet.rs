//! Sealed UDP packets. Whatever arrives is hostile until its tag checks out: nothing
//! about it is believed, nor any state changed, before that.

use chacha20poly1305::aead::{AeadInOut, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Nonce, Tag};

pub const VERSION: u8 = 1;
/// Version, kind, session and number: also the associated data of the AEAD.
pub const HEADER: usize = 18;
pub const TAG: usize = 16;
/// Small enough never to be fragmented.
pub const MAX_PACKET: usize = 1200;
/// The most a packet can carry.
pub const MAX_PAYLOAD: usize = MAX_PACKET - HEADER - TAG;
/// Packets older than the newest by this many are refused, as are repeated ones.
const WINDOW: u64 = 64;

pub type Session = [u8; 8];
pub type Key = [u8; 32];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Audio,
    /// Nothing to say, but the sender is still there (and where it is now).
    Alive,
    /// The sender leaves: the session is over.
    End,
}

impl Kind {
    fn byte(self) -> u8 {
        match self {
            Kind::Audio => 0,
            Kind::Alive => 1,
            Kind::End => 2,
        }
    }

    fn from_byte(byte: u8) -> Option<Self> {
        match byte {
            0 => Some(Kind::Audio),
            1 => Some(Kind::Alive),
            2 => Some(Kind::End),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// Too short or too long, another version or an unknown kind.
    Malformed,
    /// Another session.
    Stranger,
    /// Seen already, or too old. Only said of packets that are genuine.
    Replayed,
    /// The tag does not check out.
    Forged,
    /// The sender has used up its numbers. Never in practice.
    Exhausted,
}

/// The session a packet claims, to find its `Opener`. Nothing is checked yet.
pub fn session_of(packet: &[u8]) -> Option<Session> {
    packet.get(2..10).and_then(|s| s.try_into().ok())
}

fn nonce(number: u64) -> Nonce {
    let mut nonce = [0u8; 12];
    nonce[4..].copy_from_slice(&number.to_be_bytes());
    Nonce::from(nonce)
}

/// Seals the packets of one direction. Each key has one `Sealer`, so no number is used
/// twice with it.
pub struct Sealer {
    cipher: ChaCha20Poly1305,
    session: Session,
    next: u64,
}

impl Sealer {
    pub fn new(key: &Key, session: Session) -> Self {
        Self { cipher: ChaCha20Poly1305::new(key.into()), session, next: 0 }
    }

    /// Writes the packet for `payload` into `out` (cleared first) and returns its number.
    pub fn seal(&mut self, kind: Kind, payload: &[u8], out: &mut Vec<u8>) -> Result<u64, Refused> {
        if payload.len() > MAX_PAYLOAD {
            return Err(Refused::Malformed);
        }
        let number = self.next;
        self.next = number.checked_add(1).ok_or(Refused::Exhausted)?;
        out.clear();
        out.push(VERSION);
        out.push(kind.byte());
        out.extend_from_slice(&self.session);
        out.extend_from_slice(&number.to_be_bytes());
        out.extend_from_slice(payload);
        let (header, body) = out.split_at_mut(HEADER);
        let tag = self.cipher.encrypt_inout_detached(&nonce(number), header, body.into()).map_err(|_| Refused::Malformed)?;
        out.extend_from_slice(&tag);
        Ok(number)
    }
}

/// What an opened packet holds.
#[derive(Debug, PartialEq, Eq)]
pub struct Opened<'a> {
    pub kind: Kind,
    pub number: u64,
    /// Newer than every packet before it. Only such a packet may move where the peer is
    /// (a network change), so an old one sent again from elsewhere cannot.
    pub newest: bool,
    pub payload: &'a [u8],
}

/// Opens the packets of one direction and refuses replays.
pub struct Opener {
    cipher: ChaCha20Poly1305,
    session: Session,
    /// The highest number opened, and which of the `WINDOW` below it were (bit n = top - n).
    top: Option<u64>,
    seen: u64,
}

impl Opener {
    pub fn new(key: &Key, session: Session) -> Self {
        Self { cipher: ChaCha20Poly1305::new(key.into()), session, top: None, seen: 0 }
    }

    /// Decrypts `packet` in place. On error nothing has changed.
    pub fn open<'a>(&mut self, packet: &'a mut [u8]) -> Result<Opened<'a>, Refused> {
        if packet.len() < HEADER + TAG || packet.len() > MAX_PACKET || packet[0] != VERSION {
            return Err(Refused::Malformed);
        }
        let kind = Kind::from_byte(packet[1]).ok_or(Refused::Malformed)?;
        if packet[2..10] != self.session {
            return Err(Refused::Stranger);
        }
        let number = u64::from_be_bytes(packet[10..18].try_into().map_err(|_| Refused::Malformed)?);
        let (header, rest) = packet.split_at_mut(HEADER);
        let (body, tag) = rest.split_at_mut(rest.len() - TAG);
        let tag = Tag::try_from(&*tag).map_err(|_| Refused::Malformed)?;
        self.cipher.decrypt_inout_detached(&nonce(number), header, (&mut *body).into(), &tag).map_err(|_| Refused::Forged)?;
        // Only now: whoever cannot seal a packet learns nothing about the window.
        if !self.fresh(number) {
            return Err(Refused::Replayed);
        }
        let newest = self.top.is_none_or(|top| number > top);
        self.mark(number);
        Ok(Opened { kind, number, newest, payload: body })
    }

    fn fresh(&self, number: u64) -> bool {
        match self.top {
            None => true,
            Some(top) if number > top => true,
            Some(top) => {
                let back = top - number;
                back < WINDOW && self.seen & (1 << back) == 0
            }
        }
    }

    fn mark(&mut self, number: u64) {
        match self.top {
            Some(top) if number <= top => self.seen |= 1 << (top - number),
            Some(top) => {
                let ahead = number - top;
                self.seen = if ahead >= WINDOW { 1 } else { (self.seen << ahead) | 1 };
                self.top = Some(number);
            }
            None => {
                self.seen = 1;
                self.top = Some(number);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: Key = [7; 32];
    const SESSION: Session = *b"sesion01";

    fn pair() -> (Sealer, Opener) {
        (Sealer::new(&KEY, SESSION), Opener::new(&KEY, SESSION))
    }

    fn sealed(sealer: &mut Sealer, kind: Kind, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        sealer.seal(kind, payload, &mut out).unwrap();
        out
    }

    #[test]
    fn what_is_sealed_opens_once_and_is_not_readable_on_the_way() {
        let (mut sealer, mut opener) = pair();
        let mut packet = sealed(&mut sealer, Kind::Audio, b"hola estudio");
        assert_eq!(packet.len(), HEADER + 12 + TAG);
        assert_eq!(session_of(&packet), Some(SESSION));
        assert!(!packet.windows(5).any(|w| w == b"hola "), "the payload travels encrypted");
        let mut again = packet.clone();
        let opened = opener.open(&mut packet).unwrap();
        assert_eq!(opened, Opened { kind: Kind::Audio, number: 0, newest: true, payload: b"hola estudio" });
        assert_eq!(opener.open(&mut again), Err(Refused::Replayed));
        let mut alive = sealed(&mut sealer, Kind::Alive, b"");
        assert_eq!(opener.open(&mut alive).unwrap().kind, Kind::Alive);
    }

    #[test]
    fn any_change_is_refused_and_leaves_nothing_behind() {
        let (mut sealer, mut opener) = pair();
        let good = sealed(&mut sealer, Kind::Audio, b"trama");
        for i in 0..good.len() {
            let mut bad = good.clone();
            bad[i] ^= 0x01;
            let refused = opener.open(&mut bad).unwrap_err();
            let expected = match i {
                0 => Refused::Malformed,
                // Audio becomes `Alive`: a kind that exists, so only the tag tells.
                1 => Refused::Forged,
                2..=9 => Refused::Stranger,
                _ => Refused::Forged,
            };
            assert_eq!(refused, expected, "byte {i}");
        }
        // Not one of those moved the window: the real packet still opens.
        assert!(opener.open(&mut good.clone()).is_ok());
    }

    #[test]
    fn wrong_keys_sizes_and_sessions_are_refused() {
        let (mut sealer, _) = pair();
        let packet = sealed(&mut sealer, Kind::Audio, b"x");
        assert_eq!(Opener::new(&[8; 32], SESSION).open(&mut packet.clone()), Err(Refused::Forged));
        assert_eq!(Opener::new(&KEY, *b"otra-ses").open(&mut packet.clone()), Err(Refused::Stranger));
        let mut opener = Opener::new(&KEY, SESSION);
        assert_eq!(opener.open(&mut packet[..HEADER + TAG - 1].to_vec()), Err(Refused::Malformed));
        assert_eq!(opener.open(&mut vec![VERSION; MAX_PACKET + 1]), Err(Refused::Malformed));
        assert_eq!(opener.open(&mut []), Err(Refused::Malformed));
        assert_eq!(sealer.seal(Kind::Audio, &[0; MAX_PAYLOAD + 1], &mut Vec::new()), Err(Refused::Malformed));
        let mut out = Vec::new();
        sealer.seal(Kind::Audio, &[0; MAX_PAYLOAD], &mut out).unwrap();
        assert_eq!(out.len(), MAX_PACKET);
        assert!(opener.open(&mut out).is_ok());
    }

    #[test]
    fn late_packets_are_taken_once_within_the_window() {
        let (mut sealer, mut opener) = pair();
        let packets: Vec<_> = (0..200).map(|_| sealed(&mut sealer, Kind::Audio, b"p")).collect();
        assert!(opener.open(&mut packets[100].clone()).unwrap().newest);
        assert!(!opener.open(&mut packets[99].clone()).unwrap().newest, "late");
        let mut open = |n: usize| opener.open(&mut packets[n].clone()).map(|o| o.number);
        assert_eq!(open(37), Ok(37), "63 behind is still in the window");
        assert_eq!(open(36), Err(Refused::Replayed), "64 behind is not");
        assert_eq!(open(99), Err(Refused::Replayed));
        assert_eq!(open(101), Ok(101));
        assert_eq!(open(190), Ok(190), "a jump forward");
        assert_eq!(open(150), Ok(150));
        assert_eq!(open(126), Err(Refused::Replayed));
        assert_eq!(open(150), Err(Refused::Replayed));
        assert_eq!(open(191), Ok(191));
    }

    #[test]
    fn the_two_directions_do_not_open_each_other() {
        let up = [1; 32];
        let down = [2; 32];
        let mut dj = Sealer::new(&up, SESSION);
        let mut station = Sealer::new(&down, SESSION);
        let from_dj = sealed(&mut dj, Kind::Audio, b"voz");
        let from_station = sealed(&mut station, Kind::Audio, b"retorno");
        assert_eq!(Opener::new(&up, SESSION).open(&mut from_station.clone()), Err(Refused::Forged));
        assert_eq!(Opener::new(&down, SESSION).open(&mut from_dj.clone()), Err(Refused::Forged));
        assert_eq!(Opener::new(&up, SESSION).open(&mut from_dj.clone()).unwrap().payload, b"voz");
    }
}
