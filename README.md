# Spectrust

A ZX Spectrum 48K emulator written in Rust. It uses SDL3 for video, sound and keyboard.

## Features

- Z80 CPU, including the undocumented flags and prefixes, with unit tests
- ULA video with border, bright and flash, and a border that changes on each scanline
- Keyboard, beeper and AY-3-8912 sound
- Snapshots: SNA (48K) and Z80 (versions 1, 2 and 3, 48K)
- Tapes: TAP and TZX, played in real time or loaded at once, with the loading sound
- HUD with FPS, tape state, sound level and messages (F10 toggles it)

Not done yet: 128K mode, memory contention, 128K snapshots.

## Build

The emulator needs the SDL3 library. The tests do not need it.

```
cargo build --release
cargo build --release --no-default-features   # no window, no SDL3
cargo test --no-default-features
```

## ROM

The emulator does not include the Spectrum ROM. Get a 48K ROM image and name it `ZXS48.ROM`.
The emulator looks for it in the current folder, next to the program, and in the folders above the program.
To use another file, give its name as an argument.

## Run

```
spectrust [options] [rom_file] [snapshot] [tape]
```

A `.sna` or `.z80` file is a snapshot. A `.tap` or `.tzx` file is a tape. Any other file is the ROM.

```
spectrust game.z80
spectrust game.tap
spectrust --no-fast-load game.tap
```

| Option | Effect |
|---|---|
| `--no-fast-load` | Play tape blocks in real time. The border shows the loading stripes. |
| `--no-autoload` | Do not type `LOAD ""` when a tape is given. |
| `--mute-tape` | Do not play the tape signal through the speaker. |
| `--capture [dir]` | Save frames as PPM files and exit. |
| `--capture-frames N` | Number of frames to save (default 10). |
| `--help` | Show the options. |

A tape starts when the ROM loads. With a tape, the emulator types `LOAD ""` for you.

## Keys

The PC keys map to the Spectrum keys. Shift is Caps Shift. Alt is Symbol Shift. Enter is Enter. Esc quits.

F10 shows or hides the HUD.

## HUD

The HUD is drawn over the window, not into the emulated picture, so captures stay clean. It shows:

- the frames per second
- the tape state and block number, for example `TAPE PLAYING 3/12` (`FAST` means fast load is on)
- a level meter for the sound
- short messages: tape started or finished, a block loaded, the snapshot name

The text uses the character set of the loaded ROM.

## License

MIT
