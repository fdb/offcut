//! The window: the mat on the left, one panel on the right.

use crate::mat;
use crate::run::Job;
use crate::settings::{Settings, Tool};
use crate::state::{App, Clipboard, Dialog, Editor, Field, Machine, Sheet, Usb};
use offcut_driver::calibration::{self, OFFSETS, OVERLAPS, PASSES, PRESSURES, ROWS};
use offcut_driver::job::{Outcome, Stage};
use offcut_driver::pressure;
use offcut_driver::virtual_machine::Button as Press;
use rune::{
    ClipboardContent, Cx, El, FileDialogOptions, ScrollSpec, TextStyle, Tx, col, el, oklch, row,
    spacer, text,
};
use rune_kit::{
    Button, ButtonVariant, Callout, CodeEditor, ControlSize, Kit, NumberField, NumberFieldState,
    PaletteSeed, Progress, SegmentedControl, State, Switch, TextInput,
};

const PANEL: f32 = 312.0;
const EDITOR: f32 = 400.0;
const PAD: f32 = 20.0;
const INNER: f32 = PANEL - 2.0 * PAD;
const DRAWINGS: [&str; 5] = ["svg", "gcode", "nc", "ngc", "tap"];
const HEADING: TextStyle = TextStyle::new(17.0, 600.0).lh(23.0);

pub fn kit(dark: bool) -> Kit {
    let seed = if dark {
        PaletteSeed {
            bg: oklch(0.2, 0.012, 225.0),
            fg: oklch(0.95, 0.005, 220.0),
            accent: oklch(0.72, 0.1, 215.0),
        }
    } else {
        PaletteSeed {
            bg: oklch(0.985, 0.003, 215.0),
            fg: oklch(0.24, 0.025, 225.0),
            accent: oklch(0.47, 0.09, 220.0),
        }
    };
    Kit::from_palette(seed)
}

pub fn view(s: &App, cx: &mut Cx<App>) -> El {
    let k = &kit(cx.system_dark());
    let (w, h) = cx.window_size();
    let panel_w = if s.editor.is_some() { EDITOR } else { PANEL };
    let stage_w = (w - panel_w).max(200.0);
    let mut stage = el()
        .key("stage-area")
        .size(stage_w, h)
        .fill(k.c.layer_02)
        .child(mat::view(s, k, stage_w, h, cx.env().scale))
        .child(
            el().key("titlebar")
                .size(stage_w, mat::TITLEBAR)
                .absolute(0.0, 0.0)
                .window_drag(),
        );
    if (s.sheet.is_none() && s.editor.is_none()) || s.drop {
        stage = stage.child(welcome(s, k).absolute(0.0, 0.0).size(stage_w, h));
    }
    let panel = match (&s.job, &s.editor) {
        (Some(job), _) => job_panel(job, k),
        (None, Some(editor)) => editor_panel(s, editor, k, h),
        (None, None) => setup_panel(s, k),
    };
    let body = row()
        .key("window")
        .size(w, h)
        .fill(k.c.bg_base)
        .accepts_extensions(&DRAWINGS)
        .on_drop_files(|s: &mut App, files, _| {
            s.drop = false;
            if let Some(path) = files.first() {
                s.open(path);
            }
        })
        .on_drop_hover(|s: &mut App, over, _| s.drop = over && !s.busy())
        .child(stage)
        .child(
            col()
                .key("panel")
                .size(panel_w, h)
                .fill(k.c.bg_base)
                .child(panel),
        );
    let mut layer = vec![];
    dialogs(s, k, &mut layer);
    rune_kit::root(body, layer)
        .on_paste_content(paste)
        .on_window_focus(|s: &mut App, focused, tx| {
            // Otherwise a number that was typed before would take the next paste.
            if focused && s.editor.is_none() && !s.asks_key() {
                tx.blur();
            }
        })
}

/// Collects the forms that the clipboard has, one after the other.
fn paste(s: &mut App, content: &ClipboardContent, tx: &mut Tx) {
    if !s.can_paste() {
        return;
    }
    let text = content.text().to_string();
    tx.read_clipboard_format("com.adobe.pdf", |_: &mut App, pdf, tx| {
        tx.read_clipboard_format("image/svg+xml", |s: &mut App, svg, _| {
            s.paste(&Clipboard { pdf, svg, text });
        });
    });
}

pub fn open_dialog(tx: &mut Tx) {
    let filters = vec![("Drawings".to_string(), DRAWINGS.map(String::from).to_vec())];
    let options = FileDialogOptions {
        title: "Open a drawing".into(),
        filters,
        ..Default::default()
    };
    tx.open_file(options, |s: &mut App, result, _| match result {
        Ok(Some(path)) => s.open(&path),
        Ok(None) => {}
        Err(e) => s.error = Some(format!("Could not show the file window: {e}.")),
    });
}

