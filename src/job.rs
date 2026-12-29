//! The conversation of one job. The order, the waits, and the constants come
//! from capture 20260424-002128; the replay tests check them on other captures.

use crate::command as cmd;
use crate::crypto::{finalise, session_key, Cipher, Profile};
use crate::frame::{self, Reply};
use crate::link::Link;
use crate::path::{Point, Stroke, MAX_QUEUED_STROKES};
use crate::pressure::{self, Force, Tool};
use crate::status::{Feed, Machine, Panel};
use anyhow::{bail, ensure, Context, Result};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const POLL: Duration = Duration::from_millis(100);
/// `f0` answers after 8 s and `ee` after 4 s.
const REPLY_TIMEOUT: Duration = Duration::from_secs(30);
const OPERATOR_TIMEOUT: Duration = Duration::from_secs(600);
const MOTION_TIMEOUT: Duration = Duration::from_secs(60);
const DRAWING_TIMEOUT: Duration = Duration::from_secs(3600);

/// Speeds and accelerations. They are the same for nearly every material with
/// the fine-point blade.
const LOADING_MOTION: &str =
    "310f0f0f0f0f019001900190019003e8019001900190019003e803e803e807d007d009c403e803e80f140f1461a8";
const DRAWING_MOTION: &str =
    "310f0f0f0f0f019001900190019003e804b004b00190019003e807d007d007d007d009c44e204e200f140f1461a8";
const LOADING_MODE: &str = "30890000040c00000000020000";
/// The position of the tool follows.
const DRAWING_MODE: &str = "300800000d0c0000000000";
/// Bit 0 of the second byte is the holder. Bit 7 says that paths are curves, and stays off.
const PEN_HOLDER: u8 = 0x01;
/// Which table the pressure comes from.
const PEN_PRESSURES: u8 = 0x02;

pub const MAT_INCHES: f32 = 12.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Finished,
    /// We were asked to stop. Strokes that were already sent are drawn.
    Cancelled,
    /// The operator stopped the job on the machine.
    StoppedOnMachine,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    LoadMat,
    MeasureMat,
    PressGo,
    Calibrate,
    Draw,
    Unload,
}

impl Stage {
    /// What the operator has to do now, if anything.
    pub fn prompt(self) -> Option<&'static str> {
        match self {
            Stage::LoadMat => Some("Place the mat and press Load on the machine."),
            Stage::PressGo => Some("Press Go on the machine to start."),
            Stage::Unload => Some("Press Unload on the machine."),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Stage(Stage),
    /// The machine finished this many strokes.
    Finished(usize),
    Sent(Vec<u8>),
    Received(Vec<u8>),
}

pub struct Session<'a, L: Link> {
    link: &'a mut L,
    cipher: Cipher,
    stop: &'a AtomicBool,
    log: &'a mut dyn FnMut(Event),
    machine: Machine,
    panel: Panel,
    feed: Feed,
    /// A machine that was just switched on already has the fault bit, so it only
    /// means something when it comes on later. A refused command always ends the job.
    fault_at_start: bool,
    sent_strokes: usize,
    finished_strokes: usize,
}

impl<'a, L: Link> Session<'a, L> {
    pub fn connect(
        link: &'a mut L,
        profile: &Profile,
        nonce: [u8; 3],
        stop: &'a AtomicBool,
        log: &'a mut dyn FnMut(Event),
    ) -> Result<Self> {
        let mut hello = vec![vec![0xcf, nonce[0], nonce[1], nonce[2]]];
        hello.extend([
            cmd::capability(),
            vec![0x77],
            vec![0x03],
            cmd::machine_status(),
        ]);
        hello.extend([0x51, 0x52, 0x53, 0x54].map(cmd::register));
        hello.push(vec![0xb9]);
        hello.extend([0xa3, 0x9b, 0x11, 0x89].map(cmd::register));
        hello.push(b"\x3d\x00$$$GN\x00".to_vec());
        hello.extend([vec![0x0a], vec![0xa4], cmd::machine_status()]);
        hello.extend([0x65, 0x66].map(cmd::register));
        for body in hello {
            plain_exchange(link, &body, log)?;
        }
        let reply = plain_exchange(link, &finalise()?, &mut |_| {})?;
        let cipher = Cipher::new(&session_key(&profile.aux2, &reply)?);
        let mut session = Self {
            link,
            cipher,
            stop,
            log,
            machine: Machine::default(),
            panel: Panel::default(),
            feed: Feed::default(),
            fault_at_start: true,
            sent_strokes: 0,
            finished_strokes: 0,
        };
        session
            .exchange(cmd::machine_status())
            .context("the machine did not accept the session; check the model key")?;
        session.identify()?;
        session.send(cmd::panel([0x46, 0x00, 0xf0]))?;
        session.poll()?;
        session.fault_at_start = session.panel.fault();
        Ok(session)
    }

