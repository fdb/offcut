//! Drawings from files, and where they go on the mat.

use crate::gcode::{self, Origin};
use crate::job::MAT_INCHES;
use crate::path::Point;
use crate::pdf;
use anyhow::{ensure, Context, Result};
use std::collections::HashSet;
use std::path::Path;
use usvg::tiny_skia_path::{PathSegment, Point as SvgPoint};

/// SVG pixels per inch.
const PIXELS: f32 = 96.0;
/// Illustrator writes its points as if they were pixels.
const POINTS: f32 = 72.0;
/// Largest distance between a curve and its straight pieces, 0.025 mm, for a
/// drawing as large as the mat.
const TOLERANCE: f32 = 0.001;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Drawing {
    /// In inches.
    pub paths: Vec<Vec<Point>>,
    /// Kinds of content in the file that cannot be drawn.
    pub skipped: Vec<&'static str>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    pub min: Point,
    pub max: Point,
}

impl Bounds {
    pub fn of(paths: &[Vec<Point>]) -> Option<Self> {
        let mut points = paths.iter().flatten();
        let first = *points.next()?;
        let start = Self {
            min: first,
            max: first,
        };
        Some(points.fold(start, |b, p| Self {
            min: Point {
                x: b.min.x.min(p.x),
                y: b.min.y.min(p.y),
            },
            max: Point {
                x: b.max.x.max(p.x),
                y: b.max.y.max(p.y),
            },
        }))
    }

    pub fn width(&self) -> f32 {
        self.max.x - self.min.x
    }

    pub fn height(&self) -> f32 {
        self.max.y - self.min.y
    }
}

/// `at` is the corner of the drawing nearest to the mat origin, in inches.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub at: Point,
    pub scale: f32,
    /// Quarter turns clockwise.
    pub turns: u8,
    /// Left and right are swapped before the drawing is turned.
    pub mirrored: bool,
}

impl Drawing {
    /// `origin` is for G-code; an SVG file always has its zero at the top left.
    pub fn load(path: &Path, origin: Origin) -> Result<Self> {
        let source = std::fs::read_to_string(path)
            .with_context(|| format!("could not read {}", path.display()))?;
        let kind = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        if kind.eq_ignore_ascii_case("svg") {
            Self::from_svg(&source)
        } else {
            Self::from_gcode(&source, origin)
        }
    }

    pub fn from_gcode(source: &str, origin: Origin) -> Result<Self> {
        Ok(Self {
            paths: gcode::parse(source, origin)?,
            skipped: vec![],
        })
    }

    /// Follows the outline of every visible shape.
    pub fn from_svg(source: &str) -> Result<Self> {
        let tree = usvg::Tree::from_str(
            source,
            &usvg::Options::default(),
            &usvg::Resolvers::default(),
        )
        .context("this is not a valid SVG file")?;
        let mut paths = vec![];
        let per_inch = units_per_inch(source);
        let page = tree.root().abs_bounding_box();
        let size = page.map_or(0.0, |p| p.width().max(p.height())) / per_inch;
        collect(tree.root(), 1.0 / per_inch, tolerance(size), &mut paths);
        Self::with_lines(paths, skipped(source))
    }

    /// Follows the outline of every visible shape on the first page.
    pub fn from_pdf(data: &[u8]) -> Result<Self> {
        let outlines = pdf::read(data)?;
        let tolerance = tolerance(outlines.size());
        let mut paths = vec![];
        for path in outlines.segments() {
            flatten(path.into_iter(), tolerance, &mut paths);
        }
        // A shape with a fill and a stroke is in the PDF twice.
        let mut seen = HashSet::new();
        paths.retain(|line| seen.insert(either_way(line)));
        let kinds = [(outlines.text, "text"), (outlines.pictures, "pictures")];
        let skipped = kinds.into_iter().filter(|k| k.0).map(|k| k.1).collect();
        Self::with_lines(paths, skipped)
    }

    fn with_lines(paths: Vec<Vec<Point>>, skipped: Vec<&'static str>) -> Result<Self> {
        ensure!(
            !paths.is_empty(),
            if skipped.is_empty() {
                "the drawing has no lines or shapes".to_string()
            } else {
                format!("the drawing has only {}", skipped.join(" and "))
            }
        );
        Ok(Self { paths, skipped })
    }

    /// Where the file itself puts the drawing.
    pub fn original(&self) -> Placement {
        let at = Bounds::of(&self.paths).map_or(Point { x: 0.0, y: 0.0 }, |b| b.min);
        Placement {
            at,
            scale: 1.0,
            turns: 0,
            mirrored: false,
        }
    }

    pub fn placed(&self, placement: &Placement) -> Vec<Vec<Point>> {
        place(&self.paths, placement)
    }
}

