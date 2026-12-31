//! What Offcut remembers between two launches.

use crate::state::Machine;
use offcut_driver::job::MAT_INCHES;
use offcut_driver::plan::{self, Blade};
pub use offcut_driver::pressure::Tool;
use offcut_driver::pressure::{self, Force};
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const MM: f32 = 25.4;
const MAT: f32 = MAT_INCHES * MM;

/// Lengths are in millimetres.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub tool: Tool,
    pub blade_offset: f32,
    pub overlap: f32,
    pub overcut: f32,
    pub passes: u8,
    /// In grams.
    pub pressure: u16,
    /// From 1 to 8, where 4 is normal.
    pub speed: u8,
    pub best_order: bool,
    /// Width and height, from the top left of the mat.
    pub material: [f32; 2],
    /// G-code starts at the bottom left of the material, with Y up.
    pub y_up: bool,
    pub machine: Machine,
}

impl Default for Settings {
    fn default() -> Self {
        let Blade {
            offset,
            overlap,
            overcut,
            ..
        } = plan::Settings::default().blade.expect("a blade");
        Self {
            tool: Tool::Blade,
            blade_offset: offset * MM,
            overlap: overlap * MM,
            overcut: overcut * MM,
            passes: 1,
            pressure: pressure::PAPER,
            speed: pressure::SPEED,
            best_order: true,
            material: [MAT; 2],
            y_up: true,
            machine: Machine::Virtual,
        }
    }
}

impl Settings {
    pub fn load(path: &Path) -> Self {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        toml::from_str::<Self>(&text).unwrap_or_default().checked()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let text = toml::to_string(self).map_err(std::io::Error::other)?;
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        std::fs::write(path, text)
    }

    /// Brings every number back to what the machine can do.
    pub fn checked(mut self) -> Self {
        let whole = Self::default();
        let within = |v: f32, low: f32, high: f32, other: f32| {
            if v.is_finite() {
                v.clamp(low, high)
            } else {
                other
            }
        };
        self.blade_offset = within(self.blade_offset, 0.0, 2.0, whole.blade_offset);
        self.overlap = within(self.overlap, 0.0, 10.0, whole.overlap);
        self.overcut = within(self.overcut, 0.0, 2.0, whole.overcut);
        self.passes = self.passes.clamp(1, 10);
        let grams = self.tool.range();
        self.pressure = self.pressure.clamp(*grams.start(), *grams.end());
        self.speed = self
            .speed
            .clamp(*pressure::SPEEDS.start(), *pressure::SPEEDS.end());
        self.material = self.material.map(|side| within(side, 10.0, MAT, MAT));
        self
    }

    pub fn whole_mat(&self) -> bool {
        self.material == [MAT; 2]
    }

    pub fn plan(&self) -> plan::Settings {
        plan::Settings {
            blade: (self.tool == Tool::Blade).then_some(Blade {
                offset: self.blade_offset / MM,
                overlap: self.overlap / MM,
                overcut: self.overcut / MM,
                lift_at_points: true,
            }),
            passes: self.passes.into(),
            force: Force {
                tool: self.tool,
                pressure: self.pressure,
                speed: self.speed,
            },
        }
    }
}
