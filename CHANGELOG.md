# Changelog

## Unreleased—18 December 2026

### New features

- **CRT frame**: The picture now sits in a pixel-art frame, like a small portable CRT television. The window is larger (872x844), and the picture keeps its full size. A meter on the right shows the sound level. The left bay shows the frame rate and the tape state. The right bay shows messages, such as tape events, loaded blocks and the snapshot name. The row of keys at the bottom does nothing yet. Screen captures stay clean, without the frame.
- **Memory monitor**: Press F9 to open a second window next to the main window. Use it to find the memory cell that holds the lives or the energy of a game. You can search for an exact value, for an unknown value that changed, and for a value that went up or down by N. You can also compare with the previous step. The sizes are 8-bit, 16-bit and BCD. Poke a cell once, or freeze it. A frozen cell is written again at the end of each frame. The window also shows the Z80 registers and a hex dump. The poke list is saved next to the game file, in a `.pokes` file. The left key of the frame lights up while any cell is frozen.
- **Key recorder**: Press F10 to start and stop recording the keys you press. Each press and release is logged with the frame number and the milliseconds since the start of recording. The log is saved as `keylog-<date and time>.txt` when you stop, and the new MCP tool `get_key_log` returns it. Keys sent by the MCP server are not recorded.
- **Tape events**: The right bay reports tape activity, including fast loads, so you can see what the tape is doing.
- **Pixel font**: The HUD text uses the Pixeloid Sans font at 18 px. Build with `--features font12` or `--features font9` for smaller text.
- **MCP server**: Build with `--features mcp` and run `spectrust --mcp-port 8765` to let an MCP client, such as Claude Code, inspect and drive the emulator over HTTP. Tools read and write memory and registers, disassemble, pause, step, run frames, set breakpoints, type keys, load files, save a 48K SNA snapshot, and take a screenshot as a PNG or as text. The server listens on 127.0.0.1 only and refuses non-local `Origin` and `Host` headers. The disassembler now lives in the library and is shared with the `disasm` tool.

## 0.1.0—16 December 2026

First release of Spectrust, a ZX Spectrum 48K emulator written in Rust. It uses SDL3 for video, sound and keyboard input.

### New features

- **Z80 CPU emulation**, with unit tests.
- **Accurate video**: The border is drawn one scanline at a time, so border effects and loading stripes display correctly.
- **Sound**: Beeper and AY-3-8912 sound chip support.
- **Snapshots**: Load SNA and Z80 snapshot files.
- **Tapes**: Load TAP and TZX tapes in real time, with loading sound, or all at once for a faster start.