/// Fine enough to still be smooth when a drawing of this size is made as large as the mat.
fn tolerance(size: f32) -> f32 {
    TOLERANCE * (size / MAT_INCHES).clamp(1e-3, 1.0)
}

/// The same for a line and for that line drawn from its other end.
fn either_way(line: &[Point]) -> Vec<(i32, i32)> {
    const STEPS: f32 = 10_000.0;
    let step = |p: &Point| ((p.x * STEPS).round() as i32, (p.y * STEPS).round() as i32);
    let there: Vec<_> = line.iter().map(step).collect();
    let back = there.iter().rev().copied().collect();
    there.min(back)
}

pub fn place(paths: &[Vec<Point>], placement: &Placement) -> Vec<Vec<Point>> {
    let turn = |p: &Point| {
        let p = Point {
            x: if placement.mirrored { -p.x } else { p.x },
            y: p.y,
        };
        match placement.turns % 4 {
            0 => p,
            1 => Point { x: -p.y, y: p.x },
            2 => Point { x: -p.x, y: -p.y },
            _ => Point { x: p.y, y: -p.x },
        }
    };
    let mut paths: Vec<Vec<Point>> = paths
        .iter()
        .map(|path| path.iter().map(turn).collect())
        .collect();
    let Some(bounds) = Bounds::of(&paths) else {
        return paths;
    };
    let (at, scale) = (placement.at, placement.scale);
    for p in paths.iter_mut().flatten() {
        *p = Point {
            x: at.x + (p.x - bounds.min.x) * scale,
            y: at.y + (p.y - bounds.min.y) * scale,
        };
    }
    paths
}

/// `scale` turns the units of the file into inches.
fn collect(group: &usvg::Group, scale: f32, tolerance: f32, out: &mut Vec<Vec<Point>>) {
    for node in group.children() {
        match node {
            usvg::Node::Group(group) => collect(group, scale, tolerance, out),
            usvg::Node::Path(path) if path.is_visible() => {
                let to_inches = path.abs_transform().post_scale(scale, scale);
                if let Some(data) = path.data().clone().transform(to_inches) {
                    flatten(data.segments(), tolerance, out);
                }
            }
            _ => {}
        }
    }
}

fn flatten(segments: impl Iterator<Item = PathSegment>, tolerance: f32, out: &mut Vec<Vec<Point>>) {
    let mut line: Vec<Point> = vec![];
    let mut end = SvgPoint::zero();
    for segment in segments {
        match segment {
            PathSegment::MoveTo(p) => {
                finish(&mut line, out);
                push(&mut line, p);
                end = p;
            }
            PathSegment::LineTo(p) => {
                push(&mut line, p);
                end = p;
            }
            PathSegment::QuadTo(c, p) => {
                // The same curve as a cubic.
                let toward = |a: SvgPoint| SvgPoint {
                    x: a.x + (c.x - a.x) * 2.0 / 3.0,
                    y: a.y + (c.y - a.y) * 2.0 / 3.0,
                };
                cubic([end, toward(end), toward(p), p], tolerance, &mut line);
                end = p;
            }
            PathSegment::CubicTo(a, b, p) => {
                cubic([end, a, b, p], tolerance, &mut line);
                end = p;
            }
            PathSegment::Close => {
                if let Some(first) = line.first().copied() {
                    if line.last() != Some(&first) {
                        line.push(first);
                    }
                }
            }
        }
    }
    finish(&mut line, out);
}

fn finish(line: &mut Vec<Point>, out: &mut Vec<Vec<Point>>) {
    let line = std::mem::take(line);
    if line.len() > 1 {
        out.push(line);
    }
}

fn push(line: &mut Vec<Point>, p: SvgPoint) {
    let p = Point { x: p.x, y: p.y };
    if line.last() != Some(&p) {
        line.push(p);
    }
}

/// Wang's formula gives the number of pieces that stays within the tolerance.
fn cubic([a, b, c, d]: [SvgPoint; 4], tolerance: f32, line: &mut Vec<Point>) {
    let bend = |p: SvgPoint, q: SvgPoint, r: SvgPoint| {
        (p.x - 2.0 * q.x + r.x).hypot(p.y - 2.0 * q.y + r.y)
    };
    let worst = bend(a, b, c).max(bend(b, c, d));
    let pieces = (0.75 * worst / tolerance).sqrt().ceil().max(1.0) as usize;
    for i in 1..=pieces {
        let t = i as f32 / pieces as f32;
        let s = 1.0 - t;
        let mix = |a: f32, b: f32, c: f32, d: f32| {
            s * s * s * a + 3.0 * s * s * t * b + 3.0 * s * t * t * c + t * t * t * d
        };
        push(
            line,
            SvgPoint {
                x: mix(a.x, b.x, c.x, d.x),
                y: mix(a.y, b.y, c.y, d.y),
            },
        );
    }
}

