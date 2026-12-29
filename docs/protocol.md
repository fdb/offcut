# USB protocol

What the Rust code in this repository implements, for the machine with USB ID `20d3:0028`.
It comes from ten recorded sessions with one machine, and
from cuts on that machine. All ten sessions cut the same design. "Seen" below means seen
in those sessions; the meaning of a command is our reading of its effect.

## Transport

USB CDC-ACM, a plain virtual serial port. On macOS it is `/dev/cu.usbmodem…`.

## Frames

Every frame starts with a big-endian u16. The top bit means "encrypted" and the rest is
the payload length.

```
00 04 <4 bytes>      plain
80 10 <16 bytes>     encrypted
82 00 <512 bytes>    encrypted, path data
```

Decrypted, host to machine: `len:u16be body zeros checksum:u8`.
Decrypted, machine to host: `len:u16le body random checksum:u8`.
The checksum is the byte sum of everything before it. The payload is always
`(2 + len) / 16 + 1` blocks of 16 bytes.

## Session

1. The host sends `cf` and 3 random bytes. The machine answers with 16 random bytes.
2. The host reads the machine's state and registers, without encryption.
3. The host sends `c7`, a number from 2 to 13, and 47 random bytes.
4. The machine makes a session key and answers with 48 bytes, encrypted with the
   model key (`aux2` in `device.toml`). Decrypted they are
   `n:u8 filler[n-1] key[32] filler`.
5. Everything after this is AES-256-ECB with the session key, in both directions.

The same model key worked in all our sessions. The machine accepts status, setup and `ee`
without encryption too, but refuses `21` and `43` that way, so drawing needs the key.

## Replies

A query echoes its opcode (`60`, `73`, `71`, `a0`, `30`, `3e`, `3f`, `ea`, and `ee` with
zero arguments; `12` answers `ef`, `84` answers `14`). Other commands answer
`result opcode state detail ff`, where `result` is `00` for success and `01` for refused.
A refusal can end with `code:u8 length:u16le`, where `length` is the payload length of the
refused frame. Seen: `3c` for `43` without a mat, and `48` for a command that has to be
encrypted; the opcode in the answer is then `ff`.
After a refusal the machine is faulted and the power button flashes red and white. Bit
`80` in the lights byte of `73` is set then, but also on a healthy machine that was just
switched on.

## Status

```
60 A F ...            A: 68 idle, 0a 2a 8a busy, bit 04 stopped on the machine
                      F: bit 01 mat loaded, bit 02 feeding, bit 10 Go pressed
73 L 0f B T N         L: lights, bit 80 see above    B: bit 40 Load or Unload, 20 Go
                      T: 02 while a stroke is drawn, otherwise 03
                      N: strokes that wait, without the one being drawn
                      71 0f clears B.
ee M float32be        M: 1 while feeding, then the position in inches
```

Strokes in the machine are `N`, plus one when `T` is `02`. The recordings never have more
than 4 there. Finished strokes are the ones sent minus that number.

## Commands

| Command | Effect |
|-|-|
| `a0 00 XX` | Reads a register. `51` to `54` hold the serial number, in pieces |
| `11 00 width:f32be height:f32be` and 8 zeros | Sets the sheet size in inches |
| `ee distance:f32be` | Rolls the mat by that many inches. **Moves the machine** |
| `f0 08` | Measures before the cut. **Moves the machine** |
| `43 …` | Moves or cuts, see below. **Moves the machine** |
| `30 …` | Its last two bytes set the pressure |
| `31 …` | Speeds and accelerations |
| `78 …` | Front panel state |
| `84 03 00 00` | Ends the session |

Never send a command that moves the machine before `60` shows a mat. The machine refuses
it and stays faulted.

## Path

`43` and then records of 9 bytes, `flag:u8 x:f32le y:f32le`, in inches from the corner
of the mat. A move without cutting is a short frame with two records. Path frames hold
56 records. Flag `02` marks the first and the last record of a stroke and all others have
`00`. A stroke continues over as many frames as it needs. The machine draws straight
lines between records.

The path is corrected for the blade before it is sent: the machine gets the path of the
holder. Each straight edge is moved forward by 0.4 mm and a closed path ends 0.4 mm past
its start. `src/knife.rs` computes this from the drawing alone and comes within 0.002 inch
of what was sent.

## Pressure and speed

- Byte 1 of `30` has the holder in bit 0: 0 for the blade in holder B, 1 for a pen in holder
  A. Bit 7 says that paths are curves. Byte 10 is the pressure table, 0 for the blade and 2
  for a pen. Bytes 4 and 5 are the width and height of the sheet in inches.
- The last two bytes of `30`, big endian, are the position of the motor that pushes the
  tool down. All sessions have 4054, for light cardstock. On paper, lines get heavier
  from 70 to 214 g on our scale. The grams were not measured.
- `31` has five bytes `0f` and then big-endian u16 numbers. The first two speeds and the
  first two accelerations set how fast the blade cuts. Time with the tool down for one
  shape of about 10 mm:

| Speed | Speed field | Acceleration field | Tool down |
|-|-|-|-|
| 1 | 100 | 2000 | 2.2 to 2.3 s |
| 2 | 200 | 2000 | 1.7 to 1.8 s |
| 4 | 400 | 2000 | 1.7 s |
| 8 | 800 | 10000 | 0.8 to 0.9 s |

The machine accepts both commands again during a job, once all strokes are finished.

## Not known

- The order of the fields of `31`, and what `76` does.
- Whether a pen needs anything else. No recording has one, but a drawing with only these changes came out well.
- How many strokes the machine accepts at once. We never sent more than 4.
- A command that stops motion.
- Whether any of this holds for another model.
