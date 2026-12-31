//! What the window shows, and what each action does to it.

use crate::picture::Picture;
use crate::run::{Job, Target, sentence};
pub use crate::settings::MM;
use crate::settings::{Settings, Tool};
use offcut_driver::calibration::{self, Vary};
use offcut_driver::crypto::{Profile, parse_key};
use offcut_driver::drawing::{Bounds, Drawing, Placement, place};
use offcut_driver::gcode::Origin;
use offcut_driver::job::MAT_INCHES;
use offcut_driver::link::find_port;
use offcut_driver::path::Point;
use offcut_driver::plan::{self, Cut, ROUNDING, order, plan_each};
use offcut_driver::pressure;
use rune::{AppHandle, TextEdit, Tx};
use rune_kit::NumberFieldState;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Inches per second in the one job we recorded.
const SPEED: f32 = 3.5;
/// Seconds to put the tool down, lift it and go to the next line, from the
/// first job on a real machine.
const LIFT: f32 = 1.3;
/// Seconds between Go and the first line in that job.
const PREPARATION: f32 = 13.0;
/// A pause in typing after which the preview follows.
const TYPING: Duration = Duration::from_millis(300);
const SNOWFLAKE: &str = include_str!("../../examples/snowflake.svg");
const FIRST_GCODE: &str = "\
G21 G90 ; millimetres
G0 X20 Y20
M3 ; tool down
G1 X60
G1 Y60
G3 X20 Y60 R20
G1 Y20
M5 ; tool up
";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Machine {
    Virtual,
    Usb,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialog {
    StartUsb,
    CloseWhileRunning,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Left,
    Top,
    Width,
    Height,
    Passes,
    Pressure,
    Speed,
    BladeOffset,
    Overlap,
    Overcut,
    MaterialWidth,
    MaterialHeight,
}

/// Whether a job can start on USB.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Usb {
    NoKey,
    NotFound,
    Ready,
}

#[derive(Clone)]
pub struct Sheet {
    pub name: String,
    pub skipped: Vec<&'static str>,
    /// The text of a G-code drawing.
    pub gcode: Option<String>,
    /// How each line of the test sheet differs from the settings. Empty for a drawing.
    vary: Vec<Vary>,
    /// In the order of the file.
    original: Drawing,
    /// In the order of the job.
    sorted: Vec<Vec<Point>>,
    pub placement: Placement,
    /// The lines at their size on the mat, from the corner of the drawing, in inches.
    pub local: Vec<Vec<Point>>,
    pub size: [f32; 2],
    length: f32,
    /// Changes when `local` changes.
    pub shape: u64,
    undo: Vec<Placement>,
    grabbed: Option<Placement>,
}

impl Sheet {
    fn new(name: String, drawing: Drawing, best_order: bool) -> Self {
        let placement = drawing.original();
        let mut sheet = Self {
            name,
            skipped: drawing.skipped.clone(),
            gcode: None,
            vary: vec![],
            original: drawing,
            sorted: vec![],
            placement,
            local: vec![],
            size: [0.0; 2],
            length: 0.0,
            shape: 0,
            undo: vec![],
            grabbed: None,
        };
        sheet.sort(best_order);
        sheet
    }

    fn test(name: &str, lines: Vec<(Vec<Point>, Vary)>) -> Self {
        let (paths, vary) = lines.into_iter().unzip();
        let drawing = Drawing {
            paths,
            skipped: vec![],
        };
        let mut sheet = Self::new(name.into(), drawing, false);
        sheet.vary = vary;
        sheet
    }

    /// The material card sets its own pressure, speed and passes.
    pub fn is_card(&self) -> bool {
        self.vary.iter().any(|v| matches!(v, Vary::Cell(..)))
    }

    /// The test sheet and the material card have a fixed size and order.
    pub fn is_test(&self) -> bool {
        !self.vary.is_empty()
    }

    fn cuts(&self, settings: &plan::Settings) -> Vec<Cut> {
        let lines = self.lines();
        plan_each(lines.iter().enumerate().map(|(i, line)| {
            let vary = self.vary.get(i).copied().unwrap_or(Vary::Nothing);
            (line.as_slice(), vary.apply(settings))
        }))
    }

