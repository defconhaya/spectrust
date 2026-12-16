//! General Instrument AY-3-8912 programmable sound generator.
//!
//! Three square-wave tone channels, one noise generator, one envelope
//! generator and a mixer. The chip is stepped at `clock / 16`, which is the
//! rate of its tone, noise and envelope counters.

/// Master clock of the AY chip on a Spectrum 128 (Hz)
pub const AY_CLOCK: f64 = 1_773_400.0;
/// Rate at which `Ay::tick` must be called (Hz)
pub const AY_TICK_RATE: f64 = AY_CLOCK / 16.0;

/// Output level for each 4-bit amplitude value (logarithmic DAC), 0.0 - 1.0
const VOLUME: [f32; 16] = [
    0.0, 0.0137, 0.0205, 0.0291, 0.0423, 0.0618, 0.0847, 0.1369, 0.1691, 0.2647, 0.3527, 0.4499,
    0.5704, 0.6873, 0.8482, 1.0,
];

/// Register write masks (unused bits read back as 0)
const REG_MASK: [u8; 16] = [
    0xFF, 0x0F, 0xFF, 0x0F, 0xFF, 0x0F, 0x1F, 0xFF, 0x1F, 0x1F, 0x1F, 0xFF, 0xFF, 0x0F, 0xFF, 0xFF,
];

#[derive(Clone, Debug)]
pub struct Ay {
    regs: [u8; 16],
    tone_counter: [u32; 3],
    tone_out: [bool; 3],
    noise_counter: u32,
    noise_lfsr: u32,
    env_counter: u32,
    env_volume: u8,
    env_up: bool,
    env_hold: bool,
}

