//! A G-code reader for lines and arcs. A word that could change what is cut and
//! that we do not know is an error, because skipping it could cut the wrong thing.
//!
//! The tool is down while Z is below zero. In a file that never goes below zero,
//! `M3` or `M4` puts it down for `G1`, `G2` and `G3`, and `M5`, `S0` or `G0` lifts it.

use crate::path::Point;
use anyhow::{bail, ensure, Context, Result};

/// Largest distance between an arc and its straight pieces, in inches.
const TOLERANCE: f64 = 0.001;
const MM: f64 = 1.0 / 25.4;

/// Where the file has its zero.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Origin {
    TopLeft,
    /// Y points up, as in most G-code. The height of the material, in inches.
    BottomLeft(f32),
}

/// The lines drawn with the tool down, in inches from the top left.
pub fn parse(source: &str, origin: Origin) -> Result<Vec<Vec<Point>>> {
    let mut program = vec![];
    for (number, line) in source.lines().enumerate() {
        let words = words(line).with_context(|| format!("line {}", number + 1))?;
        if !words.is_empty() {
            program.push((number + 1, words));
        }
    }
    let mut strokes = run(&program, true)?;
    if strokes.is_empty() {
        strokes = run(&program, false)?;
    }
    ensure!(
        !strokes.is_empty(),
        "there are no lines with the tool down. Use Z below zero, or M3, to put it down"
    );
    if let Origin::BottomLeft(height) = origin {
        for p in strokes.iter_mut().flatten() {
            p.y = height - p.y;
        }
    }
    Ok(strokes)
}

type Words = Vec<(char, f64)>;

fn run(program: &[(usize, Words)], by_height: bool) -> Result<Vec<Vec<Point>>> {
    let mut state = State {
        scale: MM,
        by_height,
        ..State::default()
    };
    for (number, words) in program {
        state
            .line(words)
            .with_context(|| format!("line {number}"))?;
        if state.ended {
            break;
        }
    }
    state.lift();
    Ok(state.strokes)
}

#[derive(Default, Clone, Copy, PartialEq)]
enum Motion {
    #[default]
    Travel,
    Line,
    Clockwise,
    CounterClockwise,
}

#[derive(Default)]
struct State {
    /// Inches per unit.
    scale: f64,
    relative: bool,
    absolute_centers: bool,
    motion: Motion,
    at: (f64, f64),
    z: f64,
    /// Z controls the tool. Otherwise M3 and M5 do.
    by_height: bool,
    on: bool,
    /// `S0` switches a laser off.
    power: Option<f64>,
    ended: bool,
    current: Vec<Point>,
    strokes: Vec<Vec<Point>>,
}

#[derive(Default)]
struct Axes {
    x: Option<f64>,
    y: Option<f64>,
    i: Option<f64>,
    j: Option<f64>,
    r: Option<f64>,
}