    fn sort(&mut self, best_order: bool) {
        self.sorted = if best_order && !self.is_test() {
            order(&self.original.paths)
        } else {
            self.original.paths.clone()
        };
        self.reshape();
    }

    fn show(&mut self, placement: Placement) {
        let old = std::mem::replace(&mut self.placement, placement);
        // Moving a drawing leaves its shape alone.
        if (Placement {
            at: old.at,
            ..placement
        }) != old
        {
            self.reshape();
        }
    }

    fn reshape(&mut self) {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let corner = Point { x: 0.0, y: 0.0 };
        let placement = Placement {
            at: corner,
            ..self.placement
        };
        self.local = place(&self.sorted, &placement);
        self.size = Bounds::of(&self.local).map_or([0.0; 2], |b| [b.width(), b.height()]);
        self.length = self.local.iter().map(|line| length(line)).sum();
        self.shape = NEXT.fetch_add(1, Ordering::Relaxed);
    }

    /// The lines where they are on the mat, in inches.
    pub fn lines(&self) -> Vec<Vec<Point>> {
        place(&self.sorted, &self.placement)
    }

    pub fn bounds(&self) -> Bounds {
        let (at, [w, h]) = (self.placement.at, self.size);
        Bounds {
            min: at,
            max: Point {
                x: at.x + w,
                y: at.y + h,
            },
        }
    }

    fn inside(&self, [width, height]: [f32; 2]) -> bool {
        let b = self.bounds();
        b.min.x >= -ROUNDING
            && b.min.y >= -ROUNDING
            && b.max.x <= width + ROUNDING
            && b.max.y <= height + ROUNDING
    }

    pub fn fits(&self) -> bool {
        self.inside([MAT_INCHES; 2])
    }

    pub fn estimate(&self, settings: &plan::Settings) -> Duration {
        let mut seconds = PREPARATION;
        let mut last = None;
        for (i, line) in self.local.iter().enumerate() {
            let vary = self.vary.get(i).copied().unwrap_or(Vary::Nothing);
            let how = vary.apply(settings);
            let speed = SPEED * f32::from(how.force.speed) / f32::from(pressure::SPEED);
            seconds += how.passes as f32 * (length(line) / speed + LIFT);
            if last.replace(how.force).is_some_and(|f| f != how.force) {
                seconds += LIFT;
            }
        }
        Duration::from_secs_f32(seconds)
    }
}

fn length(line: &[Point]) -> f32 {
    line.windows(2)
        .map(|p| (p[1].x - p[0].x).hypot(p[1].y - p[0].y))
        .sum()
}

/// What another program copied. The same shape can be here in more than one form.
#[derive(Default)]
pub struct Clipboard {
    pub pdf: Option<Vec<u8>>,
    pub svg: Option<Vec<u8>>,
    pub text: String,
}

/// The G-code that is being written.
pub struct Editor {
    pub text: TextEdit,
    pub error: Option<String>,
    before: Option<Sheet>,
    changed: Option<Instant>,
}

pub struct App {
    pub handle: Option<AppHandle<App>>,
    pub sheet: Option<Sheet>,
    pub picture: RefCell<Picture>,
    pub editor: Option<Editor>,
    pub settings: Settings,
    /// None in tests, which must not touch the settings of the person.
    folder: Option<PathBuf>,
    pub more: bool,
    pub custom_material: bool,
    pub left: NumberFieldState,
    pub top: NumberFieldState,
    pub width: NumberFieldState,
    pub height: NumberFieldState,
    pub passes: NumberFieldState,
    pub pressure: NumberFieldState,
    pub speed: NumberFieldState,
    pub blade_offset: NumberFieldState,
    pub overlap: NumberFieldState,
    pub overcut: NumberFieldState,
    pub material_width: NumberFieldState,
    pub material_height: NumberFieldState,
    pub haste: f32,
    pub usb: Usb,
    key: Option<[u8; 32]>,
    port: Option<String>,
    /// What is being pasted, while there is no key or it is being changed.
    pub key_text: TextEdit,
    pub key_error: Option<String>,
    pub changing_key: bool,
    checked: Option<Instant>,
    pub job: Option<Job>,
    pub error: Option<String>,
    pub dialog: Option<Dialog>,
    pub drop: bool,
}

