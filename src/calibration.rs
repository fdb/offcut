//! A sheet to cut from a material before the real job. Each patch shows one
//! thing that can go wrong, and most rows vary one setting from left to right.

use crate::path::Point;
use crate::plan::Settings;
use crate::pressure::{Force, SPEED};
use std::f32::consts::{PI, TAU};

const MM: f32 = 25.4;

/// Between the middles of the corner marks, in mm. The diagonal is 200 mm.
pub const MARKS: [f32; 2] = [120.0, 160.0];
/// Half of a corner mark, in mm.
const ARM: f32 = 3.0;

/// Row A, in mm.
pub const OFFSETS: [f32; 7] = [0.0, 0.2, 0.3, 0.4, 0.5, 0.6, 0.8];
/// Row B, in mm.
pub const OVERLAPS: [f32; 7] = [0.0, 0.2, 0.5, 1.0, 2.0, 3.0, 4.0];
/// Row C.
pub const PASSES: [usize; 7] = [1, 2, 3, 4, 5, 6, 8];
/// Row D, diameters in mm.
pub const HOLES: [f32; 7] = [10.0, 8.0, 6.0, 4.0, 3.0, 2.0, 1.0];
/// Row E, widths in mm.
pub const STRIPS: [f32; 7] = [3.0, 2.0, 1.5, 1.0, 0.7, 0.5, 0.3];
/// Row F, in degrees.
pub const POINTS: [f32; 7] = [90.0, 60.0, 45.0, 30.0, 20.0, 10.0, 5.0];

/// Columns of the material card, in grams.
pub const PRESSURES: [u16; 8] = [70, 100, 126, 160, 214, 260, 300, 350];
/// Rows of the material card: the speed, and how many times the line is followed.
pub const ROWS: [(u8, usize); 6] = [(1, 1), (2, 1), (4, 1), (8, 1), (4, 2), (4, 3)];
/// Between two cells, in mm.
const CELL: f32 = 14.0;

/// What a line does differently from the settings of the job.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Vary {
    Nothing,
    /// In mm. A pen has none, so this changes nothing for it.
    Offset(f32),
    /// In mm.
    Overlap(f32),
    Passes(usize),
    /// A cell of the material card.
    Cell(Force, usize),
    /// Text on the material card. It is only scratched, so that it cannot tear.
    Text,
}

impl Vary {
    pub fn apply(self, settings: &Settings) -> Settings {
        let mut out = settings.clone();
        match (self, &mut out.blade) {
            (Self::Offset(mm), Some(blade)) => {
                blade.offset = mm / MM;
                // A cut past the point would hide a wrong offset.
                blade.overcut = 0.0;
            }
            (Self::Overlap(mm), Some(blade)) => blade.overlap = mm / MM,
            (Self::Passes(n), _) => out.passes = n,
            (Self::Cell(force, n), _) => {
                // The card goes lighter than a pen can.
                let range = out.force.tool.range();
                out.force = Force {
                    tool: out.force.tool,
                    pressure: force.pressure.clamp(*range.start(), *range.end()),
                    ..force
                };
                out.passes = n;
            }
            (Self::Text, _) => {
                out.passes = 1;
                out.force = Force {
                    tool: out.force.tool,
                    pressure: PRESSURES[1],
                    speed: SPEED,
                };
            }
            _ => {}
        }
        out
    }
}

/// As it is written on the sheet: .4 for 0.4.
pub fn label(value: f32) -> String {
    let text = value.to_string();
    match text.strip_prefix("0.") {
        Some(rest) => format!(".{rest}"),
        None => text,
    }
}

