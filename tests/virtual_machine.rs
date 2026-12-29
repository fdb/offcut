//! Runs whole jobs on the virtual machine, with a person who presses buttons.

use offcut_driver::command::PANEL_STATUS;
use offcut_driver::drawing::Drawing;
use offcut_driver::gcode::Origin;
use offcut_driver::job::{Event, Outcome, Session, Stage};
use offcut_driver::path::{Stroke, MAX_QUEUED_STROKES};
use offcut_driver::plan::{plan, strokes, Settings};
use offcut_driver::pressure::{Force, Tool};
use offcut_driver::status::Panel;
use offcut_driver::virtual_machine::{Button, Front, VirtualMachine};
use std::sync::atomic::{AtomicBool, Ordering};

fn squares(count: usize) -> Vec<(Stroke, Force)> {
    let code: String = (0..count)
        .map(|i| {
            let (x, y) = (1 + i % 5 * 2, 1 + i / 5 * 2);
            format!("G0 X{x} Y{y}\nM3\nG91\nG1 X1\nY1\nX-1\nY-1\nG90\nM5\n")
        })
        .collect();
    let drawing = Drawing::from_gcode(&format!("G20 G90\n{code}"), Origin::TopLeft).unwrap();
    strokes(&plan(&drawing.paths, &Settings::default())).unwrap()
}

fn run(
    count: usize,
    mut person: impl FnMut(&Event, &Front, &AtomicBool),
) -> (anyhow::Result<Outcome>, Vec<Event>, Front) {
    let mut machine = VirtualMachine::without_waiting();
    let front = machine.front();
    let stop = AtomicBool::new(false);
    let mut events = vec![];
    let mut log = |event: Event| {
        person(&event, &front, &stop);
        events.push(event);
    };
    let profile = VirtualMachine::profile();
    let result = Session::connect(&mut machine, &profile, [1, 2, 3], &stop, &mut log)
        .and_then(|mut session| session.draw(&squares(count)));
    (result, events, front)
}

fn press_what_is_asked(event: &Event, front: &Front) {
    match event {
        Event::Stage(Stage::LoadMat) => front.press(Button::Load),
        Event::Stage(Stage::PressGo) => front.press(Button::Go),
        Event::Stage(Stage::Unload) => front.press(Button::Unload),
        _ => {}
    }
}

#[test]
fn a_job_with_many_strokes_reports_each_one_and_never_overfills_the_queue() {
    let (result, events, front) = run(23, |event, front, _| press_what_is_asked(event, front));
    assert_eq!(result.unwrap(), Outcome::Finished);
    let finished: Vec<usize> = events
        .iter()
        .filter_map(|e| match e {
            Event::Finished(n) => Some(*n),
            _ => None,
        })
        .collect();
    assert_eq!(finished, (1..=23).collect::<Vec<_>>());
    let fullest = events
        .iter()
        .filter_map(|e| match e {
            Event::Received(body) if body[0] == PANEL_STATUS => Panel::parse(body),
            _ => None,
        })
        .map(|panel| panel.unfinished())
        .max();
    assert_eq!(fullest, Some(MAX_QUEUED_STROKES));
    let view = front.view();
    assert_eq!((view.finished, view.loaded), (23, false));
}

#[test]
fn a_stop_on_the_machine_ends_the_job() {
    let (result, events, _) = run(8, |event, front, _| match event {
        Event::Finished(2) => front.press(Button::Stop),
        _ => press_what_is_asked(event, front),
    });
    assert_eq!(result.unwrap(), Outcome::StoppedOnMachine);
    assert!(!events.contains(&Event::Finished(3)));
}

#[test]
fn a_stop_in_the_program_before_go_draws_nothing() {
    let (result, _, front) = run(3, |event, front, stop| match event {
        Event::Stage(Stage::PressGo) => stop.store(true, Ordering::Relaxed),
        _ => press_what_is_asked(event, front),
    });
    assert_eq!(result.unwrap(), Outcome::Cancelled);
    assert_eq!(front.view().finished, 0);
}