fn save_dialog(tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Save the G-code".into(),
        filters: vec![("G-code".into(), vec!["gcode".into()])],
        ..Default::default()
    };
    tx.save_file(options, |s: &mut App, result, _| {
        if let Ok(Some(path)) = result {
            s.save_editor(&path);
        }
    });
}

fn note(words: impl Into<String>, k: &Kit) -> El {
    text(words.into())
        .font(k.ty.text_small)
        .color(k.c.text_muted)
        .wrap()
        .w(INNER)
}

fn section(title: &str, k: &Kit) -> El {
    col().w_full().gap(10.0).child(
        text(title)
            .font(k.ty.text_small_medium)
            .color(k.c.text_base),
    )
}

fn welcome(s: &App, k: &Kit) -> El {
    let words = if s.drop {
        "Drop to open"
    } else {
        "Drop an SVG or G-code file, or paste a shape"
    };
    let mut card = col()
        .key("welcome")
        .items_center()
        .gap(14.0)
        .px(28.0)
        .py(24.0)
        .radius(14.0)
        .fill(k.c.bg_base)
        .child(text(words).font(HEADING).color(k.c.text_base));
    if !s.drop {
        card = card.child(
            row()
                .key("welcome-buttons")
                .gap(8.0)
                .child(
                    Button::new("Open a drawing")
                        .variant(ButtonVariant::Submit)
                        .control_size(ControlSize::Large)
                        .on_press(|_: &mut App, tx: &mut Tx| open_dialog(tx))
                        .build(k)
                        .key("open"),
                )
                .child(
                    Button::new("Try an example")
                        .control_size(ControlSize::Large)
                        .on_press(|s: &mut App| s.open_example())
                        .build(k)
                        .key("example"),
                )
                .child(
                    Button::new("Write G-code")
                        .control_size(ControlSize::Large)
                        .on_press(|s: &mut App| s.write_gcode())
                        .build(k)
                        .key("write"),
                ),
        );
    }
    el().center().child(card)
}

fn error(s: &App, width: f32, k: &Kit) -> Option<El> {
    s.error.as_ref().map(|error| {
        Callout::danger()
            .description(error.clone())
            .on_close(|s: &mut App| s.error = None)
            .build(k)
            .w(width)
    })
}

fn setup_panel(s: &App, k: &Kit) -> El {
    let mut list = col()
        .key("settings")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .px(PAD)
        .pt(PAD)
        .pb(PAD)
        .gap(26.0)
        .children(error(s, INNER, k));
    list = match &s.sheet {
        Some(sheet) => list
            .child(file(sheet, k))
            .children(sheet.is_test().then(|| {
                if sheet.is_card() {
                    cells(s, k)
                } else {
                    results(s, k)
                }
            }))
            .child(placement(s, sheet, k)),
        None => list.child(section("No drawing yet", k).child(note(
            "Offcut follows the outline of every shape in your file. The mat is 30.5 cm square.",
            k,
        ))),
    };
    list = list
        .child(material(s, k))
        .child(cut(s, k))
        .child(machine(s, k));
    col()
        .key("setup")
        .w_full()
        .h_full()
        .child(list)
        .child(el().w_full().h(1.0).fill(k.c.border_base))
        .child(start(s, k))
}

fn editor_panel(s: &App, editor: &Editor, k: &Kit, h: f32) -> El {
    let inner = EDITOR - 2.0 * PAD;
    let words = match &editor.error {
        Some(error) => text(error.clone()).color(k.c.danger.fg),
        None => {
            let corner = if s.settings.y_up { "bottom" } else { "top" };
            text(format!(
                "Zero is at the {corner} left of the material. The mat follows what you type."
            ))
            .color(k.c.text_muted)
        }
    };
    col()
        .key("editor")
        .w_full()
        .h_full()
        .padding(PAD)
        .gap(14.0)
        .children(error(s, inner, k))
        .child(text("G-code").font(HEADING).color(k.c.text_base))
        .child(
            CodeEditor::new(&editor.text)
                .key("gcode")
                .label("G-code")
                .line_numbers(true)
                .height((h - 250.0).max(200.0))
                .invalid(editor.error.is_some())
                .on_edit_opt(|s: &mut App| s.editor.as_mut().map(|e| &mut e.text))
                .on_change(|s: &mut App, tx: &mut Tx| s.typed(tx))
                .build(k),
        )
        .child(
            words
                .font(k.ty.text_small)
                .key("editor-note")
                .role("status")
                .wrap()
                .w(inner)
                .min_h(38.0),
        )
        .child(spacer())
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(
                    Button::new("Save as…")
                        .control_size(ControlSize::Large)
                        .on_press(|_: &mut App, tx: &mut Tx| save_dialog(tx))
                        .build(k)
                        .key("save"),
                )
                .child(spacer())
                .child(
                    Button::new("Cancel")
                        .control_size(ControlSize::Large)
                        .on_press(|s: &mut App| s.cancel_editor())
                        .build(k)
                        .key("cancel-editor"),
                )
                .child(
                    Button::new("Done")
                        .variant(ButtonVariant::Submit)
                        .control_size(ControlSize::Large)
                        .disabled(editor.error.is_some())
                        .on_press(|s: &mut App| s.finish_editor())
                        .build(k)
                        .key("done-editor"),
                ),
        )
}

