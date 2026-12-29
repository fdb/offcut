//! Runs one job on its own thread and collects what it reports.

use anyhow::Result;
use offcut_driver::crypto::Profile;
use offcut_driver::job::{Event, Outcome, Session, Stage};
use offcut_driver::link::{Link, SerialLink};
use offcut_driver::plan::{Cut, lines_done, strokes};
use offcut_driver::run_log::RunLog;
use offcut_driver::virtual_machine::{Front, View, VirtualMachine};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub enum Target {
    Virtual { haste: f32 },
    Usb { profile: Profile, logs: PathBuf },
}

pub enum Update {
    Stage(Stage),
    Finished(usize),
    End(Result<Outcome, String>),
}

pub struct Job {
    updates: Receiver<Update>,
    stop: Arc<AtomicBool>,
    /// The buttons of the virtual machine.
    pub front: Option<Front>,
    pub view: Option<View>,
    cuts: Arc<Vec<Cut>>,
    /// Lines of the drawing.
    pub total: usize,
    pub stage: Option<Stage>,
    pub finished: usize,
    pub end: Option<Result<Outcome, String>>,
}

impl Job {
    /// `wake` is called when there is something new to see.
    pub fn start(target: Target, cuts: Vec<Cut>, wake: impl Fn() + Clone + Send + 'static) -> Self {
        let (sender, updates) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let mut front = None;
        let flag = stop.clone();
        let cuts = Arc::new(cuts);
        let work = cuts.clone();
        let report = wake.clone();
        match target {
            Target::Virtual { haste } => {
                let machine = VirtualMachine::new(haste);
                front = Some(machine.front());
                let over = Arc::new(AtomicBool::new(false));
                let done = over.clone();
                thread::spawn(move || {
                    let profile = VirtualMachine::profile();
                    let result = drive(machine, &profile, &work, &flag, None, &sender, &report);
                    finish(result, &sender, &report);
                    done.store(true, Ordering::Relaxed);
                });
                // The virtual machine moves between two reports.
                thread::spawn(move || {
                    while !over.load(Ordering::Relaxed) {
                        thread::sleep(Duration::from_millis(33));
                        wake();
                    }
                });
            }
            Target::Usb { profile, logs } => {
                thread::spawn(move || {
                    let result = usb(&profile, &logs, &work, &flag, &sender, &report);
                    finish(result, &sender, &report);
                });
            }
        }
        Self {
            updates,
            stop,
            front,
            view: None,
            total: lines_done(&cuts, cuts.len()),
            cuts,
            stage: None,
            finished: 0,
            end: None,
        }
    }

    /// Takes in what was reported. Returns true if there is something new.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        loop {
            match self.updates.try_recv() {
                Ok(Update::Stage(stage)) => self.stage = Some(stage),
                Ok(Update::Finished(n)) => self.finished = lines_done(&self.cuts, n),
                Ok(Update::End(result)) => self.end = Some(result),
                Err(TryRecvError::Disconnected) if self.end.is_none() => {
                    self.end = Some(Err("The job ended unexpectedly.".into()));
                }
                Err(_) => break,
            }
            changed = true;
        }
        if let Some(front) = &self.front {
            let view = front.view();
            let finished = lines_done(&self.cuts, view.finished);
            self.finished = self.finished.max(finished);
            changed |= self.view.as_ref() != Some(&view);
            self.view = Some(view);
        }
        changed
    }

    pub fn running(&self) -> bool {
        self.end.is_none()
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub fn stopping(&self) -> bool {
        self.running() && self.stop.load(Ordering::Relaxed)
    }
}

/// Keeps the Mac from going to sleep in the middle of a long job.
struct Awake(Option<Child>);

impl Awake {
    fn start() -> Self {
        let me = std::process::id().to_string();
        let child = Command::new("/usr/bin/caffeinate")
            .args(["-i", "-w", &me])
            .spawn();
        Self(child.ok())
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        if let Some(child) = &mut self.0 {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn finish(result: Result<Outcome>, sender: &Sender<Update>, wake: &impl Fn()) {
    let _ = sender.send(Update::End(result.map_err(|e| sentence(&format!("{e:#}")))));
    wake();
}

/// The driver writes its errors in lower case without a full stop.
pub fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    let first = chars.next().map(|c| c.to_uppercase().to_string());
    let end = if text.ends_with('.') { "" } else { "." };
    format!("{}{}{end}", first.unwrap_or_default(), chars.as_str())
}

fn usb(
    profile: &Profile,
    logs: &Path,
    cuts: &[Cut],
    stop: &AtomicBool,
    sender: &Sender<Update>,
    wake: &impl Fn(),
) -> Result<Outcome> {
    let log = RunLog::create(logs)?;
    let link = SerialLink::open(&profile.port)?;
    let _awake = Awake::start();
    drive(link, profile, cuts, stop, Some(log), sender, wake)
}

fn drive(
    mut link: impl Link,
    profile: &Profile,
    cuts: &[Cut],
    stop: &AtomicBool,
    mut run_log: Option<RunLog>,
    sender: &Sender<Update>,
    wake: &impl Fn(),
) -> Result<Outcome> {
    let strokes = strokes(cuts)?;
    let mut log = |event: Event| {
        if let Some(file) = &mut run_log {
            file.write(&event);
        }
        let update = match event {
            Event::Stage(stage) => Update::Stage(stage),
            Event::Finished(n) => Update::Finished(n),
            Event::Sent(_) | Event::Received(_) => return,
        };
        let _ = sender.send(update);
        wake();
    };
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH)?.subsec_nanos();
    let [_, a, b, c] = nanos.to_be_bytes();
    let mut session = Session::connect(&mut link, profile, [a, b, c], stop, &mut log)?;
    session.draw(&strokes)
}
