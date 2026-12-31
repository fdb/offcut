<div align="center">

<img src="app/icon.svg" width="144" alt="The Offcut icon, a white fish on a blue cutting mat">

# Offcut

**Sends SVG and G-code to a desktop cutting machine over USB.**

[Download for Mac](https://github.com/fdb/offcut/releases/latest) ·
[Command line](#command-line) ·
[Protocol](docs/protocol.md)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/job-dark.png">
  <img src="docs/images/job-light.png" width="860" alt="Offcut follows a job. 21 of the 32 lines of a snowflake are done, and shown in red on the mat.">
</picture>

</div>

Offcut is a Mac app, with a command line, `offcut-cli`, beside it. It starts with a
simulated machine, so you can try a whole job without a real one.

- Open an SVG or G-code file, or drop it on the window.
- Paste a shape from a drawing program such as Illustrator with Cmd-V, at its real size.
- Move, scale, turn and mirror the drawing on the mat.
- Cut with the blade or draw with a pen, and follow each line while the machine works.
- Find the right settings for a material with a test sheet and a material card.

<table>
<tr>
<td width="50%">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/place-dark.png">
  <img src="docs/images/place-light.png" width="100%" alt="A fish placed on an A4 sheet, with fields for its place, size, material and tool.">
</picture>
</td>
<td width="50%">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/gcode-dark.png">
  <img src="docs/images/gcode-light.png" width="100%" alt="The G-code editor, with the shape it describes on the mat.">
</picture>
</td>
</tr>
<tr>
<td>Place a drawing on your material, and choose the tool and the pressure.</td>
<td>Write G-code, and see the shape on the mat while you type.</td>
</tr>
</table>

## Before you start

It works with machines that have the USB ID `20d3:0028`. No other model was tried.

> [!WARNING]
> This is an independent, unofficial project. It moves a sharp blade: stay near the
> machine, and use it at your own risk.

The command line cut several whole jobs on one real machine. The conversation is also
checked against recorded sessions. The desktop app cut and drew with a pen on that machine
too.

The [download](https://github.com/fdb/offcut/releases/latest) is signed and notarised, and
runs on Apple silicon with macOS 13 or later.

## The model key

The machine only cuts for a program that has its model key, 32 bytes. The key is not
included, and you have to provide your own. Without it you can still use `plan`, the
tests, and Offcut with its simulated machine.

In Offcut, choose USB under Machine and paste the key. For the command line,
copy `device.example.toml` to `device.toml` and fill in `aux2`. Git ignores that file.

## Desktop app

Offcut finds the machine on USB by itself. It keeps `settings.toml`, `model-key`
(readable only by the user) and `Run logs` in `~/Library/Application Support/Offcut/`.

A shape copied in a drawing program such as Illustrator opens with Cmd-V, at its real
size. It is read from the PDF on the clipboard, or from SVG if there is no PDF. Like
opening a file, pasting replaces the drawing that was there.

## Test sheet

Cut this first from a new material or with another blade. It is 126 x 166 mm and
takes about 5 minutes. In Offcut: File > Test Sheet, then pick what looks best.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/test-sheet-dark.png">
  <img src="docs/images/test-sheet-light.png" width="720" alt="The test sheet on the mat, with rows of stars, squares, holes, strips and points, and the choices for each row.">
</picture>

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

## Development

The driver and the command line are in `src/`, and the app is in `app/`.

```bash
scripts/dev.sh                      # develop
scripts/dev.sh --snap out.png --scene more --theme dark
scripts/release_mac.sh              # build target/Offcut.app and a zip of it
scripts/release_mac.sh --install    # and copy the app to ~/Applications
```

`dev.sh` keeps its settings and model key in `target/dev-data`, apart from the installed
app. A build from `release_mac.sh` runs on Apple silicon only and is not notarised, so macOS
blocks a copy of it on another Mac until the user allows it under Privacy & Security.

`--snap` only works in a debug build. `app/Offcut.icns` is made from `app/icon.svg`.

The app uses [Rune](https://github.com/anomalyco/rune), pinned to one commit because
it has no release yet. `--list-scenes` names the scenes; `--window-script` and
`--script` replay clicks from a JSON file.

`src/virtual_machine.rs` answers any drawing with the real wire format. Its
timing is estimated from one capture. It helps to work on the app and says
nothing about a real machine; `tests/holdout.rs` is the evidence for that.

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

## Licence

[MIT](LICENSE).