#[test]
fn a_stop_in_the_program_while_drawing_finishes_only_what_was_sent() {
    let (result, _, front) = run(20, |event, front, stop| match event {
        Event::Finished(5) => stop.store(true, Ordering::Relaxed),
        _ => press_what_is_asked(event, front),
    });
    assert_eq!(result.unwrap(), Outcome::Cancelled);
    let finished = front.view().finished;
    assert!(
        (5..=5 + MAX_QUEUED_STROKES).contains(&finished),
        "{finished}"
    );
}

#[test]
fn a_fault_during_the_job_ends_it() {
    let (result, _, _) = run(2, |event, front, _| {
        if matches!(event, Event::Stage(Stage::LoadMat)) {
            front.break_down();
        }
        press_what_is_asked(event, front);
    });
    assert!(format!("{:#}", result.unwrap_err()).contains("fault"));
}

/// Seen on 2026-12-26 on a machine that was just switched on.
#[test]
fn the_fault_light_of_a_fresh_machine_does_not_block_the_job() {
    let mut machine = VirtualMachine::without_waiting();
    let front = machine.front();
    front.break_down();
    let stop = AtomicBool::new(false);
    let mut log = |event: Event| press_what_is_asked(&event, &front);
    let fish = Drawing::from_svg(include_str!("../examples/fish.svg")).unwrap();
    let profile = VirtualMachine::profile();
    let mut session = Session::connect(&mut machine, &profile, [1, 2, 3], &stop, &mut log).unwrap();
    let outcome = session
        .draw(&strokes(&plan(&fish.paths, &Settings::default())).unwrap())
        .unwrap();
    assert_eq!(outcome, Outcome::Finished);
}

/// Hours of work for a machine; the clock here only moves when the driver waits.
#[test]
fn ten_thousand_cuts_run_to_the_end() {
    let code: String = (0..10_000)
        .map(|i| {
            let (x, y) = (i % 100, i / 100);
            format!("G0 X0.{x:02} Y0.{y:02}\nM3\nG91\nG1 X0.005\nG1 Y0.005\nG90\nM5\n")
        })
        .collect();
    let drawing = Drawing::from_gcode(&format!("G20 G90\n{code}"), Origin::TopLeft).unwrap();
    let cuts = strokes(&plan(&drawing.paths, &Settings::default())).unwrap();
    assert_eq!(cuts.len(), 10_000);

    let mut machine = VirtualMachine::without_waiting();
    let front = machine.front();
    let stop = AtomicBool::new(false);
    let mut waiting = 0;
    let mut log = |event: Event| {
        press_what_is_asked(&event, &front);
        if let Event::Received(body) = &event {
            if let Some(panel) = Panel::parse(body) {
                waiting = waiting.max(panel.strokes_left);
            }
        }
    };
    let profile = VirtualMachine::profile();
    let outcome = Session::connect(&mut machine, &profile, [1, 2, 3], &stop, &mut log)
        .and_then(|mut session| session.draw(&cuts));
    assert_eq!(outcome.unwrap(), Outcome::Finished);
    assert_eq!(front.view().finished, 10_000);
    assert!(usize::from(waiting) <= MAX_QUEUED_STROKES);
}

