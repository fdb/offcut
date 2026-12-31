//! Drags a simulated blade along the compensated path and compares the cut
//! with the drawing.

#[allow(dead_code)]
mod blade;

use blade::{at, distance, errors, off, walk, Blade};
use offcut_driver::drawing::Drawing;
use offcut_driver::knife::{
    compensate, follow, into_points, start_on_a_side, BLADE_OFFSET, OVERCUT, OVERLAP,
};
use offcut_driver::path::Point;

/// 0.1 mm.
const CLOSE: f32 = 0.1 / 25.4;
const FISH: &str = include_str!("../examples/fish.svg");

#[test]
fn the_fish_closes_and_keeps_its_corners() {
    let fish = Drawing::from_svg(FISH).unwrap().paths;
    let mut blade = Blade {
        heading: (1.0, 0.0),
    };
    for (i, (line, holder)) in fish
        .iter()
        .zip(compensate(&fish, BLADE_OFFSET, OVERLAP))
        .enumerate()
    {
        let (stray, missed) = errors(line, &blade.cut(&holder));
        assert!(missed < CLOSE, "line {i}: {} mm is not cut", missed * 25.4);
        // Nobody knows which way the blade points before the first line.
        if i > 0 {
            assert!(stray < CLOSE, "line {i}: {} mm off", stray * 25.4);
        }
    }
}

#[test]
fn a_square_closes_wherever_the_blade_points_at_first() {
    let square = vec![
        at(1.0, 1.0),
        at(2.0, 1.0),
        at(2.0, 2.0),
        at(1.0, 2.0),
        at(1.0, 1.0),
    ];
    let holder = compensate(std::slice::from_ref(&square), BLADE_OFFSET, OVERLAP).remove(0);
    for degrees in (0..360).step_by(15) {
        let (sin, cos) = (degrees as f32).to_radians().sin_cos();
        let mut blade = Blade {
            heading: (cos, sin),
        };
        let (stray, missed) = errors(&square, &blade.cut(&holder));
        assert!(missed < CLOSE, "{degrees}: {} mm is not cut", missed * 25.4);
        assert!(stray < 2.0 * BLADE_OFFSET + CLOSE, "{degrees}");
    }
}

#[test]
fn the_holder_never_goes_further_from_the_drawing_than_the_offset() {
    let fish = Drawing::from_svg(FISH).unwrap().paths;
    for (line, holder) in fish.iter().zip(compensate(&fish, BLADE_OFFSET, OVERLAP)) {
        for p in holder {
            assert!(off(p, line) <= BLADE_OFFSET * 1.001);
        }
    }
}

/// The rectangle of capture 20260424-002128, drawn as we would draw it.
#[test]
fn the_recording_has_the_same_path() {
    let trace = include_str!("fixtures/session-20260424-002128-1.trace");
    let sent: Vec<Point> = trace
        .split_whitespace()
        .filter(|w| w.starts_with("43") && w.len() == 1010)
        .take(2)
        .flat_map(|w| {
            let body = hex::decode(w).unwrap();
            let float = |b: &[u8]| f32::from_le_bytes(b.try_into().unwrap());
            body[1..]
                .chunks_exact(9)
                .map(|r| at(float(&r[1..5]), float(&r[5..9])))
                .collect::<Vec<_>>()
        })
        .collect();
    assert_eq!(sent.len(), 112);

    let (left, top, right, bottom, r) = (0.25, 0.25, 7.8611, 3.0111, 0.30695);
    let mut line = vec![at(left + r, top)];
    for (x, y, from) in [
        (right - r, top + r, -90.0),
        (right - r, bottom - r, 0.0),
        (left + r, bottom - r, 90.0),
        (left + r, top + r, 180.0_f32),
    ] {
        line.extend((0..=30).map(|i| {
            let (sin, cos) = (from + 3.0 * i as f32).to_radians().sin_cos();
            at(x + r * cos, y + r * sin)
        }));
    }
    let ours = compensate(&[line], BLADE_OFFSET, OVERLAP).remove(0);
    assert!(distance(ours[0], sent[0]) < 0.0005);
    let worst = sent.iter().map(|p| off(*p, &ours)).fold(0.0, f32::max);
    assert!(worst < 0.002, "{} mm apart", worst * 25.4);
}