fn file(sheet: &Sheet, k: &Kit) -> El {
    let mut out = col().key("file").w_full().gap(10.0).child(
        row()
            .w_full()
            .items_center()
            .gap(8.0)
            .child(
                text(sheet.name.clone())
                    .font(HEADING)
                    .color(k.c.text_base)
                    .grow(1.0)
                    .truncate_middle(),
            )
            .child(
                Button::new("Open…")
                    .on_press(|_: &mut App, tx: &mut Tx| open_dialog(tx))
                    .build(k)
                    .key("open"),
            ),
    );
    if sheet.gcode.is_some() {
        out = out.child(
            Button::new("Edit G-code")
                .on_press(|s: &mut App| s.write_gcode())
                .build(k)
                .key("write")
                .self_start(),
        );
    }
    if !sheet.skipped.is_empty() {
        let kinds = sheet.skipped.join(" and ");
        out = out.child(
            Callout::warning()
                .description(format!(
                    "The {kinds} in this file cannot be drawn. Convert it to outlines in your drawing program first."
                ))
                .build(k)
                .w(INNER),
        );
    }
    out
}

type Edit = fn(&mut App) -> &mut NumberFieldState;

fn number(
    key: &'static str,
    label: &'static str,
    unit: &'static str,
    state: &NumberFieldState,
    which: Field,
    edit: Edit,
    k: &Kit,
) -> El {
    let whole = matches!(which, Field::Passes | Field::Pressure | Field::Speed);
    let fine = which == Field::BladeOffset;
    let (digits, step) = match (whole, fine) {
        (true, _) => (0, 1.0),
        (_, true) => (2, 0.05),
        _ => (1, 1.0),
    };
    let input = NumberField::new(state)
        .label(label)
        .suffix(unit)
        .decimals(digits)
        .step(step)
        .width(Some((INNER - 12.0) / 2.0))
        .on_edit(edit)
        .on_commit(move |s: &mut App, v| s.set_field(which, v))
        .build(k);
    col()
        .key(key)
        .gap(4.0)
        .child(text(label).font(k.ty.text_xsmall).color(k.c.text_muted))
        .child(input)
}

fn pair(a: El, b: El) -> El {
    row().gap(12.0).child(a).child(b)
}

fn toggle(key: &'static str, label: &'static str, on: bool, f: fn(&mut App), k: &Kit) -> El {
    row()
        .w_full()
        .items_center()
        .child(text(label).font(k.ty.text_small).color(k.c.text_base))
        .child(spacer())
        .child(
            Switch::new(on)
                .key(key)
                .label(label)
                .hide_label()
                .on_toggle(f)
                .build(k),
        )
}

fn material(s: &App, k: &Kit) -> El {
    const SIZES: [[f32; 2]; 3] = [[304.8, 304.8], [210.0, 297.0], [148.0, 210.0]];
    let known = SIZES.iter().position(|size| *size == s.settings.material);
    let selected = if s.custom_material {
        3
    } else {
        known.unwrap_or(3)
    };
    let mut out = section("Material", k).key("material").child(
        SegmentedControl::new(&["Mat", "A4", "A5", "Other"], Some(selected))
            .key("material-size")
            .label("Size of the material")
            .width(Some(INNER))
            .on_pick(|s: &mut App, i, _| {
                s.custom_material = i == 3;
                if let Some(size) = SIZES.get(i) {
                    s.change(|settings| settings.material = *size);
                }
            })
            .build(k),
    );
    if selected == 3 {
        out = out.child(pair(
            number(
                "material-width",
                "Width",
                "mm",
                &s.material_width,
                Field::MaterialWidth,
                |s| &mut s.material_width,
                k,
            ),
            number(
                "material-height",
                "Height",
                "mm",
                &s.material_height,
                Field::MaterialHeight,
                |s| &mut s.material_height,
                k,
            ),
        ));
    }
    if !s.settings.whole_mat() {
        out = out.child(note("Put it in the top left corner of the grid.", k));
    }
    out
}