#[test]
fn pressure_and_speed_change_between_strokes_and_never_during_one() {
    let mut machine = VirtualMachine::without_waiting();
    let front = machine.front();
    let stop = AtomicBool::new(false);
    let mut sent = vec![];
    let mut log = |event: Event| {
        press_what_is_asked(&event, &front);
        if let Event::Sent(body) = &event {
            match body[0] {
                0x30 if body[1] == 0x08 => {
                    let grams = u16::from_be_bytes(body[11..13].try_into().unwrap());
                    sent.push(("pressure", grams, front.view().finished));
                }
                0x31 => {
                    let speed = u16::from_be_bytes(body[6..8].try_into().unwrap());
                    sent.push(("speed", speed, front.view().finished));
                }
                _ => {}
            }
        }
    };
    let force = |pressure, speed| Force {
        tool: Tool::Blade,
        pressure,
        speed,
    };
    let mut cuts = squares(4);
    for (cut, force) in
        cuts.iter_mut()
            .zip([force(126, 4), force(126, 4), force(214, 4), force(214, 8)])
    {
        cut.1 = force;
    }
    let profile = VirtualMachine::profile();
    let outcome = Session::connect(&mut machine, &profile, [1, 2, 3], &stop, &mut log)
        .and_then(|mut session| session.draw(&cuts));
    assert_eq!(outcome.unwrap(), Outcome::Finished);
    let drawing: Vec<_> = sent
        .iter()
        .skip_while(|(what, ..)| *what != "pressure")
        .take(6)
        .copied()
        .collect();
    assert_eq!(
        drawing,
        [
            ("pressure", 3298, 0),
            ("speed", 400, 0),
            ("pressure", 4054, 2),
            ("speed", 400, 2),
            ("pressure", 4054, 3),
            ("speed", 800, 3),
        ]
    );
    assert_eq!(front.view().finished, 4);
}

#[test]
fn a_wrong_pressure_or_speed_is_refused_before_the_mat_is_asked_for() {
    for (pressure, speed) in [(1000, 4), (126, 0), (126, 9)] {
        let mut machine = VirtualMachine::without_waiting();
        let stop = AtomicBool::new(false);
        let mut asked = false;
        let mut log = |event: Event| asked |= matches!(event, Event::Stage(_));
        let mut cuts = squares(2);
        cuts[1].1 = Force {
            tool: Tool::Blade,
            pressure,
            speed,
        };
        let profile = VirtualMachine::profile();
        let outcome = Session::connect(&mut machine, &profile, [1, 2, 3], &stop, &mut log)
            .and_then(|mut session| session.draw(&cuts));
        assert!(outcome.is_err());
        assert!(!asked);
    }
}

#[test]
fn a_model_key_that_does_not_fit_is_named_as_the_cause() {
    // One in sixteen wrong keys gets past the first check, so try many.
    for wrong in 0..100 {
        let mut machine = VirtualMachine::without_waiting();
        let stop = AtomicBool::new(false);
        let mut log = |_| {};
        let mut profile = VirtualMachine::profile();
        profile.aux2[0] ^= wrong + 1;
        let result = Session::connect(&mut machine, &profile, [1, 2, 3], &stop, &mut log);
        let error = format!("{:#}", result.err().expect("a wrong key was accepted"));
        assert!(error.contains("model key"), "{error}");
    }
}

/// The last `30` before the drawing, which sets the holder and its pressure.
fn drawing_mode(force: Force) -> String {
    let mut machine = VirtualMachine::without_waiting();
    let front = machine.front();
    let stop = AtomicBool::new(false);
    let mut mode = vec![];
    let mut log = |event: Event| {
        press_what_is_asked(&event, &front);
        match event {
            Event::Sent(body) if body[0] == 0x30 => mode = body,
            _ => {}
        }
    };
    let mut lines = squares(1);
    lines[0].1 = force;
    let profile = VirtualMachine::profile();
    let outcome = Session::connect(&mut machine, &profile, [1, 2, 3], &stop, &mut log)
        .and_then(|mut session| session.draw(&lines));
    assert_eq!(outcome.unwrap(), Outcome::Finished);
    hex::encode(mode)
}

#[test]
fn a_pen_job_uses_the_pen_holder_and_its_own_pressures() {
    let pen = Force {
        tool: Tool::Pen,
        pressure: 100,
        speed: 4,
    };
    assert_eq!(drawing_mode(pen), "300900000d0c00000000020351");
}

#[test]
fn a_blade_job_uses_the_blade_holder() {
    assert_eq!(drawing_mode(Force::CAPTURED), "300800000d0c00000000000fd6");
}