impl Ay {
    pub fn new() -> Self {
        Self {
            regs: [0; 16],
            tone_counter: [0; 3],
            tone_out: [false; 3],
            noise_counter: 0,
            noise_lfsr: 1,
            env_counter: 0,
            env_volume: 0,
            env_up: false,
            env_hold: true,
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    pub fn read_reg(&self, reg: u8) -> u8 {
        self.regs[(reg & 0x0F) as usize]
    }

    pub fn write_reg(&mut self, reg: u8, value: u8) {
        let r = (reg & 0x0F) as usize;
        self.regs[r] = value & REG_MASK[r];
        if r == 13 {
            self.restart_envelope();
        }
    }

    fn restart_envelope(&mut self) {
        let shape = self.regs[13];
        self.env_up = shape & 0x04 != 0; // attack
        self.env_volume = if self.env_up { 0 } else { 15 };
        self.env_hold = false;
        self.env_counter = 0;
    }

    fn tone_period(&self, ch: usize) -> u32 {
        let p = self.regs[ch * 2] as u32 | ((self.regs[ch * 2 + 1] as u32) << 8);
        p.max(1)
    }

    fn step_envelope(&mut self) {
        if self.env_hold {
            return;
        }
        let shape = self.regs[13];
        let cont = shape & 0x08 != 0;
        let alt = shape & 0x02 != 0;
        let hold = shape & 0x01 != 0;

        let at_end = if self.env_up { self.env_volume == 15 } else { self.env_volume == 0 };
        if !at_end {
            if self.env_up {
                self.env_volume += 1;
            } else {
                self.env_volume -= 1;
            }
            return;
        }

        // End of one 16-step ramp
        if !cont {
            self.env_volume = 0;
            self.env_hold = true;
        } else if hold {
            if alt {
                self.env_volume = if self.env_up { 0 } else { 15 };
            }
            self.env_hold = true;
        } else if alt {
            // Triangle: reverse direction, the end value repeats once
            self.env_up = !self.env_up;
        } else {
            self.env_volume = if self.env_up { 0 } else { 15 };
        }
    }

    /// Advance the chip by one `clock / 16` step
    pub fn tick(&mut self) {
        for ch in 0..3 {
            self.tone_counter[ch] += 1;
            if self.tone_counter[ch] >= self.tone_period(ch) {
                self.tone_counter[ch] = 0;
                self.tone_out[ch] = !self.tone_out[ch];
            }
        }

        self.noise_counter += 1;
        if self.noise_counter >= (self.regs[6] as u32).max(1) {
            self.noise_counter = 0;
            let feedback = (self.noise_lfsr ^ (self.noise_lfsr >> 3)) & 1;
            self.noise_lfsr = (self.noise_lfsr >> 1) | (feedback << 16);
        }

        self.env_counter += 1;
        let env_period = (self.regs[11] as u32 | ((self.regs[12] as u32) << 8)).max(1);
        if self.env_counter >= env_period {
            self.env_counter = 0;
            self.step_envelope();
        }
    }

    /// Current mixed output of the three channels, 0.0 - 3.0
    pub fn output(&self) -> f32 {
        let mixer = self.regs[7];
        let noise = self.noise_lfsr & 1 != 0;
        let mut sum = 0.0;
        for ch in 0..3 {
            let tone_off = mixer & (1 << ch) != 0;
            let noise_off = mixer & (8 << ch) != 0;
            if (self.tone_out[ch] || tone_off) && (noise || noise_off) {
                let amp = self.regs[8 + ch];
                let level = if amp & 0x10 != 0 { self.env_volume } else { amp & 0x0F };
                sum += VOLUME[level as usize];
            }
        }
        sum
    }
}

impl Default for Ay {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toggles(ay: &mut Ay, ticks: u32) -> u32 {
        let mut last = ay.tone_out[0];
        let mut n = 0;
        for _ in 0..ticks {
            ay.tick();
            if ay.tone_out[0] != last {
                n += 1;
                last = ay.tone_out[0];
            }
        }
        n
    }

    #[test]
    fn tone_toggles_once_per_period() {
        let mut ay = Ay::new();
        ay.write_reg(0, 100); // channel A period = 100
        // 10 full cycles = 20 toggles = 2000 ticks
        assert_eq!(toggles(&mut ay, 2000), 20);
    }

    #[test]
    fn period_is_12_bits_and_zero_acts_as_one() {
        let mut ay = Ay::new();
        ay.write_reg(1, 0xFF); // high byte masked to 4 bits
        assert_eq!(ay.read_reg(1), 0x0F);
        ay.write_reg(0, 0);
        ay.write_reg(1, 0);
        assert_eq!(ay.tone_period(0), 1);
    }

    #[test]
    fn mixer_gates_channels() {
        let mut ay = Ay::new();
        ay.write_reg(8, 15); // channel A full volume
        ay.write_reg(7, 0x3F); // everything disabled -> mixer passes constant 1
        assert!((ay.output() - 3.0 * 0.0 - VOLUME[15]).abs() < 1e-6);
        ay.write_reg(7, 0x38); // tone A on (bit 0 clear), noise off
        ay.write_reg(0, 10);
        let mut seen_high = false;
        let mut seen_low = false;
        for _ in 0..100 {
            ay.tick();
            if ay.output() > 0.5 { seen_high = true } else { seen_low = true }
        }
        assert!(seen_high && seen_low);
    }

    #[test]
    fn envelope_decay_then_hold_at_zero() {
        let mut ay = Ay::new();
        ay.write_reg(11, 1); // envelope period 1
        ay.write_reg(13, 0x09); // continue, decay, no alt, hold
        assert_eq!(ay.env_volume, 15);
        for _ in 0..40 {
            ay.tick();
        }
        assert_eq!(ay.env_volume, 0);
        assert!(ay.env_hold);
    }

    #[test]
    fn envelope_attack_hold_stays_high() {
        let mut ay = Ay::new();
        ay.write_reg(11, 1);
        ay.write_reg(13, 0x0D); // continue, attack, no alt, hold
        for _ in 0..40 {
            ay.tick();
        }
        assert_eq!(ay.env_volume, 15);
    }

    #[test]
    fn envelope_triangle_reverses() {
        let mut ay = Ay::new();
        ay.write_reg(11, 1);
        ay.write_reg(13, 0x0E); // continue, attack, alt, no hold
        let mut max = 0;
        let mut went_down = false;
        let mut prev = ay.env_volume;
        for _ in 0..80 {
            ay.tick();
            max = max.max(ay.env_volume);
            if ay.env_volume < prev { went_down = true; }
            prev = ay.env_volume;
        }
        assert_eq!(max, 15);
        assert!(went_down);
    }

    #[test]
    fn noise_lfsr_changes() {
        let mut ay = Ay::new();
        ay.write_reg(6, 1);
        let mut seen = std::collections::HashSet::new();
        for _ in 0..200 {
            ay.tick();
            seen.insert(ay.noise_lfsr);
        }
        assert!(seen.len() > 100);
    }
}