#[test]
fn an_overlap_can_be_nothing_or_end_on_a_corner() {
    let line = vec![at(1.0, 1.0), at(2.0, 1.0), at(2.0, 2.0), at(1.0, 1.0)];
    for overlap in [0.0, 0.00001, 1.0, 1.00001, 2.0] {
        let holder = compensate(std::slice::from_ref(&line), BLADE_OFFSET, overlap).remove(0);
        assert!(holder.iter().all(|p| p.x.is_finite() && p.y.is_finite()));
    }
}

#[test]
fn sharp_points_are_cut_from_both_sides() {
    let mm = |x: f32, y: f32| at(3.0 + x / 25.4, 3.0 + y / 25.4);
    let star: Vec<Point> = (0..=10)
        .map(|i| {
            let r = if i % 2 == 0 { 8.0 } else { 3.4 };
            let (sin, cos) = (i as f32 * std::f32::consts::PI / 5.0).sin_cos();
            mm(r * sin, -r * cos)
        })
        .collect();
    let wave = |period: f32| -> Vec<Point> {
        let y = |x: f32| 4.0 * (std::f32::consts::TAU * x / period).sin();
        (0..=200)
            .map(|i| mm(i as f32 / 10.0, y(i as f32 / 10.0)))
            .collect()
    };
    let circle: Vec<Point> = (0..=40)
        .map(|i| {
            let (sin, cos) = (i as f32 * std::f32::consts::TAU / 40.0).sin_cos();
            mm(sin, cos)
        })
        .collect();
    let square = [(0., 0.), (9., 0.), (9., 9.), (0., 9.), (0., 0.)].map(|p| mm(p.0, p.1));
    // Five points, two parts each. The wave has ten peaks: two ends, and nine between.
    for (name, line, parts) in [
        ("star", star, 10),
        ("tight wave", wave(4.0), 20),
        ("circle", circle, 1),
        ("square", square.to_vec(), 1),
    ] {
        let cuts = into_points(&line, OVERLAP, 0.0);
        assert_eq!(cuts.len(), parts, "{name}");
        // The blade comes in the wrong way around and has to turn at the start.
        let mut blade = Blade {
            heading: (1.0, 0.0),
        };
        let mut heading = Some(blade.heading);
        let mut all = vec![];
        for part in &cuts {
            all.extend(blade.cut(&follow(part, BLADE_OFFSET, OVERLAP, &mut heading)));
        }
        let (stray, missed) = errors(&line, &all);
        println!(
            "{name}: {} mm off, {} mm missed",
            stray * 25.4,
            missed * 25.4
        );
        assert!(stray < CLOSE && missed < CLOSE, "{name}");
    }
}

/// The sum of all changes of direction, in turns.
fn turning(path: &[Point]) -> f32 {
    let steps: Vec<(f32, f32)> = path
        .windows(2)
        .map(|p| (p[1].x - p[0].x, p[1].y - p[0].y))
        .filter(|s| s.0.hypot(s.1) > 1e-5)
        .collect();
    let sum: f32 = steps
        .windows(2)
        .map(|s| {
            let (a, b) = (s[0], s[1]);
            (a.0 * b.1 - a.1 * b.0).atan2(a.0 * b.0 + a.1 * b.1).abs()
        })
        .sum();
    sum / std::f32::consts::TAU
}

#[test]
fn the_holder_does_not_shake_in_a_tight_curve() {
    for spacing in [0.05, 0.1, 0.25] {
        let line: Vec<Point> = (0..=(24.0 / spacing) as usize)
            .map(|i| {
                let x = i as f32 * spacing;
                let y = 4.0 * (std::f32::consts::TAU * x / 4.0).sin();
                at(3.0 + x / 25.4, 3.0 + y / 25.4)
            })
            .collect();
        let mut heading = None;
        let holder = follow(&line, BLADE_OFFSET, OVERLAP, &mut heading);
        let (drawn, moved) = (turning(&line), turning(&holder));
        let mut blade = Blade {
            heading: (0.16, 0.99),
        };
        let (stray, missed) = errors(&line, &blade.cut(&holder));
        println!(
            "{spacing}: {drawn} and {moved} turns, {} mm off, {} mm missed",
            stray * 25.4,
            missed * 25.4
        );
        assert!(moved < 2.0 * drawn, "{spacing}: {moved} turns for {drawn}");
        assert!(stray < CLOSE && missed < CLOSE);
    }
}