/// Every combination of pressure with speed or passes. Goes from light to heavy,
/// so a cell that tears cannot spoil the ones that matter for a thin material.
/// Pressures above `heaviest` are left out, because they would cut into the mat.
pub fn card(heaviest: u16) -> Vec<(Vec<Point>, Vary)> {
    let pressures = || PRESSURES.into_iter().filter(|p| *p <= heaviest).enumerate();
    let mut s = Sheet(vec![]);
    s.write_as("P", 0.0, 0.0, Vary::Text);
    for (column, grams) in pressures() {
        let words = grams.to_string();
        let x = 16.0 + CELL * column as f32;
        s.write_as(&words, x - width(&words) / 2.0, 0.0, Vary::Text);
    }
    for (row, (speed, passes)) in ROWS.iter().enumerate() {
        let words = match passes {
            1 => format!("S{speed}"),
            n => format!("{n}X"),
        };
        s.write_as(&words, 0.0, 9.7 + CELL * row as f32, Vary::Text);
    }
    for (column, pressure) in pressures() {
        for (row, (speed, passes)) in ROWS.into_iter().enumerate() {
            let x = 16.0 + CELL * column as f32;
            let y = 11.5 + CELL * row as f32;
            let force = Force {
                pressure,
                speed,
                ..Force::default()
            };
            s.add(cell(x, y), Vary::Cell(force, passes));
        }
    }
    s.0
}

/// The lines in the order to cut them, in inches from the corner of the sheet.
/// The order and the size are a part of the test, so keep both.
pub fn sheet() -> Vec<(Vec<Point>, Vary)> {
    let mut s = Sheet(vec![]);
    s.marks(-1.0);
    s.row(0, "A", &OFFSETS, |s, x, y, mm| {
        s.add(star(x, y), Vary::Offset(mm));
    });
    let mut clockwise = false;
    s.row(1, "B", &OVERLAPS, |s, x, y, mm| {
        // The blade has to turn around before each square.
        clockwise = !clockwise;
        s.add(square(x, y, 5.0, clockwise), Vary::Overlap(mm));
    });
    s.row(2, "C", &PASSES.map(|n| n as f32), |s, x, y, n| {
        s.add(square(x, y, 5.0, true), Vary::Passes(n as usize));
    });
    s.row(3, "D", &HOLES, |s, x, y, mm| {
        s.add(circle(x, y, mm / 2.0), Vary::Nothing);
    });
    s.row(4, "E", &STRIPS, |s, x, y, mm| {
        for side in [-0.5, 0.5] {
            let x = x + side * mm;
            s.add(vec![(x, y - 6.0), (x, y + 6.0)], Vary::Nothing);
        }
    });
    s.row(5, "F", &POINTS, |s, x, y, degrees| {
        let (sin, cos) = (degrees / 2.0).to_radians().sin_cos();
        let leg = (6.0 / sin).min(12.0);
        let (dx, bottom) = (leg * sin, y - 6.0 + leg * cos);
        s.add(
            vec![(x - dx, bottom), (x, y - 6.0), (x + dx, bottom)],
            Vary::Nothing,
        );
    });
    s.write("G", 4.0, 135.0);
    for line in endurance() {
        s.add(line, Vary::Nothing);
    }
    s.marks(1.0);
    s.0
}

type Line = Vec<(f32, f32)>;

struct Sheet(Vec<(Vec<Point>, Vary)>);

impl Sheet {
    /// In mm from the middle of the first corner mark.
    fn add(&mut self, line: Line, vary: Vary) {
        let inches = |v: f32| (v + ARM) / MM;
        let line = line.into_iter().map(|(x, y)| Point {
            x: inches(x),
            y: inches(y),
        });
        self.0.push((line.collect(), vary));
    }

    /// One half of each corner mark. The other half comes at the end of the
    /// job, so a mat or material that slips breaks the marks.
    fn marks(&mut self, half: f32) {
        let [w, h] = MARKS;
        for (x, y) in [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)] {
            let end = half * ARM;
            self.add(vec![(x + end, y), (x, y)], Vary::Nothing);
            self.add(vec![(x, y + end), (x, y)], Vary::Nothing);
        }
    }

    fn row(
        &mut self,
        i: usize,
        name: &str,
        values: &[f32],
        mut patch: impl FnMut(&mut Self, f32, f32, f32),
    ) {
        let top = 5.0 + 19.5 * i as f32;
        self.write(name, 4.0, top + 4.2);
        for (column, value) in values.iter().enumerate() {
            let x = 20.0 + 15.0 * column as f32;
            patch(self, x, top + 6.0, *value);
            let label = label(*value);
            self.write(&label, x - width(&label) / 2.0, top + 13.3);
        }
    }

    fn write(&mut self, words: &str, x: f32, y: f32) {
        self.write_as(words, x, y, Vary::Nothing);
    }

    fn write_as(&mut self, words: &str, mut x: f32, y: f32, vary: Vary) {
        for c in words.chars() {
            for line in glyph(c) {
                let at = |(gx, gy): &(f32, f32)| (x + gx * UNIT, y + gy * UNIT);
                self.add(line.iter().map(at).collect(), vary);
            }
            x += advance(c);
        }
    }
}

