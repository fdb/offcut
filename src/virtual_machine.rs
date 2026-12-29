//! A made-up machine that accepts any drawing, for work without a machine.
//!
//! It speaks the real wire format. Its answers follow the status bits in
//! `docs/protocol.md`; its timing is an estimate from one capture. It is not
//! evidence for how a real machine behaves: `replay.rs` checks that.

use crate::command::{parse_records, END, FEED, MACHINE_STATUS, MOVE, PANEL_STATUS};
use crate::crypto::{Cipher, Profile, FINALISE};
use crate::frame::{self, Reply, FAULT};
use crate::link::Link;
use crate::path::Point;
use crate::replay;
use anyhow::{bail, ensure, Result};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Inches per second, from the rectangles in capture 20260424-002128.
const SPEED: f32 = 3.5;
const LOAD_TIME: f32 = 2.2;
const FEED_TIME: f32 = 11.0;
const PROBE_TIME: f32 = 8.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Load,
    Go,
    Unload,
    /// Ends the job, as the stop on a real machine does.
    Stop,
}

/// What a person in front of the machine would see.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    pub head: Point,
    pub tool_down: bool,
    pub loaded: bool,
    pub finished: usize,
    /// The part of the current stroke that is on the material.
    pub trail: Vec<Point>,
}

enum Clock {
    Real(Instant),
    Virtual(Duration),
}

struct Motion {
    points: Vec<Point>,
    next: usize,
    draws: bool,
}

struct Machine {
    clock: Clock,
    moved_until: Duration,
    /// How much faster than a real machine it moves.
    haste: f32,
    head: Point,
    queue: VecDeque<Motion>,
    receiving: Vec<Point>,
    finished: usize,
    loaded: bool,
    loading_until: Option<Duration>,
    feeding_until: Option<Duration>,
    go: bool,
    stopped: bool,
    fault: bool,
    /// Until the first `78`, all bits of the lights byte are set.
    lights_set: bool,
}

impl Machine {
    fn now(&self) -> Duration {
        match self.clock {
            Clock::Real(start) => start.elapsed(),
            Clock::Virtual(now) => now,
        }
    }

    fn after(&self, seconds: f32) -> Duration {
        self.now() + Duration::from_secs_f32(seconds / self.haste)
    }

    /// Moves everything to where it is now.
    fn advance(&mut self) {
        let now = self.now();
        if self.loading_until.is_some_and(|t| t <= now) {
            self.loading_until = None;
            self.loaded = true;
        }
        if self.feeding_until.is_some_and(|t| t <= now) {
            self.feeding_until = None;
        }
        let mut reach = (now - self.moved_until).as_secs_f32() * SPEED * self.haste;
        self.moved_until = now;
        while let Some(motion) = self.queue.front_mut() {
            let Some(target) = motion.points.get(motion.next).copied() else {
                self.finished += usize::from(motion.draws);
                self.queue.pop_front();
                continue;
            };
            let (dx, dy) = (target.x - self.head.x, target.y - self.head.y);
            let distance = dx.hypot(dy);
            if distance > reach {
                self.head.x += dx * reach / distance;
                self.head.y += dy * reach / distance;
                return;
            }
            reach -= distance;
            self.head = target;
            motion.next += 1;
        }
    }

    fn tool_down(&self) -> bool {
        self.queue.front().is_some_and(|m| m.draws && m.next > 0)
    }

    fn poll(&self, op: u8) -> Vec<u8> {
        if op == PANEL_STATUS {
            let lights = match (self.lights_set, self.fault) {
                (false, _) => 0xff,
                (true, true) => 0xc0,
                (true, false) => 0x40,
            };
            let down = self.tool_down();
            let waiting = self.queue.iter().filter(|m| m.draws).count() - usize::from(down);
            let tool = if down { 0x02 } else { 0x03 };
            return vec![op, lights, 0x0f, 0, tool, waiting.min(255) as u8];
        }
        let idle = self.queue.is_empty() && self.loading_until.is_none();
        let activity = if idle { 0x68 } else { 0x0a } | if self.stopped { 0x04 } else { 0 };
        let flags = u8::from(self.loaded) | if self.go { 0x10 } else { 0 };
        vec![op, activity, flags, 0, 0, 0, 0, 0, 0]
    }

    /// The answer and how long it takes.
    fn command(&mut self, body: &[u8]) -> (Vec<u8>, f32) {
        let op = body[0];
        let feeds = op == FEED && body[1..].iter().any(|b| *b != 0);
        if (op == MOVE || op == 0xf0 || feeds) && !self.loaded {
            self.fault = true;
            return (vec![FAULT, op, 0x05, 0x09, 0xff], 0.0);
        }
        let time = match op {
            MACHINE_STATUS | PANEL_STATUS => return (self.poll(op), 0.0),
            0x12 | 0xa0 | 0xea => return ([body, &[0; 8]].concat(), 0.0),
            FEED if feeds => {
                self.feeding_until = Some(self.after(FEED_TIME));
                4.0
            }
            FEED => {
                let moving = u8::from(self.feeding_until.is_some());
                return (vec![op, moving, 0, 0, 0, 0], 0.0);
            }
            MOVE => {
                self.receive_path(body);
                0.0
            }
            0x78 => {
                self.lights_set = true;
                0.0
            }
            0x71 => {
                self.go = false;
                0.0
            }
            0xf0 => PROBE_TIME,
            _ => 0.0,
        };
        (vec![0, op, 0x05, 0x01, 0xff], time)
    }

