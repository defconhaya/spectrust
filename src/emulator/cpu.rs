//! Z80 CPU core.
//!
//! Opcodes are decoded with the standard x/y/z/p/q bit split:
//! `x = op >> 6`, `y = (op >> 3) & 7`, `z = op & 7`, `p = y >> 1`, `q = y & 1`.
//! DD/FD prefixes select IX/IY in place of HL (`mode` 1 = IX, 2 = IY).

#![allow(dead_code)]

use crate::bus::System;

// Flag bits in the F register
const F_C: u8 = 0x01;
const F_N: u8 = 0x02;
const F_PV: u8 = 0x04;
const F_X: u8 = 0x08; // undocumented (bit 3)
const F_H: u8 = 0x10;
const F_Y: u8 = 0x20; // undocumented (bit 5)
const F_Z: u8 = 0x40;
const F_S: u8 = 0x80;

/// Z80 CPU registers
#[derive(Clone, Debug)]
pub struct Registers {
    pub af: u16,
    pub bc: u16,
    pub de: u16,
    pub hl: u16,
    pub af_prime: u16,
    pub bc_prime: u16,
    pub de_prime: u16,
    pub hl_prime: u16,
    pub sp: u16,
    pub pc: u16,
    pub ix: u16,
    pub iy: u16,
    pub i: u8,
    pub r: u8,
    pub im: u8,
    pub iff1: bool,
    pub iff2: bool,
    pub halt: bool,
}

