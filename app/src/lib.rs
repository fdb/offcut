//! Offcut: a window that sends drawings to a cutting machine.

mod mat;
mod picture;
pub mod run;
pub mod settings;
pub mod state;
pub mod view;

use rune::{App, AppSpec, CloseResponse, Key, KeyEvent, MenuItem, QuitResponse, Shortcut, Tx};
use state::App as State;

fn on_key(s: &mut State, event: &KeyEvent, _: &mut Tx) -> bool {
    let step = if event.mods.shift { 10.0 } else { 1.0 };
    let (dx, dy) = match event.key {
        Key::Left => (-step, 0.0),
        Key::Right => (step, 0.0),
        Key::Up => (0.0, -step),
        Key::Down => (0.0, step),
        _ => return false,
    };
    s.nudge(dx, dy);
    true
}

/// A scene must not read or write the settings of the person.
fn forget(s: &mut State) {
    let handle = s.handle.take();
    *s = State::default();
    s.handle = handle;
}

fn example(s: &mut State) {
    forget(s);
    s.open_example();
}

fn menu(title: &str, keys: &str, f: fn(&mut State, &mut Tx)) -> MenuItem<State> {
    let item = MenuItem::new(title, f);
    match keys.parse::<Shortcut>() {
        Ok(shortcut) => item.key_equivalent(shortcut),
        Err(_) => item,
    }
}

pub fn app() -> App<State> {
    let spec = AppSpec::<State> {
        min_size: Some((820.0, 660.0)),
        poll: Some(|s, _, tx| s.poll(tx)),
        on_key: Some(on_key),
        scenes: &[
            ("example", |s| example(s)),
            ("outside", |s| {
                example(s);
                s.nudge(120.0, 0.0);
            }),
            ("usb", |s| {
                example(s);
                s.choose_machine(state::Machine::Usb);
            }),
            ("usb-key-error", |s| {
                example(s);
                s.choose_machine(state::Machine::Usb);
                s.key_text = rune::TextEdit::new("00ff").secure();
                s.save_key();
            }),
            ("usb-confirm", |s| {
                example(s);
                s.dialog = Some(state::Dialog::StartUsb);
            }),
            ("usb-confirm-pen", |s| {
                example(s);
                s.choose_tool(settings::Tool::Pen);
                s.dialog = Some(state::Dialog::StartUsb);
            }),
            ("gcode", |s| {
                forget(s);
                s.write_gcode();
            }),
            ("more", |s| {
                example(s);
                s.more = true;
                s.custom_material = true;
                s.change(|v| v.material = [160.0, 220.0]);
                s.fit();
            }),
            ("material-card", |s| {
                forget(s);
                s.custom_material = true;
                s.change(|v| v.material = [210.0, 297.0]);
                s.open_card();
            }),
            ("test-sheet", |s| {
                forget(s);
                s.custom_material = true;
                s.change(|v| v.material = [160.0, 220.0]);
                s.open_test_sheet();
            }),
            ("large", |s| {
                forget(s);
                s.open_large(12_000);
            }),
            ("error", |s| {
                forget(s);
                s.open(std::path::Path::new("missing.svg"));
            }),
        ],
        ..AppSpec::new("Offcut", (1080.0, 760.0), State::launch, view::view)
    };
    let app = App::new(spec)
        .menu_item(
            menu("Open…", "mod+o", |s, tx| {
                if !s.busy() {
                    view::open_dialog(tx);
                }
            })
            .menu("File"),
        )
        .menu_item(menu("Write G-code", "mod+n", |s, _| s.write_gcode()).menu("File"))
        .menu_item(menu("Material Card", "mod+k", |s, _| s.open_card()).menu("File"))
        .menu_item(menu("Test Sheet", "mod+t", |s, _| s.open_test_sheet()).menu("File"))
        .menu_item(menu("Start", "mod+r", |s, _| s.press_start()).menu("Job"))
        .menu_item(
            menu("Stop", "mod+.", |s, _| {
                s.job.iter().for_each(run::Job::stop);
            })
            .menu("Job"),
        )
        .on_open_files(|s: &mut State, paths, _| {
            if let Some(path) = paths.first() {
                s.open(path);
            }
        })
        .menu_item(menu("Undo Move", "mod+z", |s, _| s.undo()).menu("Edit"))
        .on_close_request(|s, _| {
            if s.may_close() {
                CloseResponse::Close
            } else {
                CloseResponse::Defer
            }
        })
        .on_quit_request(|s, _| {
            if s.may_close() {
                QuitResponse::Quit
            } else {
                QuitResponse::Defer
            }
        });
    let handle = app.handle();
    app.on_ready({
        let handle = handle.clone();
        move |_| {
            let inner = handle.clone();
            handle.update(move |s: &mut State, _| s.handle = Some(inner));
        }
    })
}
