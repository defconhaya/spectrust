# Spectrust

A ZX Spectrum 48K emulator written in Rust. It uses SDL3 for video, sound and keyboard.

## Features

- Z80 CPU, including the undocumented flags and prefixes, with unit tests
- ULA video with border, bright and flash, and a border that changes on each scanline
- Keyboard, beeper and AY-3-8912 sound
- Snapshots: SNA (48K) and Z80 (versions 1, 2 and 3, 48K)
- Tapes: TAP and TZX, played in real time or loaded at once, with the loading sound
- A pixel-art CRT frame around the picture, with a volume meter, FPS, tape state and messages
- A memory monitor in a second window (F9): find memory cells that change, then poke or freeze them
- A key recorder (F10): logs the keys you press, with frame numbers and times, to a file and to the MCP server

Not done yet: 128K mode, memory contention, 128K snapshots.

## Build

The emulator needs the SDL3 library. The tests do not need it.

```
cargo build --release
cargo build --release --no-default-features   # no window, no SDL3
cargo test --no-default-features
cargo build --release --features font12       # 12 px text in the HUD (default is 18 px)
cargo build --release --features font9        # 9 px text in the HUD
cargo build --release --features mcp          # add the MCP server (see below)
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
| `--mcp-port N` | Start the MCP server on 127.0.0.1:N (needs `--features mcp`). |
| `--capture [dir]` | Save frames as PPM files and exit. |
| `--capture-frames N` | Number of frames to save (default 10). |
| `--help` | Show the options. |

A tape starts when the ROM loads. With a tape, the emulator types `LOAD ""` for you.

## Keys

The PC keys map to the Spectrum keys. Shift is Caps Shift. Alt is Symbol Shift. Enter is Enter. Esc quits.

## HUD

The window is 872x844. The picture sits in the opening of a pixel-art CRT frame, one window pixel for each picture pixel. The frame is drawn over the window, not into the emulated picture, so captures stay clean. It shows:

- the volume, as a meter on the right
- in the left bay, the frames per second and the tape state and block number, for example `TAPE PLAYING 3/12` (`FAST` means fast load is on)
- in the right bay, short messages: tape started or finished, a block loaded, the snapshot name

The row of keys at the bottom is decoration for now. The left key is the exception: it is light blue, and it lights up and stays pressed while the memory monitor freezes any address.

The frame is drawn in code (`src/frame_art.rs`). The text is Pixeloid Sans, turned into bitmaps ahead of time by `tools/gen_pixel_font.py` (see `src/pixel_font_data_*.rs`). The 18 px text is the default, and each bay shows two lines. Build with `--features font12` or `--features font9` for smaller text. The font is drawn on a 9 px grid, so 9 px and 18 px have even strokes and 12 px does not.

## Memory monitor

Press F9 to open or close the memory monitor. It is a second window, 480x844, on the right of the main window. It moves with the main window. The game keeps running. Keys go to the window that has the focus, so typing in the monitor does not press Spectrum keys. Use the mouse and the buttons.

Use it to find the cell that holds the lives or the energy of a game, then poke or freeze it.

### Search

Type numbers in decimal. Start a number with `$` for hex. The search covers RAM without the screen, `$5B00` to `$FFFF`. Each step compares the memory with the values from the previous step. Pick a size:

- 8-bit
- 16-bit, low byte first
- BCD, packed (two digits in one byte)
- BCD DIG, one digit in each byte

Pick a search type. The button row under the search changes with the type:

| Type | Buttons |
|------|---------|
| Exact value | none (type the value, then press SEARCH or Enter) |
| Unknown start | CHANGED, SAME, UP, DOWN |
| Changed by N | UP OR DOWN BY N |
| Compare | GREATER, LESS, NOT EQ, EQUAL |

A typical search: lose a life in the game, then use CHANGED or DOWN. Keep the game still, then use SAME. Repeat until a few cells stay in the list.

### Results and pokes

Each result row shows the decimal address, the hex address, the live value and the previous value. Use the mouse wheel or the scrollbar to move in the list. Select several rows with the check boxes. Each row can add the address to the poke list, poke it once, or freeze it. A row uses the value in the poke field. If the field is empty, it uses the current value. The hex dump follows the selected row. The Z80 registers are shown below it.

A poke into ROM (below `$4000`) is refused. A frozen address is written again at the end of each 50 Hz frame, also when the monitor window is closed. 16-bit and BCD values add one poke list entry for each byte.

### Poke file

The poke list is saved next to the game file, with the extension `.pokes`. For example, `dizzy5.z80` uses `dizzy5.pokes`. The file is loaded when the game starts, with its freeze flags. If there is no game file, the monitor asks for a name in the file field. Each line has the format `address value F|- note`, where `F` means frozen and `-` means not frozen.

## MCP server

An MCP client, such as Claude Code, can inspect and drive the running emulator. The server is off by default. Build with the `mcp` feature, then give a port:

```
cargo build --release --features mcp
spectrust --mcp-port 8765 game.z80
claude mcp add --transport http spectrust http://127.0.0.1:8765/mcp
```

The server listens on 127.0.0.1 only. It refuses requests with a `Origin` or `Host` header that is not local, so a web page cannot use it. There is no password: any program on your computer can use the server, and `load_file` and `save_snapshot` read and write files, so run it only when you need it.

| Tools | What they do |
|-------|--------------|
| `read_memory`, `write_memory`, `disassemble` | Read a hex dump, write RAM (not ROM), disassemble from an address |
| `get_registers`, `set_registers` | Show or change the Z80 registers |
| `get_state`, `pause`, `resume`, `step`, `run_frames`, `reset` | Control the run. `step` and `run_frames` work while paused |
| `set_breakpoint`, `clear_breakpoint`, `list_breakpoints` | Stop when the PC reaches an address. The emulator pauses by itself |
| `press_keys`, `type_text` | Use the keyboard. `type_text` types keys, not ASCII: in keyword mode the key `P` gives `PRINT` |
| `load_file`, `save_snapshot` | Load a `.sna`, `.z80`, `.tap` or `.tzx` file. Save a 48K `.sna` file |
| `screenshot`, `screen_text` | The screen as a PNG, or as 24 lines of text (matched with the ROM font) |
| `get_key_log` | The keys you pressed in the window while recording (see below) |

The window shows `Paused` or `Running` in the right bay when a tool pauses or resumes the machine.

## Key recorder

Press F10 in the emulator window to start recording the keys you press. Press F10 again to stop. The recorder saves `keylog-<date and time>.txt` in the current folder, and also saves it if you close the window while it records. Only the keys you press count. Keys sent by the MCP server are not recorded. The `get_key_log` tool returns the same text, so a client can read a recording and replay it.

The file starts with two comment lines: the UTC time at which recording started, and the column names. Then there is one line for each press or release:

```
# Spectrust key log, recording started 2026-12-21T10:15:30Z
# columns: frame, milliseconds, key, down|up (frame and ms count from the start)
0 412 Z down
31 1002 Z up
```

The frame number is the emulated frame (50 per second) and the milliseconds are real time. Both count from the start of recording, so add the milliseconds to the start time to get the clock time of a key. When the emulator is paused, the frame number stops but the milliseconds go on.

## License

MIT. The HUD font, Pixeloid Sans, is by GGBotNet and uses the SIL Open Font License 1.1. See `font/LICENSE-Pixeloid.txt`.
