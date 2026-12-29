//! Predicts recorded sessions that were not used to write the rules.
//!
//! The rules in `job.rs` come from FIT. The path comes from one corner of the
//! first rectangle in FIT plus the position and size of each rectangle. The
//! runner then talks to a simulated machine built from each held-out capture,
//! through the real framing, sealing, and encryption.
//!
//! All captures cut the same design. This tests the conversation on unseen
//! sessions, and the geometry only on unseen corners of that one design.

use offcut_driver::command::{parse_records, Record};
use offcut_driver::job::{Event, Outcome, Session};
use offcut_driver::path::{Point, Stroke};
use offcut_driver::pressure::Force;
use offcut_driver::replay::{Score, SimulatedMachine};
use offcut_driver::trace::{self, Exchange};
use std::fs;

const FIT: &str = "session-20260424-002128-1";
/// The recording stops before the session was closed.
const CUT_SHORT: [&str; 2] = [
    "session-20260423-214857-extended-1",
    "session-20260424-163334-1",
];

fn fixture(name: &str) -> Vec<Exchange> {
    let path = format!("{}/tests/fixtures/{name}.trace", env!("CARGO_MANIFEST_DIR"));
    trace::read(&fs::read_to_string(path).unwrap()).unwrap()
}

fn all() -> Vec<String> {
    let dir = format!("{}/tests/fixtures", env!("CARGO_MANIFEST_DIR"));
    let mut names: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| {
            e.unwrap()
                .file_name()
                .to_str()?
                .strip_suffix(".trace")
                .map(String::from)
        })
        .collect();
    names.sort();
    names
}

fn path_records(trace: &[Exchange]) -> Vec<Record> {
    trace
        .iter()
        .filter(|e| e.command.len() == 505)
        .flat_map(|e| parse_records(&e.command).unwrap())
        .collect()
}

/// All captures have the same pressure and speed.
fn captured(strokes: Vec<Stroke>) -> Vec<(Stroke, Force)> {
    strokes.into_iter().map(|s| (s, Force::CAPTURED)).collect()
}

/// Builds the four rectangles from one corner, turned by 90 degrees each time.
fn design() -> Vec<Stroke> {
    let fit = path_records(&fixture(FIT));
    let origin = fit[6].at;
    let corner: Vec<(f64, f64)> = fit[6..32]
        .iter()
        .map(|r| ((r.at.x - origin.x) as f64, (r.at.y - origin.y) as f64))
        .collect();
    // The design is laid out in points, 72 to the inch.
    const RADIUS: f64 = 0.322_692_5;
    const EXTEND: f64 = 0.8 / 25.4;
    const OVERCUT: f64 = 0.4 / 25.4;
    let (left, right, height) = (18.0 / 72.0, 566.0 / 72.0, 198.8 / 72.0);
    let inset = RADIUS - EXTEND;
    [18.0, 221.4, 426.1, 631.5]
        .map(|top: f64| {
            let top = top / 72.0;
            let bottom = top + height;
            let start = Point {
                x: (left + RADIUS) as f32,
                y: top as f32,
            };
            let mut points = vec![start];
            let corners = [
                (right - inset, top, 1.0, 0.0),
                (right, bottom - inset, 0.0, 1.0),
                (left + inset, bottom, -1.0, 0.0),
                (left, top + inset, 0.0, -1.0),
            ];
            for (x, y, cos, sin) in corners {
                points.extend(corner.iter().map(|(dx, dy)| Point {
                    x: (x + dx * cos - dy * sin) as f32,
                    y: (y + dx * sin + dy * cos) as f32,
                }));
            }
            points.push(Point {
                x: start.x + OVERCUT as f32,
                y: start.y,
            });
            Stroke::polyline(&points).unwrap()
        })
        .to_vec()
}

fn replay(trace: &[Exchange]) -> (anyhow::Result<Outcome>, Score, bool) {
    let mut machine = SimulatedMachine::new(trace);
    let stop = machine.stop.clone();
    let profile = SimulatedMachine::profile();
    let mut log = |_: Event| {};
    let result = Session::connect(&mut machine, &profile, [1, 2, 3], &stop, &mut log)
        .and_then(|mut session| session.draw(&captured(design())));
    let ended = machine.at_end();
    (result, machine.score, ended)
}