impl Default for App {
    fn default() -> Self {
        let empty = NumberFieldState::empty;
        let mut app = Self {
            handle: None,
            sheet: None,
            picture: RefCell::default(),
            editor: None,
            settings: Settings::default(),
            folder: None,
            more: false,
            custom_material: false,
            left: empty(),
            top: empty(),
            width: empty(),
            height: empty(),
            passes: empty(),
            pressure: empty(),
            speed: empty(),
            blade_offset: empty(),
            overlap: empty(),
            overcut: empty(),
            material_width: empty(),
            material_height: empty(),
            haste: 1.0,
            usb: Usb::NoKey,
            key: None,
            port: None,
            key_text: TextEdit::new("").secure(),
            key_error: None,
            changing_key: false,
            checked: None,
            job: None,
            error: None,
            dialog: None,
            drop: false,
        };
        app.refresh_fields();
        app
    }
}

/// Not in the settings, so that those can be shared.
const KEY_FILE: &str = "model-key";

/// Replaces the file in one step. Only this user can read it.
fn write_key(folder: &Path, key: &[u8; 32]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::create_dir_all(folder)?;
    let new = folder.join("model-key.new");
    let _ = std::fs::remove_file(&new);
    let mut options = std::fs::OpenOptions::new();
    let mut file = options
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&new)?;
    let digits: String = key.iter().map(|b| format!("{b:02x}")).collect();
    writeln!(file, "{digits}")?;
    std::fs::rename(new, folder.join(KEY_FILE))
}

/// `OFFCUT_DATA` keeps a development run away from the settings and key of the person.
fn data_folder() -> PathBuf {
    choose_folder(std::env::var_os("OFFCUT_DATA"), std::env::var_os("HOME"))
}

fn choose_folder(data: Option<OsString>, home: Option<OsString>) -> PathBuf {
    match data {
        Some(folder) if !folder.is_empty() => folder.into(),
        _ => PathBuf::from(home.unwrap_or_default()).join("Library/Application Support/Offcut"),
    }
}

impl App {
    /// The app as the person left it.
    pub fn launch() -> Self {
        Self::in_folder(data_folder())
    }

    pub fn in_folder(folder: PathBuf) -> Self {
        let settings = Settings::load(&folder.join("settings.toml"));
        let (key, key_error) = match std::fs::read_to_string(folder.join(KEY_FILE)) {
            Err(_) => (None, None),
            Ok(text) => match parse_key(&text) {
                Ok(key) => (Some(key), None),
                Err(_) => (
                    None,
                    Some("The saved model key is damaged. Paste it again.".into()),
                ),
            },
        };
        let mut app = Self {
            custom_material: !settings.whole_mat(),
            settings,
            folder: Some(folder),
            key,
            key_error,
            ..Self::default()
        };
        app.refresh_fields();
        app.check_usb();
        app
    }

    pub fn busy(&self) -> bool {
        self.job.as_ref().is_some_and(Job::running)
    }

    /// Whether the drawing and the settings can change now.
    fn editable(&self) -> bool {
        self.job.is_none()
    }

    /// In inches.
    pub fn material(&self) -> [f32; 2] {
        self.settings.material.map(|side| side / MM)
    }

    fn origin(&self) -> Origin {
        if self.settings.y_up {
            Origin::BottomLeft(self.material()[1])
        } else {
            Origin::TopLeft
        }
    }

