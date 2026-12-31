//! Operates the window as a person would, with the virtual machine.

use offcut::settings::{Settings, Tool};
use offcut::state::{App, Field, MM, Machine, Usb};
use offcut::view::view;
use offcut_driver::drawing::Drawing;
use offcut_driver::gcode::Origin;
use offcut_driver::job::Outcome;
use rune::{ClipboardOffer, Env, Key, KeyEvent, Mods, Runtime, TextEdit, Tx};
use std::path::Path;
use std::thread::sleep;
use std::time::{Duration, Instant};

const SIZE: (f32, f32) = (1080.0, 760.0);

fn window(state: App) -> Runtime<App> {
    let env = Env {
        system_dark: false,
        scale: 1.0,
    };
    let mut rt = Runtime::new(state, view, SIZE, env);
    rt.frame(0.0);
    rt
}

/// Never uses the settings or the model key of the person.
fn empty() -> App {
    App::default()
}

fn gcode(text: &str) -> Drawing {
    Drawing::from_gcode(text, Origin::TopLeft).unwrap()
}

fn with_example() -> App {
    let mut app = empty();
    app.open_example();
    app
}

fn click(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no {key} on screen"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.02);
}

/// Clicks every button that shows up in `keys` until the job has ended.
fn run_until_end(rt: &mut Runtime<App>, keys: &[&str], check: impl Fn(&Runtime<App>)) {
    // A slow computer may take long over the whole job, but each step has to come in time.
    let mut last = (Instant::now(), None);
    while rt.state.busy() {
        let job = rt.state.job.as_ref().unwrap();
        let step = Some((format!("{:?}", job.stage), job.finished));
        if last.1 != step {
            last = (Instant::now(), step);
        }
        assert!(
            last.0.elapsed() < Duration::from_secs(10),
            "the job hangs at {:?} after {} lines",
            job.stage,
            job.finished
        );
        rt.update(|s, tx| {
            s.poll(tx);
        });
        rt.frame(0.02);
        if rt.state.busy() {
            check(rt);
        }
        for key in keys {
            if rt.find(key).is_some() {
                click(rt, key);
            }
        }
        sleep(Duration::from_millis(5));
    }
    rt.frame(0.02);
}

#[test]
fn a_whole_job_runs_with_the_buttons_on_screen() {
    let mut app = empty();
    app.haste = 100.0;
    // The driver pauses after each line, so a small drawing keeps this short.
    let square = "G21 G90\nM3\nG1 X40\nY40\nX0\nY0\nM5\nG0 X50\nM3\nG1 X90\nM5";
    app.set_drawing("square".into(), gcode(square));
    let mut rt = window(app);
    click(&mut rt, "start");
    let place = rt.find("unload");
    run_until_end(&mut rt, &["load", "go", "unload"], |rt| {
        assert_eq!(rt.find("unload"), place, "the buttons stay in place");
    });

    let job = rt.state.job.as_ref().unwrap();
    assert_eq!(job.end, Some(Ok(Outcome::Finished)));
    assert_eq!(job.finished, job.total);
    click(&mut rt, "done");
    assert!(rt.state.job.is_none());
    assert!(rt.state.can_start());
}

#[test]
fn the_example_opens_ready_to_start() {
    let mut rt = window(empty());
    click(&mut rt, "start");
    assert!(rt.state.job.is_none());
    click(&mut rt, "example");
    assert!(rt.state.can_start());
}

#[test]
fn stop_ends_a_job_that_waits_for_the_mat() {
    let mut app = with_example();
    app.haste = 100.0;
    let mut rt = window(app);
    click(&mut rt, "start");
    run_until_end(&mut rt, &["stop"], |_| {});
    let job = rt.state.job.as_ref().unwrap();
    assert_eq!(job.end, Some(Ok(Outcome::Cancelled)));
    assert_eq!(job.finished, 0);
}

#[test]
fn nothing_changes_the_drawing_during_a_job() {
    let mut app = with_example();
    app.start();
    let before = app.sheet.as_ref().unwrap().placement;
    app.nudge(10.0, 0.0);
    app.undo();
    app.set_drawing("other".into(), gcode("M3\nG1 X10 Y10\nM5"));
    let sheet = app.sheet.as_ref().unwrap();
    assert_eq!(sheet.placement, before);
    assert_eq!(sheet.name, "snowflake.svg");
}

