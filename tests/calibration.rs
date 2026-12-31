//! The test sheet must show a wrong setting, and must not blame a right one.

#![allow(dead_code)]

mod blade;

use blade::{errors, Blade};
use offcut_driver::calibration::{
    card, sheet, Vary, MARKS, OFFSETS, OVERLAPS, PASSES, PRESSURES, ROWS,
};
use offcut_driver::drawing::Bounds;
use offcut_driver::knife::OVERCUT;
use offcut_driver::path::Point;
use offcut_driver::plan::{plan_each, strokes, Cut, Settings};
use std::sync::OnceLock;

const MM: f32 = 25.4;

fn cuts() -> Vec<Cut> {
    let sheet = sheet();
    let all = Settings::default();
    plan_each(sheet.iter().map(|(l, v)| (l.as_slice(), v.apply(&all))))
}

/// What the simulated blade does to each line that `pick` wants, in mm.
fn results(pick: impl Fn(Vary) -> bool) -> Vec<(Vary, f32, f32)> {
    static CUT: OnceLock<Vec<Vec<Point>>> = OnceLock::new();
    let sheet = sheet();
    let cut = CUT.get_or_init(|| {
        let mut blade = Blade {
            heading: (1.0, 0.0),
        };
        let mut out = vec![vec![]; sheet.len()];
        for c in cuts() {
            out[c.line].extend(blade.cut(&c.path));
        }
        out
    });
    let chosen = sheet.iter().zip(cut).filter(|((_, vary), _)| pick(*vary));
    chosen
        .map(|((line, vary), cut)| {
            let (stray, missed) = errors(line, cut);
            (*vary, stray * MM, missed * MM)
        })
        .collect()
}

#[test]
fn it_has_its_real_size() {
    let lines: Vec<_> = sheet().into_iter().map(|(line, _)| line).collect();
    let b = Bounds::of(&lines).unwrap();
    assert!((b.width() * MM - MARKS[0] - 6.0).abs() < 0.001);
    assert!((b.height() * MM - MARKS[1] - 6.0).abs() < 0.001);
    assert_eq!(MARKS[0].hypot(MARKS[1]), 200.0);
    assert!(b.min.x >= 0.0 && b.min.y >= 0.0);
}

#[test]
fn patches_do_not_touch() {
    // Only the halves of a corner mark and the parts of row G may be close.
    let sheet = sheet();
    let boxes: Vec<_> = sheet
        .iter()
        .filter(|(_, v)| *v != Vary::Nothing)
        .map(|(l, _)| Bounds::of(std::slice::from_ref(l)).unwrap())
        .collect();
    for (i, a) in boxes.iter().enumerate() {
        for b in &boxes[..i] {
            let gap = (a.min.x - b.max.x)
                .max(b.min.x - a.max.x)
                .max(a.min.y - b.max.y)
                .max(b.min.y - a.max.y);
            assert!(gap * MM > 1.0, "{} mm", gap * MM);
        }
    }
}

#[test]
fn only_the_right_offset_gives_a_clean_star() {
    let stars = results(|v| matches!(v, Vary::Offset(_)));
    assert_eq!(stars.len(), OFFSETS.len());
    let mut worst = vec![];
    for (vary, stray, missed) in &stars {
        println!("{vary:?}: {stray:.2} mm off, {missed:.2} mm missed");
        worst.push(stray.max(*missed));
    }
    let right = OFFSETS.iter().position(|o| *o == 0.4).unwrap();
    assert!(worst[right] < 0.1);
    for i in (0..right).chain(right + 1..worst.len()) {
        assert!(worst[i] > 2.0 * worst[right], "{}", OFFSETS[i]);
        let further = if i < right {
            i.checked_sub(1)
        } else {
            Some(i + 1)
        };
        if let Some(further) = further.and_then(|f| worst.get(f)) {
            assert!(*further > worst[i]);
        }
    }
}

#[test]
fn squares_test_every_overlap_and_number_of_passes() {
    let squares = results(|v| matches!(v, Vary::Overlap(_)));
    assert_eq!(squares.len(), OVERLAPS.len());
    for (_, stray, missed) in squares {
        assert!(stray.max(missed) < 0.1);
    }
    let (sheet, cuts) = (sheet(), cuts());
    let passes: Vec<_> = (0..sheet.len())
        .filter(|i| matches!(sheet[*i].1, Vary::Passes(_)))
        .map(|i| cuts.iter().filter(|c| c.line == i).count())
        .collect();
    assert_eq!(passes, PASSES);
}

