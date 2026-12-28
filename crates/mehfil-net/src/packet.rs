//! Wire format of one mesh packet: a 16-byte header, then the payload.
//!
//! ```text
//! 0      2    3     4          12      16
//! | "MF" | v1 | kind | sender u64 | seq u32 | payload...
//! ```

use crate::PeerId;

pub const MAGIC: [u8; 2] = *b"MF";
pub const VERSION: u8 = 1;
pub const HEADER: usize = 16;
pub const MAX_PACKET: usize = 1200;

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Kind {
    /// Discovery advert, sent to the multicast group.
    Beacon = 1,
    /// Per-path latency probe; payload is the sender's timestamp in µs.
    Ping = 2,
    /// Echo of a ping's payload, on the same path.
    Pong = 3,
    /// Application data; payload is `channel u8` then bytes. De-duplicated by seq.
    Data = 4,
}

impl Kind {
    fn from_u8(v: u8) -> Option<Self> {
        Some(match v {
            1 => Self::Beacon,
            2 => Self::Ping,
            3 => Self::Pong,
            4 => Self::Data,
            _ => return None,
        })
    }
}

pub struct Header {
    pub kind: Kind,
    pub sender: PeerId,
    pub seq: u32,
}

pub fn encode(buf: &mut Vec<u8>, kind: Kind, sender: PeerId, seq: u32, payload: &[&[u8]]) {
    buf.clear();
    buf.extend_from_slice(&MAGIC);
    buf.push(VERSION);
    buf.push(kind as u8);
    buf.extend_from_slice(&sender.0.to_le_bytes());
    buf.extend_from_slice(&seq.to_le_bytes());
    for p in payload {
        buf.extend_from_slice(p);
    }
}

pub fn decode(buf: &[u8]) -> Option<(Header, &[u8])> {
    if buf.len() < HEADER || buf[0..2] != MAGIC || buf[2] != VERSION {
        return None;
    }
    let kind = Kind::from_u8(buf[3])?;
    let sender = PeerId(u64::from_le_bytes(buf[4..12].try_into().ok()?));
    let seq = u32::from_le_bytes(buf[12..16].try_into().ok()?);
    Some((Header { kind, sender, seq }, &buf[HEADER..]))
}

/// Sliding-window duplicate filter over 32-bit sequence numbers.
#[derive(Default)]
pub struct Dedupe {
    top: Option<u32>,
    /// Bit `n` set: `top - n` has been seen.
    window: u128,
}

impl Dedupe {
    /// Returns true the first time `seq` is seen (within a 128-packet window).
    pub fn accept(&mut self, seq: u32) -> bool {
        let Some(top) = self.top else {
            self.top = Some(seq);
            self.window = 1;
            return true;
        };
        let ahead = seq.wrapping_sub(top) as i32;
        if ahead > 0 {
            self.window = if ahead >= 128 {
                0
            } else {
                self.window << ahead
            };
            self.window |= 1;
            self.top = Some(seq);
            true
        } else {
            let back = (-ahead) as u32;
            if back >= 128 {
                return false;
            }
            let bit = 1u128 << back;
            if self.window & bit != 0 {
                false
            } else {
                self.window |= bit;
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let mut buf = Vec::new();
        encode(&mut buf, Kind::Data, PeerId(42), 7, &[&[1], b"hi"]);
        let (h, p) = decode(&buf).unwrap();
        assert_eq!(h.kind, Kind::Data);
        assert_eq!(h.sender, PeerId(42));
        assert_eq!(h.seq, 7);
        assert_eq!(p, &[1, b'h', b'i']);
    }

    #[test]
    fn dedupe() {
        let mut d = Dedupe::default();
        assert!(d.accept(10));
        assert!(!d.accept(10));
        assert!(d.accept(12));
        assert!(d.accept(11));
        assert!(!d.accept(11));
        assert!(!d.accept(12));
        assert!(d.accept(500));
        assert!(!d.accept(12));
        assert!(d.accept(499));
    }
}