fn pressures(now: u16, k: &Kit) -> El {
    const GRAMS: [u16; 3] = [pressure::PAPER, pressure::CAPTURED, pressure::CARDSTOCK];
    SegmentedControl::new(
        &["Paper", "Light card", "Card"],
        GRAMS.iter().position(|g| *g == now),
    )
    .key("pressures")
    .label("Pressure for")
    .width(Some(INNER))
    .on_pick(|s: &mut App, i, _| s.change(|v| v.pressure = GRAMS[i]))
    .build(k)
}

fn cut(s: &App, k: &Kit) -> El {
    let settings = &s.settings;
    let blade = settings.tool == Tool::Blade;
    let mut out = section("Tool", k)
        .key("cut")
        .child(
            SegmentedControl::new(&["Blade", "Pen"], Some(usize::from(!blade)))
                .key("tool")
                .label("Tool")
                .width(Some(INNER))
                .on_pick(|s: &mut App, i, _| {
                    s.choose_tool(if i == 0 { Tool::Blade } else { Tool::Pen });
                })
                .build(k),
        )
        .children(blade.then(|| pressures(settings.pressure, k)))
        .child(pair(
            number(
                "pressure",
                "Pressure",
                "g",
                &s.pressure,
                Field::Pressure,
                |s| &mut s.pressure,
                k,
            ),
            number(
                "speed",
                "Speed",
                "of 8",
                &s.speed,
                Field::Speed,
                |s| &mut s.speed,
                k,
            ),
        ))
        .child(row().w_full().child(number(
            "passes",
            "Times over each line",
            "×",
            &s.passes,
            Field::Passes,
            |s| &mut s.passes,
            k,
        )));
    if s.more {
        if blade {
            out = out
                .child(pair(
                    number("offset", "Blade offset", "mm", &s.blade_offset, Field::BladeOffset, |s| &mut s.blade_offset, k),
                    number("overlap", "Overlap", "mm", &s.overlap, Field::Overlap, |s| &mut s.overlap, k),
                ))
                .child(row().w_full().child(number(
                    "overcut",
                    "Cut past sharp points",
                    "mm",
                    &s.overcut,
                    Field::Overcut,
                    |s| &mut s.overcut,
                    k,
                )))
                .child(note(
                    "The offset is how far the tip trails the middle of the blade. The overlap closes shapes by cutting past their start. If sharp points stay attached, cut further past them.",
                    k,
                ));
        }
        out = out
            .child(toggle(
                "best-order",
                "Inside first, shortest way",
                settings.best_order,
                |s| s.change(|v| v.best_order = !v.best_order),
                k,
            ))
            .child(toggle(
                "y-up",
                "G-code starts at the bottom",
                settings.y_up,
                |s| s.change(|v| v.y_up = !v.y_up),
                k,
            ));
    }
    let label = if s.more {
        "Fewer settings"
    } else {
        "More settings"
    };
    out.child(
        row()
            .gap(8.0)
            .child(
                Button::new(label)
                    .on_press(|s: &mut App| s.more = !s.more)
                    .build(k)
                    .key("more"),
            )
            .children((!s.sheet.as_ref().is_some_and(Sheet::is_test)).then(|| {
                Button::new("Material card")
                    .on_press(|s: &mut App| s.open_card())
                    .build(k)
                    .key("material-card")
            })),
    )
}