    pub fn status(&self) -> (Machine, Panel) {
        (self.machine, self.panel)
    }

    /// Loads the mat, draws the strokes, and unloads. Moves the machine.
    pub fn draw(&mut self, strokes: &[(Stroke, Force)]) -> Result<Outcome> {
        for (stroke, force) in strokes {
            stroke.check_inside(MAT_INCHES, MAT_INCHES)?;
            // Refuses a bad value before anything moves.
            drawing_mode(*force)?;
            drawing_motion(*force)?;
        }
        let first = strokes.first().context("there is nothing to draw")?.1;
        self.send(cmd::sheet(MAT_INCHES, MAT_INCHES))?;
        self.send(cmd::commit_sheet())?;
        self.send(cmd::panel([0x06, 0x20, 0x00]))?;

        (self.log)(Event::Stage(Stage::LoadMat));
        if !self.wait_for_operator(|s| s.machine.loaded() && s.machine.idle())? {
            return self.cancel();
        }
        (self.log)(Event::Stage(Stage::MeasureMat));
        self.measure_mat()?;

        self.send(cmd::clear_buttons())?;
        self.send(cmd::clear_buttons())?;
        self.send(cmd::panel([0x00, 0x00, 0x00]))?;
        self.send(cmd::panel([0x02, 0x08, 0x00]))?;
        (self.log)(Event::Stage(Stage::PressGo));
        if !self.wait_for_operator(|s| s.machine.go_pressed())? {
            return self.cancel();
        }
        (self.log)(Event::Stage(Stage::Calibrate));
        self.prepare_to_draw(first)?;

        (self.log)(Event::Stage(Stage::Draw));
        let outcome = self.stream(strokes, first)?;
        if outcome == Outcome::StoppedOnMachine {
            self.send(cmd::panel([0x00, 0x00, 0x00]))?;
            self.send(cmd::clear_buttons())?;
            self.wait_for_unload()?;
            self.send(cmd::delay())?;
            self.send(cmd::delay())?;
        } else {
            self.send(cmd::head_up())?;
            self.send(cmd::head_ready())?;
            self.send(cmd::travel(Point { x: 4.0, y: 0.0 }))?;
            self.send(cmd::head_up())?;
            self.wait("return to the start", MOTION_TIMEOUT, |s| s.machine.idle())?;
            self.send(cmd::panel([0x46, 0x24, 0xf0]))?;
            self.pause(200);
            self.send(cmd::clear_buttons())?;
            self.wait_for_unload()?;
            self.send(cmd::sheet(MAT_INCHES, MAT_INCHES))?;
            self.send(cmd::commit_sheet())?;
            self.send(cmd::panel([0x02, 0x00, 0x00]))?;
            self.send(cmd::clear_buttons())?;
        }
        self.pause(400);
        self.identify()?;
        self.pause(300);
        self.send(cmd::panel([0x47, 0x00, 0xf0]))?;
        self.close()?;
        Ok(outcome)
    }

    /// Rolls the mat past the sensor. The April runner left this out.
    fn measure_mat(&mut self) -> Result<()> {
        self.poll_feed()?;
        self.send(cmd::sheet(4.0, MAT_INCHES))?;
        self.send(constant(LOADING_MODE))?;
        self.section(&constant(LOADING_MOTION))?;
        self.send(cmd::feed(MAT_INCHES))?;
        let deadline = self.link.now() + MOTION_TIMEOUT;
        loop {
            self.poll()?;
            self.poll_feed()?;
            if !self.feed.moving {
                break;
            }
            ensure!(self.link.now() < deadline, "the mat did not stop moving");
            self.link.sleep(POLL);
        }
        self.send(cmd::head_ready())?;
        self.send(cmd::travel(Point { x: 4.0, y: 0.25 }))?;
        self.send(cmd::head_up())?;
        self.wait("move to the start", MOTION_TIMEOUT, |s| s.machine.idle())
    }

