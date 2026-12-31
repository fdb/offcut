use anyhow::Result;
use clap::{Args as ClapArgs, Parser, Subcommand};
use offcut_driver::crypto::Profile;
use offcut_driver::drawing::Drawing;
use offcut_driver::gcode::Origin;
use offcut_driver::job::{Event, Session};
use offcut_driver::knife::{BLADE_OFFSET, OVERCUT, OVERLAP};
use offcut_driver::link::SerialLink;
use offcut_driver::path::{Point, Stroke};
use offcut_driver::plan::{order, plan, plan_each, strokes, Blade, Settings};
use offcut_driver::pressure::{Force, Tool};
use offcut_driver::run_log::RunLog;
use offcut_driver::{calibration, job, pressure};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Drive a desktop cutting machine over USB.
#[derive(Parser)]
struct Args {
    /// Device profile
    #[arg(long, default_value = "device.toml", global = true)]
    profile: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Check an SVG or G-code file and show what would be drawn. Does not use the machine.
    Plan(Drawn),
    /// Connect and read the status. Nothing moves.
    Status,
    /// Draw an SVG or G-code file. This moves the machine.
    Draw(Drawn),
}

#[derive(ClapArgs)]
struct Drawn {
    /// SVG or G-code
    #[arg(required_unless_present_any = ["test_sheet", "material_card"])]
    file: Option<PathBuf>,
    /// Use the test sheet, 126 x 166 mm, 10 mm from the top left of the mat
    #[arg(long, conflicts_with_all = ["file", "keep_order", "y_down"])]
    test_sheet: bool,
    /// Cut a grid of pressures and speeds, 124 x 87 mm, 10 mm from the top left
    #[arg(long, conflicts_with_all = ["file", "keep_order", "y_down", "test_sheet",
        "pressure", "speed", "passes", "pen"])]
    material_card: bool,
    /// Leave out the heavier columns of the material card, in grams. They can cut into
    /// the mat when the material is thin.
    #[arg(long, requires = "material_card", default_value_t = *pressure::RANGE.end(),
        value_parser = clap::value_parser!(u16).range(70..=350))]
    max_pressure: u16,
    /// How far the tip trails the middle of the blade, in mm
    #[arg(long, default_value_t = BLADE_OFFSET * 25.4, value_parser = up_to::<2>)]
    blade_offset: f32,
    /// How far a closed shape is cut past its start, in mm
    #[arg(long, default_value_t = OVERLAP * 25.4, value_parser = up_to::<10>)]
    overlap: f32,
    /// How far to cut past a sharp point so that the piece comes loose, in mm
    #[arg(long, default_value_t = OVERCUT * 25.4, value_parser = up_to::<2>)]
    overcut: f32,
    /// Follow the lines exactly. Without this, the path is corrected for a blade.
    #[arg(long)]
    pen: bool,
    /// How hard the tool presses, in grams: 126 for copy paper (default), 214 for
    /// light cardstock, 320 for medium cardstock, 100 for a pen (default with --pen)
    #[arg(long, value_parser = clap::value_parser!(u16).range(70..=350))]
    pressure: Option<u16>,
    /// How fast the blade moves, from 1 to 8
    #[arg(long, default_value_t = pressure::SPEED, value_parser = clap::value_parser!(u8).range(1..=8))]
    speed: u8,
    /// Keep the blade down in sharp points. Faster, but thin paper can tear there.
    #[arg(long)]
    turn_at_points: bool,
    /// How many times each line is followed
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u8).range(1..=10))]
    passes: u8,
    /// Keep the order of the file
    #[arg(long)]
    keep_order: bool,
    /// Read G-code with zero at the top left of the mat and Y pointing down
    #[arg(long)]
    y_down: bool,
}

fn up_to<const MAX: u8>(text: &str) -> Result<f32, String> {
    let value: f32 = text.parse().map_err(|_| "not a number".to_string())?;
    if (0.0..=f32::from(MAX)).contains(&value) {
        Ok(value)
    } else {
        Err(format!("must be between 0 and {MAX}"))
    }
}