/// The material card again, to click the cell that came out best.
fn cells(s: &App, k: &Kit) -> El {
    const NAMES: f32 = 32.0;
    const GAP: f32 = 4.0;
    let side = (INNER - NAMES) / PRESSURES.len() as f32 - GAP;
    let now = (
        s.settings.pressure,
        s.settings.speed,
        usize::from(s.settings.passes),
    );
    let word = |words: String, width: f32| {
        el().w(width)
            .center()
            .child(text(words).font(k.ty.text_xsmall).color(k.c.text_muted))
    };
    let mut grid = col().key("cells").gap(GAP).child(
        row()
            .gap(GAP)
            .child(word("g".into(), NAMES - GAP))
            .children(PRESSURES.map(|grams| word(grams.to_string(), side))),
    );
    for (line, (speed, passes)) in ROWS.into_iter().enumerate() {
        let name = match passes {
            1 => format!("S{speed}"),
            n => format!("{n}X"),
        };
        let cell = |(column, pressure): (usize, u16)| {
            let chosen = now == (pressure, speed, passes);
            let times = if passes == 1 {
                "once"
            } else {
                "over each line"
            };
            let label = match passes {
                1 => format!("{pressure} grams, speed {speed}, {times}"),
                n => format!("{pressure} grams, speed {speed}, {n} times {times}"),
            };
            el().key(format!("cell-{column}-{line}"))
                .size(side, side)
                .radius(4.0)
                .border(1.0, k.c.border_strong)
                .fill(if chosen { k.c.text_base } else { k.c.bg_base })
                .hover(k.c.layer_02)
                .role("button")
                .label(label)
                .a11y_selected(chosen)
                .focusable(true)
                .on_press(move |s: &mut App| s.pick_cell(pressure, speed, passes))
        };
        grid = grid.child(
            row()
                .gap(GAP)
                .child(word(name, NAMES - GAP).h(side))
                .children(PRESSURES.into_iter().enumerate().map(cell)),
        );
    }
    section("After cutting, click the best cell", k)
        .key("results")
        .child(note(
            "Peel the card off the mat. Take the lightest cell that comes out whole with clean corners.",
            k,
        ))
        .child(grid)
        .child(note(
            "Across is the pressure in grams. S is the speed. 2X and 3X follow each line two and three times.",
            k,
        ))
}

/// What to look for on the test sheet, and the settings that follow from it.
fn results(s: &App, k: &Kit) -> El {
    let v = &s.settings;
    let near = |values: &[f32], now: f32| values.iter().position(|x| (x - now).abs() < 0.005);
    let pick = |key: &'static str, values: &[f32], now: f32, set: fn(&mut Settings, usize)| {
        let labels: Vec<String> = values.iter().map(|v| calibration::label(*v)).collect();
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        SegmentedControl::new(&labels, near(values, now))
            .key(key)
            .label(key)
            .width(Some(INNER))
            .on_pick(move |s: &mut App, i, _| s.change(|v| set(v, i)))
            .build(k)
    };
    let row = |letter: &str, words: &str| note(format!("{letter}  {words}"), k);
    let mut out = section("After cutting, pick the best", k).key("results");
    if v.tool == Tool::Blade {
        out = out
            .child(row(
                "A",
                "The star with the sharpest points. This is the blade offset in mm.",
            ))
            .child(pick("Blade offset", &OFFSETS, v.blade_offset, |v, i| {
                v.blade_offset = OFFSETS[i]
            }))
            .child(row(
                "B",
                "The first square with closed sides. This is the overlap in mm.",
            ))
            .child(pick("Overlap", &OVERLAPS, v.overlap, |v, i| {
                v.overlap = OVERLAPS[i]
            }));
    }
    let passes = PASSES.map(|n| n as f32);
    out.child(row("C", "The first square that comes out by itself. This is how often to follow each line. If none does, raise the pressure and cut the sheet again."))
        .child(pick("Times over each line", &passes, v.passes.into(), |v, i| {
            v.passes = PASSES[i] as u8;
        }))
        .child(row("D E F", "The smallest hole, strip and point that did not tear. Keep your drawing larger than these."))
        .child(row("G", "Lines should be whole, without tears."))
        .child(row("+", "Corner marks are 120 and 160 mm apart, and 200 mm across. A broken mark means that the material slipped."))
}

fn placement(s: &App, sheet: &Sheet, k: &Kit) -> El {
    let action = |key: &'static str, label: &str, f: fn(&mut App)| {
        Button::new(label)
            .on_press(move |s: &mut App| f(s))
            .build(k)
            .key(key)
    };
    let mut out = section("Place on the mat", k).key("placement").child(pair(
        number(
            "left",
            "From left",
            "mm",
            &s.left,
            Field::Left,
            |s| &mut s.left,
            k,
        ),
        number(
            "top",
            "From top",
            "mm",
            &s.top,
            Field::Top,
            |s| &mut s.top,
            k,
        ),
    ));
    if !sheet.is_test() {
        out = out.child(pair(
            number(
                "width",
                "Width",
                "mm",
                &s.width,
                Field::Width,
                |s| &mut s.width,
                k,
            ),
            number(
                "height",
                "Height",
                "mm",
                &s.height,
                Field::Height,
                |s| &mut s.height,
                k,
            ),
        ));
    }
    out = out.child(
        row()
            .gap(8.0)
            .child(action("center", "Center", App::center))
            .children((!sheet.is_test()).then(|| action("fit", "Fit", App::fit)))
            .child(action("turn", "Turn", App::turn))
            .child(action("mirror", "Mirror", App::mirror)),
    );
    if !sheet.fits() {
        out = out.child(
            Callout::warning()
                .description(if sheet.is_test() {
                    "Part of the test sheet is outside the mat. Choose Center."
                } else {
                    "Part of the drawing is outside the mat. Move it, or choose Fit."
                })
                .build(k)
                .w(INNER),
        );
    } else if s.beside_material() {
        out = out.child(
            Callout::warning()
                .description("Part of the drawing is outside the material. The tool would touch the mat there.")
                .build(k)
                .w(INNER),
        );
    }
    out
}