/// Characters are 2 units wide and 4 high.
const UNIT: f32 = 0.9;

fn advance(c: char) -> f32 {
    UNIT * if c == '.' { 1.0 } else { 3.0 }
}

fn width(words: &str) -> f32 {
    words.chars().map(advance).sum::<f32>() - UNIT
}

/// Single lines that never close, so that no part of a character falls out.
fn glyph(c: char) -> &'static [&'static [(f32, f32)]] {
    match c {
        '0' => &[&[
            (0.7, 0.0),
            (0.0, 0.0),
            (0.0, 4.0),
            (2.0, 4.0),
            (2.0, 0.0),
            (1.3, 0.0),
        ]],
        '1' => &[&[(1.0, 0.0), (1.0, 4.0)]],
        '2' => &[&[
            (0.0, 0.0),
            (2.0, 0.0),
            (2.0, 2.0),
            (0.0, 2.0),
            (0.0, 4.0),
            (2.0, 4.0),
        ]],
        '3' => &[
            &[(0.0, 0.0), (2.0, 0.0), (2.0, 4.0), (0.0, 4.0)],
            &[(0.3, 2.0), (1.4, 2.0)],
        ],
        '4' => &[
            &[(0.0, 0.0), (0.0, 2.0), (1.4, 2.0)],
            &[(2.0, 0.0), (2.0, 4.0)],
        ],
        '5' | 'S' => &[&[
            (2.0, 0.0),
            (0.0, 0.0),
            (0.0, 2.0),
            (2.0, 2.0),
            (2.0, 4.0),
            (0.0, 4.0),
        ]],
        '6' => &[&[
            (2.0, 0.0),
            (0.0, 0.0),
            (0.0, 4.0),
            (2.0, 4.0),
            (2.0, 2.0),
            (0.6, 2.0),
        ]],
        '7' => &[&[(0.0, 0.0), (2.0, 0.0), (2.0, 4.0)]],
        '8' => &[&[
            (2.0, 1.4),
            (2.0, 0.0),
            (0.0, 0.0),
            (0.0, 4.0),
            (2.0, 4.0),
            (2.0, 2.0),
            (0.6, 2.0),
        ]],
        '9' => &[&[
            (1.4, 2.0),
            (0.0, 2.0),
            (0.0, 0.0),
            (2.0, 0.0),
            (2.0, 4.0),
            (0.0, 4.0),
        ]],
        '.' => &[&[(0.0, 3.2), (0.0, 4.0)]],
        'P' => &[&[(0.0, 4.0), (0.0, 0.0), (2.0, 0.0), (2.0, 2.0), (0.6, 2.0)]],
        'X' => &[&[(0.0, 0.0), (2.0, 4.0)], &[(2.0, 0.0), (0.0, 4.0)]],
        'A' => &[
            &[(0.0, 4.0), (0.0, 0.0), (2.0, 0.0), (2.0, 4.0)],
            &[(0.5, 2.0), (1.5, 2.0)],
        ],
        'B' => &[
            &[(0.5, 0.0), (2.0, 1.0), (0.6, 2.0), (2.0, 3.0), (0.5, 4.0)],
            &[(0.0, 0.0), (0.0, 4.0)],
        ],
        'C' => &[&[(2.0, 0.0), (0.0, 0.0), (0.0, 4.0), (2.0, 4.0)]],
        'D' => &[
            &[(0.5, 0.0), (2.0, 1.0), (2.0, 3.0), (0.5, 4.0)],
            &[(0.0, 0.0), (0.0, 4.0)],
        ],
        'E' => &[
            &[(2.0, 0.0), (0.0, 0.0), (0.0, 4.0), (2.0, 4.0)],
            &[(0.6, 2.0), (1.6, 2.0)],
        ],
        'F' => &[
            &[(2.0, 0.0), (0.0, 0.0), (0.0, 4.0)],
            &[(0.6, 2.0), (1.6, 2.0)],
        ],
        'G' => &[&[
            (2.0, 0.0),
            (0.0, 0.0),
            (0.0, 4.0),
            (2.0, 4.0),
            (2.0, 2.0),
            (1.0, 2.0),
        ]],
        _ => &[],
    }
}