    fn prepare_to_draw(&mut self, force: Force) -> Result<()> {
        self.send(cmd::clear_buttons())?;
        self.pause(100);
        self.send(cmd::panel([0x02, 0x04, 0x00]))?;
        self.send(cmd::delay())?;
        self.pause(400);
        self.send(cmd::panel([0x01, 0x01, 0x00]))?;
        self.pause(600);
        self.send(cmd::probe())?;
        self.send(cmd::probe_result())?;
        self.pause(400);
        self.send(cmd::head_up())?;
        self.wait("finish the calibration", MOTION_TIMEOUT, |s| {
            s.machine.idle()
        })?;
        self.send(cmd::sheet(13.0, MAT_INCHES))?;
        self.use_force(force)
    }

    fn use_force(&mut self, force: Force) -> Result<()> {
        self.send(drawing_mode(force)?)?;
        self.section(&drawing_motion(force)?)?;
        self.send(cmd::head_ready())?;
        self.pause(200);
        self.send(cmd::head_up())?;
        self.pause(100);
        self.send(cmd::before_path())?;
        self.send(cmd::head_ready())?;
        self.pause(1000);
        Ok(())
    }

    fn section(&mut self, motion: &[u8]) -> Result<()> {
        self.send(motion.to_vec())?;
        self.send(cmd::begin_section())?;
        self.send(cmd::begin_section())?;
        self.send(cmd::end_section())
    }

    /// Waits until everything that was sent is drawn.
    fn finish_strokes(&mut self) -> Result<()> {
        // The machine may still look idle just after the upload.
        let started = self.link.now();
        while self.machine.idle() && self.link.now() - started < Duration::from_secs(2) {
            self.poll()?;
            self.link.sleep(POLL);
        }
        self.wait("finish drawing", DRAWING_TIMEOUT, |s| {
            s.machine.stopped() || (s.machine.idle() && s.panel.strokes_left == 0)
        })
    }

    fn stream(&mut self, strokes: &[(Stroke, Force)], mut now: Force) -> Result<Outcome> {
        let mut outcome = Outcome::Finished;
        for (sent, (stroke, force)) in strokes.iter().enumerate() {
            if self.stop.load(Ordering::Relaxed) {
                outcome = Outcome::Cancelled;
                break;
            }
            if *force != now {
                self.finish_strokes()?;
                if self.machine.stopped() {
                    return Ok(Outcome::StoppedOnMachine);
                }
                self.use_force(*force)?;
                now = *force;
            }
            if sent >= MAX_QUEUED_STROKES {
                self.wait("work through its queue", DRAWING_TIMEOUT, |s| {
                    s.machine.stopped() || s.panel.unfinished() < MAX_QUEUED_STROKES
                })?;
                if self.machine.stopped() {
                    return Ok(Outcome::StoppedOnMachine);
                }
            }
            for frame in stroke.frames() {
                self.send(frame)?;
            }
            self.sent_strokes += 1;
            self.pause(200);
        }
        self.finish_strokes()?;
        Ok(if self.machine.stopped() {
            Outcome::StoppedOnMachine
        } else {
            outcome
        })
    }

    fn wait_for_unload(&mut self) -> Result<()> {
        (self.log)(Event::Stage(Stage::Unload));
        self.wait("unload the mat", OPERATOR_TIMEOUT, |s| !s.machine.loaded())
    }

    fn cancel(&mut self) -> Result<Outcome> {
        self.close()?;
        Ok(Outcome::Cancelled)
    }

    pub fn close(&mut self) -> Result<()> {
        self.send(cmd::delay())?;
        self.send(cmd::panel([0x46, 0x00, 0xf0]))?;
        self.send(cmd::end_session())
    }

    fn identify(&mut self) -> Result<()> {
        self.send(cmd::capability())?;
        self.send(cmd::register(0xd0))?;
        self.send(cmd::register(0xd4))
    }

    /// Returns false if we were asked to stop.
    fn wait_for_operator(&mut self, ready: impl Fn(&Self) -> bool) -> Result<bool> {
        self.wait("the operator", OPERATOR_TIMEOUT, |s| {
            ready(s) || s.stop.load(Ordering::Relaxed)
        })?;
        Ok(ready(self))
    }

    fn wait(&mut self, what: &str, limit: Duration, ready: impl Fn(&Self) -> bool) -> Result<()> {
        let deadline = self.link.now() + limit;
        loop {
            self.poll()?;
            if ready(self) {
                return Ok(());
            }
            ensure!(self.link.now() < deadline, "timed out waiting for: {what}");
            self.link.sleep(POLL);
        }
    }

