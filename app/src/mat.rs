//! The mat with the drawing on it.

use crate::state::{App, MM};
use offcut_driver::drawing::Bounds;
use offcut_driver::job::MAT_INCHES;
use offcut_driver::path::Point;
use rune::{Color, Cursor, El, LineCap, Phase, Pixels, Shape, canvas, el, oklch, text};
use rune_kit::Kit;

/// Room for the ruler and the edge of the mat, in points.
const EDGE: f32 = 44.0;
/// The window buttons are above the mat.
pub const TITLEBAR: f32 = 28.0;
const TOP: f32 = EDGE + 18.0;
/// Width of the mat around its grid.
const RIM: f32 = 26.0;

struct Ink {
    mat: Color,
    paper: Color,
    /// Laid over the part of the mat without material.
    bare: Color,
    mark: Color,
    fine: Color,
    coarse: Color,
    line: Color,
    done: Color,
    outside: Color,
}

pub fn done_color(dark: bool) -> Color {
    oklch(if dark { 0.76 } else { 0.58 }, 0.19, 32.0)
}

fn ink(dark: bool) -> Ink {
    if dark {
        Ink {
            mat: oklch(0.36, 0.06, 215.0),
            paper: oklch(0.29, 0.045, 218.0),
            bare: oklch(0.36, 0.06, 215.0).alpha(0.75),
            mark: oklch(0.88, 0.03, 215.0),
            fine: oklch(0.34, 0.045, 218.0),
            coarse: oklch(0.42, 0.055, 218.0),
            line: oklch(0.95, 0.01, 215.0),
            done: done_color(true),
            outside: oklch(0.8, 0.16, 75.0),
        }
    } else {
        Ink {
            mat: oklch(0.58, 0.095, 218.0),
            paper: oklch(0.93, 0.03, 212.0),
            bare: oklch(0.58, 0.095, 218.0).alpha(0.4),
            mark: oklch(0.99, 0.01, 212.0),
            fine: oklch(0.885, 0.036, 212.0),
            coarse: oklch(0.80, 0.055, 214.0),
            line: oklch(0.27, 0.05, 225.0),
            done: done_color(false),
            outside: oklch(0.58, 0.16, 60.0),
        }
    }
}

#[derive(Clone, Copy)]
struct Layout {
    origin: [f32; 2],
    /// Points per inch.
    scale: f32,
}

impl Layout {
    fn new(w: f32, h: f32) -> Self {
        let side = (w - 2.0 * EDGE).min(h - TOP - EDGE).max(120.0);
        Self {
            origin: [
                ((w - side) / 2.0).round(),
                (TOP + (h - TOP - EDGE - side) / 2.0).round(),
            ],
            scale: side / MAT_INCHES,
        }
    }

    fn at(&self, p: Point) -> [f32; 2] {
        [
            self.origin[0] + p.x * self.scale,
            self.origin[1] + p.y * self.scale,
        ]
    }

    fn inches(&self, x: f32, y: f32) -> Point {
        Point {
            x: (x - self.origin[0]) / self.scale,
            y: (y - self.origin[1]) / self.scale,
        }
    }
}

/// `scale` is the number of pixels in a point.
pub fn view(s: &App, k: &Kit, w: f32, h: f32, scale: f32) -> El {
    let layout = Layout::new(w, h);
    let c = ink(k.dark);
    let editable = s.sheet.is_some() && s.job.is_none() && s.editor.is_none();
    let mut stage = el()
        .key("stage")
        .size(w, h)
        .child(
            canvas(draw_mat(s, layout, &c))
                .key("mat")
                .size(w, h)
                .absolute(0.0, 0.0),
        )
        .children(ruler(layout, c.mark, k))
        .children(drawing(s, layout, &c, scale))
        .child(
            canvas(draw_marks(s, layout, &c))
                .key("marks")
                .size(w, h)
                .absolute(0.0, 0.0),
        );
    if editable {
        stage = stage
            .cursor(Cursor::Grab)
            .on_drag(move |s: &mut App, d, _| match d.phase {
                Phase::Down => s.grab(layout.inches(d.x, d.y)),
                Phase::Move => s.drag(d.dx / layout.scale, d.dy / layout.scale),
                Phase::Up => {
                    let kept = if d.cancelled() {
                        0.0
                    } else {
                        1.0 / layout.scale
                    };
                    s.drag(d.dx * kept, d.dy * kept);
                    s.release();
                }
            });
    }
    stage
}