impl State {
    fn line(&mut self, words: &Words) -> Result<()> {
        let mut axes = Axes::default();
        let mut z = None;
        for (letter, value) in words {
            match (letter, *value) {
                ('G', 0.0) => self.motion = Motion::Travel,
                ('G', 1.0) => self.motion = Motion::Line,
                ('G', 2.0) => self.motion = Motion::Clockwise,
                ('G', 3.0) => self.motion = Motion::CounterClockwise,
                ('G', 20.0) => self.scale = 1.0,
                ('G', 21.0) => self.scale = MM,
                ('G', 90.0) => self.relative = false,
                ('G', 91.0) => self.relative = true,
                ('G', 90.1) => self.absolute_centers = true,
                ('G', 91.1) => self.absolute_centers = false,
                // Dwell, plane XY, no compensation, first work offset, path mode, feed mode.
                ('G', 4.0 | 17.0 | 40.0 | 43.0 | 49.0 | 54.0 | 61.0 | 64.0 | 80.0 | 94.0) => {}
                ('X', v) => axes.x = Some(v),
                ('Y', v) => axes.y = Some(v),
                ('Z', v) => z = Some(v),
                ('I', v) => axes.i = Some(v),
                ('J', v) => axes.j = Some(v),
                ('R', v) => axes.r = Some(v),
                ('S', v) => self.power = Some(v),
                ('M', 3.0 | 4.0) => self.on = true,
                ('M', 5.0) => self.on = false,
                ('M', 2.0 | 30.0) => self.ended = true,
                ('M', 6.0) if self.strokes.is_empty() && self.current.is_empty() => {}
                ('M', 6.0) => bail!("the tool cannot be changed during a job"),
                ('M', 7.0..=9.0) | ('N' | 'O' | 'F' | 'T' | 'P' | 'H' | 'D', _) => {}
                (letter, value) => bail!("{letter}{value} is not supported"),
            }
        }
        if let Some(v) = z {
            let v = v * self.scale;
            self.z = if self.relative { self.z + v } else { v };
        }
        if !self.down() {
            self.lift();
        } else if self.current.is_empty() {
            self.current.push(point(self.at));
        }
        self.go(&axes)
    }

    fn down(&self) -> bool {
        if self.by_height {
            // Repeated relative moves do not add up to exactly zero.
            return self.z < -1e-9;
        }
        self.on && self.power != Some(0.0) && self.motion != Motion::Travel
    }

    fn go(&mut self, axes: &Axes) -> Result<()> {
        let arc = matches!(self.motion, Motion::Clockwise | Motion::CounterClockwise);
        let center = axes.i.is_some() || axes.j.is_some();
        ensure!(
            arc || !(center || axes.r.is_some()),
            "I, J and R need G2 or G3"
        );
        if axes.x.is_none() && axes.y.is_none() && !center {
            return Ok(());
        }
        let axis = |old: f64, new: Option<f64>| match new {
            Some(v) if self.relative => old + v * self.scale,
            Some(v) => v * self.scale,
            None => old,
        };
        let from = self.at;
        let to = (axis(from.0, axes.x), axis(from.1, axes.y));
        ensure!(
            (to.0 as f32).is_finite() && (to.1 as f32).is_finite(),
            "the position is too far away"
        );
        let points = if arc {
            self.arc(from, to, axes)?
        } else {
            vec![to]
        };
        self.at = to;
        if self.down() {
            self.current.extend(points.into_iter().map(point));
        }
        Ok(())
    }

    fn arc(&self, from: (f64, f64), to: (f64, f64), axes: &Axes) -> Result<Vec<(f64, f64)>> {
        let clockwise = self.motion == Motion::Clockwise;
        let center = match axes.r {
            Some(r) => center_from_radius(from, to, r * self.scale, clockwise)?,
            None => {
                ensure!(
                    axes.i.is_some() || axes.j.is_some(),
                    "an arc needs I and J, or R"
                );
                let one = |start: f64, v: Option<f64>| match v {
                    Some(v) if self.absolute_centers => v * self.scale,
                    v => start + v.unwrap_or(0.0) * self.scale,
                };
                (one(from.0, axes.i), one(from.1, axes.j))
            }
        };
        let spoke = |p: (f64, f64)| (p.0 - center.0, p.1 - center.1);
        let (a, b) = (spoke(from), spoke(to));
        let (radius, end_radius) = (a.0.hypot(a.1), b.0.hypot(b.1));
        ensure!(radius > 0.0 && radius.is_finite(), "the arc has no radius");
        ensure!(
            (radius - end_radius).abs() < 0.02_f64.max(radius * 0.005),
            "the arc does not end on its own circle"
        );
        let turn = std::f64::consts::TAU;
        let start = a.1.atan2(a.0);
        let mut sweep = (b.1.atan2(b.0) - start).rem_euclid(turn);
        // Without this, rounding turns a full circle into nothing.
        if sweep < 1e-9 || turn - sweep < 1e-9 {
            sweep = turn;
        } else if clockwise {
            sweep -= turn;
        }
        if clockwise {
            sweep = -sweep.abs();
        }
        let step = 2.0 * (1.0 - (TOLERANCE / radius).min(1.0)).acos();
        let pieces = (sweep.abs() / step).ceil().clamp(1.0, 100_000.0) as usize;
        let mut out: Vec<_> = (1..pieces)
            .map(|i| {
                let part = i as f64 / pieces as f64;
                let (sin, cos) = (start + sweep * part).sin_cos();
                let r = radius + (end_radius - radius) * part;
                (center.0 + r * cos, center.1 + r * sin)
            })
            .collect();
        out.push(to);
        Ok(out)
    }