impl Drawn {
    fn settings(&self) -> Settings {
        Settings {
            passes: self.passes.into(),
            force: Force {
                tool: if self.pen { Tool::Pen } else { Tool::Blade },
                pressure: self.pressure.unwrap_or(if self.pen {
                    pressure::PEN
                } else {
                    pressure::PAPER
                }),
                speed: self.speed,
            },
            blade: (!self.pen).then_some(Blade {
                offset: self.blade_offset / 25.4,
                overlap: self.overlap / 25.4,
                overcut: self.overcut / 25.4,
                lift_at_points: !self.turn_at_points,
            }),
        }
    }

    fn strokes(&self) -> Result<Vec<(Stroke, Force)>> {
        let settings = self.settings();
        let Some(file) = &self.file else {
            let sheet = if self.material_card {
                calibration::card(self.max_pressure)
            } else {
                calibration::sheet()
            };
            let (lines, vary): (Vec<_>, Vec<_>) = sheet.into_iter().unzip();
            let margin = 10.0 / 25.4;
            let lines: Vec<Vec<Point>> = lines
                .into_iter()
                .map(|line| {
                    let moved = line.into_iter().map(|p| Point {
                        x: p.x + margin,
                        y: p.y + margin,
                    });
                    moved.collect()
                })
                .collect();
            let each = lines.iter().zip(vary);
            return strokes(&plan_each(
                each.map(|(line, vary)| (line.as_slice(), vary.apply(&settings))),
            ));
        };
        let origin = if self.y_down {
            Origin::TopLeft
        } else {
            Origin::BottomLeft(job::MAT_INCHES)
        };
        let mut drawing = Drawing::load(file, origin)?;
        if !drawing.skipped.is_empty() {
            println!("skipped: {}", drawing.skipped.join(", "));
        }
        if !self.keep_order {
            drawing.paths = order(&drawing.paths);
        }
        strokes(&plan(&drawing.paths, &settings))
    }
}

fn main() -> Result<()> {
    let args = Args::parse();
    match args.command {
        Command::Plan(drawn) => show(&drawn.strokes()?),
        Command::Status => with_session(&Profile::load(&args.profile)?, |s| {
            println!("{:?}", s.status());
            s.close()
        }),
        Command::Draw(drawn) => {
            let strokes = drawn.strokes()?;
            with_session(&Profile::load(&args.profile)?, |s| {
                println!("{:?}", s.draw(&strokes)?);
                Ok(())
            })
        }
    }
}

fn show(strokes: &[(Stroke, Force)]) -> Result<()> {
    for (i, (stroke, force)) in strokes.iter().enumerate() {
        stroke.check_inside(job::MAT_INCHES, job::MAT_INCHES)?;
        let r = stroke.records();
        let (a, b) = (r[0].at, r[r.len() - 1].at);
        let frames = stroke.frames().count();
        println!(
            "stroke {}: ({:.3}, {:.3}) to ({:.3}, {:.3}) in, {frames} frames, {} g, speed {}",
            i + 1,
            a.x,
            a.y,
            b.x,
            b.y,
            force.pressure,
            force.speed
        );
    }
    Ok(())
}

fn with_session(
    profile: &Profile,
    f: impl FnOnce(&mut Session<SerialLink>) -> Result<()>,
) -> Result<()> {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    ctrlc::set_handler(move || {
        if flag.swap(true, Ordering::Relaxed) {
            std::process::exit(130);
        }
        eprintln!("Stopping. If the machine is drawing, press its pause button.");
    })?;
    let mut run_log = RunLog::create(Path::new("run-logs"))?;
    let mut log = |event: Event| {
        if let Event::Stage(stage) = &event {
            stage.prompt().into_iter().for_each(|p| println!("{p}"));
        }
        run_log.write(&event);
    };
    let mut link = SerialLink::open(&profile.port)?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .subsec_nanos();
    let [_, a, b, c] = nanos.to_be_bytes();
    f(&mut Session::connect(
        &mut link,
        profile,
        [a, b, c],
        &stop,
        &mut log,
    )?)
}
