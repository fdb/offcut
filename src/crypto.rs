//! Session setup and AES-256-ECB.

use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use aes::{Aes256, Block};
use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use std::path::Path;

pub const FINALISE: u8 = 0xc7;

/// How to reach a machine: its port, and the key of its model. The file lives
/// outside the repository.
#[derive(Clone)]
pub struct Profile {
    pub port: String,
    pub aux2: [u8; 32],
}

#[derive(Deserialize)]
struct ProfileFile {
    port: String,
    aux2: String,
}

impl Profile {
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("no device profile at {}", path.display()))?;
        let file: ProfileFile = toml::from_str(&text).context("the device profile is not valid")?;
        Ok(Self {
            port: file.port,
            aux2: parse_key(&file.aux2)?,
        })
    }
}

/// Reads a model key as people copy it: spaces, line breaks, `:`, `-`, `,` and `0x`
/// between the digits do not matter.
pub fn parse_key(text: &str) -> Result<[u8; 32]> {
    let digits: String = text
        .split(|c: char| c.is_whitespace() || ":-,".contains(c))
        .map(|part| part.trim_start_matches("0x"))
        .collect();
    ensure!(!digits.is_empty(), "the model key is empty");
    ensure!(
        digits.chars().all(|c| c.is_ascii_hexdigit()),
        "a model key has only the characters 0 to 9 and a to f"
    );
    let mut out = [0; 32];
    hex::decode_to_slice(&digits, &mut out).map_err(|_| {
        anyhow::anyhow!(
            "a model key has 64 characters, but this has {}",
            digits.len()
        )
    })?;
    Ok(out)
}

#[derive(Clone)]
pub struct Cipher(Aes256);

impl Cipher {
    pub fn new(key: &[u8; 32]) -> Self {
        Self(Aes256::new(key.into()))
    }

    pub fn encrypt(&self, data: &[u8]) -> Vec<u8> {
        self.blocks(data, |block| self.0.encrypt_block(block))
    }

    pub fn decrypt(&self, data: &[u8]) -> Vec<u8> {
        self.blocks(data, |block| self.0.decrypt_block(block))
    }

    fn blocks(&self, data: &[u8], f: impl Fn(&mut Block)) -> Vec<u8> {
        assert_eq!(data.len() % 16, 0);
        let mut out = data.to_vec();
        out.chunks_exact_mut(16)
            .for_each(|chunk| f(Block::from_mut_slice(chunk)));
        out
    }
}

/// Asks for a session key: `c7`, a number from 2 to 13, and random filler, as
/// in the recordings.
pub fn finalise() -> Result<[u8; 49]> {
    let mut body = [0; 49];
    getrandom::fill(&mut body).map_err(|e| anyhow::anyhow!("no random numbers: {e}"))?;
    body[0] = FINALISE;
    body[1] = body[1] % 12 + 2;
    Ok(body)
}

/// The reply decrypts to `n:u8 filler[n-1] key[32] filler`.
pub fn session_key(aux2: &[u8; 32], reply: &[u8]) -> Result<[u8; 32]> {
    ensure!(
        reply.len() == 48,
        "session reply has {} bytes, expected 48",
        reply.len()
    );
    let plain = Cipher::new(aux2).decrypt(reply);
    let start = plain[0] as usize;
    ensure!(
        (1..=16).contains(&start),
        "the model key does not fit this machine"
    );
    Ok(plain[start..start + 32].try_into().unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn a_key_can_be_pasted_the_way_people_copy_it() {
        let plain = "00ff".repeat(16);
        let spaced = "0x00, 0xFF, ".repeat(16);
        let colons = vec!["00:ff"; 16].join(":");
        for text in [&plain, &spaced, &colons, &format!(" {plain}\n")] {
            assert_eq!(parse_key(text).unwrap(), [0x00, 0xff].repeat(16)[..]);
        }
        for (text, why) in [("", "empty"), ("00ff", "4"), ("zz", "0 to 9")] {
            let error = parse_key(text).unwrap_err().to_string();
            assert!(error.contains(why), "{error}");
        }
    }

    #[test]
    fn finalise_has_the_recorded_form() {
        let bodies: Vec<_> = (0..1000).map(|_| finalise().unwrap()).collect();
        assert!(bodies.iter().all(|b| b[0] == FINALISE));
        let numbers: BTreeSet<u8> = bodies.iter().map(|b| b[1]).collect();
        assert_eq!(numbers, (2..=13).collect());
        assert_ne!(bodies[0][2..], bodies[1][2..]);
    }

    #[test]
    fn a_profile_that_still_has_a_public_key_loads() {
        let key = "22".repeat(32);
        let text = format!("port = \"p\"\naux2 = \"{key}\"\npublic_key = \"{key}\"\n");
        assert!(toml::from_str::<ProfileFile>(&text).is_ok());
    }

    #[test]
    fn session_key_refuses_a_foreign_profile() {
        let mut plain = [0u8; 48];
        plain[0] = 17;
        let reply = Cipher::new(&[1; 32]).encrypt(&plain);
        assert!(session_key(&[1; 32], &reply).is_err());
        assert!(session_key(&[1; 32], &reply[..32]).is_err());
    }
}