/// A file that gives its size in millimetres or inches is taken at its word.
fn units_per_inch(source: &str) -> f32 {
    let Ok(document) = usvg::roxmltree::Document::parse(source) else {
        return PIXELS;
    };
    let real_size = ["width", "height"].iter().any(|side| {
        let value = document
            .root_element()
            .attribute(*side)
            .unwrap_or("")
            .trim();
        ["mm", "cm", "in", "pt", "pc"]
            .iter()
            .any(|unit| value.ends_with(unit))
    });
    let illustrator = document.descendants().filter(|n| n.is_comment()).any(|n| {
        n.text()
            .is_some_and(|t| t.contains("Generator: Adobe Illustrator"))
    });
    if illustrator && !real_size {
        POINTS
    } else {
        PIXELS
    }
}

fn skipped(source: &str) -> Vec<&'static str> {
    let Ok(document) = usvg::roxmltree::Document::parse(source) else {
        return vec![];
    };
    [("text", "text"), ("image", "pictures")]
        .into_iter()
        .filter(|(tag, _)| {
            document
                .descendants()
                .any(|n| n.is_element() && n.tag_name().name() == *tag)
        })
        .map(|(_, name)| name)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn svg(body: &str) -> String {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="50.8mm" height="50.8mm" viewBox="0 0 2 2">{body}</svg>"#
        )
    }

    fn near(a: Point, x: f32, y: f32) -> bool {
        (a.x - x).abs() < 1e-4 && (a.y - y).abs() < 1e-4
    }

    #[test]
    fn shapes_come_out_in_inches_with_their_transforms() {
        let source = svg(
            r#"<g transform="translate(1 0)"><rect x="0.25" y="0.5" width="0.5" height="1"/></g>"#,
        );
        let drawing = Drawing::from_svg(&source).unwrap();
        assert_eq!(drawing.paths.len(), 1);
        let path = &drawing.paths[0];
        assert_eq!(path.len(), 5);
        assert!(near(path[0], 1.25, 0.5) && near(path[2], 1.75, 1.5));
        assert_eq!(path[0], path[4]);
    }

    #[test]
    fn an_illustrator_file_without_a_real_size_is_in_points() {
        const MADE_BY: &str = "<!-- Generator: Adobe Illustrator 31.0.0, SVG Export Plug-In -->";
        let width = |before: &str, size: &str, inside: &str| {
            let source = format!(
                r#"{before}<svg xmlns="http://www.w3.org/2000/svg" {size} viewBox="0 0 288 288">{inside}<rect x="72" y="72" width="144" height="72"/></svg>"#
            );
            let drawing = Drawing::from_svg(&source).unwrap();
            Bounds::of(&drawing.paths).unwrap().width()
        };
        let same = |a: f32, b: f32| assert!((a - b).abs() < 1e-4, "{a} is not {b}");
        same(width("", "", MADE_BY), 2.0);
        // Older versions put the comment first and write the size in pixels.
        same(width(MADE_BY, r#"width="288px" height="288px""#, ""), 2.0);
        // A real size wins, and other programs mean pixels.
        same(width("", r#"width="4in" height="4in""#, MADE_BY), 2.0);
        same(
            width("", r#"width="101.6mm" height="101.6mm""#, MADE_BY),
            2.0,
        );
        same(width("", "", ""), 1.5);
    }

    #[test]
    fn curves_stay_within_the_tolerance() {
        let drawing = Drawing::from_svg(&svg(r#"<circle cx="1" cy="1" r="0.9"/>"#)).unwrap();
        let points = &drawing.paths[0];
        for pair in points.windows(2) {
            let middle = ((pair[0].x + pair[1].x) / 2.0, (pair[0].y + pair[1].y) / 2.0);
            let error = ((middle.0 - 1.0).hypot(middle.1 - 1.0) - 0.9).abs();
            assert!(error < TOLERANCE * 1.5, "{error}");
        }
        assert!(points.len() < 300, "{} points", points.len());
    }

    #[test]
    fn a_small_drawing_stays_smooth_when_it_is_enlarged() {
        let small = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24"><circle cx="12" cy="12" r="12"/></svg>"#;
        let drawing = Drawing::from_svg(small).unwrap();
        let mut large = drawing.original();
        large.scale = 48.0;
        for p in drawing.placed(&large)[0].windows(2) {
            let middle = ((p[0].x + p[1].x) / 2.0, (p[0].y + p[1].y) / 2.0);
            let error = ((middle.0 - 6.0).hypot(middle.1 - 6.0) - 6.0).abs();
            assert!(error < TOLERANCE * 2.0, "{error}");
        }
    }

    #[test]
    fn what_cannot_be_drawn_is_named() {
        let unpainted = svg(r#"<path fill="none" d="M0 0L1 1"/>"#);
        assert!(Drawing::from_svg(&unpainted).is_err());
        let mixed = svg(r#"<text x="0" y="1">Hi</text><path stroke="red" d="M0 0L1 1"/>"#);
        assert_eq!(Drawing::from_svg(&mixed).unwrap().skipped, ["text"]);
        let error = Drawing::from_svg(&svg("<text>Hi</text>")).unwrap_err();
        assert!(error.to_string().contains("only text"));
        assert!(Drawing::from_svg("not svg").is_err());
    }

    /// A page of 144 by 72 points. The reader finds the objects without a table.
    fn pdf(body: &str) -> Vec<u8> {
        let length = body.len();
        format!(
            "%PDF-1.4
1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj
2 0 obj <</Type/Pages/Kids[3 0 R]/Count 1>> endobj
3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 144 72]/Contents 4 0 R/Resources<<
/Shading<</S 5 0 R>>/Font<</F 6 0 R>>/XObject<</I 7 0 R>>>>>> endobj
4 0 obj <</Length {length}>> stream
{body}
endstream endobj
5 0 obj <</ShadingType 2/ColorSpace/DeviceGray/Coords[0 0 144 0]/Extend[true true]
/Function<</FunctionType 2/Domain[0 1]/N 1/C0[0]/C1[1]>>>> endobj
6 0 obj <</Type/Font/Subtype/Type1/BaseFont/Helvetica>> endobj
7 0 obj <</Subtype/Image/Width 1/Height 1/ColorSpace/DeviceGray/BitsPerComponent 8/Length 1>> stream
x
endstream endobj
trailer <</Root 1 0 R>>
%%EOF"
        )
        .into_bytes()
    }

    #[test]
    fn a_pdf_has_its_real_size_and_the_right_way_up() {
        let drawing = Drawing::from_pdf(&pdf("q 1 0 0 1 36 0 cm 0 36 72 18 re f Q")).unwrap();
        let b = Bounds::of(&drawing.paths).unwrap();
        assert!(near(b.min, 0.5, 0.25) && near(b.max, 1.5, 0.5), "{b:?}");
        assert!(drawing.skipped.is_empty());
    }

    #[test]
    fn a_shape_with_a_fill_and_a_stroke_is_one_line() {
        let both = "0 0 m 40 0 l 40 30 l h B";
        let apart = "0 0 m 40 0 l 40 30 l h f 0 0 m 40 0 l 40 30 l h S";
        for body in [both, apart] {
            assert_eq!(Drawing::from_pdf(&pdf(body)).unwrap().paths.len(), 1);
        }
        let hole = "0 0 40 30 re 10 10 20 10 re f*";
        assert_eq!(Drawing::from_pdf(&pdf(hole)).unwrap().paths.len(), 2);
    }

    #[test]
    fn a_clip_is_left_out_unless_a_gradient_fills_it() {
        let clipped = "0 0 144 72 re W n 0 0 m 40 0 l 40 30 l h f";
        let gradient = "0 0 144 72 re W n q 0 0 m 40 0 l 40 30 l h W n /S sh Q";
        for body in [clipped, gradient] {
            let paths = Drawing::from_pdf(&pdf(body)).unwrap().paths;
            assert_eq!(paths.len(), 1, "{body}");
            assert_eq!(paths[0].len(), 4, "{body}");
        }
    }

    #[test]
    fn a_pdf_names_what_cannot_be_drawn() {
        let text = "BT /F 12 Tf (Hi) Tj ET";
        let mixed = format!("{text} q 9 0 0 9 0 0 cm /I Do Q 0 0 m 40 0 l S");
        let drawing = Drawing::from_pdf(&pdf(&mixed)).unwrap();
        assert_eq!(drawing.skipped, ["text", "pictures"]);
        assert_eq!(drawing.paths.len(), 1);
        let error = Drawing::from_pdf(&pdf(text)).unwrap_err();
        assert!(error.to_string().contains("only text"));
        assert!(Drawing::from_pdf(b"not a pdf").is_err());
    }

    #[test]
    fn a_turned_and_scaled_drawing_keeps_its_corner() {
        let drawing = Drawing::from_gcode("G20\nM3\nG1 X2\nG1 Y1\nM5", Origin::TopLeft).unwrap();
        let at = Point { x: 3.0, y: 4.0 };
        for turns in 0..4 {
            let placed = drawing.placed(&Placement {
                at,
                scale: 2.0,
                turns,
                mirrored: false,
            });
            let b = Bounds::of(&placed).unwrap();
            assert_eq!(b.min, at);
            let size = if turns % 2 == 0 {
                (4.0, 2.0)
            } else {
                (2.0, 4.0)
            };
            assert_eq!((b.width(), b.height()), size);
        }
        assert_eq!(drawing.placed(&drawing.original()), drawing.paths);
    }
}