    fn receive_path(&mut self, body: &[u8]) {
        if self.stopped {
            return;
        }
        for record in parse_records(body).unwrap_or_default() {
            let started = !self.receiving.is_empty();
            self.receiving.push(record.at);
            if started && record.flag == END {
                let points = std::mem::take(&mut self.receiving);
                let draws = points.iter().any(|p| *p != points[0]);
                self.queue.push_back(Motion {
                    points,
                    next: 0,
                    draws,
                });
            }
        }
    }
}

/// The buttons and the view of a virtual machine. Clones share one machine.
#[derive(Clone)]
pub struct Front(Arc<Mutex<Machine>>);

impl Front {
    fn machine(&self) -> MutexGuard<'_, Machine> {
        let mut machine = self.0.lock().unwrap_or_else(|e| e.into_inner());
        machine.advance();
        machine
    }

    /// Switches on the light that a refused command leaves on.
    pub fn break_down(&self) {
        self.machine().fault = true;
    }

    pub fn press(&self, button: Button) {
        let mut m = self.machine();
        let idle = m.queue.is_empty();
        match button {
            Button::Load if !m.loaded && m.loading_until.is_none() => {
                m.loading_until = Some(m.after(LOAD_TIME))
            }
            Button::Go if m.loaded => m.go = true,
            Button::Unload if idle => {
                m.loaded = false;
                m.stopped = false;
            }
            Button::Stop if !idle => {
                m.queue.clear();
                m.receiving.clear();
                m.stopped = true;
            }
            _ => {}
        }
    }

    pub fn view(&self) -> View {
        let m = self.machine();
        let trail = match m.queue.front() {
            Some(motion) if m.tool_down() => {
                let mut trail = motion.points[..motion.next].to_vec();
                trail.push(m.head);
                trail
            }
            _ => vec![],
        };
        View {
            head: m.head,
            tool_down: m.tool_down(),
            loaded: m.loaded,
            finished: m.finished,
            trail,
        }
    }
}

pub struct VirtualMachine {
    front: Front,
    session: Option<Cipher>,
    input: Vec<u8>,
    output: VecDeque<u8>,
    ready: Duration,
}

impl VirtualMachine {
    /// Moves `haste` times as fast as a real machine, in real time.
    pub fn new(haste: f32) -> Self {
        Self::with_clock(Clock::Real(Instant::now()), haste)
    }

    /// Runs on a clock that only moves when the host waits.
    pub fn without_waiting() -> Self {
        Self::with_clock(Clock::Virtual(Duration::ZERO), 1.0)
    }

    fn with_clock(clock: Clock, haste: f32) -> Self {
        let machine = Machine {
            clock,
            moved_until: Duration::ZERO,
            haste,
            head: Point { x: 0.0, y: 0.0 },
            queue: VecDeque::new(),
            receiving: vec![],
            finished: 0,
            loaded: false,
            loading_until: None,
            feeding_until: None,
            go: false,
            stopped: false,
            fault: false,
            lights_set: false,
        };
        Self {
            front: Front(Arc::new(Mutex::new(machine))),
            session: None,
            input: vec![],
            output: VecDeque::new(),
            ready: Duration::ZERO,
        }
    }

    pub fn profile() -> Profile {
        replay::SimulatedMachine::profile()
    }

    pub fn front(&self) -> Front {
        self.front.clone()
    }

    fn answer(&mut self, encrypted: bool, payload: &[u8]) -> Result<()> {
        if !encrypted {
            ensure!(!payload.is_empty(), "empty command");
            let reply = if payload[0] == FINALISE {
                let (reply, session) = replay::accept_session(payload)?;
                self.session = session;
                reply
            } else {
                [payload, &[0; 8]].concat()
            };
            self.output.extend(frame::header(false, reply.len()));
            self.output.extend(reply);
            return Ok(());
        }
        let Some(cipher) = &self.session else {
            bail!("encrypted command outside a session");
        };
        let body = frame::unpad_host(&cipher.decrypt(payload))?;
        ensure!(!body.is_empty(), "empty command");
        let mut machine = self.front.machine();
        let (body, seconds) = machine.command(&body);
        self.ready = machine.after(seconds);
        let payload = cipher.encrypt(&Reply { body }.to_plain());
        self.output.extend(frame::header(true, payload.len()));
        self.output.extend(payload);
        Ok(())
    }
}

impl Link for VirtualMachine {
    fn write(&mut self, bytes: &[u8]) -> Result<()> {
        self.input.extend(bytes);
        while self.input.len() >= 2 {
            let (encrypted, len) = frame::parse_header([self.input[0], self.input[1]]);
            if self.input.len() < 2 + len {
                break;
            }
            let payload: Vec<u8> = self.input.drain(..2 + len).skip(2).collect();
            self.answer(encrypted, &payload)?;
        }
        Ok(())
    }

    fn read_exact(&mut self, out: &mut [u8], _: Duration) -> Result<()> {
        self.pass(self.ready.saturating_sub(self.now()));
        ensure!(self.output.len() >= out.len(), "nothing to read");
        out.iter_mut()
            .for_each(|b| *b = self.output.pop_front().unwrap());
        Ok(())
    }

    fn now(&self) -> Duration {
        self.front.machine().now()
    }

    /// The driver waits for the machine, so its waits are shorter too.
    fn sleep(&mut self, time: Duration) {
        let haste = self.front.machine().haste;
        self.pass(time.div_f32(haste));
    }
}

impl VirtualMachine {
    fn pass(&mut self, time: Duration) {
        let mut machine = self.front.machine();
        if let Clock::Virtual(now) = &mut machine.clock {
            *now += time;
        } else {
            drop(machine);
            std::thread::sleep(time);
        }
    }
}