#[test]
fn a_drawing_outside_the_mat_cannot_start() {
    let mut app = with_example();
    app.nudge(200.0, 0.0);
    let mut rt = window(app);
    click(&mut rt, "start");
    assert!(rt.state.job.is_none());
    click(&mut rt, "fit");
    assert!(rt.state.can_start());
}

#[test]
fn usb_needs_a_model_key_and_a_connected_machine() {
    let mut app = with_example();
    app.choose_machine(Machine::Usb);
    assert_eq!(app.usb, Usb::NoKey);
    app.press_start();
    app.start();
    assert!(app.job.is_none() && app.dialog.is_none());
}

#[test]
fn placement_can_be_changed_and_undone() {
    let mut app = with_example();
    let start = app.sheet.as_ref().unwrap().bounds();
    assert!(!app.can_undo());

    app.set_field(Field::Width, Some(100.0));
    app.set_field(Field::Left, Some(20.0));
    app.turn();
    let b = app.sheet.as_ref().unwrap().bounds();
    assert!((b.height() * 25.4 - 100.0).abs() < 0.01);

    app.set_field(Field::Height, app.height.value());
    for _ in 0..3 {
        app.undo();
    }
    assert!(!app.can_undo(), "an unchanged field is not a step");
    let b = app.sheet.as_ref().unwrap().bounds();
    assert!((b.min.x - start.min.x).abs() < 1e-4 && (b.width() - start.width()).abs() < 1e-4);
}

#[test]
fn dragging_moves_the_drawing_as_one_step() {
    let mut rt = window(with_example());
    let before = rt.state.sheet.as_ref().unwrap().bounds().min;
    let (x, y) = rt.find("stage").unwrap();
    rt.pointer_down(x, y);
    for i in 1..=10 {
        rt.pointer_move(x + 4.0 * i as f32, y);
        rt.frame(0.02);
    }
    rt.pointer_up(x + 40.0, y);
    rt.frame(0.02);
    let after = rt.state.sheet.as_ref().unwrap().bounds().min;
    // The mat is 654 points wide in this window.
    assert!((after.x - before.x - 40.0 * 12.0 / 654.0).abs() < 0.001);
    assert_eq!(after.y, before.y);
    rt.update(|s, _| s.undo());
    assert!((rt.state.sheet.as_ref().unwrap().bounds().min.x - before.x).abs() < 1e-4);
    assert!(!rt.state.can_undo());
}

#[test]
fn a_file_that_cannot_be_opened_keeps_the_current_drawing() {
    let mut app = with_example();
    app.open(Path::new("missing.svg"));
    assert!(app.error.is_some());
    assert_eq!(app.sheet.unwrap().name, "snowflake.svg");
}

/// Copies `offer` in another program and presses Cmd-V.
fn copy_and_paste(rt: &mut Runtime<App>, offer: ClipboardOffer) {
    rt.window_focus(false);
    rt.frame(0.02);
    let clipboard = rune::clipboard::memory();
    clipboard.set_offer(offer);
    rt.use_clipboard(&clipboard);
    rt.window_focus(true);
    rt.frame(0.02);
    let mods = Mods {
        cmd: true,
        ..Mods::default()
    };
    let key = Key::Command('v');
    rt.key(KeyEvent { key, mods });
    for _ in 0..6 {
        rt.frame(0.02);
    }
}

/// A square inch, and the same as an SVG that is half as large.
const PDF: &str = "%PDF-1.4
1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj
2 0 obj <</Type/Pages/Kids[3 0 R]/Count 1>> endobj
3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 72 72]/Contents 4 0 R>> endobj
4 0 obj <</Length 15>> stream
0 0 72 72 re f
endstream endobj
trailer <</Root 1 0 R>>
%%EOF";
const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="0.5in" height="0.5in"><path d="M0 0H48V48H0Z"/></svg>"#;