    pub fn open(&mut self, path: &Path) {
        if self.busy() {
            return;
        }
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned();
        let svg = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("svg"));
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(_) if !path.exists() => {
                self.error = Some(format!(
                    "{name} is no longer there. It may have been moved or renamed."
                ));
                return;
            }
            Err(e) => {
                self.error = Some(format!("Could not open {name}: {e}."));
                return;
            }
        };
        let drawing = if svg {
            Drawing::from_svg(&text)
        } else {
            Drawing::from_gcode(&text, self.origin())
        };
        match drawing {
            Ok(drawing) => {
                self.set_drawing(name, drawing);
                if let Some(sheet) = &mut self.sheet {
                    sheet.gcode = (!svg).then_some(text);
                }
            }
            Err(e) => self.error = Some(format!("Could not open {name}: {e:#}.")),
        }
    }

    pub fn open_example(&mut self) {
        let drawing = Drawing::from_svg(SNOWFLAKE).expect("the example is valid");
        self.open_centered("snowflake.svg", drawing);
    }

    fn open_centered(&mut self, name: &str, drawing: Drawing) {
        self.set_drawing(name.into(), drawing);
        self.center();
        self.sheet.iter_mut().for_each(|s| s.undo.clear());
    }

    /// Not while G-code is being written, which would be lost.
    pub fn can_paste(&self) -> bool {
        !self.busy() && self.editor.is_none()
    }

    /// Opens a copied shape in the middle of the material.
    pub fn paste(&mut self, copied: &Clipboard) {
        if !self.can_paste() {
            return;
        }
        // A PDF comes first because its units have a fixed size.
        let pdf = copied.pdf.as_deref().map(Drawing::from_pdf);
        let text = copied
            .text
            .contains("<svg")
            .then_some(copied.text.as_bytes());
        let svg = [copied.svg.as_deref(), text].into_iter().flatten();
        let svg = svg.map(|svg| Drawing::from_svg(&String::from_utf8_lossy(svg)));
        let mut why = None;
        for drawing in pdf.into_iter().chain(svg) {
            match drawing {
                Ok(drawing) => return self.open_centered("Pasted shape", drawing),
                Err(e) => why = why.or(Some(format!("Could not paste: {e:#}."))),
            }
        }
        self.error = Some(why.unwrap_or_else(|| {
            "There is no shape to paste. Copy one in your drawing program first.".into()
        }));
    }

    pub fn open_test_sheet(&mut self) {
        self.open_test(Sheet::test("Test sheet", calibration::sheet()));
    }

    pub fn open_card(&mut self) {
        self.open_test(Sheet::test(
            "Material card",
            calibration::card(*pressure::RANGE.end()),
        ));
    }

    fn open_test(&mut self, sheet: Sheet) {
        if self.busy() {
            return;
        }
        self.set_drawing(String::new(), Drawing::default());
        self.sheet = Some(sheet);
        self.set_field(Field::Left, Some(10.0));
        self.set_field(Field::Top, Some(10.0));
        self.sheet.iter_mut().for_each(|s| s.undo.clear());
    }

    /// Takes the settings of one cell of the material card.
    pub fn pick_cell(&mut self, pressure: u16, speed: u8, passes: usize) {
        self.change(|s| {
            (s.pressure, s.speed, s.passes) = (pressure, speed, passes as u8);
        });
    }

    /// Many small shapes, to see how the app keeps up.
    #[doc(hidden)]
    pub fn open_large(&mut self, count: usize) {
        let across = (count as f32).sqrt().ceil();
        let cell = 11.0 / across;
        let shape = |i: usize| {
            let (column, row) = (i as f32 % across, (i as f32 / across).floor());
            let points = 12 + i % 24;
            let at = |j: usize| {
                let (sin, cos) = (j as f32 / points as f32 * std::f32::consts::TAU).sin_cos();
                let r = cell * if j.is_multiple_of(2) { 0.42 } else { 0.25 };
                Point {
                    x: 0.5 + cell * (column + 0.5) + r * cos,
                    y: 0.5 + cell * (row + 0.5) + r * sin,
                }
            };
            (0..=points).map(at).collect()
        };
        let drawing = Drawing {
            paths: (0..count).map(shape).collect(),
            skipped: vec![],
        };
        self.set_drawing("large.svg".into(), drawing);
    }

    pub fn set_drawing(&mut self, name: String, drawing: Drawing) {
        if self.busy() {
            return;
        }
        self.error = None;
        self.job = None;
        self.editor = None;
        self.sheet = Some(Sheet::new(name, drawing, self.settings.best_order));
        self.refresh_fields();
    }

    /// Opens the G-code of the drawing, or a first example.
    pub fn write_gcode(&mut self) {
        if !self.editable() || self.editor.is_some() {
            return;
        }
        self.error = None;
        let text = self.sheet.as_ref().and_then(|s| s.gcode.clone());
        let new = text.is_none();
        self.editor = Some(Editor {
            text: TextEdit::new(text.unwrap_or_else(|| FIRST_GCODE.into())),
            error: None,
            before: self.sheet.clone(),
            changed: None,
        });
        if new {
            self.sheet = None;
            self.read_editor();
        }
    }

    pub fn typed(&mut self, tx: &mut Tx) {
        if let Some(editor) = &mut self.editor {
            editor.changed = Some(Instant::now());
            tx.wake_after(TYPING);
        }
    }

    /// Shows the G-code in the editor on the mat, or what is wrong with it.
    pub fn read_editor(&mut self) {
        let origin = self.origin();
        let Some(editor) = &mut self.editor else {
            return;
        };
        editor.changed = None;
        let text = editor.text.text.to_string();
        match Drawing::from_gcode(&text, origin) {
            Ok(drawing) => {
                editor.error = None;
                let name = self.sheet.as_ref().map(|s| s.name.clone());
                let name = name.unwrap_or_else(|| "Untitled.gcode".into());
                let mut sheet = Sheet::new(name, drawing, self.settings.best_order);
                sheet.gcode = Some(text);
                self.sheet = Some(sheet);
                self.refresh_fields();
            }
            Err(e) => {
                let words = format!("{e:#}.");
                let mut chars = words.chars();
                let first = chars.next().map(|c| c.to_ascii_uppercase());
                editor.error = Some(first.into_iter().chain(chars).collect());
            }
        }
    }

    /// Keeps the drawing. The editor stays open while there is a mistake.
    pub fn finish_editor(&mut self) {
        if self.editor.as_ref().is_some_and(|e| e.changed.is_some()) {
            self.read_editor();
        }
        if self.editor.as_ref().is_some_and(|e| e.error.is_none()) {
            self.editor = None;
        }
    }

    pub fn cancel_editor(&mut self) {
        if let Some(editor) = self.editor.take() {
            self.sheet = editor.before;
            self.refresh_fields();
        }
    }

    pub fn save_editor(&mut self, path: &Path) {
        let Some(editor) = &self.editor else { return };
        let text: &str = &editor.text.text;
        match std::fs::write(path, text) {
            Ok(()) => {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
                if let (Some(sheet), Some(name)) = (&mut self.sheet, name) {
                    sheet.name = name;
                }
            }
            Err(e) => self.error = Some(format!("Could not save the file: {e}.")),
        }
    }

    fn refresh_fields(&mut self) {
        let round = |mm: f32, digits: f64| Some((f64::from(mm) * digits).round() / digits);
        let s = &self.settings;
        self.passes.set_value(Some(f64::from(s.passes)));
        self.pressure.set_value(Some(f64::from(s.pressure)));
        self.speed.set_value(Some(f64::from(s.speed)));
        self.blade_offset.set_value(round(s.blade_offset, 100.0));
        self.overlap.set_value(round(s.overlap, 10.0));
        self.overcut.set_value(round(s.overcut, 10.0));
        self.material_width.set_value(round(s.material[0], 10.0));
        self.material_height.set_value(round(s.material[1], 10.0));
        let Some(sheet) = &self.sheet else { return };
        let b = sheet.bounds();
        self.left.set_value(round(b.min.x * MM, 10.0));
        self.top.set_value(round(b.min.y * MM, 10.0));
        self.width.set_value(round(b.width() * MM, 10.0));
        self.height.set_value(round(b.height() * MM, 10.0));
    }

    pub fn change(&mut self, change: impl FnOnce(&mut Settings)) {
        if !self.editable() {
            return;
        }
        let old = self.settings.clone();
        change(&mut self.settings);
        self.settings = self.settings.clone().checked();
        if self.settings != old {
            if self.settings.best_order != old.best_order {
                let best = self.settings.best_order;
                self.sheet.iter_mut().for_each(|s| s.sort(best));
            }
            let moved = self.settings.y_up && self.settings.material[1] != old.material[1];
            if self.settings.y_up != old.y_up || moved {
                self.read_gcode_again();
            }
            self.save_settings();
        }
        self.refresh_fields();
    }

    fn save_settings(&mut self) {
        if let Some(folder) = &self.folder
            && let Err(e) = self.settings.save(&folder.join("settings.toml"))
        {
            self.error = Some(format!("Could not save the settings: {e}."));
        }
    }

    /// The zero of the G-code has moved. A drawing that was placed by hand stays.
    fn read_gcode_again(&mut self) {
        let origin = self.origin();
        let best = self.settings.best_order;
        if let Some(sheet) = &mut self.sheet
            && let Some(text) = &sheet.gcode
            && let Ok(drawing) = Drawing::from_gcode(text, origin)
        {
            let mut next = Sheet::new(sheet.name.clone(), drawing, best);
            next.gcode = Some(text.clone());
            if !sheet.undo.is_empty() {
                next.show(sheet.placement);
                next.undo = std::mem::take(&mut sheet.undo);
            }
            *sheet = next;
        }
    }

    /// Changes the placement as one step that can be undone.
    fn place(&mut self, change: impl FnOnce(&Sheet, [f32; 2]) -> Placement) {
        if !self.editable() {
            return;
        }
        let material = self.material();
        if let Some(sheet) = &mut self.sheet {
            let mut next = change(sheet, material);
            if sheet.is_test() {
                next.scale = 1.0;
            }
            if next != sheet.placement {
                sheet.undo.push(sheet.placement);
                sheet.show(next);
            }
        }
        self.refresh_fields();
    }

    pub fn can_undo(&self) -> bool {
        self.editable() && self.sheet.as_ref().is_some_and(|s| !s.undo.is_empty())
    }

    pub fn undo(&mut self) {
        if self.can_undo()
            && let Some(sheet) = &mut self.sheet
            && let Some(last) = sheet.undo.pop()
        {
            sheet.show(last);
            self.refresh_fields();
        }
    }

    pub fn set_field(&mut self, field: Field, value: Option<f64>) {
        let Some(value) = value.map(|v| v as f32) else {
            self.refresh_fields();
            return;
        };
        match field {
            Field::Passes => self.change(|s| s.passes = value.round().clamp(1.0, 10.0) as u8),
            Field::Pressure => {
                self.change(|s| s.pressure = value.round().clamp(0.0, 1000.0) as u16)
            }
            Field::Speed => self.change(|s| s.speed = value.round().clamp(0.0, 100.0) as u8),
            Field::BladeOffset => self.change(|s| s.blade_offset = value),
            Field::Overlap => self.change(|s| s.overlap = value),
            Field::Overcut => self.change(|s| s.overcut = value),
            Field::MaterialWidth => self.change(|s| s.material[0] = value),
            Field::MaterialHeight => self.change(|s| s.material[1] = value),
            _ => self.place(|sheet, _| {
                let (mut p, b) = (sheet.placement, sheet.bounds());
                let value = value / MM;
                // A field shows tenths, so leaving it unchanged must not move anything.
                let same = |old: f32| ((old - value) * MM).abs() < 0.051;
                match field {
                    Field::Left if !same(b.min.x) => p.at.x = value,
                    Field::Top if !same(b.min.y) => p.at.y = value,
                    Field::Width if !same(b.width()) && value > 0.0 && b.width() > 0.0 => {
                        p.scale *= value / b.width();
                    }
                    Field::Height if !same(b.height()) && value > 0.0 && b.height() > 0.0 => {
                        p.scale *= value / b.height();
                    }
                    _ => {}
                }
                p
            }),
        }
    }

    pub fn nudge(&mut self, dx_mm: f32, dy_mm: f32) {
        self.place(|sheet, _| {
            let mut p = sheet.placement;
            p.at.x += dx_mm / MM;
            p.at.y += dy_mm / MM;
            p
        });
    }

    /// Turns a quarter clockwise around the middle.
    pub fn turn(&mut self) {
        self.place(|sheet, _| {
            let (mut p, [w, h]) = (sheet.placement, sheet.size);
            p.turns = (p.turns + 1) % 4;
            p.at.x += (w - h) / 2.0;
            p.at.y -= (w - h) / 2.0;
            p
        });
    }

    /// Swaps left and right as they are on the mat now.
    pub fn mirror(&mut self) {
        self.place(|sheet, _| {
            let mut p = sheet.placement;
            p.mirrored = !p.mirrored;
            if p.turns % 2 == 1 {
                p.turns = (p.turns + 2) % 4;
            }
            p
        });
    }

    pub fn center(&mut self) {
        self.place(|sheet, [width, height]| {
            let (mut p, [w, h]) = (sheet.placement, sheet.size);
            p.at = Point {
                x: (width - w) / 2.0,
                y: (height - h) / 2.0,
            };
            p
        });
    }

    /// Makes the drawing as large as the material allows, with a margin.
    pub fn fit(&mut self) {
        if self.sheet.as_ref().is_some_and(Sheet::is_test) {
            return self.center();
        }
        self.place(|sheet, [width, height]| {
            let margin = (10.0 / MM).min(width.min(height) / 10.0);
            let (mut p, [w, h]) = (sheet.placement, sheet.size);
            let room = |side: f32, of: f32| (side - 2.0 * margin) / of.max(1e-3);
            let factor = room(width, w).min(room(height, h));
            p.scale *= factor;
            p.at = Point {
                x: (width - w * factor) / 2.0,
                y: (height - h * factor) / 2.0,
            };
            p
        });
    }

    /// Starts a drag if `at` (inches) is on the drawing.
    pub fn grab(&mut self, at: Point) {
        const REACH: f32 = 4.0 / MM;
        if !self.editable() {
            return;
        }
        if let Some(sheet) = &mut self.sheet {
            let b = sheet.bounds();
            let hit = (b.min.x - REACH..=b.max.x + REACH).contains(&at.x)
                && (b.min.y - REACH..=b.max.y + REACH).contains(&at.y);
            sheet.grabbed = hit.then_some(sheet.placement);
        }
    }

    pub fn drag(&mut self, dx: f32, dy: f32) {
        if let Some(sheet) = &mut self.sheet
            && let Some(mut p) = sheet.grabbed
        {
            p.at.x += dx;
            p.at.y += dy;
            sheet.show(p);
            self.refresh_fields();
        }
    }

    pub fn release(&mut self) {
        if let Some(sheet) = &mut self.sheet
            && let Some(start) = sheet.grabbed.take()
            && start != sheet.placement
        {
            sheet.undo.push(start);
        }
    }

    /// Whether a part of the drawing misses the material but not the mat.
    pub fn beside_material(&self) -> bool {
        let material = self.material();
        let sheet = self.sheet.as_ref();
        sheet.is_some_and(|s| s.fits() && !s.inside(material))
    }

    pub fn can_start(&self) -> bool {
        self.editable()
            && self.editor.is_none()
            && self.sheet.as_ref().is_some_and(Sheet::fits)
            && (self.settings.machine == Machine::Virtual || self.usb == Usb::Ready)
    }

    /// What to do before a job with this drawing can start.
    pub fn before_start(&self) -> Option<&'static str> {
        if !self.sheet.as_ref()?.fits() {
            return Some("Move the drawing onto the mat to start.");
        }
        match (self.settings.machine, &self.usb) {
            (Machine::Virtual, _) | (_, Usb::Ready) => None,
            (_, Usb::NotFound) => Some("Connect your machine to start."),
            (_, Usb::NoKey) => Some("Enter the model key under Machine to start."),
        }
    }

    /// Asks first when a real machine would move.
    pub fn press_start(&mut self) {
        if !self.can_start() {
            return;
        }
        match self.settings.machine {
            Machine::Virtual => self.start(),
            Machine::Usb => self.dialog = Some(Dialog::StartUsb),
        }
    }

    pub fn start(&mut self) {
        self.dialog = None;
        if !self.can_start() {
            return;
        }
        let logs = self.folder.clone().unwrap_or_else(data_folder);
        let target = match (self.settings.machine, self.key, &self.port) {
            (Machine::Virtual, ..) => Target::Virtual { haste: self.haste },
            (Machine::Usb, Some(aux2), Some(port)) => Target::Usb {
                profile: Profile {
                    port: port.clone(),
                    aux2,
                },
                logs: logs.join("Run logs"),
            },
            (Machine::Usb, ..) => return,
        };
        let handle = self.handle.clone();
        let wake = move || {
            if let Some(handle) = &handle {
                handle.wake();
            }
        };
        if let Some(sheet) = &self.sheet {
            let cuts = sheet.cuts(&self.settings.plan());
            self.job = Some(Job::start(target, cuts, wake));
        }
    }

    pub fn close_job(&mut self) {
        if !self.busy() {
            self.job = None;
        }
    }

    /// A virtual job can be dropped. A real machine would be left in a session.
    pub fn may_close(&mut self) -> bool {
        let real = self
            .job
            .as_ref()
            .is_some_and(|j| j.running() && j.front.is_none());
        if real {
            self.dialog = Some(Dialog::CloseWhileRunning);
        }
        !real
    }

    pub fn save_key(&mut self) {
        self.key_error = match self.store_key() {
            Ok(()) => {
                self.close_key();
                None
            }
            Err(why) => Some(why),
        };
        self.check_usb();
    }

    fn store_key(&mut self) -> Result<(), String> {
        let key = parse_key(&self.key_text.text).map_err(|e| sentence(&e.to_string()))?;
        if let Some(folder) = &self.folder {
            write_key(folder, &key).map_err(|e| format!("Could not save the model key: {e}."))?;
        }
        self.key = Some(key);
        Ok(())
    }

    /// Whether the field for the model key is on screen.
    pub fn asks_key(&self) -> bool {
        self.settings.machine == Machine::Usb && (self.usb == Usb::NoKey || self.changing_key)
    }

    pub fn change_key(&mut self) {
        self.changing_key = true;
    }

    /// Forgets what was pasted. A key that was saved before stays.
    pub fn close_key(&mut self) {
        self.changing_key = false;
        self.key_text = TextEdit::new("").secure();
        self.key_error = None;
    }

    fn check_usb(&mut self) {
        self.checked = Some(Instant::now());
        self.port = self.key.and_then(|_| find_port());
        self.usb = match (&self.key, &self.port) {
            (None, _) => Usb::NoKey,
            (_, None) => Usb::NotFound,
            _ => Usb::Ready,
        };
    }

    pub fn choose_machine(&mut self, machine: Machine) {
        self.change(|s| s.machine = machine);
        if machine == Machine::Usb {
            self.check_usb();
        }
    }

    /// A pen and a blade each start with their usual pressure.
    pub fn choose_tool(&mut self, tool: Tool) {
        self.change(|s| {
            if s.tool != tool {
                s.tool = tool;
                s.pressure = match tool {
                    Tool::Blade => pressure::PAPER,
                    Tool::Pen => pressure::PEN,
                };
            }
        });
    }

    /// Returns true if the window has to be drawn again.
    pub fn poll(&mut self, tx: &mut Tx) -> bool {
        const USB: Duration = Duration::from_secs(1);
        let mut changed = self.job.as_mut().is_some_and(Job::poll);
        let typed = self.editor.as_ref().and_then(|e| e.changed);
        if let Some(at) = typed {
            if at.elapsed() >= TYPING {
                self.read_editor();
                changed = true;
            } else {
                tx.wake_after(TYPING);
            }
        }
        if self.settings.machine == Machine::Usb && self.job.is_none() {
            if self.checked.is_none_or(|t| t.elapsed() >= USB) {
                let before = self.usb.clone();
                self.check_usb();
                changed |= before != self.usb;
            }
            tx.wake_after(USB);
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_development_run_has_its_own_folder() {
        let home = || Some("/home".into());
        let usual = Path::new("/home/Library/Application Support/Offcut");
        assert_eq!(
            choose_folder(Some("/dev".into()), home()),
            Path::new("/dev")
        );
        assert_eq!(choose_folder(Some("".into()), home()), usual);
        assert_eq!(choose_folder(None, home()), usual);
    }
}
