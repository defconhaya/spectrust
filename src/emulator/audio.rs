//! Audio system for Sinclair Spectrum
//!
//! Three sound sources are mixed into one mono 16-bit stream:
//! 1. Beeper - a 1-bit level the program sets through bit 4 of port 0xFE.
//! 2. AY-3-8912 PSG - 3 tone channels, noise and an envelope (128K style ports).
//! 3. Tape - the level of the tape signal while a tape plays (the loading sound).
//!
//! Port writes are logged with their T-state timestamp. At the end of each
//! frame `end_frame` replays the log and renders `SAMPLES_PER_FRAME` samples,
//! so the timing of beeper toggles and AY register writes stays accurate
//! inside the frame.

use super::ay::{Ay, AY_TICK_RATE};

/// Output sample rate (Hz)
pub const SAMPLE_RATE: u32 = 44100;
/// Samples rendered for each 50 Hz frame
pub const SAMPLES_PER_FRAME: usize = (SAMPLE_RATE / 50) as usize;

/// Never keep more than this many unread samples (about one second)
const MAX_QUEUED_SAMPLES: usize = SAMPLE_RATE as usize;
/// Mixer input when the beeper and the tape are low and the AY is silent (start of the DC filter)
const SILENT_LEVEL: f32 = -0.25;
/// Loudness of the tape signal in the mix (the beeper uses 0.30)
const TAPE_VOLUME: f32 = 0.20;
/// Flush the event log into the chip state if it grows past this size
const MAX_EVENTS: usize = 65_536;

#[derive(Clone, Copy, Debug)]
enum Event {
    Ear(bool),
    Tape(bool),
    Ay(u8, u8),
}

/// Audio system for the Spectrum
pub struct Audio {
    /// AY chip as the renderer sees it (advanced in step with the samples)
    ay: Ay,
    /// AY registers as the CPU sees them (updated at once, used for reads)
    ay_cpu: Ay,
    ay_selected: u8,
    /// Beeper level at the render position
    ear: bool,
    /// Tape signal level at the render position
    tape_ear: bool,
    /// Writes since the last rendered frame: (absolute T-state, event)
    events: Vec<(u32, Event)>,
    /// Rendered mono samples not yet taken by the output device
    samples: Vec<i16>,
    ay_phase: f64,
    last_ay: f32,
    dc_x: f32,
    dc_y: f32,
}

