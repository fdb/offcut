//! Paints the lines of a drawing once, so that moving a drawing or watching a
//! job costs the same for ten lines and for ten thousand.

use crate::state::Sheet;
use offcut_driver::path::Point;
use rune::Pixels;
use tiny_skia::{FillRule, LineCap, LineJoin, Mask, PathBuilder, Stroke, Transform};

/// Room around the drawing for the width of its lines, in pixels.
const PAD: f32 = 6.0;
const LARGEST: f32 = 4096.0;

#[derive(Default)]
pub struct Picture {
    shape: u64,
    /// Pixels per inch.
    detail: f32,
    pub lines: Pixels,
    pub done: Pixels,
    done_mask: Option<Mask>,
    done_count: usize,
}

/// Where a picture goes, in inches around the corner of the drawing.
pub struct Frame {
    pub pad: f32,
    pub width: f32,
    pub height: f32,
}

impl Picture {
    /// Paints what is new since the last time. `points` is the size of an inch
    /// on screen and `scale` the pixels in a point.
    pub fn update(&mut self, sheet: &Sheet, finished: usize, points: f32, scale: f32) -> Frame {
        let [w, h] = sheet.size;
        let room = LARGEST - 2.0 * PAD;
        let detail = (points * scale).min(room / w.max(h).max(1e-3));
        let (width, height) = (
            (w * detail + 2.0 * PAD).ceil() as u32,
            (h * detail + 2.0 * PAD).ceil() as u32,
        );
        let fresh = self.shape != sheet.shape || self.detail != detail;
        if fresh {
            (self.shape, self.detail) = (sheet.shape, detail);
            self.done_mask = None;
            self.done_count = 0;
            if let Some(mut mask) = Mask::new(width, height) {
                paint(&mut mask, &sheet.local, detail, 1.5 * scale);
                self.lines.set(width, height, white(&mask));
            }
        }
        let finished = finished.min(sheet.local.len());
        if finished < self.done_count {
            self.done_mask = None;
            self.done_count = 0;
        }
        if finished > self.done_count {
            if self.done_mask.is_none() {
                self.done_mask = Mask::new(width, height);
            }
            if let Some(mask) = &mut self.done_mask {
                let lines = &sheet.local[self.done_count..finished];
                paint(mask, lines, detail, 2.5 * scale);
                self.done.set(width, height, white(mask));
            }
            self.done_count = finished;
        }
        Frame {
            pad: PAD / detail,
            width: width as f32 / detail,
            height: height as f32 / detail,
        }
    }
}

fn paint(mask: &mut Mask, lines: &[Vec<Point>], detail: f32, width: f32) {
    let stroke = Stroke {
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    let place = |p: &Point| (p.x * detail + PAD, p.y * detail + PAD);
    for line in lines {
        let mut path = PathBuilder::with_capacity(line.len() + 1, line.len());
        let mut last = (f32::MIN, f32::MIN);
        for (i, p) in line.iter().enumerate() {
            let (x, y) = place(p);
            // Steps below a third of a pixel do not show.
            let step = (x - last.0).hypot(y - last.1);
            if i == 0 {
                path.move_to(x, y);
            } else if step > 0.3 || i + 1 == line.len() {
                path.line_to(x, y);
            } else {
                continue;
            }
            last = (x, y);
        }
        let outline = path.finish().and_then(|p| p.stroke(&stroke, 1.0));
        if let Some(outline) = outline {
            mask.fill_path(&outline, FillRule::Winding, true, Transform::identity());
        }
    }
}

/// The view gives the picture its colour.
fn white(mask: &Mask) -> Vec<u8> {
    mask.data()
        .iter()
        .flat_map(|a| [255, 255, 255, *a])
        .collect()
}
