//! Decrypted sessions as text, one exchange per line:
//! `ms P|E command latency_ms reply`. A status poll is dropped if it repeats the answer of an
//! earlier poll since the last command. The first poll after a command stays,
//! because it shows that nothing had changed yet. The session key and the
//! 48-byte session reply are left out.

use crate::command::{feed_status, machine_status, panel_status};
use anyhow::{Context, Result};

#[derive(Debug, Clone, PartialEq)]
pub struct Exchange {
    pub ms: u64,
    pub encrypted: bool,
    pub command: Vec<u8>,
    pub latency_ms: u64,
    pub reply: Vec<u8>,
}

impl Exchange {
    pub fn is_poll(&self) -> bool {
        self.encrypted && is_poll(&self.command)
    }
}

pub fn is_poll(command: &[u8]) -> bool {
    command == machine_status() || command == panel_status() || command == feed_status()
}

pub fn read(text: &str) -> Result<Vec<Exchange>> {
    let line = |line: &str| -> Option<Exchange> {
        let f: Vec<_> = line.split(' ').collect();
        let encrypted = *f.get(1)? == "E";
        let reply = if *f.get(4)? == "-" {
            vec![]
        } else {
            hex::decode(f[4]).ok()?
        };
        Some(Exchange {
            ms: f[0].parse().ok()?,
            encrypted,
            command: hex::decode(f[2]).ok()?,
            latency_ms: f[3].parse().ok()?,
            reply,
        })
    };
    text.lines()
        .enumerate()
        .map(|(i, l)| line(l).with_context(|| format!("bad trace line {}", i + 1)))
        .collect()
}
