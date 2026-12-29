//! Wire framing. Every frame starts with a big-endian u16 whose top bit means
//! "encrypted" and whose other bits are the payload length:
//!
//! ```text
//! 00 LL  body                      plaintext
//! 80 10  16 bytes of ciphertext    encrypted, 0x010 bytes
//! 82 00  512 bytes of ciphertext   encrypted, 0x200 bytes
//! ```
//!
//! An encrypted host payload decrypts to `len:u16be body zeros checksum`. An
//! encrypted device payload decrypts to `len:u16le body random checksum`.

use anyhow::{bail, ensure, Result};

pub const ENCRYPTED: u16 = 0x8000;
/// Largest payload seen on the wire (the path frames).
pub const MAX_PAYLOAD: usize = 512;
/// Result code of a refused command. No query has this opcode.
pub const FAULT: u8 = 0x01;

pub fn checksum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0, |sum, b| sum.wrapping_add(*b))
}

pub fn header(encrypted: bool, len: usize) -> [u8; 2] {
    let flag = if encrypted { ENCRYPTED } else { 0 };
    (flag | len as u16).to_be_bytes()
}

pub fn parse_header(bytes: [u8; 2]) -> (bool, usize) {
    let word = u16::from_be_bytes(bytes);
    (word & ENCRYPTED != 0, (word & !ENCRYPTED) as usize)
}

/// Pads to the next multiple of 16 and always leaves room for the checksum.
pub fn pad_host(body: &[u8]) -> Result<Vec<u8>> {
    let used = 2 + body.len();
    let total = (used / 16 + 1) * 16;
    ensure!(
        total <= MAX_PAYLOAD,
        "command of {} bytes does not fit in one frame",
        body.len()
    );
    let mut out = Vec::with_capacity(total);
    out.extend((body.len() as u16).to_be_bytes());
    out.extend(body);
    out.resize(total - 1, 0);
    out.push(checksum(&out));
    Ok(out)
}

pub fn unpad_host(plain: &[u8]) -> Result<Vec<u8>> {
    verify(plain)?;
    let len = u16::from_be_bytes([plain[0], plain[1]]) as usize;
    ensure!(
        2 + len < plain.len(),
        "command length {len} exceeds its frame"
    );
    Ok(plain[2..2 + len].to_vec())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    /// A query echoes its opcode. Other commands answer
    /// `result:u8 opcode state:u8 detail:u8 ff`.
    pub body: Vec<u8>,
}

impl Reply {
    pub fn parse(plain: &[u8]) -> Result<Self> {
        verify(plain)?;
        let len = u16::from_le_bytes([plain[0], plain[1]]) as usize;
        ensure!(
            2 + len < plain.len(),
            "reply length {len} exceeds its frame"
        );
        Ok(Self {
            body: plain[2..2 + len].to_vec(),
        })
    }

    pub fn is_fault(&self) -> bool {
        self.body.first() == Some(&FAULT)
    }

    pub fn to_plain(&self) -> Vec<u8> {
        let total = ((2 + self.body.len()) / 16 + 1) * 16;
        let mut out = (self.body.len() as u16).to_le_bytes().to_vec();
        out.extend(&self.body);
        out.resize(total - 1, 0);
        out.push(checksum(&out));
        out
    }
}

fn verify(plain: &[u8]) -> Result<()> {
    if plain.len() < 16 || !plain.len().is_multiple_of(16) {
        bail!(
            "decrypted payload has {} bytes, which is not a whole number of blocks",
            plain.len()
        );
    }
    let (last, rest) = plain.split_last().unwrap();
    ensure!(
        checksum(rest) == *last,
        "checksum mismatch: wrong key or damaged data"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_and_path_frames_share_one_header() {
        assert_eq!(header(true, 16), [0x80, 0x10]);
        assert_eq!(header(true, 512), [0x82, 0x00]);
        assert_eq!(parse_header([0x82, 0x00]), (true, 512));
        assert_eq!(parse_header([0x00, 0x31]), (false, 49));
    }

    #[test]
    fn padding_always_leaves_room_for_the_checksum() {
        for (body, total) in [(1, 16), (13, 16), (14, 32), (20, 32), (46, 64), (505, 512)] {
            let body = vec![0x60; body];
            let padded = pad_host(&body).unwrap();
            assert_eq!(padded.len(), total);
            assert_eq!(unpad_host(&padded).unwrap(), body);
        }
        assert!(pad_host(&[0; 510]).is_err());
    }

    /// A reply from a real machine to a move without a mat, and
    /// the answer to the same command in capture 20260424-002128.
    #[test]
    fn the_logged_fault_is_recognised() {
        let reply = |hex| Reply::parse(&hex::decode(hex).unwrap()).unwrap();
        assert!(reply("080001430509ff3c200041a76040fb38").is_fault());
        assert!(!reply("05000043c401ff7e81df025bcba79b54").is_fault());
    }

    #[test]
    fn a_damaged_reply_is_refused() {
        let mut plain = Reply {
            body: vec![0x71, 0x0f],
        }
        .to_plain();
        assert!(Reply::parse(&plain).is_ok());
        plain[5] ^= 1;
        assert!(Reply::parse(&plain).is_err());
    }
}
