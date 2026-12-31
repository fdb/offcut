//! Path of the knife holder for a cut that follows a drawing.

use crate::path::Point;

/// The tip of the standard blade trails the middle of its holder by 0.4 mm. In
/// the path that was sent in capture 20260424-002128, every straight
/// edge is moved forward by this distance.
pub const BLADE_OFFSET: f32 = 0.4 / 25.4;
/// How far a closed shape is cut past its start. The recordings have 0.4 mm. The
/// blade can point anywhere when it comes down, and needs 1 mm to fall in line.
pub const OVERLAP: f32 = 1.0 / 25.4;
/// How far the blade cuts past a sharp point where it lifts. In card, cuts that ended
/// in the point itself stopped about 0.2 to 0.5 mm before it and held the piece. This
/// was measured from a photo of one triangle, about 10 mm wide.
pub const OVERCUT: f32 = 0.7 / 25.4;

/// Below this turn, in radians, one point is enough to go around a corner.
const SMOOTH: f32 = 0.2;
/// The same between two short pieces, which are a curve. Going around each of its
/// points shakes the blade.
const CURVE: f32 = 1.2;
/// Points that are closer than this have no useful direction.
const SAME: f32 = 1e-4;

pub type Direction = (f32, f32);

/// The machine moves the holder, so the holder has to go where the tip then
/// follows the drawing: `offset` ahead of the tip, and around it at a corner.
pub fn compensate(paths: &[Vec<Point>], offset: f32, overlap: f32) -> Vec<Vec<Point>> {
    let mut heading = None;
    paths
        .iter()
        .map(|path| follow(path, offset, overlap, &mut heading))
        .collect()
}

/// The path of the holder for one line. `heading` is where the blade points
/// before and after it.
pub fn follow(
    path: &[Point],
    offset: f32,
    overlap: f32,
    heading: &mut Option<Direction>,
) -> Vec<Point> {
    let mut tip: Vec<Point> = Vec::with_capacity(path.len());
    for p in path {
        if tip.last().is_none_or(|q| distance(*q, *p) > SAME) {
            tip.push(*p);
        }
    }
    if tip.len() < 2 {
        return path.to_vec();
    }
    if is_closed(path) {
        run_on(&mut tip, overlap);
    }
    let mut out = vec![];
    let mut before = f32::MAX;
    for pair in tip.windows(2) {
        let length = distance(pair[0], pair[1]);
        let next = (
            (pair[1].x - pair[0].x) / length,
            (pair[1].y - pair[0].y) / length,
        );
        // The blade keeps its direction while it is up.
        let curve = before.max(length) < 3.0 * offset;
        let smooth = if curve { CURVE } else { SMOOTH };
        let from = heading.unwrap_or(next);
        swivel(pair[0], from, next, offset, smooth, &mut out);
        before = length;
        *heading = Some(next);
    }
    let end = tip[tip.len() - 1];
    out.extend(heading.map(|h| ahead(end, h, offset)));
    out
}

/// Cuts a line into parts that each end in a sharp point, where the blade would
/// have to turn around. In a point the paper is almost loose, and turning tears it.
/// The parts start on a side, because there the paper still holds. Each one goes
/// `overcut` past its point, so that the two cuts cross.
pub fn into_points(path: &[Point], overlap: f32, overcut: f32) -> Vec<Vec<Point>> {
    let closed = is_closed(path);
    let mut line: Vec<Point> = Vec::with_capacity(path.len());
    for p in path {
        if line.last().is_none_or(|q| distance(*q, *p) > SAME) {
            line.push(*p);
        }
    }
    let mut points = corners(&line, closed, SHARP);
    if points.is_empty() {
        return vec![path.to_vec()];
    }
    if closed {
        // Start in a point, so that every part goes from one to the next.
        line.pop();
        let first = points[0];
        line.rotate_left(first);
        line.push(line[0]);
        points.iter_mut().for_each(|i| *i -= first);
        points.push(line.len() - 1);
    }
    let mut out = vec![];
    if !closed {
        out.push(line[..=points[0]].to_vec());
    }
    for pair in points.windows(2) {
        let part = &line[pair[0]..=pair[1]];
        // The middle is often a corner.
        let start = length(part) / 4.0;
        let mut back = cut_off(part, (start + overlap).min(2.0 * start));
        back.reverse();
        let mut other = part.to_vec();
        other.reverse();
        let mut forward = cut_off(&other, 3.0 * start);
        forward.reverse();
        out.extend([back, forward]);
    }
    if !closed {
        let mut last = line[points[points.len() - 1]..].to_vec();
        last.reverse();
        out.push(last);
    }
    out.iter_mut().for_each(|part| go_past(part, overcut));
    out
}

/// Continues a line straight on after its end.
fn go_past(line: &mut Vec<Point>, length: f32) {
    let n = line.len();
    if n < 2 || length <= SAME {
        return;
    }
    let (from, to) = (line[n - 2], line[n - 1]);
    let step = distance(from, to);
    if step > SAME {
        line.push(Point {
            x: to.x + (to.x - from.x) / step * length,
            y: to.y + (to.y - from.y) / step * length,
        });
    }
}

