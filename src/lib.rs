//! Direct control of a desktop cutting machine over USB CDC.
//! The protocol is described in `docs/protocol.md`.

pub mod calibration;
pub mod command;
pub mod crypto;
pub mod drawing;
pub mod frame;
pub mod gcode;
pub mod job;
pub mod knife;
pub mod link;
pub mod path;
mod pdf;
pub mod plan;
pub mod pressure;
pub mod replay;
pub mod run_log;
pub mod status;
pub mod trace;
pub mod virtual_machine;
