//! Command bodies (opcode and arguments). Names describe observed effects;
//! `docs/protocol.md` lists how certain each one is.

use crate::path::Point;

pub const MOVE: u8 = 0x43;
pub const FEED: u8 = 0xee;
pub const MACHINE_STATUS: u8 = 0x60;
pub const PANEL_STATUS: u8 = 0x73;

pub fn machine_status() -> Vec<u8> {
    vec![MACHINE_STATUS, 0, 0, 0]
}
pub fn panel_status() -> Vec<u8> {
    vec![PANEL_STATUS]
}
pub fn feed_status() -> Vec<u8> {
    vec![FEED, 0, 0, 0, 0]
}
/// Rolls the material in by `inches`. This moves the machine.
pub fn feed(inches: f32) -> Vec<u8> {
    [&[FEED][..], &inches.to_be_bytes()].concat()
}
pub fn capability() -> Vec<u8> {
    vec![0x12, 0, 0, 0]
}
pub fn register(id: u8) -> Vec<u8> {
    vec![0xa0, 0, id]
}
/// Drives the front panel state.
pub fn panel(args: [u8; 3]) -> Vec<u8> {
    vec![0x78, args[0], args[1], args[2]]
}
/// Clears latched button presses.
pub fn clear_buttons() -> Vec<u8> {
    vec![0x71, 0x0f]
}
pub fn sheet(width: f32, height: f32) -> Vec<u8> {
    [
        &[0x11, 0][..],
        &width.to_be_bytes(),
        &height.to_be_bytes(),
        &[0; 8],
    ]
    .concat()
}
pub fn commit_sheet() -> Vec<u8> {
    vec![0xed, 0x02]
}
pub fn delay() -> Vec<u8> {
    vec![0x68, 0xff]
}
pub fn probe() -> Vec<u8> {
    vec![0xf0, 0x08]
}
pub fn probe_result() -> Vec<u8> {
    vec![0xea]
}
pub fn begin_section() -> Vec<u8> {
    let mut body = vec![0; 20];
    (body[0], body[2]) = (0x3e, 0x02);
    body
}
pub fn end_section() -> Vec<u8> {
    vec![0x3f, 0]
}
pub fn head_up() -> Vec<u8> {
    vec![0x22, 0, 0, 0]
}
pub fn head_ready() -> Vec<u8> {
    vec![0x21, 0, 0, 0]
}
pub fn before_path() -> Vec<u8> {
    vec![0x76, 0, 0, 0, 0x3e, 0, 0, 0, 0x80]
}
pub fn end_session() -> Vec<u8> {
    vec![0x84, 0x03, 0, 0]
}

/// One path point. `END` marks the first and the last point of a stroke.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Record {
    pub flag: u8,
    pub at: Point,
}
pub const END: u8 = 0x02;

pub fn records(records: &[Record]) -> Vec<u8> {
    let mut body = vec![MOVE];
    for r in records {
        body.push(r.flag);
        body.extend(r.at.x.to_le_bytes());
        body.extend(r.at.y.to_le_bytes());
    }
    body
}

pub fn parse_records(body: &[u8]) -> Option<Vec<Record>> {
    if body.first() != Some(&MOVE) || body.len() % 9 != 1 {
        return None;
    }
    let float = |b: &[u8]| f32::from_le_bytes(b.try_into().unwrap());
    Some(
        body[1..]
            .chunks_exact(9)
            .map(|c| Record {
                flag: c[0],
                at: Point {
                    x: float(&c[1..5]),
                    y: float(&c[5..9]),
                },
            })
            .collect(),
    )
}

/// A pen-up move, sent as a two-point stroke of zero length.
pub fn travel(to: Point) -> Vec<u8> {
    records(&[Record { flag: END, at: to }; 2])
}