impl Audio {
    pub fn new() -> Self {
        Self {
            ay: Ay::new(),
            ay_cpu: Ay::new(),
            ay_selected: 0,
            ear: false,
            tape_ear: false,
            events: Vec::new(),
            samples: Vec::new(),
            ay_phase: 0.0,
            last_ay: 0.0,
            dc_x: SILENT_LEVEL,
            dc_y: 0.0,
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// Beeper level written to bit 4 of port 0xFE at T-state `t`
    pub fn set_ear(&mut self, t: u32, level: bool) {
        self.log(t, Event::Ear(level));
    }

    /// Tape signal level at T-state `t`
    pub fn set_tape_ear(&mut self, t: u32, level: bool) {
        self.log(t, Event::Tape(level));
    }

    /// Select an AY register (write to port 0xFFFD)
    pub fn ay_select(&mut self, reg: u8) {
        self.ay_selected = reg & 0x0F;
    }

    /// Write the selected AY register (write to port 0xBFFD)
    pub fn ay_write(&mut self, t: u32, value: u8) {
        let reg = self.ay_selected;
        self.ay_cpu.write_reg(reg, value);
        self.log(t, Event::Ay(reg, value));
    }

    /// Read the selected AY register (read from port 0xFFFD)
    pub fn ay_read(&self) -> u8 {
        self.ay_cpu.read_reg(self.ay_selected)
    }

    fn log(&mut self, t: u32, event: Event) {
        if self.events.len() >= MAX_EVENTS {
            // Nobody is rendering frames (headless run): apply and forget
            let events = std::mem::take(&mut self.events);
            for (_, e) in events {
                self.apply(e);
            }
        }
        self.events.push((t, event));
    }

    fn apply(&mut self, event: Event) {
        match event {
            Event::Ear(level) => self.ear = level,
            Event::Tape(level) => self.tape_ear = level,
            Event::Ay(reg, value) => self.ay.write_reg(reg, value),
        }
    }

    /// Render the audio for the frame that ran from T-state `frame_start`
    /// to `frame_end` and append it to the sample queue.
    pub fn end_frame(&mut self, frame_start: u32, frame_end: u32) {
        let frame_t = frame_end.wrapping_sub(frame_start).max(1) as f64;
        let events = std::mem::take(&mut self.events);
        let mut next = 0usize;
        let ticks_per_sample = AY_TICK_RATE / SAMPLE_RATE as f64;
        let n = SAMPLES_PER_FRAME as f64;

        for i in 0..SAMPLES_PER_FRAME {
            let t0 = frame_t * i as f64 / n;
            let t1 = frame_t * (i + 1) as f64 / n;

            // Beeper: average level over this sample interval
            let mut high = 0.0;
            let mut tape_high = 0.0;
            let mut cur = t0;
            while next < events.len() {
                let (ts, event) = events[next];
                let rel = ts.wrapping_sub(frame_start);
                // Events from before this frame (or a wrapped counter) count as time 0
                let te = if rel > 0x8000_0000 { 0.0 } else { rel as f64 };
                if te >= t1 {
                    break;
                }
                let te = te.clamp(cur, t1);
                if self.ear {
                    high += te - cur;
                }
                if self.tape_ear {
                    tape_high += te - cur;
                }
                cur = te;
                self.apply(event);
                next += 1;
            }
            if self.ear {
                high += t1 - cur;
            }
            if self.tape_ear {
                tape_high += t1 - cur;
            }
            let beeper = (high / (t1 - t0)) as f32;
            let tape = (tape_high / (t1 - t0)) as f32;

            // AY: average the chip output over the ticks that fit in this sample
            self.ay_phase += ticks_per_sample;
            let ticks = self.ay_phase as u32;
            self.ay_phase -= ticks as f64;
            let ay = if ticks == 0 {
                self.last_ay
            } else {
                let mut sum = 0.0;
                for _ in 0..ticks {
                    self.ay.tick();
                    sum += self.ay.output();
                }
                sum / ticks as f32
            };
            self.last_ay = ay;

            // Mix, then remove the DC offset so silence is silent
            let x = (beeper - 0.5) * 0.30 + (tape - 0.5) * TAPE_VOLUME + (ay / 3.0) * 0.50;
            let y = x - self.dc_x + 0.995 * self.dc_y;
            self.dc_x = x;
            self.dc_y = y;
            self.samples.push((y * 32767.0).clamp(-32768.0, 32767.0) as i16);
        }

        // Writes at the very end of the frame are applied now.
        // Writes that belong to a later frame stay in the log.
        for &(ts, event) in &events[next..] {
            let rel = ts.wrapping_sub(frame_start);
            if rel <= 0x8000_0000 && rel as f64 > frame_t {
                self.events.push((ts, event));
            } else {
                self.apply(event);
            }
        }

        if self.samples.len() > MAX_QUEUED_SAMPLES {
            let excess = self.samples.len() - MAX_QUEUED_SAMPLES;
            self.samples.drain(..excess);
        }
    }

    /// Take all rendered samples (mono, signed 16-bit, `SAMPLE_RATE` Hz)
    pub fn take_samples(&mut self) -> Vec<i16> {
        std::mem::take(&mut self.samples)
    }
}

impl Default for Audio {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: u32 = 69888;

    #[test]
    fn renders_one_frame_of_samples() {
        let mut a = Audio::new();
        a.end_frame(0, FRAME);
        assert_eq!(a.take_samples().len(), SAMPLES_PER_FRAME);
        assert!(a.take_samples().is_empty());
    }

    #[test]
    fn silence_is_silent() {
        let mut a = Audio::new();
        for f in 0..5 {
            a.end_frame(f * FRAME, (f + 1) * FRAME);
        }
        assert!(a.take_samples().iter().all(|&s| s == 0));
    }

    #[test]
    fn beeper_square_wave_is_audible() {
        let mut a = Audio::new();
        // Toggle every 1000 T-states (about 1.75 kHz)
        let mut t = 0;
        let mut level = false;
        while t < FRAME {
            level = !level;
            a.set_ear(t, level);
            t += 1000;
        }
        a.end_frame(0, FRAME);
        let s = a.take_samples();
        let peak = s.iter().map(|&v| (v as i32).abs()).max().unwrap();
        assert!(peak > 2000, "peak = {}", peak);
    }

    #[test]
    fn ay_tone_is_audible() {
        let mut a = Audio::new();
        a.ay_select(0);
        a.ay_write(0, 50); // channel A period
        a.ay_select(7);
        a.ay_write(0, 0x3E); // tone A on, everything else off
        a.ay_select(8);
        a.ay_write(0, 15); // channel A volume
        a.end_frame(0, FRAME);
        let s = a.take_samples();
        let peak = s.iter().map(|&v| (v as i32).abs()).max().unwrap();
        assert!(peak > 2000, "peak = {}", peak);
    }

    #[test]
    fn ay_tone_has_the_right_pitch() {
        let mut a = Audio::new();
        a.ay_select(0);
        a.ay_write(0, 50); // period 50 -> 1773400 / (32 * 50) = 1108.4 Hz
        a.ay_select(7);
        a.ay_write(0, 0x3E);
        a.ay_select(8);
        a.ay_write(0, 15);
        let frames = 25; // half a second
        for f in 0..frames {
            a.end_frame(f * FRAME, (f + 1) * FRAME);
        }
        let s = a.take_samples();
        // Count rising zero crossings
        let rising = s.windows(2).filter(|w| w[0] <= 0 && w[1] > 0).count() as f64;
        let seconds = s.len() as f64 / SAMPLE_RATE as f64;
        let hz = rising / seconds;
        assert!((hz - 1108.4).abs() < 30.0, "measured {} Hz", hz);
    }

    #[test]
    fn beeper_has_the_right_pitch() {
        let mut a = Audio::new();
        // Toggle every 1597 T-states: 3500000 / (2 * 1597) = about 1096 Hz at 3.5 MHz
        let half = 1597u32;
        let frames = 25u32;
        let mut t = 0u32;
        let mut level = false;
        while t < frames * FRAME {
            level = !level;
            a.set_ear(t, level);
            t += half;
        }
        for f in 0..frames {
            a.end_frame(f * FRAME, (f + 1) * FRAME);
        }
        let s = a.take_samples();
        let rising = s.windows(2).filter(|w| w[0] <= 0 && w[1] > 0).count() as f64;
        let hz = rising / (s.len() as f64 / SAMPLE_RATE as f64);
        let expected = 3_500_000.0 / (2.0 * half as f64);
        assert!((hz - expected).abs() < 30.0, "measured {} Hz, expected {}", hz, expected);
    }

    #[test]
    fn ay_registers_read_back_immediately() {
        let mut a = Audio::new();
        a.ay_select(1);
        a.ay_write(0, 0xFF);
        assert_eq!(a.ay_read(), 0x0F); // only 4 bits are stored
        a.ay_select(2);
        a.ay_write(0, 0xAB);
        assert_eq!(a.ay_read(), 0xAB);
    }

    #[test]
    fn event_log_is_bounded() {
        let mut a = Audio::new();
        for i in 0..(MAX_EVENTS as u32 * 3) {
            a.set_ear(i, i % 2 == 0);
        }
        assert!(a.events.len() <= MAX_EVENTS);
    }
}