fn machine(s: &App, k: &Kit) -> El {
    let selected = usize::from(s.settings.machine == Machine::Usb);
    let out = section("Machine", k).key("machine").child(
        SegmentedControl::new(&["Simulated", "USB"], Some(selected))
            .key("target")
            .label("Machine")
            .width(Some(INNER))
            .on_pick(|s: &mut App, i, _| {
                s.choose_machine(if i == 1 {
                    Machine::Usb
                } else {
                    Machine::Virtual
                });
            })
            .build(k),
    );
    if s.settings.machine == Machine::Virtual {
        let speeds = [1.0, 10.0, 100.0];
        return out
            .child(note(
                "Practice a whole job on screen. Nothing real moves.",
                k,
            ))
            .child(
                row()
                    .w_full()
                    .items_center()
                    .child(text("Speed").font(k.ty.text_small).color(k.c.text_base))
                    .child(spacer())
                    .child(
                        SegmentedControl::new(
                            &["Real", "10×", "100×"],
                            speeds.iter().position(|v| *v == s.haste),
                        )
                        .key("speed")
                        .label("Speed")
                        .width(Some(176.0))
                        .on_pick(move |s: &mut App, i, _| s.haste = speeds[i])
                        .build(k),
                    ),
            );
    }
    if s.asks_key() {
        return out.child(key_form(s, k));
    }
    out.child(note(
        if s.usb == Usb::Ready {
            "Your machine is connected."
        } else {
            "No machine found. Connect it with a USB cable, switch it on, and close other software that uses it."
        },
        k,
    ))
    .child(
        Button::new("Change model key…")
            .on_press(App::change_key)
            .build(k)
            .key("change-key")
            .self_start(),
    )
}

fn key_form(s: &App, k: &Kit) -> El {
    let mut buttons = row().key("key-buttons").gap(8.0).child(
        Button::new("Save key")
            .variant(ButtonVariant::Submit)
            .on_press(App::save_key)
            .build(k)
            .key("save-key"),
    );
    if s.changing_key {
        buttons = buttons.child(
            Button::new("Cancel")
                .on_press(App::close_key)
                .build(k)
                .key("cancel-key"),
        );
    }
    let mut out = col()
        .key("key-form")
        .gap(10.0)
        .child(
            note(
                "Offcut needs the model key of your machine: 64 characters, 0 to 9 and a to f.",
                k,
            )
            .key("key-note"),
        )
        .child(
            TextInput::new(&s.key_text)
                .secure()
                .label("Model key")
                .placeholder("Paste the model key")
                .invalid(s.key_error.is_some())
                .width(Some(INNER))
                .on_edit(|s: &mut App| &mut s.key_text)
                .on_submit(|s: &mut App, _: &mut Tx| s.save_key())
                .build(k)
                .key("model-key"),
        );
    if let Some(why) = &s.key_error {
        out = out.child(
            Callout::warning()
                .description(why.as_str())
                .build(k)
                .key("key-error")
                .w(INNER),
        );
    }
    out.child(buttons)
}

fn duration(seconds: u64) -> String {
    let minutes = (seconds + 30) / 60;
    match seconds {
        0..90 => format!("about {} seconds", seconds.div_ceil(10) * 10),
        90..5400 => format!("about {minutes} minutes"),
        _ => format!("about {} h {:02} min", minutes / 60, minutes % 60 / 5 * 5),
    }
}

/// 12345 becomes 12,345.
fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn start(s: &App, k: &Kit) -> El {
    let mut out = col().key("start-area").w_full().padding(PAD).gap(10.0);
    if let Some(sheet) = &s.sheet {
        let n = sheet.local.len();
        let lines = if n == 1 { "line" } else { "lines" };
        let time = duration(sheet.estimate(&s.settings.plan()).as_secs());
        out = out.child(note(format!("{} {lines}, {time}", grouped(n)), k));
        if let Some(why) = s.before_start() {
            out = out.child(note(why, k).key("before-start"));
        }
    }
    out.child(
        wide(
            Button::new("Start")
                .variant(ButtonVariant::Submit)
                .disabled(!s.can_start())
                .on_press(|s: &mut App| s.press_start()),
            k,
        )
        .key("start"),
    )
}