    pub fn poll(&mut self) -> Result<()> {
        let body = self.exchange(cmd::machine_status())?;
        self.machine = Machine::parse(&body).context("unexpected answer to a status request")?;
        let body = self.exchange(cmd::panel_status())?;
        self.panel = Panel::parse(&body).context("unexpected answer to a panel request")?;
        ensure!(
            self.fault_at_start || !self.panel.fault(),
            "the machine reports a fault; switch it off and on again"
        );
        // The panel may not count a stroke yet that was sent just now, but it
        // never counts one as waiting after it was finished.
        let finished = self.sent_strokes.saturating_sub(self.panel.unfinished());
        if finished > self.finished_strokes && !self.machine.stopped() {
            self.finished_strokes = finished;
            (self.log)(Event::Finished(finished));
        }
        Ok(())
    }

    fn poll_feed(&mut self) -> Result<()> {
        let body = self.exchange(cmd::feed_status())?;
        self.feed = Feed::parse(&body).context("unexpected answer to a feed request")?;
        Ok(())
    }

    fn pause(&mut self, ms: u64) {
        self.link.sleep(Duration::from_millis(ms));
    }

    fn send(&mut self, body: Vec<u8>) -> Result<()> {
        self.exchange(body).map(drop)
    }

    fn exchange(&mut self, body: Vec<u8>) -> Result<Vec<u8>> {
        let payload = self.cipher.encrypt(&frame::pad_host(&body)?);
        (self.log)(Event::Sent(body.clone()));
        self.link.write(&frame::header(true, payload.len()))?;
        self.link.write(&payload)?;
        let (encrypted, bytes) = read_frame(self.link)?;
        ensure!(
            encrypted && bytes.len() % 16 == 0,
            "the machine left the encrypted session"
        );
        let reply = Reply::parse(&self.cipher.decrypt(&bytes))?;
        (self.log)(Event::Received(reply.body.clone()));
        if reply.is_fault() {
            bail!(
                "the machine reported a fault after command {} ({}); switch it off and on again",
                hex::encode(&body[..body.len().min(9)]),
                hex::encode(&reply.body)
            );
        }
        Ok(reply.body)
    }
}

fn plain_exchange<L: Link>(
    link: &mut L,
    body: &[u8],
    log: &mut dyn FnMut(Event),
) -> Result<Vec<u8>> {
    log(Event::Sent(body.to_vec()));
    link.write(&frame::header(false, body.len()))?;
    link.write(body)?;
    let (encrypted, reply) = read_frame(link)?;
    ensure!(
        !encrypted,
        "the machine is already in a session; switch it off and on again"
    );
    log(Event::Received(reply.clone()));
    Ok(reply)
}

fn read_frame<L: Link>(link: &mut L) -> Result<(bool, Vec<u8>)> {
    let mut head = [0; 2];
    link.read_exact(&mut head, REPLY_TIMEOUT)?;
    let (encrypted, len) = frame::parse_header(head);
    ensure!(
        len <= frame::MAX_PAYLOAD,
        "the machine sent an unreadable frame"
    );
    let mut body = vec![0; len];
    link.read_exact(&mut body, REPLY_TIMEOUT)?;
    Ok((encrypted, body))
}

fn drawing_mode(force: Force) -> Result<Vec<u8>> {
    let mut body = constant(DRAWING_MODE);
    if force.tool == Tool::Pen {
        body[1] |= PEN_HOLDER;
        body[10] = PEN_PRESSURES;
    }
    body.extend(pressure::position(force.tool, force.pressure)?.to_be_bytes());
    Ok(body)
}

/// `31` has ten speeds and then ten accelerations. The first two of each fit the
/// cutting speed.
fn drawing_motion(force: Force) -> Result<Vec<u8>> {
    const SPEEDS: usize = 6;
    const ACCELERATIONS: usize = SPEEDS + 20;
    let (speed, acceleration) = force.motion()?;
    let mut body = constant(DRAWING_MOTION);
    for (at, value) in [(SPEEDS, speed), (ACCELERATIONS, acceleration)] {
        body[at..at + 2].copy_from_slice(&value.to_be_bytes());
        body[at + 2..at + 4].copy_from_slice(&value.to_be_bytes());
    }
    Ok(body)
}

fn constant(hex: &str) -> Vec<u8> {
    hex::decode(hex).expect("valid constant")
}
