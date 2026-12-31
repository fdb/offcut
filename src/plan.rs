//! From the lines of a drawing to the strokes of a job.

use crate::job::MAT_INCHES;
use crate::knife;
use crate::path::{Point, Stroke, MAX_STROKE_RECORDS};
use crate::pressure::Force;
use anyhow::Result;
use std::collections::HashMap;

/// In inches. A drawing as large as the mat can be this much larger by rounding.
pub const ROUNDING: f32 = 0.001;

/// In inches.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Blade {
    pub offset: f32,
    pub overlap: f32,
    /// How far a cut goes past a sharp point, if the blade lifts there.
    pub overcut: f32,
    /// Cuts into a sharp point from both sides, and does not turn the blade in it.
    pub lift_at_points: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// None for a pen, whose tip is in the middle of the holder.
    pub blade: Option<Blade>,
    /// How many times each line is followed.
    pub passes: usize,
    pub force: Force,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            blade: Some(Blade {
                offset: knife::BLADE_OFFSET,
                overlap: knife::OVERLAP,
                overcut: knife::OVERCUT,
                lift_at_points: true,
            }),
            passes: 1,
            force: Force::default(),
        }
    }
}

/// One stroke of the machine.
#[derive(Debug, Clone, PartialEq)]
pub struct Cut {
    /// Where the holder goes.
    pub path: Vec<Point>,
    /// The line of the drawing that this is a part of.
    pub line: usize,
    pub force: Force,
}

pub fn plan(lines: &[Vec<Point>], settings: &Settings) -> Vec<Cut> {
    plan_each(lines.iter().map(|line| (line.as_slice(), settings.clone())))
}

/// Like `plan`, for lines that each have their own settings.
pub fn plan_each<'a>(lines: impl IntoIterator<Item = (&'a [Point], Settings)>) -> Vec<Cut> {
    let mut heading = None;
    let mut out = vec![];
    for (line, (points, settings)) in lines.into_iter().enumerate() {
        for _ in 0..settings.passes.max(1) {
            let parts = match settings.blade {
                Some(b) => {
                    let line = knife::start_on_a_side(points);
                    if b.lift_at_points {
                        knife::into_points(&line, b.overlap, b.overcut)
                    } else {
                        vec![line]
                    }
                }
                None => vec![points.to_vec()],
            };
            for part in parts {
                let mut path = match settings.blade {
                    Some(b) => knife::follow(&part, b.offset, b.overlap, &mut heading),
                    None => part,
                };
                // Next to the edge of the mat the holder would have to go just past it.
                let past = |b: Blade| b.offset + if b.lift_at_points { b.overcut } else { 0.0 };
                let reach = settings.blade.map_or(0.0, past) + ROUNDING;
                for v in path.iter_mut().flat_map(|p| [&mut p.x, &mut p.y]) {
                    if (-reach..=MAT_INCHES + reach).contains(v) {
                        *v = v.clamp(0.0, MAT_INCHES);
                    }
                }
                out.extend(split(&path).map(|part| Cut {
                    path: part.to_vec(),
                    line,
                    force: settings.force,
                }));
            }
        }
    }
    out
}

pub fn strokes(cuts: &[Cut]) -> Result<Vec<(Stroke, Force)>> {
    cuts.iter()
        .map(|c| Ok((Stroke::polyline(&c.path)?, c.force)))
        .collect()
}

/// How many lines are complete after this many strokes.
pub fn lines_done(cuts: &[Cut], strokes: usize) -> usize {
    match cuts.get(strokes) {
        Some(next) => next.line,
        None => cuts.last().map_or(0, |c| c.line + 1),
    }
}

/// A path that is too long for one stroke continues in a next one that starts
/// where it stopped.
fn split(path: &[Point]) -> impl Iterator<Item = &[Point]> {
    const POINTS: usize = MAX_STROKE_RECORDS - 1;
    let mut rest = path;
    std::iter::from_fn(move || {
        if rest.len() < 2 {
            return None;
        }
        let end = rest.len().min(POINTS);
        let part = &rest[..end];
        rest = &rest[end - 1..];
        Some(part)
    })
}

/// Distance between the end of each line and the start of the next, in inches.
pub fn travel(lines: &[Vec<Point>]) -> f32 {
    lines
        .windows(2)
        .filter_map(|pair| Some(distance(*pair[0].last()?, *pair[1].first()?)))
        .sum()
}

/// Goes to the nearest line each time, but cuts a shape only after everything
/// inside it, because a piece that is cut out can move.
pub fn order(lines: &[Vec<Point>]) -> Vec<Vec<Point>> {
    let lines: Vec<&Vec<Point>> = lines.iter().filter(|l| l.len() > 1).collect();
    let parents = parents(&lines);
    let mut waiting = vec![0usize; lines.len()];
    for parent in parents.iter().flatten() {
        waiting[*parent] += 1;
    }
    let mut ends = Ends::new(&lines);
    for (i, line) in lines.iter().enumerate() {
        if waiting[i] == 0 {
            ends.add(i, line);
        }
    }
    let mut out = Vec::with_capacity(lines.len());
    let mut at = ends.corner;
    while let Some((i, backwards)) = ends.take_nearest(at, &lines) {
        let mut line = lines[i].clone();
        if backwards {
            line.reverse();
        }
        at = line[line.len() - 1];
        out.push(line);
        if let Some(parent) = parents[i] {
            waiting[parent] -= 1;
            if waiting[parent] == 0 {
                ends.add(parent, lines[parent]);
            }
        }
    }
    out
}