fn wide(button: Button, k: &Kit) -> El {
    button
        .control_size(ControlSize::ExtraLarge)
        .build(k)
        .w(INNER)
        .justify_center()
}

const STEPS: [(Option<Stage>, &str); 7] = [
    (None, "Connect"),
    (Some(Stage::LoadMat), "Load the mat"),
    (Some(Stage::MeasureMat), "Measure the mat"),
    (Some(Stage::PressGo), "Press Go"),
    (Some(Stage::Calibrate), "Check the tool"),
    (Some(Stage::Draw), "Follow the lines"),
    (Some(Stage::Unload), "Unload the mat"),
];

fn job_panel(job: &Job, k: &Kit) -> El {
    let (title, words) = headline(job);
    let failed = matches!(job.end, Some(Err(_)));
    let mut panel = col()
        .key("job")
        .w_full()
        .h_full()
        .padding(PAD)
        .gap(24.0)
        .child(
            col()
                .key("headline")
                .role("status")
                // Two lines of text, so that the buttons below stay in place.
                .min_h(74.0)
                .gap(6.0)
                .child(
                    text(title)
                        .font(TextStyle::new(22.0, 600.0).lh(28.0))
                        .color(if failed { k.c.danger.fg } else { k.c.text_base })
                        .wrap()
                        .w(INNER),
                )
                .child(note(words, k)),
        )
        .child(steps(job, k));
    if job.front.is_some() && job.running() {
        panel = panel.child(front_buttons(job, k));
    }
    panel = panel.child(spacer());
    if job.running() {
        let drawing = job.stage >= Some(Stage::Draw);
        let help = match (job.stopping(), drawing, job.front.is_some()) {
            (true, ..) => "Stopping…",
            (_, true, false) => {
                "If you stop, the machine still completes up to 4 lines. To halt it at once, press pause on the machine."
            }
            (_, true, true) => "If you stop, the machine still completes up to 4 lines.",
            _ => "",
        };
        if !help.is_empty() && job.stage != Some(Stage::Unload) {
            panel = panel.child(note(help, k));
        }
        let can_stop = !job.stopping() && job.stage != Some(Stage::Unload);
        panel.child(
            wide(
                Button::new("Stop")
                    .variant(ButtonVariant::Danger)
                    .disabled(!can_stop)
                    .on_press(|s: &mut App| s.job.iter().for_each(Job::stop)),
                k,
            )
            .key("stop"),
        )
    } else {
        panel.child(
            wide(
                Button::new("Back to the drawing")
                    .variant(ButtonVariant::Submit)
                    .on_press(|s: &mut App| s.close_job()),
                k,
            )
            .key("done"),
        )
    }
}

fn headline(job: &Job) -> (&'static str, String) {
    let count = format!(
        "{} of {} lines are done.",
        grouped(job.finished),
        grouped(job.total)
    );
    match &job.end {
        Some(Ok(Outcome::Finished)) => ("Finished", "All lines are done.".into()),
        Some(Ok(Outcome::Cancelled)) => ("Stopped", count),
        Some(Ok(Outcome::StoppedOnMachine)) => ("Stopped on the machine", count),
        Some(Err(why)) => ("The job failed", why.clone()),
        None => match job.stage {
            None => ("Connecting", "This takes a second.".into()),
            Some(Stage::LoadMat) => (
                "Load the mat",
                "Place the mat against the rollers and press Load on the machine.".into(),
            ),
            Some(Stage::MeasureMat) => ("Measuring the mat", "Keep your hands clear.".into()),
            Some(Stage::PressGo) => ("Press Go", "The machine is ready to start.".into()),
            Some(Stage::Calibrate) => ("Checking the tool", "Keep your hands clear.".into()),
            Some(Stage::Draw) => ("Working", count),
            Some(Stage::Unload) => ("Unload the mat", "Press Unload on the machine.".into()),
        },
    }
}

