//! Traces come from a real machine. These replies would tell which one.

use offcut_driver::trace;
use std::fs;

const BLANK: [&[u8]; 12] = [
    // The serial number, in pieces.
    &[0xa0, 0, 0x51],
    &[0xa0, 0, 0x52],
    &[0xa0, 0, 0x53],
    &[0xa0, 0, 0x54],
    // Numbers that may belong to one machine.
    &[0xa0, 0, 0x9b],
    &[0xa0, 0, 0xa3],
    &[0xa0, 0, 0x65],
    &[0xa0, 0, 0x66],
    &[0xa0, 0, 0xd0],
    &[0xb9],
    &[0x77],
    BLUETOOTH_NAME,
];

/// The name ends in digits that may belong to one machine.
const BLUETOOTH_NAME: &[u8] = &[0x3d, 0, 0x24, 0x24, 0x24, 0x47, 0x4e, 0];

#[test]
fn traces_do_not_identify_a_machine() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");
    let mut checked = 0;
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "trace") {
            continue;
        }
        for e in trace::read(&fs::read_to_string(&path).unwrap()).unwrap() {
            if BLANK.contains(&e.command.as_slice()) {
                // This reply repeats only two bytes of the command.
                let echo = if e.command == BLUETOOTH_NAME {
                    2
                } else {
                    e.command.len()
                };
                let value = e.reply.get(echo..).unwrap_or_default();
                assert!(
                    value.iter().all(|b| *b == 0),
                    "{} has a reply to {:02x?}",
                    path.display(),
                    e.command
                );
                checked += 1;
            }
        }
    }
    assert!(checked > 0);
}
