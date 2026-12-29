//! How hard the tool presses.
//!
//! A material has a pressure in grams, and a table goes from grams to a position of
//! the motor that pushes the tool down. The last two bytes of command `30` are that
//! position. In every capture it is 4054, which the table gives for 214 g, the
//! pressure for light cardstock.

use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;

/// Each has its own holder, with its own motor.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tool {
    /// In holder B, on the right.
    #[default]
    Blade,
    /// In holder A, on the left.
    Pen,
}

impl Tool {
    /// The pressures this tool can have, in grams.
    pub fn range(self) -> RangeInclusive<u16> {
        match self {
            Self::Blade => RANGE,
            Self::Pen => PEN..=350,
        }
    }
}

/// The pressures for the fine-point blade, in grams.
pub const RANGE: RangeInclusive<u16> = 70..=350;
/// Light cardstock, 176 g/m2. All captures used this.
pub const CAPTURED: u16 = 214;
/// Copy paper. On 90 g/m2 the material card was clean here and on both sides of it.
pub const PAPER: u16 = 126;
/// A pen.
pub const PEN: u16 = 100;
/// Medium cardstock, 216 g/m2.
pub const CARDSTOCK: u16 = 320;

/// Grams and position, for the fine-point blade on a mat.
const TABLE: [(u16, u16); 15] = [
    (70, 2862),
    (72, 2890),
    (79, 2918),
    (86, 2974),
    (96, 3058),
    (100, 3086),
    (110, 3170),
    (131, 3338),
    (225, 4150),
    (248, 4262),
    (276, 4402),
    (291, 4486),
    (302, 4542),
    (325, 4654),
    (352, 4794),
];

/// The same for a pen. It starts at 101 g, which is close enough to 100.
const PEN_TABLE: [(u16, u16); 13] = [
    (100, 849),
    (112, 873),
    (122, 937),
    (129, 969),
    (139, 1009),
    (180, 1161),
    (191, 1185),
    (203, 1209),
    (208, 1217),
    (219, 1241),
    (251, 1265),
    (300, 1369),
    (350, 1465),
];

/// The position that goes in command `30`. A position for one tool is far too much or
/// too little for the other.
pub fn position(tool: Tool, grams: u16) -> Result<u16> {
    ensure!(
        tool.range().contains(&grams),
        "the pressure is {grams} g; it must be between {} and {} g",
        tool.range().start(),
        tool.range().end()
    );
    let table = match tool {
        Tool::Blade => &TABLE[..],
        Tool::Pen => &PEN_TABLE[..],
    };
    let pair = table
        .windows(2)
        .find(|pair| grams <= pair[1].0)
        .context("the pressure is not in the table")?;
    let ((g0, p0), (g1, p1)) = (pair[0], pair[1]);
    let part = u32::from(grams - g0) * u32::from(p1 - p0) / u32::from(g1 - g0);
    Ok(p0 + part as u16)
}

/// How a stroke is cut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Force {
    pub tool: Tool,
    /// In grams.
    pub pressure: u16,
    /// From 1 to 8, where 4 is normal.
    pub speed: u8,
}

/// The slowest and the fastest.
pub const SPEEDS: RangeInclusive<u8> = 1..=8;
pub const SPEED: u8 = 4;

impl Force {
    /// What all captures have.
    pub const CAPTURED: Self = Self {
        tool: Tool::Blade,
        pressure: CAPTURED,
        speed: SPEED,
    };

    /// Speed and acceleration for command `31`. The acceleration is 20 up to
    /// speed 4, and 100 at speed 8.
    pub fn motion(self) -> Result<(u16, u16)> {
        ensure!(
            SPEEDS.contains(&self.speed),
            "the speed is {}; it must be between {} and {}",
            self.speed,
            SPEEDS.start(),
            SPEEDS.end()
        );
        let speed = u16::from(self.speed);
        let acceleration = 20 + 20 * speed.saturating_sub(4);
        Ok((speed * 100, acceleration * 100))
    }
}

impl Default for Force {
    fn default() -> Self {
        Self {
            tool: Tool::Blade,
            pressure: PAPER,
            speed: SPEED,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_cardstock_gives_the_recorded_position() {
        assert_eq!(position(Tool::Blade, CAPTURED).unwrap(), 0x0fd6);
    }

    #[test]
    fn more_grams_press_deeper_and_paper_is_light() {
        for tool in [Tool::Blade, Tool::Pen] {
            let all: Vec<u16> = tool.range().map(|g| position(tool, g).unwrap()).collect();
            assert!(all.windows(2).all(|p| p[0] <= p[1]));
        }
        assert_eq!(position(Tool::Blade, PAPER).unwrap(), 3298);
    }

    #[test]
    fn a_pressure_outside_the_range_is_refused() {
        for grams in [0, 69, 351, u16::MAX] {
            assert!(position(Tool::Blade, grams).is_err());
            assert!(position(Tool::Pen, grams).is_err());
        }
        assert!(position(Tool::Pen, PEN - 1).is_err());
    }

    #[test]
    fn speeds_are_the_known_pairs() {
        let motion = |speed| {
            Force {
                speed,
                ..Force::CAPTURED
            }
            .motion()
        };
        assert_eq!(motion(4).unwrap(), (400, 2000));
        assert_eq!(motion(8).unwrap(), (800, 10000));
        assert!(motion(0).is_err() && motion(9).is_err());
    }
}