/// Centimetres, on the edge of the mat.
fn ruler(l: Layout, color: Color, k: &Kit) -> Vec<El> {
    let label = |cm: i32| text(cm.to_string()).font(k.ty.small_medium).color(color);
    (0..=30)
        .step_by(5)
        .flat_map(|cm| {
            let step = cm as f32 * 10.0 / MM * l.scale;
            let [x, y] = l.origin;
            [
                el().size(24.0, 14.0)
                    .center()
                    .absolute(x + step - 12.0, y - 17.0)
                    .child(label(cm)),
                el().size(20.0, 14.0)
                    .center()
                    .absolute(x - 22.0, y + step - 7.0)
                    .child(label(cm)),
            ]
        })
        // The two zeros share one corner.
        .skip(1)
        .collect()
}

/// The painted lines, and over them the ones that are done.
fn drawing(s: &App, l: Layout, c: &Ink, scale: f32) -> Vec<El> {
    let Some(sheet) = &s.sheet else {
        return vec![];
    };
    let mut picture = s.picture.borrow_mut();
    let finished = s.job.as_ref().map_or(0, |j| j.finished);
    let frame = picture.update(sheet, finished, l.scale, scale);
    let corner = l.at(sheet.placement.at);
    // Between two pixels the picture would be blurred.
    let snap = |v: f32| ((v - frame.pad * l.scale) * scale).round() / scale;
    let layer = |key: &'static str, pixels: &Pixels, color: Color| {
        el().key(key)
            .size(frame.width * l.scale, frame.height * l.scale)
            .absolute(snap(corner[0]), snap(corner[1]))
            .pixels(pixels)
            .pixels_tint(color)
    };
    let color = if sheet.fits() { c.line } else { c.outside };
    let mut out = vec![layer("lines", &picture.lines, color)];
    if finished > 0 {
        out.push(layer("done-lines", &picture.done, c.done));
    }
    out
}

fn draw_mat(s: &App, l: Layout, c: &Ink) -> Shape {
    let [x, y] = l.origin;
    let side = MAT_INCHES * l.scale;
    let rim = RIM;
    let mut shape = Shape::new()
        .rounded_rect(
            [x - rim, y - rim, side + 2.0 * rim, side + 2.0 * rim],
            16.0,
            c.mat,
        )
        .rect([x, y, side, side], c.paper);
    for cm in 1..=30 {
        let at = cm as f32 * 10.0 / MM * l.scale;
        let color = if cm % 5 == 0 { c.coarse } else { c.fine };
        shape = shape
            .line([x + at, y], [x + at, y + side], 1.0, LineCap::Butt, color)
            .line([x, y + at], [x + side, y + at], 1.0, LineCap::Butt, color);
    }
    let [width, height] = s.material().map(|side| side * l.scale);
    if width < side {
        shape = shape.rect([x + width, y, side - width, side], c.bare);
    }
    if height < side {
        shape = shape.rect([x, y + height, width, side - height], c.bare);
    }
    shape
}

fn draw_marks(s: &App, l: Layout, c: &Ink) -> Shape {
    let mut shape = Shape::new();
    let Some(sheet) = &s.sheet else { return shape };
    let y = l.origin[1];
    let rim = RIM;
    let points = |line: &[Point]| line.iter().map(|p| l.at(*p)).collect::<Vec<_>>();
    let color = if sheet.fits() { c.line } else { c.outside };
    if s.job.is_none() {
        return corners(shape, sheet.bounds(), l, color);
    }
    if let Some(view) = s.job.as_ref().and_then(|j| j.view.as_ref()) {
        if view.trail.len() > 1 {
            shape = shape.stroke(points(&view.trail), 2.5, c.done);
        }
        if view.loaded {
            let [hx, hy] = l.at(view.head);
            let r = if view.tool_down { 6.0 } else { 9.0 };
            shape = shape
                .line(
                    [hx, y - rim],
                    [hx, y - rim + 8.0],
                    3.0,
                    LineCap::Round,
                    c.done,
                )
                .rounded_rect([hx - r, hy - r, 2.0 * r, 2.0 * r], r, c.done.alpha(0.3))
                .rounded_rect([hx - 3.0, hy - 3.0, 6.0, 6.0], 3.0, c.done);
        }
    }
    shape
}

/// Marks the box around the drawing at its corners.
fn corners(mut shape: Shape, b: Bounds, l: Layout, color: Color) -> Shape {
    const GAP: f32 = 8.0;
    const ARM: f32 = 10.0;
    let ([x0, y0], [x1, y1]) = (l.at(b.min), l.at(b.max));
    for (x, dx) in [(x0 - GAP, ARM), (x1 + GAP, -ARM)] {
        for (y, dy) in [(y0 - GAP, ARM), (y1 + GAP, -ARM)] {
            let bracket = vec![[x + dx, y], [x, y], [x, y + dy]];
            shape = shape.stroke(bracket, 1.5, color.alpha(0.55));
        }
    }
    shape
}