fn steps(job: &Job, k: &Kit) -> El {
    let done = mat::done_color(k.dark);
    let finished = matches!(job.end, Some(Ok(Outcome::Finished)));
    let current = STEPS.iter().position(|(stage, _)| *stage == job.stage);
    let current = current.unwrap_or(0);
    let mut list = col().key("steps").w_full().gap(9.0);
    for (i, (stage, label)) in STEPS.iter().enumerate() {
        let past = finished || i < current;
        let now = !finished && i == current;
        let dot = el().size(10.0, 10.0).radius(5.0);
        let dot = if past {
            dot.fill(done)
        } else if now {
            dot.border(3.0, done)
        } else {
            dot.border(1.5, k.c.border_strong)
        };
        let color = if now { k.c.text_base } else { k.c.text_muted };
        let font = if now {
            k.ty.text_small_medium
        } else {
            k.ty.text_small
        };
        list = list.child(
            row()
                .key(format!("step-{i}"))
                .items_center()
                .gap(12.0)
                .child(dot)
                .child(text(*label).font(font).color(color)),
        );
        if *stage == Some(Stage::Draw) {
            let share = job.finished as f32 / job.total.max(1) as f32;
            list = list.child(
                el().pl(22.0).w_full().child(
                    Progress::new(Some(share))
                        .label("Lines done")
                        .color(done)
                        .build(k)
                        .w(INNER - 22.0),
                ),
            );
        }
    }
    list
}

/// The panel of the virtual machine. The button that is needed now stands out.
fn front_buttons(job: &Job, k: &Kit) -> El {
    let wanted = match job.stage {
        Some(Stage::LoadMat) => Some(Press::Load),
        Some(Stage::PressGo) => Some(Press::Go),
        Some(Stage::Unload) => Some(Press::Unload),
        _ => None,
    };
    let button = |key: &'static str, label: &str, which: Press, enabled: bool| {
        let variant = if wanted == Some(which) {
            ButtonVariant::Contrast
        } else {
            ButtonVariant::Neutral
        };
        Button::new(label)
            .variant(variant)
            .state(if enabled {
                State::Rest
            } else {
                State::Disabled
            })
            .on_press(move |s: &mut App| {
                if let Some(front) = s.job.as_ref().and_then(|j| j.front.as_ref()) {
                    front.press(which);
                }
            })
            .build(k)
            .key(key)
    };
    let drawing = job.stage == Some(Stage::Draw);
    section("Buttons on the simulated machine", k)
        .key("front")
        .padding(14.0)
        .radius(12.0)
        .fill(k.c.layer_02)
        .child(
            row()
                .gap(6.0)
                .child(button(
                    "load",
                    "Load",
                    Press::Load,
                    wanted == Some(Press::Load),
                ))
                .child(button("go", "Go", Press::Go, wanted == Some(Press::Go)))
                .child(button("cancel", "Cancel", Press::Stop, drawing))
                .child(button(
                    "unload",
                    "Unload",
                    Press::Unload,
                    wanted == Some(Press::Unload),
                )),
        )
}

fn dialogs(s: &App, k: &Kit, layer: &mut Vec<El>) {
    let dismiss = |label: &str| {
        Button::new(label)
            .control_size(ControlSize::Large)
            .on_press(|s: &mut App| s.dialog = None)
            .build(k)
            .key("dismiss")
    };
    let body = |words: &str| {
        text(words)
            .font(k.ty.body)
            .color(k.c.text_muted)
            .wrap()
            .w_full()
    };
    rune_kit::Dialog::alert("start-usb", "Start on your machine?")
        .open(s.dialog == Some(Dialog::StartUsb))
        .width(440.0)
        .fit()
        .body_padded(true)
        .on_close(|s: &mut App| s.dialog = None)
        .child(body(
            &format!("{} Stay next to the machine, and be ready to press its pause button. The pressure is {} g. Try a new material on a piece of scrap first.", match s.settings.tool {
                Tool::Blade => "Put the blade in holder B, on the right.",
                Tool::Pen => "Put the pen in holder A, on the left.",
            }, s.settings.pressure),
        ))
        .footer(
            row().w_full().gap(8.0).child(spacer()).child(dismiss("Not now")).child(
                Button::new("Start")
                    .variant(ButtonVariant::Submit)
                    .control_size(ControlSize::Large)
                    .on_press(|s: &mut App| s.start())
                    .build(k)
                    .key("confirm-start"),
            ),
        )
        .build(k, layer);
    rune_kit::Dialog::alert("close-running", "The machine is still working")
        .open(s.dialog == Some(Dialog::CloseWhileRunning))
        .width(440.0)
        .fit()
        .body_padded(true)
        .on_close(|s: &mut App| s.dialog = None)
        .child(body(
            "Choose Stop and wait until the job has ended. Then you can close Offcut.",
        ))
        .footer(row().w_full().child(spacer()).child(dismiss("OK")))
        .build(k, layer);
}
