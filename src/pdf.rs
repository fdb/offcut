//! The outlines in a PDF, which is how drawing programs put shapes on the clipboard.

use anyhow::{anyhow, Context as _, Result};
use hayro_interpret::font::GlyphRun;
use hayro_interpret::hayro_syntax::Pdf;
use hayro_interpret::kurbo::{Affine, BezPath, PathEl, Point, Rect, Shape};
use hayro_interpret::pattern::Pattern;
use hayro_interpret::{
    interpret_page, BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image,
    ImageDrawProps, InterpreterCache, InterpreterSettings, InterpreterWarning, Paint, SoftMask,
    TransformExt,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use usvg::tiny_skia_path::{PathSegment, Point as Corner};

/// PDF units per inch.
const UNITS: f64 = 72.0;

#[derive(Default)]
pub struct Outlines {
    /// In points, with zero at the top left of the page.
    paths: Vec<BezPath>,
    pub text: bool,
    pub pictures: bool,
    /// Each clip with the box that is left after it and all clips before it.
    clips: Vec<(BezPath, Rect)>,
}

/// Reads the first page.
pub fn read(data: &[u8]) -> Result<Outlines> {
    let pdf = Pdf::new(data.to_vec()).map_err(|e| anyhow!("this is not a valid PDF: {e}"))?;
    let page = pdf.pages().first().context("the PDF has no page")?;
    let (width, height) = page.render_dimensions();
    let cache = InterpreterCache::new();
    // Text in a font that is not in the PDF does not reach `draw_glyph_run`.
    let no_font = Arc::new(AtomicBool::new(false));
    let settings = InterpreterSettings {
        warning_sink: Arc::new({
            let no_font = no_font.clone();
            move |warning| {
                if matches!(warning, InterpreterWarning::UnsupportedFont) {
                    no_font.store(true, Ordering::Relaxed);
                }
            }
        }),
        ..InterpreterSettings::default()
    };
    let mut context = Context::new(
        page.initial_transform(true).to_kurbo(),
        Rect::new(0.0, 0.0, width.into(), height.into()),
        &cache,
        page.xref(),
        settings,
    );
    let mut outlines = Outlines::default();
    interpret_page(page, &mut context, &mut outlines);
    outlines.text |= no_font.load(Ordering::Relaxed);
    Ok(outlines)
}

impl Outlines {
    /// The longest side of everything together, in inches.
    pub fn size(&self) -> f32 {
        let boxes = self.paths.iter().map(Shape::bounding_box);
        let all = boxes.reduce(|a, b| a.union(b)).unwrap_or(Rect::ZERO);
        (all.width().max(all.height()) / UNITS) as f32
    }

    /// The segments of each path, in inches.
    pub fn segments(&self) -> impl Iterator<Item = Vec<PathSegment>> + '_ {
        let at = |p: Point| Corner {
            x: (p.x / UNITS) as f32,
            y: (p.y / UNITS) as f32,
        };
        self.paths.iter().map(move |path| {
            let segment = |el| match el {
                PathEl::MoveTo(p) => PathSegment::MoveTo(at(p)),
                PathEl::LineTo(p) => PathSegment::LineTo(at(p)),
                PathEl::QuadTo(a, p) => PathSegment::QuadTo(at(a), at(p)),
                PathEl::CurveTo(a, b, p) => PathSegment::CubicTo(at(a), at(b), at(p)),
                PathEl::ClosePath => PathSegment::Close,
            };
            path.iter().map(segment).collect()
        })
    }

    fn add(&mut self, path: &BezPath, transform: Affine) {
        self.paths.push(transform * path.clone());
    }
}

fn is_shading(paint: &Paint) -> bool {
    matches!(paint, Paint::Pattern(p) if matches!(**p, Pattern::Shading(_)))
}

impl<'a> Device<'a> for Outlines {
    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, _: &DrawMode) {
        self.add(path, props.transform);
    }

    /// A gradient fills everything inside the clip, so there the clip is the shape.
    fn draw_rect(&mut self, rect: &Rect, props: DrawProps<'a>, _: &DrawMode) {
        const ROUNDING: f64 = 0.01;
        if is_shading(&props.paint) {
            let drawn = props.transform.transform_rect_bbox(*rect);
            if let Some((shape, left)) = self.clips.last() {
                if drawn.inflate(ROUNDING, ROUNDING).contains_rect(*left) {
                    self.paths.push(shape.clone());
                    return;
                }
            }
        }
        self.add(&rect.to_path(0.1), props.transform);
    }

    fn push_clip_path(&mut self, clip: &ClipPath) {
        let own = clip.path.bounding_box();
        let left = self.clips.last().map_or(own, |(_, b)| b.intersect(own));
        self.clips.push((clip.path.clone(), left));
    }

    fn pop_clip(&mut self) {
        self.clips.pop();
    }

    fn draw_glyph_run(&mut self, _: &GlyphRun<'_, 'a>, _: DrawProps<'a>, mode: &DrawMode) {
        self.text |= !matches!(mode, DrawMode::Invisible);
    }

    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {
        self.pictures = true;
    }

    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'a>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
    }

    fn pop_transparency_group(&mut self) {}
}