#[test]
fn held_out_sessions_are_predicted() {
    let names = all();
    assert_eq!(names.len(), 10);
    let (mut commands, mut matched) = (0, 0);
    for name in &names {
        let (result, score, ended) = replay(&fixture(name));
        let role = if name == FIT { "fit " } else { "held" };
        let outcome = result
            .as_ref()
            .map_or_else(|e| format!("{e:#}"), |o| format!("{o:?}"));
        println!(
            "{role} {name:<36} {:>3}/{:<3} early {} path error {:.1e} in  {outcome}",
            score.matched,
            score.commands,
            score.early.len(),
            score.worst_path_error
        );
        for d in &score.differences {
            println!(
                "     step {}: recorded {} sent {}",
                d.step,
                hex::encode(&d.recorded[..d.recorded.len().min(24)]),
                hex::encode(&d.sent[..d.sent.len().min(24)])
            );
        }
        for e in &score.early {
            println!("     early: {}", hex::encode(e));
        }
        assert!(ended, "{name}: the recording was not used up");
        assert!(
            result.is_ok() || CUT_SHORT.contains(&name.as_str()),
            "{name}: {outcome}"
        );
        assert!(
            score.early.is_empty(),
            "{name}: commands were sent too soon"
        );
        // This session keeps one value of command 30 from the job before it.
        let allowed = usize::from(name == "session-20260423-232549-2");
        assert_eq!(score.differences.len(), allowed, "{name}");
        if name != FIT {
            commands += score.commands;
            matched += score.matched;
        }
    }
    println!("held-out total: {matched}/{commands}");
}

/// The control: the command list of the April runner, which made the machine
/// fault. The scorer is only worth something if it rejects this.
#[test]
fn the_april_command_list_is_rejected() {
    let text = fs::read_to_string(format!(
        "{}/tests/fixtures/april-direct-run.commands",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let april: Vec<_> = text.lines().map(|l| hex::decode(l).unwrap()).collect();
    let recorded: Vec<_> = fixture(FIT)
        .into_iter()
        .filter(|e| e.encrypted && !e.is_poll())
        .map(|e| e.command)
        .collect();
    let agree = april
        .iter()
        .zip(&recorded)
        .take_while(|(a, b)| a == b)
        .count();
    println!("april agrees for {agree} of {} commands", recorded.len());
    assert_eq!(
        recorded[agree],
        [0xee, 0x41, 0x40, 0, 0],
        "the feed is the first missing command"
    );
    assert_eq!(april[agree][0], 0x21);
}

/// A machine that never reports a mat must never be asked to move.
#[test]
fn nothing_moves_without_a_mat() {
    let mut trace = fixture(FIT);
    let load = trace
        .iter()
        .position(|e| e.command == [0x78, 0x06, 0x20, 0x00])
        .unwrap();
    for e in &mut trace[load..] {
        if e.command[0] == 0x60 {
            e.reply[2] = 0;
        }
    }
    let mut machine = SimulatedMachine::new(&trace);
    let stop = machine.stop.clone();
    let mut sent = Vec::new();
    let mut log = |event: Event| {
        if let Event::Sent(body) = event {
            sent.push(body);
        }
    };
    let error = Session::connect(
        &mut machine,
        &SimulatedMachine::profile(),
        [0; 3],
        &stop,
        &mut log,
    )
    .and_then(|mut s| s.draw(&captured(design())))
    .unwrap_err();
    assert!(error.to_string().contains("the operator"), "{error:#}");
    let moves = |b: &Vec<u8>| matches!(b[0], 0x43 | 0xf0) || (b[0] == 0xee && b[1..] != [0; 4]);
    assert!(!sent.iter().any(moves));
}

/// The first faulty reply of the April runs ends the job at once.
#[test]
fn a_fault_stops_the_job() {
    let mut trace = fixture(FIT);
    let at = trace
        .iter()
        .position(|e| e.encrypted && e.command[0] == 0x43)
        .unwrap();
    trace[at].reply = hex::decode("01430509ff3c2000").unwrap();
    let mut machine = SimulatedMachine::new(&trace);
    let stop = machine.stop.clone();
    let mut last = Vec::new();
    let mut log = |event: Event| {
        if let Event::Sent(body) = event {
            last = body;
        }
    };
    let error = Session::connect(
        &mut machine,
        &SimulatedMachine::profile(),
        [0; 3],
        &stop,
        &mut log,
    )
    .and_then(|mut s| s.draw(&captured(design())))
    .unwrap_err();
    assert!(error.to_string().contains("fault"), "{error:#}");
    assert_eq!(last[0], 0x43, "a command followed the fault");
}