#[test]
fn everything_else_is_clean_with_the_right_settings() {
    let rest = results(|v| v == Vary::Nothing);
    let (sheet, cuts) = (sheet(), cuts());
    let lines: Vec<_> = (0..sheet.len())
        .filter(|i| sheet[*i].1 == Vary::Nothing)
        .collect();
    // Nobody knows which way the blade points before the first line.
    for (i, (_, stray, missed)) in rest.iter().enumerate().skip(1) {
        // Lines that lift in a sharp point are cut past it on purpose.
        let lifts = cuts.iter().filter(|c| c.line == lines[i]).count() > 1;
        let past = if lifts { OVERCUT * MM } else { 0.0 };
        assert!(
            *missed < 0.15 && *stray < 0.15 + past,
            "{i}: {stray} {missed}"
        );
    }
    strokes(&cuts).unwrap();
}

/// If the blade turns by itself while it is up, a short overlap leaves a gap.
#[test]
fn a_loose_blade_needs_the_overlap() {
    let (sheet, cuts) = (sheet(), cuts());
    let mut missed = vec![];
    for (i, (line, vary)) in sheet.iter().enumerate() {
        if let Vary::Overlap(mm) = vary {
            let cut = cuts.iter().find(|c| c.line == i).unwrap();
            let worst = (0..360).step_by(30).map(|degrees| {
                let (sin, cos) = (degrees as f32).to_radians().sin_cos();
                let mut blade = Blade {
                    heading: (cos, sin),
                };
                errors(line, &blade.cut(&cut.path)).1 * MM
            });
            missed.push(worst.fold(0.0, f32::max));
            println!("overlap {mm}: {:.2} mm missed", missed[missed.len() - 1]);
        }
    }
    let enough = OVERLAPS.iter().position(|o| *o == 1.0).unwrap();
    assert!(missed[0] > 0.3);
    assert!(missed[enough..].iter().all(|m| *m < 0.1));
}

#[test]
fn the_card_has_every_combination_once_and_goes_from_light_to_heavy() {
    let card = card(350);
    let cells: Vec<_> = card
        .iter()
        .filter_map(|(line, vary)| match vary {
            Vary::Cell(force, passes) => Some((line, *force, *passes)),
            _ => None,
        })
        .collect();
    assert_eq!(cells.len(), PRESSURES.len() * ROWS.len());
    let kinds: std::collections::HashSet<_> = cells.iter().map(|c| (c.1, c.2)).collect();
    assert_eq!(kinds.len(), cells.len());
    assert!(cells.windows(2).all(|c| c[0].1.pressure <= c[1].1.pressure));

    // No two cells touch, and nothing is outside the size that is promised.
    let bounds = |line: &[Point]| {
        let xs = line.iter().map(|p| p.x * MM);
        let ys = line.iter().map(|p| p.y * MM);
        let min = |v: Vec<f32>| v.into_iter().fold(f32::MAX, f32::min);
        let max = |v: Vec<f32>| v.into_iter().fold(f32::MIN, f32::max);
        [
            min(xs.clone().collect()),
            min(ys.clone().collect()),
            max(xs.collect()),
            max(ys.collect()),
        ]
    };
    let boxes: Vec<_> = cells.iter().map(|c| bounds(c.0)).collect();
    for (i, a) in boxes.iter().enumerate() {
        for b in &boxes[i + 1..] {
            assert!(
                a[2] + 3.0 < b[0] || b[2] + 3.0 < a[0] || a[3] + 3.0 < b[1] || b[3] + 3.0 < a[1]
            );
        }
    }
    let all: Vec<Point> = card.iter().flat_map(|c| c.0.clone()).collect();
    let [left, top, right, bottom] = bounds(&all);
    println!("card {left} {top} {right} {bottom}");
    assert!(left >= -0.01 && top >= -0.01 && right <= 125.0 && bottom <= 90.0);
}

#[test]
fn a_lighter_card_has_no_cell_or_label_above_its_limit() {
    let light = card(214);
    let cells = light.iter().filter_map(|(_, vary)| match vary {
        Vary::Cell(force, _) => Some(force.pressure),
        _ => None,
    });
    let cells: Vec<_> = cells.collect();
    assert_eq!(cells.len(), 5 * ROWS.len());
    assert_eq!(cells.iter().max(), Some(&214));
    let right = |card: &[(Vec<Point>, Vary)]| {
        let points = card.iter().flat_map(|(line, _)| line);
        points.map(|p| p.x * MM).fold(0.0, f32::max)
    };
    assert!((right(&card(350)) - right(&light) - 3.0 * 14.0).abs() < 1.0);
}
