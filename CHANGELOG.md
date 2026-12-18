# Changelog

## Unreleased — 17 December 2026

### New features

- **On-screen HUD**: A heads-up display now shows the frame rate, tape state, sound level and status messages while you play. It draws with the glyphs from the loaded ROM, so it looks at home on the Spectrum screen. Press F10 to show or hide it. Screen captures stay clean, without the HUD.
- **Tape events**: The HUD reports tape activity, including fast loads, so you can see what the tape is doing.

## 0.1.0 — 16 December 2026

First release of Spectrust, a ZX Spectrum 48K emulator written in Rust. It uses SDL3 for video, sound and keyboard input.

### New features

- **Z80 CPU emulation**, with unit tests.
- **Accurate video**: The border is drawn one scanline at a time, so border effects and loading stripes display correctly.
- **Sound**: Beeper and AY-3-8912 sound chip support.
- **Snapshots**: Load SNA and Z80 snapshot files.
- **Tapes**: Load TAP and TZX tapes in real time, with loading sound, or all at once for a faster start.