/// Lets a closed line that starts in a corner start on a side instead. The blade
/// comes down and lifts there, and in a corner that can leave a piece attached.
pub fn start_on_a_side(path: &[Point]) -> Vec<Point> {
    let mut line = path.to_vec();
    line.dedup_by(|b, a| distance(*a, *b) <= SAME);
    if !is_closed(path) || line.len() < 3 {
        return path.to_vec();
    }
    let found = corners(&line, true, BEND);
    if !found
        .iter()
        .any(|i| distance(line[*i], line[0]) <= 2.0 * NEAR)
    {
        return path.to_vec();
    }
    // Start in a corner, so that every side is one piece of the line.
    line.pop();
    let first = found[0];
    line.rotate_left(first);
    line.push(line[0]);
    let mut ends: Vec<usize> = found.iter().map(|i| i - first).collect();
    ends.push(line.len() - 1);
    let mut best = (0.0, 0);
    for pair in ends.windows(2) {
        let side = length(&line[pair[0]..=pair[1]]);
        if side > best.0 {
            best = (side, pair[0]);
        }
    }
    let (side, from) = best;
    let half = cut_off(&line[from..], side / 2.0);
    let middle = half[half.len() - 1];
    let next = from + half.len() - 1;
    let mut out = vec![middle];
    out.extend_from_slice(&line[next..]);
    out.extend_from_slice(&line[1..next]);
    out.push(middle);
    out
}

/// In degrees. From here the blade lifts in a point instead of turning.
const SHARP: f32 = 110.0;
/// In degrees. From here a closed line does not start in a corner.
const BEND: f32 = 30.0;
const NEAR: f32 = 0.5 / 25.4;

/// Where the direction changes by more than `least` within `NEAR` on both sides.
fn corners(line: &[Point], closed: bool, least: f32) -> Vec<usize> {
    let n = if closed { line.len() - 1 } else { line.len() };
    // The nearest point of the line that is far enough away.
    let look = |i: usize, forward: bool| {
        let mut j = i;
        for _ in 0..n {
            if !closed && j == if forward { n - 1 } else { 0 } {
                return None;
            }
            j = (j + if forward { 1 } else { n - 1 }) % n;
            if distance(line[i], line[j]) >= NEAR {
                return Some(line[j]);
            }
        }
        None
    };
    let mut found: Vec<(f32, usize)> = (0..n)
        .filter_map(|i| {
            let (a, b, c) = (look(i, false)?, line[i], look(i, true)?);
            let (from, to) = ((b.x - a.x, b.y - a.y), (c.x - b.x, c.y - b.y));
            let turn = (from.0 * to.1 - from.1 * to.0).atan2(from.0 * to.0 + from.1 * to.1);
            let degrees = turn.abs().to_degrees();
            (degrees > least).then_some((degrees, i))
        })
        .collect();
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut out: Vec<usize> = vec![];
    for (_, i) in found {
        if out.iter().all(|j| distance(line[i], line[*j]) > 2.0 * NEAR) {
            out.push(i);
        }
    }
    out.sort();
    out
}

fn length(path: &[Point]) -> f32 {
    path.windows(2).map(|p| distance(p[0], p[1])).sum()
}

/// The first part of a path.
fn cut_off(path: &[Point], length: f32) -> Vec<Point> {
    let mut left = length;
    let mut out = vec![path[0]];
    for p in path.windows(2) {
        let step = distance(p[0], p[1]);
        if step >= left {
            let t = left / step;
            out.push(Point {
                x: p[0].x + (p[1].x - p[0].x) * t,
                y: p[0].y + (p[1].y - p[0].y) * t,
            });
            break;
        }
        out.push(p[1]);
        left -= step;
    }
    out
}

pub fn is_closed(path: &[Point]) -> bool {
    path.len() > 2 && distance(path[0], path[path.len() - 1]) < 10.0 * SAME
}

/// Continues a closed path along its own start.
fn run_on(path: &mut Vec<Point>, length: f32) {
    let mut left = length;
    for i in 1..path.len() {
        // A shorter piece would have no direction.
        if left <= SAME {
            return;
        }
        let (from, to) = (path[path.len() - 1], path[i]);
        let step = distance(from, to);
        if step <= SAME {
            continue;
        }
        if step >= left {
            let t = left / step;
            path.push(Point {
                x: from.x + (to.x - from.x) * t,
                y: from.y + (to.y - from.y) * t,
            });
            return;
        }
        path.push(to);
        left -= step;
    }
}

/// Moves the holder around the tip from one direction to the next.
fn swivel(
    tip: Point,
    from: Direction,
    to: Direction,
    offset: f32,
    smooth: f32,
    out: &mut Vec<Point>,
) {
    let turn = (from.0 * to.1 - from.1 * to.0).atan2(from.0 * to.0 + from.1 * to.1);
    let steps = if turn.abs() <= smooth {
        1.0
    } else {
        (turn.abs() / SMOOTH).ceil()
    };
    let first = if steps > 1.0 { 0 } else { 1 };
    for i in first..=steps as usize {
        // A slight bend takes the direction in the middle.
        let part = if steps > 1.0 { i as f32 / steps } else { 0.5 };
        let (sin, cos) = (turn * part).sin_cos();
        let direction = (from.0 * cos - from.1 * sin, from.0 * sin + from.1 * cos);
        out.push(ahead(tip, direction, offset));
    }
}

fn ahead(tip: Point, direction: Direction, offset: f32) -> Point {
    Point {
        x: tip.x + direction.0 * offset,
        y: tip.y + direction.1 * offset,
    }
}

fn distance(a: Point, b: Point) -> f32 {
    (a.x - b.x).hypot(a.y - b.y)
}
