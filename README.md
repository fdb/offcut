# Offcut

Sends SVG and G-code to a desktop cutting machine over USB. It has a desktop app, Offcut,
and a command line, `offcut-cli`. The protocol is in [`docs/protocol.md`](docs/protocol.md).

It works with machines that have the USB ID `20d3:0028`. No other model was tried.

This is an independent, unofficial project. It moves a sharp blade: stay near the machine,
and use it at your own risk.

The command line cut several whole jobs on one real machine. The conversation is also
checked against recorded sessions. The desktop app cut and drew with a pen on that machine
too.

## The model key

The machine only cuts for a program that has its model key, 32 bytes. The key is not
included, and you have to provide your own. Without it you can still use `plan`, the
tests, and Offcut with its simulated machine.

In Offcut, choose USB under Machine and paste the key. For the command line,
copy `device.example.toml` to `device.toml` and fill in `aux2`. Git ignores that file.

## Command line

```bash
cargo test --workspace                      # the verify command, app included
cargo test --test holdout -- --nocapture    # with the score per session
cargo run -- plan examples/snowflake.svg    # check a file; no machine needed
cargo run -- status                         # connect and read; nothing moves
cargo run -- draw examples/square.gcode     # moves the machine
```

`status` and `draw` need the model key. Each run writes every command and reply to
`run-logs/`.

`plan` and `draw` correct the path for the blade, cut inner shapes first, and take
the shortest way. `--pen`, `--passes N` and `--keep-order` change that. G-code
starts at the bottom left with Y up; `--y-down` starts at the top left.

In a point sharper than 70 degrees the blade does not turn, because that tears copy
paper. It cuts into the point from both sides and lifts there, so a star takes 10
strokes. `--turn-at-points` keeps the blade down, which is faster.

Each of those cuts goes 0.7 mm past the point, so that the two cross and the piece comes
loose. That leaves a small nick outside the shape. If points stay attached, raise it with
`--overcut 1`; where shapes are close together, lower it. In Offcut it is "Cut past sharp
points". A closed shape that starts in a corner is cut from the middle of a side instead.

## Test sheet

Cut this first from a new material or with another blade. It is 126 x 166 mm and
takes about 5 minutes. In Offcut: File > Test Sheet, then pick what looks best.

```bash
cargo run -- draw --test-sheet                       # moves the machine
cargo run -- draw drawing.svg --blade-offset 0.5 --overlap 1 --passes 2
```

| Row | Varies | Look for |
|-|-|-|
| A | Blade offset, 0 to 0.8 mm | the star with the sharpest points |
| B | Overlap, 0 to 4 mm | the first square with closed sides |
| C | Passes, 1 to 8 | the first square that comes out by itself |
| D | Holes, 10 to 1 mm | the smallest round one |
| E | Strips, 3 to 0.3 mm | the narrowest one that did not tear |
| F | Points, 90 to 5 degrees | the sharpest one that did not tear |
| G | Long, dense and jerky lines | whole lines, no tears |
| + | Corner marks | 120 and 160 mm apart, 200 mm across; halves that line up |

Each corner mark is cut half at the start and half at the end, so it breaks when
the material slips. Rows A, B and C use your settings for everything but the one
they vary; the other rows use all of them. After a change of the offset, cut the
sheet again before you trust the other rows.

The pressure is one value for the whole sheet: `--pressure` in grams, 126 for copy
paper by default. Light cardstock is 214 and medium cardstock 320.

`offcut-cli draw --material-card` cuts a grid of pressures and speeds, 124 x 87 mm, to find
what suits a material. For copy paper add `--max-pressure 214`: the heavier columns
would cut into the mat. On 90 g/m2 paper the default, 126 g at speed 4 in one pass, cuts
through and stays clean.

## Desktop app

`app/` is Offcut, a Mac app for placing an SVG or G-code file on the mat, writing
G-code with a live preview, and following the job. It starts with a
simulated machine, so it needs no real one.

A shape copied in a drawing program such as Illustrator opens with Cmd-V, at its real
size. It is read from the PDF on the clipboard, or from SVG if there is no PDF. Like
opening a file, pasting replaces the drawing that was there.

```bash
scripts/dev.sh                      # develop
scripts/dev.sh --snap out.png --scene more --theme dark
scripts/release_mac.sh              # build target/Offcut.app and a zip of it
scripts/release_mac.sh --install    # and copy the app to ~/Applications
```

`dev.sh` keeps its settings and model key in `target/dev-data`, apart from the installed
app. A build from `release_mac.sh` runs on Apple silicon only and is not notarised, so macOS
blocks a copy of it on another Mac until the user allows it under Privacy & Security.

### Releases

`.github/workflows/release.yml` tests, builds, signs and notarises the app, and puts the zip
in a GitHub release. The version comes from `app/Cargo.toml`, so raise it there first, and in
`Cargo.lock`. Then do one of these:

- Push a tag with that version, such as `v0.2.0`. Another version stops the run.
- Run the Release workflow by hand on `main`. It makes the tag itself. Without "Publish" it
  only builds and signs, and keeps the zip with the run.

`.github/workflows/build.yml` tests and builds every pull request and every push to `main`.
The runs on `main` also fill the cache that makes a release fast, so let the one for your
last commit end before you push a tag.

The signing keys are secrets in the `release` environment. `scripts/sign_mac.sh` lists them.

`--snap` only works in a debug build. `app/Offcut.icns` is made from `app/icon.svg`.

It uses [Rune](https://github.com/anomalyco/rune), pinned to one commit because
it has no release yet. `--list-scenes` names the scenes; `--window-script` and
`--script` replay clicks from a JSON file.

It finds the machine on USB by itself. It keeps `settings.toml`, `model-key`
(readable only by the user) and `Run logs` in `~/Library/Application Support/Offcut/`.

`src/virtual_machine.rs` answers any drawing with the real wire format. Its
timing is estimated from one capture. It helps to work on the app and says
nothing about a real machine; `tests/holdout.rs` is the evidence for that.

## Limits

- Pressure is known for the fine-point blade and a pen on a mat (`src/pressure.rs`). The
  blade goes in holder B, on the right, and the pen in holder A, on the left. On small
  shapes `--speed` 2 and 4 take the same time; 8 is about twice as fast and 1 is slower.
- 12 x 12 inch mat. Coordinates run from the mat corner, in the file's units.
- G-code: lines and arcs in the XY plane; the list is in `src/gcode.rs`. The tool
  is down while Z is below zero. In a file that never goes below zero, `M3` or `M4`
  puts it down for `G1 G2 G3`. A word that could change the cut is an error.
- SVG: outlines only. Text and pictures are left out, and the app says so.
  A file without a size in millimetres or inches is read at 96 units per inch, or at 72
  if a comment in it says that Illustrator made it.
- The blade correction (`src/knife.rs`) is tested with a simulated blade and
  against a recorded path. It ran on
  a real machine; the best offset was not read from paper yet.
- At most 447 points in one stroke and 4 strokes in the machine, because more
  was never observed. A longer line continues in a next stroke.
- Stopping from the program lets the machine complete the strokes it already has.
- We know no command that stops motion. Use the pause button on the machine.

## Licence

[MIT](LICENSE).
