# Offcut

Drives a desktop cutting machine (USB ID `20d3:0028`) over USB. `src/` is the driver and
command line, `app/` the desktop app, `docs/protocol.md` the protocol.

**Verify:** `cargo test --workspace`

- `device.toml` and `run-logs/` belong to one machine. Never commit them.
- The traces in `tests/fixtures/` have the serial number and Bluetooth name of the machine
  blanked, and `tests/private_data.rs` checks that. Do the same for a trace you add.
- Never send motion (`43`, `f0`, `ee` with a distance) before `60` shows a mat.
- Do not add files, code or keys from other software.
- Write "the machine". No brand, company or product names of cutting machines or their
  software, in any file, file name or commit message.
- Users provide their own model key. Do not write how to get one, in any file, message in
  the app, issue or commit message.