#[test]
fn a_copied_shape_opens_in_the_middle_at_its_real_size() {
    let pdf = || ClipboardOffer::new().mime("com.adobe.pdf", PDF);
    let offers = [
        (pdf(), 1.0),
        (pdf().text(SVG), 1.0),
        (ClipboardOffer::new().mime("image/svg+xml", SVG), 0.5),
        (ClipboardOffer::new().text(SVG), 0.5),
    ];
    for (offer, size) in offers {
        let mut rt = window(empty());
        copy_and_paste(&mut rt, offer);
        let app = &rt.state;
        assert_eq!(app.error, None);
        let sheet = app.sheet.as_ref().unwrap();
        assert!((sheet.size[0] - size).abs() < 1e-4 && (sheet.size[1] - size).abs() < 1e-4);
        let middle = sheet.placement.at.x + size / 2.0;
        assert!((middle - app.material()[0] / 2.0).abs() < 1e-4);
        assert!(app.can_start() && !app.can_undo());
    }
}

#[test]
fn a_shape_can_be_pasted_after_typing_a_number() {
    let mut rt = window(with_example());
    click(&mut rt, "width");
    rt.paste("50");
    rt.frame(0.02);
    copy_and_paste(&mut rt, ClipboardOffer::new().text(SVG));
    assert_eq!(rt.state.sheet.as_ref().unwrap().name, "Pasted shape");
}

#[test]
fn pasting_something_else_keeps_the_drawing_and_says_why() {
    let mut rt = window(with_example());
    copy_and_paste(&mut rt, ClipboardOffer::new().text("a shopping list"));
    assert!(rt.state.error.as_ref().unwrap().contains("no shape"));
    copy_and_paste(&mut rt, ClipboardOffer::new().text("<svg"));
    assert!(rt.state.error.as_ref().unwrap().contains("Could not paste"));
    assert_eq!(rt.state.sheet.as_ref().unwrap().name, "snowflake.svg");
}

#[test]
fn pasting_does_not_throw_away_gcode_that_is_being_written() {
    let mut rt = window(empty());
    rt.update(|s, _| s.write_gcode());
    rt.frame(0.02);
    copy_and_paste(&mut rt, ClipboardOffer::new().text(SVG));
    assert!(rt.state.editor.is_some());
    assert_ne!(rt.state.sheet.as_ref().unwrap().name, "Pasted shape");
}

fn write(app: &mut App, text: &str) {
    app.editor.as_mut().unwrap().text = TextEdit::new(text);
    app.read_editor();
}

#[test]
fn gcode_can_be_written_and_is_shown_on_the_mat() {
    let mut rt = window(empty());
    click(&mut rt, "write");
    assert!(rt.state.sheet.is_some(), "the first example is shown");
    rt.update(|s, _| write(s, "G21\nM3\nG1 X50 Y30\nG7"));
    rt.frame(0.02);
    let error = rt.state.editor.as_ref().unwrap().error.clone().unwrap();
    assert_eq!(error, "Line 4: G7 is not supported.");
    click(&mut rt, "done-editor");
    assert!(rt.state.editor.is_some(), "a mistake keeps the editor open");

    rt.update(|s, _| write(s, "G21\nM3\nG1 X50 Y30"));
    rt.frame(0.02);
    click(&mut rt, "done-editor");
    assert!(rt.state.editor.is_none() && rt.state.can_start());
    // Zero is at the bottom left, so the line ends 30 mm above the bottom.
    let b = rt.state.sheet.as_ref().unwrap().bounds();
    assert!((b.min.y * 25.4 - 274.8).abs() < 0.01 && (b.max.x * 25.4 - 50.0).abs() < 0.01);
}

#[test]
fn cancel_brings_back_the_drawing_from_before() {
    let mut app = empty();
    app.set_drawing("a".into(), gcode("M3\nG1 X10 Y10\nM5"));
    let shape = app.sheet.as_ref().unwrap().shape;
    app.write_gcode();
    write(&mut app, "M3\nG1 X99");
    assert_ne!(app.sheet.as_ref().unwrap().shape, shape);
    app.cancel_editor();
    assert_eq!(app.sheet.as_ref().unwrap().shape, shape);
}

#[test]
fn typing_shows_up_after_a_pause() {
    let mut app = empty();
    app.write_gcode();
    let mut tx = Tx::default();
    app.editor.as_mut().unwrap().text = TextEdit::new("M3\nG1 X99");
    app.typed(&mut tx);
    app.poll(&mut tx);
    assert!(app.sheet.as_ref().unwrap().bounds().max.x * MM < 90.0);
    sleep(Duration::from_millis(320));
    assert!(app.poll(&mut tx));
    assert!((app.sheet.as_ref().unwrap().bounds().max.x * MM - 99.0).abs() < 0.01);
}

