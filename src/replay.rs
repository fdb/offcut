//! A simulated machine that answers from a recorded session.
//!
//! Status answers follow the recorded time since the last command, so a runner
//! that sends a command too soon meets a machine that is not ready. The machine
//! records a difference when a command differs from the recorded one, and an
//! early command when a status change that preceded it in the recording had not
//! happened yet.

use crate::command::{MACHINE_STATUS, MOVE, PANEL_STATUS};
use crate::crypto::{Cipher, Profile, FINALISE};
use crate::frame::{self, Reply, FAULT};
use crate::link::Link;
use crate::status::{Feed, Machine, Panel};
use crate::trace::{is_poll, Exchange};
use anyhow::{bail, ensure, Result};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

const AUX2: [u8; 32] = [0x22; 32];
const SESSION: [u8; 32] = [0x33; 32];
/// Path coordinates may differ by this many inches (0.25 micrometres).
const TOLERANCE: f32 = 1e-5;

#[derive(Debug, Clone, PartialEq)]
pub struct Difference {
    pub step: usize,
    pub recorded: Vec<u8>,
    pub sent: Vec<u8>,
}

#[derive(Debug, Default, Clone)]
pub struct Score {
    pub commands: usize,
    pub matched: usize,
    pub differences: Vec<Difference>,
    pub early: Vec<Vec<u8>>,
    /// Largest coordinate error over all path records.
    pub worst_path_error: f32,
}

struct Step {
    exchange: Exchange,
    /// Status changes after this command: time since its reply, and the reply.
    after: Vec<(u64, u8, Vec<u8>)>,
}

pub struct SimulatedMachine {
    steps: Vec<Step>,
    next: usize,
    now: u64,
    since: u64,
    status: HashMap<u8, Vec<u8>>,
    session: Option<Cipher>,
    input: Vec<u8>,
    output: VecDeque<u8>,
    /// Raised when the recording shows that the person cancelled the job.
    pub stop: Arc<AtomicBool>,
    /// Answer motion with a fault when no mat is loaded, as the real one does.
    pub guard_motion: bool,
    pub score: Score,
}

impl SimulatedMachine {
    pub fn new(trace: &[Exchange]) -> Self {
        let mut steps: Vec<Step> = Vec::new();
        for e in trace {
            match steps.last_mut() {
                Some(step) if e.is_poll() => {
                    let sent = step.exchange.ms + step.exchange.latency_ms;
                    let at = (e.ms + e.latency_ms).saturating_sub(sent);
                    step.after.push((at, e.command[0], e.reply.clone()));
                }
                _ => steps.push(Step {
                    exchange: e.clone(),
                    after: vec![],
                }),
            }
        }
        let score = Score {
            commands: steps.len(),
            ..Score::default()
        };
        Self {
            steps,
            next: 0,
            now: 0,
            since: 0,
            status: HashMap::new(),
            session: None,
            input: vec![],
            output: VecDeque::new(),
            stop: Arc::default(),
            guard_motion: true,
            score,
        }
    }

    pub fn profile() -> Profile {
        Profile {
            port: "simulated".into(),
            aux2: AUX2,
        }
    }

    /// The recording ends here. Captures often stop before the session closed.
    pub fn at_end(&self) -> bool {
        self.next == self.steps.len()
    }

    fn receive(&mut self) -> Result<()> {
        while self.input.len() >= 2 {
            let (encrypted, len) = frame::parse_header([self.input[0], self.input[1]]);
            if self.input.len() < 2 + len {
                break;
            }
            let payload: Vec<u8> = self.input.drain(..2 + len).skip(2).collect();
            match (encrypted, &self.session) {
                (false, None) => self.plain(payload)?,
                (true, Some(cipher)) => {
                    let body = frame::unpad_host(&cipher.clone().decrypt(&payload))?;
                    self.encrypted(body)?;
                }
                _ => bail!("frame does not fit the state of the session"),
            }
        }
        Ok(())
    }

    fn plain(&mut self, body: Vec<u8>) -> Result<()> {
        let mut reply = self.command(&body)?.reply;
        if body[0] == FINALISE {
            (reply, self.session) = accept_session(&body)?;
        }
        self.output.extend(frame::header(false, reply.len()));
        self.output.extend(reply);
        Ok(())
    }

    fn encrypted(&mut self, body: Vec<u8>) -> Result<()> {
        let reply = if is_poll(&body) {
            self.now += 1;
            Reply {
                body: self.poll(body[0]),
            }
        } else if body[0] == MOVE && self.guard_motion && !self.state().1.loaded() {
            Reply {
                body: vec![FAULT, MOVE, 0x05, 0x09, 0xff, 0x3c, 0x20, 0x00],
            }
        } else {
            let e = self.command(&body)?;
            Reply { body: e.reply }
        };
        let payload = self.session.as_ref().unwrap().encrypt(&reply.to_plain());
        self.output.extend(frame::header(true, payload.len()));
        self.output.extend(payload);
        Ok(())
    }

    fn poll(&mut self, op: u8) -> Vec<u8> {
        self.raise_stop();
        let elapsed = self.now - self.since;
        let recorded: Vec<_> = self.current().iter().filter(|(_, o, _)| *o == op).collect();
        // Before the first recorded poll the true state is unknown; use that poll.
        let due = recorded
            .iter()
            .rev()
            .find(|(at, _, _)| *at <= elapsed)
            .or(recorded.first());
        if let Some((_, _, reply)) = due {
            let reply = reply.clone();
            self.status.insert(op, reply);
        }
        let empty = if op == MACHINE_STATUS {
            vec![op, 0x68, 0, 0, 0, 0, 0, 0, 0]
        } else {
            vec![op, 0, 0, 0, 0, 0]
        };
        self.status.get(&op).cloned().unwrap_or(empty)
    }