impl Registers {
    pub fn new() -> Self {
        Self {
            af: 0xFFFF,
            bc: 0,
            de: 0,
            hl: 0,
            af_prime: 0,
            bc_prime: 0,
            de_prime: 0,
            hl_prime: 0,
            sp: 0xFFFF,
            pc: 0x0000,
            ix: 0,
            iy: 0,
            i: 0,
            r: 0,
            im: 0,
            iff1: false,
            iff2: false,
            halt: false,
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    #[inline]
    pub fn a(&self) -> u8 {
        (self.af >> 8) as u8
    }

    #[inline]
    pub fn f(&self) -> u8 {
        self.af as u8
    }

    #[inline]
    pub fn set_a(&mut self, v: u8) {
        self.af = (self.af & 0x00FF) | ((v as u16) << 8);
    }

    #[inline]
    pub fn set_f(&mut self, f: u8) {
        self.af = (self.af & 0xFF00) | (f as u16);
    }
}

impl Default for Registers {
    fn default() -> Self {
        Self::new()
    }
}

pub struct Cpu {
    pub regs: Registers,
    pub t_states: u32,
    /// Interrupt pending flag - set by system when INT signal is asserted
    pub interrupt_pending: bool,
    /// EI blocks interrupts until the instruction after it has run
    ei_delay: bool,
}

impl Default for Cpu {
    fn default() -> Self {
        Self::new()
    }
}

#[inline]
fn parity(v: u8) -> bool {
    v.count_ones() % 2 == 0
}

impl Cpu {
    pub fn new() -> Self {
        Self {
            regs: Registers::new(),
            t_states: 0,
            interrupt_pending: false,
            ei_delay: false,
        }
    }

    pub fn reset(&mut self) {
        self.regs.reset();
        self.t_states = 0;
        self.interrupt_pending = false;
        self.ei_delay = false;
    }

    /// Request a maskable interrupt (INT)
    pub fn request_interrupt(&mut self) {
        self.interrupt_pending = true;
    }

    /// Clear interrupt request
    pub fn clear_interrupt(&mut self) {
        self.interrupt_pending = false;
    }

    /// Execute one instruction (or accept one interrupt)
    pub fn step(&mut self, sys: &mut dyn System) {
        let block_int = self.ei_delay;
        self.ei_delay = false;

        if self.interrupt_pending && self.regs.iff1 && !block_int {
            self.accept_interrupt(sys);
            return;
        }
        if self.regs.halt {
            // HALT: the CPU executes NOPs until an interrupt arrives
            self.inc_r();
            self.t_states = self.t_states.wrapping_add(4);
            return;
        }
        let t = self.execute(sys);
        self.t_states = self.t_states.wrapping_add(t);
    }

    fn accept_interrupt(&mut self, sys: &mut dyn System) {
        self.interrupt_pending = false;
        self.regs.iff1 = false;
        self.regs.iff2 = false;
        self.regs.halt = false;
        self.inc_r();
        let pc = self.regs.pc;
        self.push16(sys, pc);
        let t = match self.regs.im {
            2 => {
                // The Spectrum leaves the data bus at 0xFF during INT acknowledge
                let vector = ((self.regs.i as u16) << 8) | 0xFF;
                self.regs.pc = self.read16(sys, vector);
                19
            }
            _ => {
                self.regs.pc = 0x0038;
                13
            }
        };
        self.t_states = self.t_states.wrapping_add(t);
    }

    // ---------------------------------------------------------------- helpers

    #[inline]
    fn inc_r(&mut self) {
        self.regs.r = (self.regs.r & 0x80) | (self.regs.r.wrapping_add(1) & 0x7F);
    }

    fn fetch8(&mut self, sys: &mut dyn System) -> u8 {
        let v = sys.read(self.regs.pc);
        self.regs.pc = self.regs.pc.wrapping_add(1);
        v
    }

    fn fetch_op(&mut self, sys: &mut dyn System) -> u8 {
        self.inc_r();
        self.fetch8(sys)
    }

    fn fetch16(&mut self, sys: &mut dyn System) -> u16 {
        let lo = self.fetch8(sys) as u16;
        let hi = self.fetch8(sys) as u16;
        (hi << 8) | lo
    }

    fn read16(&self, sys: &mut dyn System, addr: u16) -> u16 {
        let lo = sys.read(addr) as u16;
        let hi = sys.read(addr.wrapping_add(1)) as u16;
        (hi << 8) | lo
    }

    fn write16(&mut self, sys: &mut dyn System, addr: u16, v: u16) {
        sys.write(addr, v as u8);
        sys.write(addr.wrapping_add(1), (v >> 8) as u8);
    }

    fn push16(&mut self, sys: &mut dyn System, v: u16) {
        self.regs.sp = self.regs.sp.wrapping_sub(1);
        sys.write(self.regs.sp, (v >> 8) as u8);
        self.regs.sp = self.regs.sp.wrapping_sub(1);
        sys.write(self.regs.sp, v as u8);
    }

    fn pop16(&mut self, sys: &mut dyn System) -> u16 {
        let lo = sys.read(self.regs.sp) as u16;
        self.regs.sp = self.regs.sp.wrapping_add(1);
        let hi = sys.read(self.regs.sp) as u16;
        self.regs.sp = self.regs.sp.wrapping_add(1);
        (hi << 8) | lo
    }

    fn jr(&mut self, d: i8) {
        self.regs.pc = self.regs.pc.wrapping_add(d as i16 as u16);
    }

    /// Condition codes: NZ, Z, NC, C, PO, PE, P, M
    fn cond(&self, cc: u8) -> bool {
        let f = self.regs.f();
        match cc & 7 {
            0 => f & F_Z == 0,
            1 => f & F_Z != 0,
            2 => f & F_C == 0,
            3 => f & F_C != 0,
            4 => f & F_PV == 0,
            5 => f & F_PV != 0,
            6 => f & F_S == 0,
            _ => f & F_S != 0,
        }
    }

    /// 8-bit register by index (0=B 1=C 2=D 3=E 4=H 5=L 7=A). Index 6 is not valid here.
    fn get8(&self, i: u8, mode: u8) -> u8 {
        match i {
            0 => (self.regs.bc >> 8) as u8,
            1 => self.regs.bc as u8,
            2 => (self.regs.de >> 8) as u8,
            3 => self.regs.de as u8,
            4 => (self.idx(mode) >> 8) as u8,
            5 => self.idx(mode) as u8,
            _ => self.regs.a(),
        }
    }

    fn set8(&mut self, i: u8, mode: u8, v: u8) {
        let w = v as u16;
        match i {
            0 => self.regs.bc = (self.regs.bc & 0x00FF) | (w << 8),
            1 => self.regs.bc = (self.regs.bc & 0xFF00) | w,
            2 => self.regs.de = (self.regs.de & 0x00FF) | (w << 8),
            3 => self.regs.de = (self.regs.de & 0xFF00) | w,
            4 => {
                let n = (self.idx(mode) & 0x00FF) | (w << 8);
                self.set_idx(mode, n);
            }
            5 => {
                let n = (self.idx(mode) & 0xFF00) | w;
                self.set_idx(mode, n);
            }
            _ => self.regs.set_a(v),
        }
    }

    fn idx(&self, mode: u8) -> u16 {
        match mode {
            0 => self.regs.hl,
            1 => self.regs.ix,
            _ => self.regs.iy,
        }
    }

    fn set_idx(&mut self, mode: u8, v: u16) {
        match mode {
            0 => self.regs.hl = v,
            1 => self.regs.ix = v,
            _ => self.regs.iy = v,
        }
    }

    /// 16-bit register pair: 0=BC 1=DE 2=HL/IX/IY 3=SP
    fn get_rp(&self, p: u8, mode: u8) -> u16 {
        match p {
            0 => self.regs.bc,
            1 => self.regs.de,
            2 => self.idx(mode),
            _ => self.regs.sp,
        }
    }

    fn set_rp(&mut self, p: u8, mode: u8, v: u16) {
        match p {
            0 => self.regs.bc = v,
            1 => self.regs.de = v,
            2 => self.set_idx(mode, v),
            _ => self.regs.sp = v,
        }
    }

    /// Effective address of the (HL) / (IX+d) / (IY+d) operand and its extra T-states
    fn mem_ea(&mut self, sys: &mut dyn System, mode: u8) -> (u16, u32) {
        if mode == 0 {
            (self.regs.hl, 0)
        } else {
            let d = self.fetch8(sys) as i8;
            (self.idx(mode).wrapping_add(d as i16 as u16), 8)
        }
    }

    // ------------------------------------------------------------------ flags

    /// Flags for an 8-bit result: S, Z, Y, X from the result
    fn szyx(r: u8) -> u8 {
        (r & (F_S | F_Y | F_X)) | if r == 0 { F_Z } else { 0 }
    }

    fn flags8(&mut self, r: u8, h: bool, pv: bool, n: bool, c: bool) {
        let mut f = Self::szyx(r);
        if h { f |= F_H; }
        if pv { f |= F_PV; }
        if n { f |= F_N; }
        if c { f |= F_C; }
        self.regs.set_f(f);
    }

    fn alu(&mut self, op: u8, v: u8) {
        let a = self.regs.a();
        let carry = self.regs.f() & F_C != 0;
        match op & 7 {
            0 | 1 => {
                let cin = if op & 7 == 1 && carry { 1u16 } else { 0 };
                let sum = a as u16 + v as u16 + cin;
                let r = sum as u8;
                let h = (a & 0x0F) as u16 + (v & 0x0F) as u16 + cin > 0x0F;
                let pv = ((a ^ v) & 0x80 == 0) && ((a ^ r) & 0x80 != 0);
                self.flags8(r, h, pv, false, sum > 0xFF);
                self.regs.set_a(r);
            }
            2 | 3 | 7 => {
                let cin = if op & 7 == 3 && carry { 1u16 } else { 0 };
                let diff = (a as u16).wrapping_sub(v as u16).wrapping_sub(cin);
                let r = diff as u8;
                let h = ((a & 0x0F) as u16) < (v & 0x0F) as u16 + cin;
                let pv = ((a ^ v) & 0x80 != 0) && ((a ^ r) & 0x80 != 0);
                let c = (a as u16) < v as u16 + cin;
                self.flags8(r, h, pv, true, c);
                if op & 7 == 7 {
                    // CP: undocumented flags come from the operand
                    let f = (self.regs.f() & !(F_Y | F_X)) | (v & (F_Y | F_X));
                    self.regs.set_f(f);
                } else {
                    self.regs.set_a(r);
                }
            }
            4 => {
                let r = a & v;
                self.flags8(r, true, parity(r), false, false);
                self.regs.set_a(r);
            }
            5 => {
                let r = a ^ v;
                self.flags8(r, false, parity(r), false, false);
                self.regs.set_a(r);
            }
            _ => {
                let r = a | v;
                self.flags8(r, false, parity(r), false, false);
                self.regs.set_a(r);
            }
        }
    }

    fn inc8(&mut self, v: u8) -> u8 {
        let r = v.wrapping_add(1);
        let c = self.regs.f() & F_C != 0;
        self.flags8(r, v & 0x0F == 0x0F, v == 0x7F, false, c);
        r
    }

    fn dec8(&mut self, v: u8) -> u8 {
        let r = v.wrapping_sub(1);
        let c = self.regs.f() & F_C != 0;
        self.flags8(r, v & 0x0F == 0, v == 0x80, true, c);
        r
    }

    /// ADD HL/IX/IY, rr
    fn add16(&mut self, mode: u8, v: u16) {
        let a = self.idx(mode);
        let sum = a as u32 + v as u32;
        let r = sum as u16;
        let h = (a & 0x0FFF) + (v & 0x0FFF) > 0x0FFF;
        let mut f = self.regs.f() & (F_S | F_Z | F_PV);
        f |= ((r >> 8) as u8) & (F_Y | F_X);
        if h { f |= F_H; }
        if sum > 0xFFFF { f |= F_C; }
        self.regs.set_f(f);
        self.set_idx(mode, r);
    }

    fn adc_sbc_hl(&mut self, v: u16, subtract: bool) {
        let hl = self.regs.hl;
        let cin = (self.regs.f() & F_C) as u32;
        let (r32, h, pv, c);
        if subtract {
            r32 = (hl as u32).wrapping_sub(v as u32).wrapping_sub(cin);
            h = ((hl & 0x0FFF) as u32) < (v & 0x0FFF) as u32 + cin;
            let r = r32 as u16;
            pv = ((hl ^ v) & 0x8000 != 0) && ((hl ^ r) & 0x8000 != 0);
            c = (hl as u32) < v as u32 + cin;
        } else {
            r32 = hl as u32 + v as u32 + cin;
            h = (hl & 0x0FFF) as u32 + (v & 0x0FFF) as u32 + cin > 0x0FFF;
            let r = r32 as u16;
            pv = ((hl ^ v) & 0x8000 == 0) && ((hl ^ r) & 0x8000 != 0);
            c = r32 > 0xFFFF;
        }
        let r = r32 as u16;
        let mut f = ((r >> 8) as u8) & (F_S | F_Y | F_X);
        if r == 0 { f |= F_Z; }
        if h { f |= F_H; }
        if pv { f |= F_PV; }
        if subtract { f |= F_N; }
        if c { f |= F_C; }
        self.regs.set_f(f);
        self.regs.hl = r;
    }

    /// CB-prefix shifts and rotates (y selects the operation)
    fn rot(&mut self, y: u8, v: u8) -> u8 {
        let old_c = self.regs.f() & F_C != 0;
        let (r, c) = match y & 7 {
            0 => ((v << 1) | (v >> 7), v & 0x80 != 0),                           // RLC
            1 => ((v >> 1) | (v << 7), v & 0x01 != 0),                           // RRC
            2 => ((v << 1) | old_c as u8, v & 0x80 != 0),                        // RL
            3 => ((v >> 1) | ((old_c as u8) << 7), v & 0x01 != 0),               // RR
            4 => (v << 1, v & 0x80 != 0),                                        // SLA
            5 => ((v >> 1) | (v & 0x80), v & 0x01 != 0),                         // SRA
            6 => ((v << 1) | 1, v & 0x80 != 0),                                  // SLL (undocumented)
            _ => (v >> 1, v & 0x01 != 0),                                        // SRL
        };
        self.flags8(r, false, parity(r), false, c);
        r
    }

    /// Returns (result, write_back)
    fn cb_op(&mut self, x: u8, y: u8, v: u8) -> (u8, bool) {
        match x {
            0 => (self.rot(y, v), true),
            1 => {
                let zero = v & (1 << y) == 0;
                let mut f = (v & (F_Y | F_X)) | F_H | (self.regs.f() & F_C);
                if zero { f |= F_Z | F_PV; }
                if y == 7 && !zero { f |= F_S; }
                self.regs.set_f(f);
                (v, false)
            }
            2 => (v & !(1 << y), true),
            _ => (v | (1 << y), true),
        }
    }

    fn daa(&mut self) {
        let a = self.regs.a();
        let f = self.regs.f();
        let n = f & F_N != 0;
        let mut adj = 0u8;
        let mut carry = f & F_C != 0;
        if f & F_H != 0 || (a & 0x0F) > 9 {
            adj |= 0x06;
        }
        if carry || a > 0x99 {
            adj |= 0x60;
            carry = true;
        }
        let r = if n { a.wrapping_sub(adj) } else { a.wrapping_add(adj) };
        let h = if n { f & F_H != 0 && (a & 0x0F) < 6 } else { (a & 0x0F) > 9 };
        let mut nf = Self::szyx(r);
        if h { nf |= F_H; }
        if parity(r) { nf |= F_PV; }
        if n { nf |= F_N; }
        if carry { nf |= F_C; }
        self.regs.set_f(nf);
        self.regs.set_a(r);
    }

    // -------------------------------------------------------------- execution

    fn execute(&mut self, sys: &mut dyn System) -> u32 {
        let mut mode = 0u8;
        let mut t = 0u32;
        let mut op = self.fetch_op(sys);
        while op == 0xDD || op == 0xFD {
            mode = if op == 0xDD { 1 } else { 2 };
            t += 4;
            op = self.fetch_op(sys);
        }
        t + match op {
            0xED => self.exec_ed(sys),
            0xCB if mode == 0 => self.exec_cb(sys),
            0xCB => self.exec_indexed_cb(sys, mode),
            _ => self.exec_main(sys, op, mode),
        }
    }

    fn exec_cb(&mut self, sys: &mut dyn System) -> u32 {
        let op = self.fetch_op(sys);
        let (x, y, z) = (op >> 6, (op >> 3) & 7, op & 7);
        if z == 6 {
            let addr = self.regs.hl;
            let v = sys.read(addr);
            let (r, wb) = self.cb_op(x, y, v);
            if wb {
                sys.write(addr, r);
            }
            if x == 1 { 12 } else { 15 }
        } else {
            let v = self.get8(z, 0);
            let (r, wb) = self.cb_op(x, y, v);
            if wb {
                self.set8(z, 0, r);
            }
            8
        }
    }

    fn exec_indexed_cb(&mut self, sys: &mut dyn System, mode: u8) -> u32 {
        let d = self.fetch8(sys) as i8;
        let op = self.fetch8(sys);
        let (x, y, z) = (op >> 6, (op >> 3) & 7, op & 7);
        let addr = self.idx(mode).wrapping_add(d as i16 as u16);
        let v = sys.read(addr);
        let (r, wb) = self.cb_op(x, y, v);
        if wb {
            sys.write(addr, r);
            if z != 6 {
                // Undocumented: result is also copied to a register
                self.set8(z, 0, r);
            }
        }
        if x == 1 { 16 } else { 19 }
    }

    fn exec_main(&mut self, sys: &mut dyn System, op: u8, mode: u8) -> u32 {
        let x = op >> 6;
        let y = (op >> 3) & 7;
        let z = op & 7;
        let p = y >> 1;
        let q = y & 1;

        match x {
            0 => match z {
                0 => match y {
                    0 => 4, // NOP
                    1 => {
                        // EX AF,AF'
                        std::mem::swap(&mut self.regs.af, &mut self.regs.af_prime);
                        4
                    }
                    2 => {
                        // DJNZ d
                        let d = self.fetch8(sys) as i8;
                        let b = ((self.regs.bc >> 8) as u8).wrapping_sub(1);
                        self.set8(0, 0, b);
                        if b != 0 {
                            self.jr(d);
                            13
                        } else {
                            8
                        }
                    }
                    3 => {
                        let d = self.fetch8(sys) as i8;
                        self.jr(d);
                        12
                    }
                    _ => {
                        let d = self.fetch8(sys) as i8;
                        if self.cond(y - 4) {
                            self.jr(d);
                            12
                        } else {
                            7
                        }
                    }
                },
                1 => {
                    if q == 0 {
                        let nn = self.fetch16(sys);
                        self.set_rp(p, mode, nn);
                        10
                    } else {
                        let v = self.get_rp(p, mode);
                        self.add16(mode, v);
                        11
                    }
                }
                2 => match (q, p) {
                    (0, 0) => { sys.write(self.regs.bc, self.regs.a()); 7 }
                    (0, 1) => { sys.write(self.regs.de, self.regs.a()); 7 }
                    (0, 2) => {
                        let nn = self.fetch16(sys);
                        let v = self.idx(mode);
                        self.write16(sys, nn, v);
                        16
                    }
                    (0, _) => {
                        let nn = self.fetch16(sys);
                        sys.write(nn, self.regs.a());
                        13
                    }
                    (_, 0) => { let v = sys.read(self.regs.bc); self.regs.set_a(v); 7 }
                    (_, 1) => { let v = sys.read(self.regs.de); self.regs.set_a(v); 7 }
                    (_, 2) => {
                        let nn = self.fetch16(sys);
                        let v = self.read16(sys, nn);
                        self.set_idx(mode, v);
                        16
                    }
                    (_, _) => {
                        let nn = self.fetch16(sys);
                        let v = sys.read(nn);
                        self.regs.set_a(v);
                        13
                    }
                },
                3 => {
                    let v = self.get_rp(p, mode);
                    let r = if q == 0 { v.wrapping_add(1) } else { v.wrapping_sub(1) };
                    self.set_rp(p, mode, r);
                    6
                }
                4 | 5 => {
                    let inc = z == 4;
                    if y == 6 {
                        let (addr, extra) = self.mem_ea(sys, mode);
                        let v = sys.read(addr);
                        let r = if inc { self.inc8(v) } else { self.dec8(v) };
                        sys.write(addr, r);
                        11 + extra
                    } else {
                        let v = self.get8(y, mode);
                        let r = if inc { self.inc8(v) } else { self.dec8(v) };
                        self.set8(y, mode, r);
                        4
                    }
                }
                6 => {
                    if y == 6 {
                        let (addr, extra) = self.mem_ea(sys, mode);
                        let n = self.fetch8(sys);
                        sys.write(addr, n);
                        10 + if extra > 0 { 5 } else { 0 }
                    } else {
                        let n = self.fetch8(sys);
                        self.set8(y, mode, n);
                        7
                    }
                }
                _ => {
                    // Accumulator and flag operations
                    let a = self.regs.a();
                    match y {
                        0..=3 => {
                            // RLCA, RRCA, RLA, RRA
                            let old = self.regs.f();
                            let r = self.rot(y, a);
                            self.regs.set_a(r);
                            let f = (old & (F_S | F_Z | F_PV)) | (self.regs.f() & (F_Y | F_X | F_C));
                            self.regs.set_f(f);
                        }
                        4 => self.daa(),
                        5 => {
                            // CPL
                            let r = !a;
                            self.regs.set_a(r);
                            let f = (self.regs.f() & (F_S | F_Z | F_PV | F_C)) | F_H | F_N | (r & (F_Y | F_X));
                            self.regs.set_f(f);
                        }
                        6 => {
                            // SCF
                            let f = (self.regs.f() & (F_S | F_Z | F_PV)) | F_C | (a & (F_Y | F_X));
                            self.regs.set_f(f);
                        }
                        _ => {
                            // CCF
                            let old = self.regs.f();
                            let mut f = (old & (F_S | F_Z | F_PV)) | (a & (F_Y | F_X));
                            if old & F_C != 0 { f |= F_H; } else { f |= F_C; }
                            self.regs.set_f(f);
                        }
                    }
                    4
                }
            },
            1 => {
                if op == 0x76 {
                    self.regs.halt = true;
                    4
                } else if y == 6 {
                    let (addr, extra) = self.mem_ea(sys, mode);
                    let v = self.get8(z, 0);
                    sys.write(addr, v);
                    7 + extra
                } else if z == 6 {
                    let (addr, extra) = self.mem_ea(sys, mode);
                    let v = sys.read(addr);
                    self.set8(y, 0, v);
                    7 + extra
                } else {
                    let v = self.get8(z, mode);
                    self.set8(y, mode, v);
                    4
                }
            }
            2 => {
                if z == 6 {
                    let (addr, extra) = self.mem_ea(sys, mode);
                    let v = sys.read(addr);
                    self.alu(y, v);
                    7 + extra
                } else {
                    let v = self.get8(z, mode);
                    self.alu(y, v);
                    4
                }
            }
            _ => match z {
                0 => {
                    // RET cc
                    if self.cond(y) {
                        self.regs.pc = self.pop16(sys);
                        11
                    } else {
                        5
                    }
                }
                1 => {
                    if q == 0 {
                        // POP rr
                        let v = self.pop16(sys);
                        match p {
                            0 => self.regs.bc = v,
                            1 => self.regs.de = v,
                            2 => self.set_idx(mode, v),
                            _ => self.regs.af = v,
                        }
                        10
                    } else {
                        match p {
                            0 => { self.regs.pc = self.pop16(sys); 10 } // RET
                            1 => {
                                // EXX
                                std::mem::swap(&mut self.regs.bc, &mut self.regs.bc_prime);
                                std::mem::swap(&mut self.regs.de, &mut self.regs.de_prime);
                                std::mem::swap(&mut self.regs.hl, &mut self.regs.hl_prime);
                                4
                            }
                            2 => { self.regs.pc = self.idx(mode); 4 } // JP (HL)
                            _ => { self.regs.sp = self.idx(mode); 6 } // LD SP,HL
                        }
                    }
                }
                2 => {
                    // JP cc,nn
                    let nn = self.fetch16(sys);
                    if self.cond(y) {
                        self.regs.pc = nn;
                    }
                    10
                }
                3 => match y {
                    0 => { self.regs.pc = self.fetch16(sys); 10 } // JP nn
                    2 => {
                        // OUT (n),A
                        let n = self.fetch8(sys) as u16;
                        let a = self.regs.a();
                        sys.io_write((a as u16) << 8 | n, a);
                        11
                    }
                    3 => {
                        // IN A,(n)
                        let n = self.fetch8(sys) as u16;
                        let a = self.regs.a();
                        let v = sys.io_read((a as u16) << 8 | n);
                        self.regs.set_a(v);
                        11
                    }
                    4 => {
                        // EX (SP),HL
                        let sp = self.regs.sp;
                        let v = self.read16(sys, sp);
                        let h = self.idx(mode);
                        self.write16(sys, sp, h);
                        self.set_idx(mode, v);
                        19
                    }
                    5 => {
                        // EX DE,HL
                        std::mem::swap(&mut self.regs.de, &mut self.regs.hl);
                        4
                    }
                    6 => { self.regs.iff1 = false; self.regs.iff2 = false; 4 } // DI
                    _ => {
                        // EI (CB handled in execute())
                        self.regs.iff1 = true;
                        self.regs.iff2 = true;
                        self.ei_delay = true;
                        4
                    }
                },
                4 => {
                    // CALL cc,nn
                    let nn = self.fetch16(sys);
                    if self.cond(y) {
                        let pc = self.regs.pc;
                        self.push16(sys, pc);
                        self.regs.pc = nn;
                        17
                    } else {
                        10
                    }
                }
                5 => {
                    if q == 0 {
                        // PUSH rr
                        let v = match p {
                            0 => self.regs.bc,
                            1 => self.regs.de,
                            2 => self.idx(mode),
                            _ => self.regs.af,
                        };
                        self.push16(sys, v);
                        11
                    } else {
                        // CALL nn (DD/ED/FD handled in execute())
                        let nn = self.fetch16(sys);
                        let pc = self.regs.pc;
                        self.push16(sys, pc);
                        self.regs.pc = nn;
                        17
                    }
                }
                6 => {
                    let n = self.fetch8(sys);
                    self.alu(y, n);
                    7
                }
                _ => {
                    // RST y*8
                    let pc = self.regs.pc;
                    self.push16(sys, pc);
                    self.regs.pc = (y as u16) * 8;
                    11
                }
            },
        }
    }

    fn exec_ed(&mut self, sys: &mut dyn System) -> u32 {
        let op = self.fetch_op(sys);
        let x = op >> 6;
        let y = (op >> 3) & 7;
        let z = op & 7;
        let p = y >> 1;
        let q = y & 1;

        match x {
            1 => match z {
                0 => {
                    // IN r,(C); r = 6 only sets flags
                    let v = sys.io_read(self.regs.bc);
                    let c = self.regs.f() & F_C != 0;
                    self.flags8(v, false, parity(v), false, c);
                    if y != 6 {
                        self.set8(y, 0, v);
                    }
                    12
                }
                1 => {
                    // OUT (C),r; r = 6 outputs 0
                    let v = if y == 6 { 0 } else { self.get8(y, 0) };
                    sys.io_write(self.regs.bc, v);
                    12
                }
                2 => {
                    let v = self.get_rp(p, 0);
                    self.adc_sbc_hl(v, q == 0);
                    15
                }
                3 => {
                    let nn = self.fetch16(sys);
                    if q == 0 {
                        let v = self.get_rp(p, 0);
                        self.write16(sys, nn, v);
                    } else {
                        let v = self.read16(sys, nn);
                        self.set_rp(p, 0, v);
                    }
                    20
                }
                4 => {
                    // NEG
                    let a = self.regs.a();
                    let r = 0u8.wrapping_sub(a);
                    self.flags8(r, a & 0x0F != 0, a == 0x80, true, a != 0);
                    self.regs.set_a(r);
                    8
                }
                5 => {
                    // RETN / RETI
                    self.regs.iff1 = self.regs.iff2;
                    self.regs.pc = self.pop16(sys);
                    14
                }
                6 => {
                    self.regs.im = [0, 0, 1, 2, 0, 0, 1, 2][y as usize];
                    8
                }
                _ => match y {
                    0 => { self.regs.i = self.regs.a(); 9 }
                    1 => { self.regs.r = self.regs.a(); 9 }
                    2 | 3 => {
                        let v = if y == 2 { self.regs.i } else { self.regs.r };
                        self.regs.set_a(v);
                        let c = self.regs.f() & F_C != 0;
                        self.flags8(v, false, self.regs.iff2, false, c);
                        9
                    }
                    4 | 5 => {
                        // RRD / RLD
                        let hl = self.regs.hl;
                        let m = sys.read(hl);
                        let a = self.regs.a();
                        let (nm, na) = if y == 4 {
                            ((a << 4) | (m >> 4), (a & 0xF0) | (m & 0x0F))
                        } else {
                            ((m << 4) | (a & 0x0F), (a & 0xF0) | (m >> 4))
                        };
                        sys.write(hl, nm);
                        self.regs.set_a(na);
                        let c = self.regs.f() & F_C != 0;
                        self.flags8(na, false, parity(na), false, c);
                        18
                    }
                    _ => 8,
                },
            },
            2 if z <= 3 && y >= 4 => self.exec_block(sys, y, z),
            _ => 8, // NOP
        }
    }

    /// LDI/LDD/LDIR/LDDR, CPI/CPD/CPIR/CPDR, INI/IND/INIR/INDR, OUTI/OUTD/OTIR/OTDR
    fn exec_block(&mut self, sys: &mut dyn System, y: u8, z: u8) -> u32 {
        let dec = y & 1 == 1;
        let repeat = y >= 6;
        let step = |v: u16| if dec { v.wrapping_sub(1) } else { v.wrapping_add(1) };
        let c = self.regs.f() & F_C;

        let again = match z {
            0 => {
                // LDx
                let v = sys.read(self.regs.hl);
                sys.write(self.regs.de, v);
                self.regs.hl = step(self.regs.hl);
                self.regs.de = step(self.regs.de);
                self.regs.bc = self.regs.bc.wrapping_sub(1);
                let n = v.wrapping_add(self.regs.a());
                let mut f = (self.regs.f() & (F_S | F_Z | F_C)) | (n & F_X) | ((n & 0x02) << 4);
                if self.regs.bc != 0 { f |= F_PV; }
                self.regs.set_f(f);
                self.regs.bc != 0
            }
            1 => {
                // CPx
                let v = sys.read(self.regs.hl);
                let a = self.regs.a();
                let r = a.wrapping_sub(v);
                let h = (a & 0x0F) < (v & 0x0F);
                self.regs.hl = step(self.regs.hl);
                self.regs.bc = self.regs.bc.wrapping_sub(1);
                let n = r.wrapping_sub(h as u8);
                let mut f = c | F_N | (r & F_S) | (n & F_X) | ((n & 0x02) << 4);
                if r == 0 { f |= F_Z; }
                if h { f |= F_H; }
                if self.regs.bc != 0 { f |= F_PV; }
                self.regs.set_f(f);
                self.regs.bc != 0 && r != 0
            }
            2 => {
                // INx
                let v = sys.io_read(self.regs.bc);
                sys.write(self.regs.hl, v);
                self.regs.hl = step(self.regs.hl);
                let b = ((self.regs.bc >> 8) as u8).wrapping_sub(1);
                self.set8(0, 0, b);
                let f = (Self::szyx(b) & !F_PV) | F_N | c;
                self.regs.set_f(f);
                b != 0
            }
            _ => {
                // OUTx
                let v = sys.read(self.regs.hl);
                let b = ((self.regs.bc >> 8) as u8).wrapping_sub(1);
                self.set8(0, 0, b);
                sys.io_write(self.regs.bc, v);
                self.regs.hl = step(self.regs.hl);
                let f = (Self::szyx(b) & !F_PV) | F_N | c;
                self.regs.set_f(f);
                b != 0
            }
        };

        if repeat && again {
            self.regs.pc = self.regs.pc.wrapping_sub(2);
            21
        } else {
            16
        }
    }
}

#[cfg(test)]
#[path = "cpu_tests.rs"]
mod cpu_tests;