#[test]
fn a_line_without_sharp_points_is_left_as_it_is() {
    let straight = vec![at(1.0, 1.0), at(2.0, 1.0)];
    let bent = vec![at(1.0, 1.0), at(2.0, 1.0), at(2.0, 2.0)];
    let there_and_back = vec![at(1.0, 1.0), at(2.0, 1.0), at(1.0, 1.0)];
    for line in [straight, bent] {
        assert_eq!(
            into_points(&line, OVERLAP, 0.0),
            std::slice::from_ref(&line)
        );
    }
    for part in into_points(&there_and_back, OVERLAP, 0.0) {
        assert!(part.iter().all(|p| p.x.is_finite() && p.y.is_finite()));
    }
}

/// A blade that stops short of where it is sent, as it does in card, must still cut
/// the point loose.
#[test]
fn cuts_cross_in_a_sharp_point_when_the_blade_stops_short() {
    const SHORT: f32 = 0.5 / 25.4;
    let mm = |x: f32, y: f32| at(3.0 + x / 25.4, 3.0 + y / 25.4);
    // The triangle in the photo, about 10 mm wide.
    let triangle = [(0., 11.), (4.8, 0.), (10., 11.4), (0., 11.)].map(|p| mm(p.0, p.1));
    let left_in = |overcut: f32| {
        let mut cut = vec![];
        for part in into_points(&triangle, OVERLAP, overcut) {
            let (from, to) = (part[part.len() - 2], part[part.len() - 1]);
            let t = SHORT / distance(from, to);
            let mut short = part.clone();
            short.pop();
            short.push(at(to.x + (from.x - to.x) * t, to.y + (from.y - to.y) * t));
            cut.push(short);
        }
        let gap = |p: &Point| cut.iter().map(|c| off(*p, c)).fold(f32::MAX, f32::min);
        triangle.iter().map(gap).fold(0.0, f32::max)
    };
    assert!(left_in(0.0) > 0.9 * SHORT);
    assert!(left_in(OVERCUT) < 0.001 / 25.4);
}

#[test]
fn a_closed_line_starts_on_a_side() {
    let square = [(1., 1.), (2., 1.), (2., 3.), (1., 3.), (1., 1.)].map(|p| at(p.0, p.1));
    let moved = start_on_a_side(&square);
    let expected = [(2., 2.), (2., 3.), (1., 3.), (1., 1.), (2., 1.), (2., 2.)];
    assert_eq!(moved, expected.map(|p| at(p.0, p.1)));

    // One corner, with a curve around the rest.
    let mut drop = vec![at(2.0, 1.0)];
    drop.extend((0..=40).map(|i| {
        let (sin, cos) = (-30.0 + 6.0 * i as f32).to_radians().sin_cos();
        at(2.0 + 0.2 * cos, 1.4 + 0.2 * sin)
    }));
    drop.push(drop[0]);
    let moved = start_on_a_side(&drop);
    assert!(distance(moved[0], drop[0]) > 0.4);
    assert_eq!(moved[0], moved[moved.len() - 1]);
    let (stray, missed) = errors(&drop, &walk(&moved));
    assert!(stray < 0.0005 && missed < 0.0005, "{stray} {missed}");

    // These have nothing to gain.
    let open = square[..4].to_vec();
    assert_eq!(start_on_a_side(&open), open);
    let from_a_side = [(1.5, 1.), (2., 1.), (2., 3.), (1., 3.), (1., 1.), (1.5, 1.)];
    let from_a_side = from_a_side.map(|p| at(p.0, p.1));
    assert_eq!(start_on_a_side(&from_a_side), from_a_side);
}