    fn lift(&mut self) {
        let points = std::mem::take(&mut self.current);
        if points.iter().any(|p| *p != points[0]) {
            self.strokes.push(points);
        }
    }
}

/// A negative radius means the longer of the two arcs.
fn center_from_radius(
    from: (f64, f64),
    to: (f64, f64),
    radius: f64,
    clockwise: bool,
) -> Result<(f64, f64)> {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let chord = dx.hypot(dy);
    ensure!(chord > 0.0, "a full circle needs I and J");
    let half = chord / 2.0;
    ensure!(
        radius.abs() >= half - 0.0005,
        "R is too small to reach the end of the arc"
    );
    let height = (radius * radius - half * half).max(0.0).sqrt();
    let side = if clockwise == (radius > 0.0) {
        -height
    } else {
        height
    };
    Ok((
        from.0 + dx / 2.0 - dy / chord * side,
        from.1 + dy / 2.0 + dx / chord * side,
    ))
}

fn point(at: (f64, f64)) -> Point {
    Point {
        x: at.0 as f32,
        y: at.1 as f32,
    }
}

fn words(line: &str) -> Result<Words> {
    let mut code = String::new();
    let mut depth = 0;
    for c in line.chars() {
        match c {
            ';' if depth == 0 => break,
            '(' => depth += 1,
            ')' if depth > 0 => depth -= 1,
            '%' => {}
            c if depth == 0 && !c.is_whitespace() => code.push(c.to_ascii_uppercase()),
            _ => {}
        }
    }
    let mut rest = code.as_str();
    let mut out = Vec::new();
    while let Some(letter) = rest.chars().next() {
        if !letter.is_ascii_alphabetic() {
            bail!("cannot read '{rest}'");
        }
        rest = &rest[1..];
        let end = rest
            .find(|c: char| c.is_ascii_alphabetic())
            .unwrap_or(rest.len());
        let value: f64 = rest[..end]
            .parse()
            .with_context(|| format!("there is no number after {letter}"))?;
        out.push((letter, value));
        rest = &rest[end..];
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(source: &str) -> Result<Vec<Vec<Point>>> {
        parse(source, Origin::TopLeft)
    }

    fn near(p: Point, x: f32, y: f32) -> bool {
        (p.x - x).hypot(p.y - y) < 1e-4
    }

    #[test]
    fn millimetres_and_tool_changes() {
        let strokes =
            read("G21 G90\nG0 X25.4 Y25.4 ; go\nM3\nG1 X50.8 (across)\nY50.8\nM5\nG0X0Y0").unwrap();
        assert_eq!(strokes.len(), 1);
        let expected = [(1.0, 1.0), (2.0, 1.0), (2.0, 2.0)].map(|(x, y)| Point { x, y });
        assert_eq!(strokes[0], expected);
    }

    #[test]
    fn z_controls_the_tool_in_inches_and_relative_mode() {
        let strokes =
            read("G20\nG0 X1 Y1\nG91\nG1 Z-0.1\nX1\nG1 Z0.1\nX1\nZ-0.1\nY1\nZ0.1").unwrap();
        assert_eq!(strokes.len(), 2);
        assert_eq!(strokes[1][1], Point { x: 3.0, y: 2.0 });
    }

    #[test]
    fn a_spindle_that_runs_all_the_time_does_not_cut_above_the_material() {
        let strokes =
            read("G20\nT1 M6\nG0 Z1\nM3 S9000\nG1 X5\nG1 Z-1\nX6\nG0 Z1\nX0\nM5\nM30").unwrap();
        assert_eq!(strokes.len(), 1);
        assert!(near(strokes[0][0], 5.0, 0.0) && near(strokes[0][1], 6.0, 0.0));
    }

    #[test]
    fn a_laser_is_off_during_travel_and_at_zero_power() {
        let strokes =
            read("G20 M4 S0\nG0 X1\nS500\nG1 X2\nG0 X3\nG1 X4\nG1 X5 S0\nG1 X6 S9").unwrap();
        let ends: Vec<_> = strokes.iter().map(|s| (s[0].x, s[s.len() - 1].x)).collect();
        assert_eq!(ends, [(1.0, 2.0), (3.0, 4.0), (5.0, 6.0)]);
    }

    #[test]
    fn arcs_turn_the_right_way() {
        const HALF: f32 = std::f32::consts::FRAC_1_SQRT_2;
        for (arc, x, y) in [
            ("G3 X0 Y1 I-1 J0", HALF, HALF),
            ("G3 X0 Y1 R1", HALF, HALF),
            ("G2 X0 Y1 I-1 J0", -HALF, -HALF),
            ("G2 X0 Y1 R-1", -HALF, -HALF),
            ("G2 X0 Y1 R1", 1.0 - HALF, 1.0 - HALF),
            ("G90.1 G3 X0 Y1 I0 J0", HALF, HALF),
        ] {
            let strokes = read(&format!("G20\nG0 X1\nM3\n{arc}")).unwrap();
            let line = &strokes[0];
            assert!(near(line[line.len() - 1], 0.0, 1.0), "{arc}");
            let passes = line
                .windows(2)
                .any(|s| (s[0].x - x).hypot(s[0].y - y) < 0.06);
            assert!(passes, "{arc} does not go through ({x}, {y})");
        }
    }

    #[test]
    fn a_full_circle_is_round() {
        let strokes = read("G20\nG0 X2 Y1\nM3\nG2 I-1").unwrap();
        for pair in strokes[0].windows(2) {
            let middle = ((pair[0].x + pair[1].x) / 2.0, (pair[0].y + pair[1].y) / 2.0);
            let error = ((middle.0 - 1.0).hypot(middle.1 - 1.0) - 1.0).abs();
            assert!(error < 0.0011, "{error}");
        }
        let lowest = strokes[0].iter().map(|p| p.x).fold(9.0, f32::min);
        assert!(lowest < 0.002);
    }

    #[test]
    fn y_points_up_from_the_bottom_of_the_material() {
        let strokes = parse("G20\nM3\nG1 X1 Y2", Origin::BottomLeft(10.0)).unwrap();
        assert!(near(strokes[0][0], 0.0, 10.0) && near(strokes[0][1], 1.0, 8.0));
    }

    #[test]
    fn mistakes_name_their_line() {
        for (bad, line) in [
            ("G28", 1),
            ("M3\nG1 Xabc", 2),
            ("M3\nG1 X1\nM6", 3),
            ("M3\nG2 X1 Y1", 2),
            ("M3\nG2 X1 Y1 R0.1", 2),
            ("M3\n\nG2 X9 Y1 I1 J0", 3),
            ("G1 X1 I4", 1),
        ] {
            let error = format!("{:#}", read(bad).unwrap_err());
            assert!(
                error.starts_with(&format!("line {line}:")),
                "{bad}: {error}"
            );
        }
        assert!(read("G0 X1").is_err());
        let far = format!("M3\nG1 X1{}", "0".repeat(60));
        assert!(read(&far).is_err());
    }
}
