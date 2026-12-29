//! Writes the paths of the holder for stars and waves that are cut in two ways:
//! turning in the points (first, third, fifth star, left wave) and lifting there.
//! Cut it with `draw --pen --keep-order --pressure 126`: the paths need no more
//! correction for the blade.

use offcut_driver::path::Point;
use offcut_driver::plan::{plan_each, Settings};
use std::f32::consts::{PI, TAU};

fn main() {
    let mut lines: Vec<(Vec<Point>, bool)> = vec![];
    let mm = |x: f32, y: f32| Point {
        x: x / 25.4,
        y: y / 25.4,
    };
    for i in 0..6 {
        let star = (0..=10).map(|j| {
            let r = if j % 2 == 0 { 8.0 } else { 3.4 };
            let (sin, cos) = (j as f32 * PI / 5.0).sin_cos();
            mm(30.0 + 22.0 * i as f32 + r * sin, 258.0 - r * cos)
        });
        lines.push((star.collect(), i % 2 == 1));
    }
    for (left, lift) in [(22.0, false), (60.0, true)] {
        let wave = (0..=240).map(|j| {
            let x = j as f32 / 10.0;
            mm(left + x, 278.0 + 4.0 * (TAU * x / 4.0).sin())
        });
        lines.push((wave.collect(), lift));
    }
    let cuts = plan_each(lines.iter().map(|(line, lift)| {
        let mut settings = Settings::default();
        settings
            .blade
            .iter_mut()
            .for_each(|b| b.lift_at_points = *lift);
        (line.as_slice(), settings)
    }));
    println!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="12in" height="12in" viewBox="0 0 12 12">"#
    );
    for cut in cuts {
        let points: Vec<String> = cut
            .path
            .iter()
            .map(|p| format!("{} {}", p.x, p.y))
            .collect();
        println!(
            r#"<path fill="none" stroke="black" stroke-width=".005" d="M{}"/>"#,
            points.join(" L")
        );
    }
    println!("</svg>");
}
