//! A simulated blade.

use offcut_driver::knife::BLADE_OFFSET;
use offcut_driver::path::Point;

pub fn at(x: f32, y: f32) -> Point {
    Point { x, y }
}

pub fn distance(a: Point, b: Point) -> f32 {
    (a.x - b.x).hypot(a.y - b.y)
}

/// Points along a path, close together.
pub fn walk(path: &[Point]) -> Vec<Point> {
    let step = BLADE_OFFSET / 50.0;
    let mut out = vec![path[0]];
    for p in path.windows(2) {
        let n = (distance(p[0], p[1]) / step).ceil().max(1.0) as usize;
        out.extend((1..=n).map(|i| {
            let t = i as f32 / n as f32;
            at(
                p[0].x + (p[1].x - p[0].x) * t,
                p[0].y + (p[1].y - p[0].y) * t,
            )
        }));
    }
    out
}

pub fn off(p: Point, path: &[Point]) -> f32 {
    path.windows(2)
        .map(|s| {
            let (dx, dy) = (s[1].x - s[0].x, s[1].y - s[0].y);
            let len = (dx * dx + dy * dy).max(f32::MIN_POSITIVE);
            let t = (((p.x - s[0].x) * dx + (p.y - s[0].y) * dy) / len).clamp(0.0, 1.0);
            distance(p, at(s[0].x + dx * t, s[0].y + dy * t))
        })
        .fold(f32::MAX, f32::min)
}

/// A tip that is pulled by its holder and keeps its direction while it is up.
pub struct Blade {
    /// From the tip to the holder.
    pub heading: (f32, f32),
}

impl Blade {
    pub fn cut(&mut self, holder: &[Point]) -> Vec<Point> {
        let d = BLADE_OFFSET;
        let mut tip = at(
            holder[0].x - d * self.heading.0,
            holder[0].y - d * self.heading.1,
        );
        walk(holder)
            .into_iter()
            .map(|h| {
                let pull = distance(h, tip);
                if pull > d {
                    self.heading = ((h.x - tip.x) / pull, (h.y - tip.y) / pull);
                    tip = at(h.x - d * self.heading.0, h.y - d * self.heading.1);
                }
                tip
            })
            .collect()
    }
}

/// How far the cut strays from the drawing, and how much of the drawing it misses.
pub fn errors(drawing: &[Point], cut: &[Point]) -> (f32, f32) {
    let worst =
        |points: &[Point], path: &[Point]| points.iter().map(|p| off(*p, path)).fold(0.0, f32::max);
    // 0.08 mm apart is enough to compare. The simulation itself is finer.
    let thin = |points: Vec<Point>| {
        let last = points[points.len() - 1];
        let some = points.into_iter().step_by(10);
        some.chain([last]).collect::<Vec<_>>()
    };
    let cut = thin(cut.to_vec());
    (worst(&cut, drawing), worst(&thin(walk(drawing)), &cut))
}