/// Starts between two points, so that the overlap does not hide a bad point.
fn star(x: f32, y: f32) -> Line {
    (0..=10)
        .map(|i| {
            let r = if i % 2 == 0 { 2.5 } else { 6.5 };
            let (sin, cos) = (PI * (i as f32 / 5.0 - 0.7)).sin_cos();
            (x + r * cos, y + r * sin)
        })
        .collect()
}

/// Starts in the middle of the top side.
fn square(x: f32, y: f32, r: f32, clockwise: bool) -> Line {
    let side = if clockwise { r } else { -r };
    vec![
        (x, y - r),
        (x + side, y - r),
        (x + side, y + r),
        (x - side, y + r),
        (x - side, y - r),
        (x, y - r),
    ]
}

/// Three sharp corners and a round one, 10 mm wide.
fn cell(x: f32, y: f32) -> Line {
    let mut line = vec![(x, y - 5.0), (x + 5.0, y - 5.0)];
    line.extend((0..=16).map(|i| {
        let (sin, cos) = (PI / 2.0 * i as f32 / 16.0).sin_cos();
        (x + 1.0 + 4.0 * cos, y + 1.0 + 4.0 * sin)
    }));
    line.extend([(x - 5.0, y + 5.0), (x - 5.0, y - 5.0), (x, y - 5.0)]);
    line
}

fn circle(x: f32, y: f32, r: f32) -> Line {
    let mut line: Line = (0..72)
        .map(|i| {
            let (sin, cos) = (TAU * i as f32 / 72.0).sin_cos();
            (x + r * cos, y + r * sin)
        })
        .collect();
    line.push(line[0]);
    line
}

/// Row G: long, dense and jerky lines.
fn endurance() -> Vec<Line> {
    // Longer than one stroke, so this also shows whether strokes join.
    let spiral = (0..=900)
        .map(|i| {
            let t = i as f32 / 900.0;
            let (sin, cos) = (TAU * 12.0 * t).sin_cos();
            let r = 1.0 + 13.0 * t;
            (28.0 + r * cos, 137.0 + r * sin)
        })
        .collect();
    let (mut saw, mut steps) = (vec![(46.0, 130.0)], vec![(46.0, 137.0)]);
    let (mut x, mut tooth) = (46.0, 5.0);
    while x + tooth < 81.0 {
        saw.extend([(x + tooth / 2.0, 123.0), (x + tooth, 130.0)]);
        steps.extend([
            (x + tooth / 2.0, 137.0),
            (x + tooth / 2.0, 142.0),
            (x + tooth, 142.0),
            (x + tooth, 137.0),
        ]);
        x += tooth;
        tooth = (tooth * 0.86_f32).max(0.6);
    }
    let wave = (0..=400)
        .map(|i| {
            let t = i as f32 / 400.0;
            let turns = 2.0 * t + 8.0 * t * t;
            (46.0 + 34.0 * t, 150.0 - 3.0 * (TAU * turns).sin())
        })
        .collect();
    let mut out = vec![spiral, saw, steps, wave];
    // Inside first. The rings are narrower towards the middle.
    out.extend([0.5, 1.0, 2.0, 3.5, 6.0, 9.5, 14.0].map(|r| square(98.0, 137.0, r, true)));
    out
}