/// The smallest closed line around each line.
fn parents(lines: &[&Vec<Point>]) -> Vec<Option<usize>> {
    struct Shape {
        line: usize,
        min: Point,
        max: Point,
        area: f32,
    }
    let mut shapes: Vec<Shape> = lines
        .iter()
        .enumerate()
        .map(|(line, points)| {
            let (mut min, mut max) = (points[0], points[0]);
            for p in *points {
                min = Point {
                    x: min.x.min(p.x),
                    y: min.y.min(p.y),
                };
                max = Point {
                    x: max.x.max(p.x),
                    y: max.y.max(p.y),
                };
            }
            let area = (max.x - min.x) * (max.y - min.y);
            Shape {
                line,
                min,
                max,
                area,
            }
        })
        .collect();
    shapes.sort_by(|a, b| a.area.total_cmp(&b.area));
    let mut out = vec![None; lines.len()];
    for (i, inner) in shapes.iter().enumerate() {
        out[inner.line] = shapes[i + 1..]
            .iter()
            .find(|outer| {
                outer.min.x <= inner.min.x
                    && outer.min.y <= inner.min.y
                    && outer.max.x >= inner.max.x
                    && outer.max.y >= inner.max.y
                    && outer.area > inner.area
                    && knife::is_closed(lines[outer.line])
                    && contains(lines[outer.line], lines[inner.line][0])
            })
            .map(|outer| outer.line);
    }
    out
}

fn contains(shape: &[Point], p: Point) -> bool {
    shape.windows(2).fold(false, |inside, s| {
        let crosses = (s[0].y > p.y) != (s[1].y > p.y)
            && p.x < s[0].x + (p.y - s[0].y) / (s[1].y - s[0].y) * (s[1].x - s[0].x);
        inside != crosses
    })
}

/// The ends of the lines that can be cut now, in square cells.
struct Ends {
    size: f32,
    cells: HashMap<(i32, i32), Vec<(usize, bool)>>,
    left: usize,
    /// The place with a line end that is nearest to the origin, roughly.
    corner: Point,
    low: (i32, i32),
    high: (i32, i32),
}

impl Ends {
    fn new(lines: &[&Vec<Point>]) -> Self {
        let ends = || lines.iter().flat_map(|l| [l[0], l[l.len() - 1]]);
        let low = ends().fold((f32::MAX, f32::MAX), |m, p| (m.0.min(p.x), m.1.min(p.y)));
        let high = ends().fold((f32::MIN, f32::MIN), |m, p| (m.0.max(p.x), m.1.max(p.y)));
        let side = (high.0 - low.0).max(high.1 - low.1).max(1e-3);
        let size = side / (lines.len() as f32).sqrt().clamp(1.0, 1000.0);
        let cell = |p: (f32, f32)| ((p.0 / size).floor() as i32, (p.1 / size).floor() as i32);
        Self {
            size,
            cells: HashMap::new(),
            left: 0,
            corner: Point { x: low.0, y: low.1 },
            low: cell(low),
            high: cell(high),
        }
    }

    fn cell(&self, p: Point) -> (i32, i32) {
        (
            (p.x / self.size).floor() as i32,
            (p.y / self.size).floor() as i32,
        )
    }

    fn add(&mut self, i: usize, line: &[Point]) {
        self.left += 1;
        let start = self.cell(line[0]);
        self.cells.entry(start).or_default().push((i, false));
        if !knife::is_closed(line) {
            let end = self.cell(line[line.len() - 1]);
            self.cells.entry(end).or_default().push((i, true));
        }
    }

    fn take_nearest(&mut self, at: Point, lines: &[&Vec<Point>]) -> Option<(usize, bool)> {
        if self.left == 0 {
            return None;
        }
        let (cx, cy) = self.cell(at);
        let mut best: Option<(f32, usize, bool)> = None;
        let mut ring = 0;
        // Everything in a later ring is at least this far away.
        while best.is_none_or(|(d, ..)| d > (ring - 1).max(0) as f32 * self.size) {
            for (x, y) in self.ring(cx, cy, ring) {
                for (i, backwards) in self.cells.get(&(x, y)).into_iter().flatten() {
                    let d = distance(at, end_of(lines[*i], *backwards));
                    if best.is_none_or(|(b, ..)| d < b) {
                        best = Some((d, *i, *backwards));
                    }
                }
            }
            ring += 1;
        }
        let (_, i, backwards) = best?;
        for backwards in [false, true] {
            let cell = self.cell(end_of(lines[i], backwards));
            if let Some(entries) = self.cells.get_mut(&cell) {
                entries.retain(|e| *e != (i, backwards));
            }
        }
        self.left -= 1;
        Some((i, backwards))
    }

    /// The cells at this distance that can hold something.
    fn ring(&self, cx: i32, cy: i32, r: i32) -> impl Iterator<Item = (i32, i32)> {
        let (low, high) = (self.low, self.high);
        let rows = (cy - r).max(low.1)..=(cy + r).min(high.1);
        rows.flat_map(move |y| {
            let whole = (y - cy).abs() == r;
            let step = if whole || r == 0 { 1 } else { 2 * r as usize };
            let xs = (cx - r..=cx + r).step_by(step);
            xs.filter(move |x| (low.0..=high.0).contains(x))
                .map(move |x| (x, y))
        })
    }
}

fn end_of(line: &[Point], backwards: bool) -> Point {
    line[if backwards { line.len() - 1 } else { 0 }]
}

fn distance(a: Point, b: Point) -> f32 {
    (a.x - b.x).hypot(a.y - b.y)
}