    fn current(&self) -> &[(u64, u8, Vec<u8>)] {
        self.next
            .checked_sub(1)
            .map_or(&[], |i| &self.steps[i].after)
    }

    /// The person cancelled if the recording closes the session where a mat or
    /// a button press was awaited.
    fn raise_stop(&mut self) {
        let Some(next) = self.steps.get(self.next) else {
            return;
        };
        let waiting =
            self.next > 0 && self.steps[self.next - 1].exchange.command == [0x78, 0x02, 0x08, 0x00];
        let end = self.current().last().map_or(0, |(at, _, _)| *at);
        if waiting && next.exchange.command == [0x68, 0xff] && self.now - self.since > end {
            self.stop.store(true, Ordering::Relaxed);
        }
    }

    /// The parts of the status a host has to wait for.
    fn state(&self) -> (bool, Machine, u8) {
        let get = |op| self.status.get(&op).cloned().unwrap_or_default();
        (
            Feed::parse(&get(crate::command::FEED))
                .unwrap_or_default()
                .moving,
            Machine::parse(&get(MACHINE_STATUS)).unwrap_or_default(),
            Panel::parse(&get(PANEL_STATUS))
                .unwrap_or_default()
                .strokes_left,
        )
    }

    fn command(&mut self, body: &[u8]) -> Result<Exchange> {
        ensure!(self.next < self.steps.len(), "the recording ends here");
        let previous = self
            .next
            .checked_sub(1)
            .map(|i| self.steps[i].exchange.command.clone());
        // Path frames are streamed without waiting for a status.
        let streaming = body[0] == MOVE && body.len() > 19;
        if self.session.is_some() && previous.is_some() && !streaming {
            let elapsed = self.now - self.since;
            for op in [MACHINE_STATUS, PANEL_STATUS, crate::command::FEED] {
                if self.current().iter().any(|(_, o, _)| *o == op) {
                    self.poll(op);
                }
            }
            let seen = self.state();
            for (_, op, reply) in self.current().to_vec() {
                self.status.insert(op, reply);
            }
            if seen != self.state() && self.current().iter().any(|(at, _, _)| *at > elapsed) {
                self.score.early.push(body.to_vec());
            }
        } else {
            for (_, op, reply) in self.current().to_vec() {
                self.status.insert(op, reply);
            }
        }
        let e = self.steps[self.next].exchange.clone();
        let (same, error) = compare(&e.command, body);
        self.score.worst_path_error = self.score.worst_path_error.max(error);
        if same {
            self.score.matched += 1;
        } else {
            self.score.differences.push(Difference {
                step: self.next,
                recorded: e.command.clone(),
                sent: body.to_vec(),
            });
            ensure!(
                e.command.first() == body.first(),
                "command {} differs from the recording",
                self.next
            );
        }
        self.next += 1;
        self.now += e.latency_ms.max(1);
        self.since = self.now;
        Ok(e)
    }
}

/// Checks that a session request has the recorded form. Returns
/// the reply and the cipher of the session.
pub(crate) fn accept_session(request: &[u8]) -> Result<(Vec<u8>, Option<Cipher>)> {
    ensure!(
        request.len() == 49 && (2..=13).contains(&request[1]),
        "the session request does not have the recorded form"
    );
    let mut plain = [0x5a; 48];
    plain[0] = 12;
    plain[12..44].copy_from_slice(&SESSION);
    let reply = Cipher::new(&AUX2).encrypt(&plain);
    Ok((reply, Some(Cipher::new(&SESSION))))
}

/// The two random fields compare by length. Path coordinates have a tolerance.
fn compare(recorded: &[u8], sent: &[u8]) -> (bool, f32) {
    if recorded.first() != sent.first() || recorded.len() != sent.len() {
        return (false, 0.0);
    }
    if matches!(recorded[0], 0xcf | FINALISE) {
        return (true, 0.0);
    }
    match (
        crate::command::parse_records(recorded),
        crate::command::parse_records(sent),
    ) {
        (Some(a), Some(b)) => {
            let error = a.iter().zip(&b).fold(0f32, |worst, (a, b)| {
                worst
                    .max((a.at.x - b.at.x).abs())
                    .max((a.at.y - b.at.y).abs())
            });
            (
                error <= TOLERANCE && a.iter().zip(&b).all(|(a, b)| a.flag == b.flag),
                error,
            )
        }
        _ => (recorded == sent, 0.0),
    }
}

impl Link for SimulatedMachine {
    fn write(&mut self, bytes: &[u8]) -> Result<()> {
        self.input.extend(bytes);
        self.receive()
    }

    fn read_exact(&mut self, out: &mut [u8], _: Duration) -> Result<()> {
        ensure!(
            self.output.len() >= out.len(),
            "the simulated machine has nothing to say"
        );
        out.iter_mut()
            .for_each(|b| *b = self.output.pop_front().unwrap());
        Ok(())
    }

    fn now(&self) -> Duration {
        Duration::from_millis(self.now)
    }

    fn sleep(&mut self, time: Duration) {
        self.now += time.as_millis() as u64;
    }
}
