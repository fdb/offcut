//! Order, passes and strokes of large jobs.

use offcut_driver::knife::{BLADE_OFFSET, OVERCUT, OVERLAP};
use offcut_driver::path::{Point, MAX_STROKE_RECORDS};
use offcut_driver::plan::{order, plan, travel, Settings};
use std::time::{Duration, Instant};

fn square(x: f32, y: f32, side: f32) -> Vec<Point> {
    [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0), (0.0, 0.0)]
        .map(|(a, b)| Point {
            x: x + a * side,
            y: y + b * side,
        })
        .to_vec()
}

/// A fixed pseudo-random sequence between 0 and 1.
fn random() -> impl FnMut() -> f32 {
    let mut seed = 7u32;
    move || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / (1 << 24) as f32
    }
}

fn scattered(n: usize) -> Vec<Vec<Point>> {
    let mut next = random();
    (0..n)
        .map(|_| square(next() * 11.0, next() * 11.0, 0.05))
        .collect()
}

#[test]
fn what_is_inside_is_cut_first() {
    let paths = vec![
        square(0.0, 0.0, 9.0),
        square(1.0, 1.0, 5.0),
        square(2.0, 2.0, 1.0),
        square(7.0, 7.0, 1.0),
    ];
    let sorted = order(&paths);
    let place = |x: f32| {
        sorted
            .iter()
            .position(|p| p[0].x == x || p[0].y == x)
            .unwrap()
    };
    assert_eq!(sorted.len(), 4);
    assert!(place(2.0) < place(1.0) && place(1.0) < place(0.0));
    assert!(place(7.0) < place(0.0));
}

#[test]
fn neighbours_do_not_wait_for_each_other() {
    // The boxes around these overlap, but neither is inside the other.
    let paths = vec![square(0.0, 0.0, 2.0), square(1.0, 1.0, 2.0)];
    assert_eq!(order(&paths).len(), 2);
}

#[test]
fn an_open_line_may_be_drawn_from_its_other_end() {
    let at = |x, y| Point { x, y };
    let paths = vec![
        vec![at(0.1, 0.0), at(5.0, 0.0)],
        vec![at(0.0, 1.0), at(5.0, 1.0)],
    ];
    let sorted = order(&paths);
    assert_eq!(sorted[1][0], at(5.0, 1.0));
}

#[test]
fn twenty_thousand_shapes_are_ordered_fast_and_travel_less() {
    let paths = scattered(20_000);
    let start = Instant::now();
    let sorted = order(&paths);
    let time = start.elapsed();
    assert_eq!(sorted.len(), paths.len());
    assert!(travel(&sorted) < travel(&paths) / 20.0);
    println!("20,000 shapes ordered in {time:?}");
    assert!(time < Duration::from_secs(10), "{time:?}");
}

#[test]
fn passes_repeat_each_line_and_long_lines_continue() {
    let long: Vec<Point> = (0..1000)
        .map(|i| Point {
            x: i as f32 / 100.0,
            y: 1.0,
        })
        .collect();
    let settings = Settings {
        blade: None,
        passes: 2,
        ..Settings::default()
    };
    let cuts = plan(&[long.clone(), square(0.0, 2.0, 1.0)], &settings);
    let lines: Vec<_> = cuts.iter().map(|c| c.line).collect();
    assert_eq!(lines, [0, 0, 0, 0, 0, 0, 1, 1]);
    assert!(cuts.iter().all(|c| c.path.len() < MAX_STROKE_RECORDS));
    assert_eq!(cuts[0].path.last(), cuts[1].path.first());
    assert_eq!(cuts[3].path[0], long[0]);
}

#[test]
fn a_blade_changes_the_path_and_a_pen_does_not() {
    let paths = [square(1.0, 1.0, 1.0)];
    let mut settings = Settings {
        blade: None,
        passes: 1,
        ..Settings::default()
    };
    assert_eq!(plan(&paths, &settings)[0].path, paths[0]);
    settings.blade = Some(offcut_driver::plan::Blade {
        offset: BLADE_OFFSET,
        overlap: OVERLAP,
        overcut: OVERCUT,
        lift_at_points: false,
    });
    assert!(plan(&paths, &settings)[0].path.len() > paths[0].len());
}

#[test]
fn a_drawing_as_large_as_the_mat_stays_on_it() {
    let at = |x, y| Point { x, y };
    // Its points are in the corners of the mat, so the blade cannot go past them.
    let triangle = vec![at(0.0, 0.0), at(12.0, 0.0), at(0.0, 12.0), at(0.0, 0.0)];
    for cut in plan(&[square(0.0, 0.0, 12.0), triangle], &Settings::default()) {
        let stroke = offcut_driver::path::Stroke::polyline(&cut.path).unwrap();
        stroke.check_inside(12.0, 12.0).unwrap();
    }
    let outside = plan(&[square(-0.5, 0.0, 1.0)], &Settings::default());
    let stroke = offcut_driver::path::Stroke::polyline(&outside[0].path).unwrap();
    assert!(stroke.check_inside(12.0, 12.0).is_err());
}

/// A mirrored drawing must be mirrored before it is turned, on every side.
#[test]
fn a_mirrored_drawing_swaps_left_and_right() {
    use offcut_driver::drawing::{place, Placement};
    let at = |x, y| Point { x, y };
    let line = vec![vec![at(1.0, 1.0), at(3.0, 2.0)]];
    let placement = Placement {
        at: at(0.0, 0.0),
        scale: 1.0,
        turns: 0,
        mirrored: true,
    };
    assert_eq!(place(&line, &placement)[0], [at(2.0, 0.0), at(0.0, 1.0)]);
}

/// On copy paper, stars that turned the blade in their points tore and stars that
/// lifted there did not (run-logs/1798366214.log).
#[test]
fn a_blade_lifts_at_sharp_points_and_stays_down_in_square_corners() {
    let star: Vec<Point> = (0..=10)
        .map(|j| {
            let r = if j % 2 == 0 { 0.3 } else { 0.13 };
            let (sin, cos) = (j as f32 * std::f32::consts::PI / 5.0).sin_cos();
            Point {
                x: 1.0 + r * sin,
                y: 1.0 - r * cos,
            }
        })
        .collect();
    let blade = Settings::default();
    let pen = Settings {
        blade: None,
        ..Settings::default()
    };
    assert_eq!(plan(&[star.clone()], &blade).len(), 10);
    assert_eq!(plan(&[square(1.0, 1.0, 1.0)], &blade).len(), 1);
    assert_eq!(plan(&[star], &pen).len(), 1);
}
