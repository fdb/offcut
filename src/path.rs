//! Geometry to path frames.

use crate::command::{records, Record, END};
use anyhow::{ensure, Result};

/// Inches from the mat origin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

pub const RECORDS_PER_FRAME: usize = 56;
/// No more than this was ever queued in our captures. The machine
/// may accept more, but nobody has seen it do so.
pub const MAX_QUEUED_STROKES: usize = 4;
pub const MAX_STROKE_RECORDS: usize = 8 * RECORDS_PER_FRAME;

#[derive(Debug, Clone, PartialEq)]
pub struct Stroke(Vec<Record>);

impl Stroke {
    /// Fills whole frames by repeating the first point, as in our captures.
    pub fn polyline(points: &[Point]) -> Result<Self> {
        ensure!(points.len() >= 2, "a stroke needs at least two points");
        let used = points.len() + 1;
        ensure!(
            used <= MAX_STROKE_RECORDS,
            "a stroke has {} points; the limit is {}",
            points.len(),
            MAX_STROKE_RECORDS - 1
        );
        let padding = used.next_multiple_of(RECORDS_PER_FRAME) - used;
        let mut at = vec![points[0]; padding];
        at.extend(points);
        at.push(points[points.len() - 1]);
        let last = at.len() - 1;
        let flag = |i| if i == 0 || i == last { END } else { 0 };
        Ok(Self(
            at.into_iter()
                .enumerate()
                .map(|(i, at)| Record { flag: flag(i), at })
                .collect(),
        ))
    }

    pub fn records(&self) -> &[Record] {
        &self.0
    }

    pub fn frames(&self) -> impl Iterator<Item = Vec<u8>> + '_ {
        self.0.chunks(RECORDS_PER_FRAME).map(records)
    }

    pub fn check_inside(&self, width: f32, height: f32) -> Result<()> {
        for r in &self.0 {
            let ok = (0.0..=width).contains(&r.at.x) && (0.0..=height).contains(&r.at.y);
            ensure!(
                ok,
                "point ({}, {}) in is outside the {width} x {height} in mat",
                r.at.x,
                r.at.y
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strokes_fill_whole_frames_and_flag_only_their_ends() {
        let points: Vec<_> = (0..60)
            .map(|i| Point {
                x: i as f32 / 10.0,
                y: 1.0,
            })
            .collect();
        let stroke = Stroke::polyline(&points).unwrap();
        assert_eq!(stroke.records().len(), 112);
        assert!(stroke.frames().all(|f| f.len() == 505));
        let flagged: Vec<_> = (0..112)
            .filter(|&i| stroke.records()[i].flag == END)
            .collect();
        assert_eq!(flagged, [0, 111]);
    }

    #[test]
    fn points_off_the_mat_are_refused() {
        for bad in [
            Point { x: 12.1, y: 1.0 },
            Point { x: 1.0, y: -0.1 },
            Point {
                x: f32::NAN,
                y: 1.0,
            },
        ] {
            let stroke = Stroke::polyline(&[Point { x: 1.0, y: 1.0 }, bad]).unwrap();
            assert!(stroke.check_inside(12.0, 12.0).is_err());
        }
    }
}