#[test]
fn settings_are_kept_and_repaired() {
    let folder = std::env::temp_dir().join(format!("offcut-test-{}", std::process::id()));
    let mut app = App::in_folder(folder.clone());
    assert_eq!(app.settings, Settings::default());
    app.choose_tool(Tool::Pen);
    app.set_field(Field::Passes, Some(3.0));
    app.set_field(Field::MaterialWidth, Some(160.0));
    let again = App::in_folder(folder.clone());
    assert_eq!(again.settings, app.settings);
    assert_eq!((again.settings.passes, again.settings.tool), (3, Tool::Pen));
    assert!(again.custom_material);

    let file = folder.join("settings.toml");
    std::fs::write(
        &file,
        "passes = 200\nblade_offset = nan\nmaterial = [9000.0, -4.0]",
    )
    .unwrap();
    let repaired = App::in_folder(folder.clone()).settings;
    assert_eq!(repaired.passes, 10);
    assert!((repaired.blade_offset - 0.4).abs() < 0.001);
    assert!((repaired.material[0] - 304.8).abs() < 0.01 && repaired.material[1] == 10.0);
    std::fs::write(&file, "not settings").unwrap();
    assert_eq!(App::in_folder(folder.clone()).settings, Settings::default());
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn passes_count_as_one_line_each() {
    let mut app = empty();
    app.haste = 100.0;
    app.set_drawing("line".into(), gcode("M3\nG1 X40\nM5\nG0 Y9\nM3\nG1 X0"));
    app.set_field(Field::Passes, Some(3.0));
    let mut rt = window(app);
    click(&mut rt, "start");
    run_until_end(&mut rt, &["load", "go", "unload"], |rt| {
        assert!(rt.state.job.as_ref().unwrap().finished <= 2);
    });
    let job = rt.state.job.as_ref().unwrap();
    assert_eq!((job.finished, job.total), (2, 2));
}

#[test]
fn fit_uses_the_material_and_a_drawing_beside_it_is_noticed() {
    let mut app = with_example();
    app.set_field(Field::MaterialWidth, Some(160.0));
    app.set_field(Field::MaterialHeight, Some(220.0));
    app.fit();
    let b = app.sheet.as_ref().unwrap().bounds();
    assert!(b.max.x * MM <= 150.1 && b.max.y * MM <= 210.1 && !app.beside_material());
    app.nudge(100.0, 0.0);
    assert!(app.beside_material() && app.can_start());
}

#[test]
fn mirroring_swaps_what_is_on_screen_after_a_turn_too() {
    let mut app = empty();
    app.set_drawing("l".into(), gcode("M3\nG1 X20\nG1 Y50"));
    for turns in 0..4 {
        let before = app.sheet.as_ref().unwrap().lines();
        let b = app.sheet.as_ref().unwrap().bounds();
        app.mirror();
        let after = app.sheet.as_ref().unwrap().lines();
        for (p, q) in before.iter().flatten().zip(after.iter().flatten()) {
            assert!((b.min.x + b.max.x - p.x - q.x).abs() < 1e-3, "{turns}");
            assert!((p.y - q.y).abs() < 1e-3, "{turns}");
        }
        app.mirror();
        app.turn();
    }
}

/// The limits are far above what was measured, to notice only a real change.
#[test]
fn twelve_thousand_lines_stay_smooth() {
    let mut app = empty();
    let time = |what: &str, limit: u64, f: &mut dyn FnMut()| {
        let start = Instant::now();
        f();
        let time = start.elapsed();
        println!("{what}: {time:?}");
        assert!(time < Duration::from_millis(limit), "{what}: {time:?}");
    };
    time("open", 5000, &mut || app.open_large(12_000));
    assert_eq!(app.sheet.as_ref().unwrap().local.len(), 12_000);
    app.haste = 100.0;
    let mut rt = window(app);
    let (x, y) = rt.find("stage").unwrap();
    rt.pointer_down(x, y);
    let mut step = 0.0;
    time("20 frames of a drag", 2000, &mut || {
        for _ in 0..20 {
            step += 1.0;
            rt.pointer_move(x + step, y);
            rt.frame(0.02);
        }
    });
    rt.pointer_up(x + step, y);
    rt.frame(0.02);
    time("start", 5000, &mut || click(&mut rt, "start"));
    let mut frames = 0;
    let start = Instant::now();
    while rt.state.job.as_ref().unwrap().finished < 40 {
        assert!(start.elapsed() < Duration::from_secs(20));
        rt.update(|s, tx| {
            s.poll(tx);
        });
        rt.frame(0.02);
        for key in ["load", "go"] {
            if rt.find(key).is_some() {
                click(&mut rt, key);
            }
        }
        frames += 1;
        sleep(Duration::from_millis(5));
    }
    println!("{frames} frames in {:?}", start.elapsed());
    rt.update(|s, _| s.job.as_ref().unwrap().stop());
}

#[test]
fn a_large_gcode_file_can_be_edited() {
    let text: String = (0..10_000)
        .map(|i| {
            let (x, y) = (i % 100 * 3, i / 100 * 3);
            format!("G0 X{x} Y{y}\nM3\nG1 X{}.5\nG1 Y{}.5\nM5\n", x, y)
        })
        .collect();
    let file = std::env::temp_dir().join(format!("offcut-large-{}.gcode", std::process::id()));
    std::fs::write(&file, format!("G21 G90\n{text}")).unwrap();
    let mut app = empty();
    app.open(&file);
    std::fs::remove_file(&file).unwrap();
    assert_eq!(app.sheet.as_ref().unwrap().local.len(), 10_000);
    let mut rt = window(app);
    let start = Instant::now();
    click(&mut rt, "write");
    println!("open the editor: {:?}", start.elapsed());
    let start = Instant::now();
    for _ in 0..10 {
        rt.update(|s, _| s.editor.as_mut().unwrap().text.insert(";"));
        rt.frame(0.02);
    }
    let time = start.elapsed();
    println!("10 letters: {time:?}");
    assert!(time < Duration::from_secs(3), "{time:?}");
}

#[test]
fn a_blocked_start_says_what_to_do() {
    let mut app = with_example();
    assert!(app.can_start());
    assert_eq!(app.before_start(), None);
    app.nudge(1000.0, 0.0);
    assert!(!app.can_start());
    assert!(app.before_start().unwrap().contains("mat"));
    app.nudge(-1000.0, 0.0);
    app.choose_machine(Machine::Usb);
    assert!(!app.can_start());
    assert!(app.before_start().unwrap().contains("model key"));
}

#[test]
fn the_test_sheet_keeps_its_size_and_order() {
    let mut app = empty();
    app.open_test_sheet();
    let sheet = app.sheet.as_ref().unwrap();
    let (size, first) = (sheet.size, sheet.local[0].clone());
    assert!((size[0] * MM - 126.0).abs() < 0.01 && (size[1] * MM - 166.0).abs() < 0.01);
    app.fit();
    app.set_field(Field::Width, Some(200.0));
    app.change(|s| s.best_order = false);
    app.change(|s| s.best_order = true);
    let sheet = app.sheet.as_ref().unwrap();
    assert_eq!((sheet.size, &sheet.local[0]), (size, &first));
    assert!(app.can_start());
}

#[test]
fn the_test_sheet_runs_to_the_end_and_sets_what_was_picked() {
    let mut app = empty();
    app.open_test_sheet();
    app.haste = 100.0;
    let mut rt = window(app);
    click(&mut rt, "start");
    run_until_end(&mut rt, &["load", "go", "unload"], |_| {});
    let job = rt.state.job.as_ref().unwrap();
    assert_eq!(job.finished, rt.state.sheet.as_ref().unwrap().local.len());
    rt.update(|s, _| {
        s.close_job();
        s.change(|v| v.blade_offset = 0.5);
    });
    rt.frame(0.02);
    // The middle of the seven choices.
    click(&mut rt, "Blade offset");
    assert_eq!(rt.state.settings.blade_offset, 0.4);
}

#[test]
fn pressure_follows_the_tool_and_stays_in_range() {
    let mut app = with_example();
    assert_eq!(app.settings.pressure, 126);
    app.set_field(Field::Pressure, Some(5000.0));
    assert_eq!(app.settings.pressure, 350);
    app.choose_tool(Tool::Pen);
    assert_eq!(app.settings.pressure, 100);
    app.choose_tool(Tool::Blade);
    let mut rt = window(app);
    // The middle of the three choices.
    click(&mut rt, "pressures");
    assert_eq!(rt.state.settings.pressure, 214);
}

#[test]
fn a_cell_of_the_material_card_sets_pressure_speed_and_passes() {
    let mut app = empty();
    app.open_card();
    assert!(app.can_start());
    app.haste = 100.0;
    let mut rt = window(app);
    click(&mut rt, "start");
    run_until_end(&mut rt, &["load", "go", "unload"], |_| {});
    let job = rt.state.job.as_ref().unwrap();
    assert_eq!(job.finished, rt.state.sheet.as_ref().unwrap().local.len());
    rt.update(|s, _| s.close_job());
    rt.frame(0.02);
    click(&mut rt, "cell-3-1");
    let s = &rt.state.settings;
    assert_eq!((s.pressure, s.speed, s.passes), (160, 2, 1));
    click(&mut rt, "cell-0-5");
    let s = &rt.state.settings;
    assert_eq!((s.pressure, s.speed, s.passes), (70, 4, 3));
}

#[test]
fn the_app_treats_sharp_points_as_the_command_line_does() {
    let ours = Settings::default().plan().blade.unwrap();
    let theirs = offcut_driver::plan::Settings::default().blade.unwrap();
    assert!(ours.lift_at_points && theirs.lift_at_points);
    assert!((ours.overcut - theirs.overcut).abs() < 1e-6);
}

/// Made up; the virtual machine has a key of its own.
const KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

fn paste_key(rt: &mut Runtime<App>, key: &str) {
    click(rt, "model-key");
    rt.paste(key);
    rt.frame(0.02);
    click(rt, "save-key");
}

#[test]
fn a_pasted_model_key_is_kept_in_a_file_of_its_own() {
    use std::os::unix::fs::PermissionsExt;
    let folder = std::env::temp_dir().join(format!("offcut-key-{}", std::process::id()));
    let mut app = App::in_folder(folder.clone());
    app.choose_machine(Machine::Usb);
    assert_eq!(app.usb, Usb::NoKey);
    let mut rt = window(app);
    // As copied from a document, with spaces and capitals.
    let copied = format!(" {} {}\n", KEY[..32].to_uppercase(), &KEY[32..]);
    paste_key(&mut rt, &copied);
    assert_eq!(rt.state.key_error, None);
    assert_ne!(rt.state.usb, Usb::NoKey);
    assert!(rt.find("model-key").is_none(), "the field is still there");

    let file = folder.join("model-key");
    assert_eq!(std::fs::read_to_string(&file).unwrap().trim(), KEY);
    let mode = std::fs::metadata(&file).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    let settings = std::fs::read_to_string(folder.join("settings.toml")).unwrap();
    assert!(!settings.contains(KEY));

    let mut again = App::in_folder(folder.clone());
    again.choose_machine(Machine::Usb);
    assert_ne!(again.usb, Usb::NoKey);
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_wrong_paste_says_what_is_wrong_and_keeps_the_old_key() {
    let folder = std::env::temp_dir().join(format!("offcut-bad-key-{}", std::process::id()));
    let mut app = App::in_folder(folder.clone());
    app.choose_machine(Machine::Usb);
    let mut rt = window(app);
    paste_key(&mut rt, &KEY[..62]);
    assert!(rt.state.key_error.as_ref().unwrap().contains("62"));
    assert!(!folder.join("model-key").exists());
    assert_eq!(rt.state.usb, Usb::NoKey);

    rt.update(|s, _| s.key_text = TextEdit::new(KEY).secure());
    rt.frame(0.02);
    click(&mut rt, "save-key");
    click(&mut rt, "change-key");
    paste_key(&mut rt, "not a key");
    assert!(rt.state.key_error.is_some());
    let kept = std::fs::read_to_string(folder.join("model-key")).unwrap();
    assert_eq!(kept.trim(), KEY);
    click(&mut rt, "cancel-key");
    assert!(rt.find("model-key").is_none());
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn the_pen_reaches_the_job_with_its_holder() {
    let mut app = with_example();
    assert_eq!(app.settings.plan().force.tool, Tool::Blade);
    app.choose_tool(Tool::Pen);
    let plan = app.settings.plan();
    assert_eq!((plan.force.tool, plan.force.pressure), (Tool::Pen, 100));
    assert!(plan.blade.is_none());
    // Lighter than a pen can.
    app.set_field(Field::Pressure, Some(70.0));
    assert_eq!(app.settings.pressure, 100);
}
