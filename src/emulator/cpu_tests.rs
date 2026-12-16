//! Unit tests for the Z80 core.
//!
//! Expected values come from the Z80 documentation (or from simple
//! independent reference formulas), not from reading the implementation.
//! Test code is loaded at address 0x0000. Data lives at 0x4000 and up.
//! The stack starts at 0xF000.

use super::*;
use crate::bus::System;

// ------------------------------------------------------------------ harness

struct TestSys {
    mem: Vec<u8>,
    outs: Vec<(u16, u8)>,
    ins: Vec<u16>,
    in_value: u8,
}

impl TestSys {
    fn new() -> Self {
        Self { mem: vec![0; 0x10000], outs: Vec::new(), ins: Vec::new(), in_value: 0xFF }
    }
}

impl System for TestSys {
    fn read(&self, addr: u16) -> u8 {
        self.mem[addr as usize]
    }
    fn write(&mut self, addr: u16, value: u8) {
        self.mem[addr as usize] = value;
    }
    fn io_read(&mut self, port: u16) -> u8 {
        self.ins.push(port);
        self.in_value
    }
    fn io_write(&mut self, port: u16, value: u8) {
        self.outs.push((port, value));
    }
}

struct M {
    cpu: Cpu,
    sys: TestSys,
}

impl M {
    fn new(code: &[u8]) -> M {
        let mut m = M { cpu: Cpu::new(), sys: TestSys::new() };
        m.load(code);
        m.cpu.regs.sp = 0xF000;
        m.cpu.regs.af = 0;
        m
    }

    fn load(&mut self, code: &[u8]) {
        self.sys.mem[..code.len()].copy_from_slice(code);
        self.cpu.regs.pc = 0;
    }

    /// Execute one instruction; returns the T-states it took
    fn step(&mut self) -> u32 {
        let before = self.cpu.t_states;
        self.cpu.step(&mut self.sys);
        self.cpu.t_states.wrapping_sub(before)
    }

    fn run(&mut self, n: usize) {
        for _ in 0..n {
            self.step();
        }
    }

    fn a(&self) -> u8 {
        self.cpu.regs.a()
    }
    fn f(&self) -> u8 {
        self.cpu.regs.f()
    }
    fn b(&self) -> u8 {
        (self.cpu.regs.bc >> 8) as u8
    }
    fn mem(&self, addr: u16) -> u8 {
        self.sys.mem[addr as usize]
    }
    fn set_mem(&mut self, addr: u16, v: u8) {
        self.sys.mem[addr as usize] = v;
    }
}

/// Flags compared without the undocumented bits 3 and 5
const DOC: u8 = !(F_X | F_Y);

fn parity_even(v: u8) -> bool {
    let mut n = 0;
    for i in 0..8 {
        if v & (1 << i) != 0 {
            n += 1;
        }
    }
    n % 2 == 0
}

fn flag_byte(s: bool, z: bool, y: u8, h: bool, x: u8, pv: bool, n: bool, c: bool) -> u8 {
    (if s { F_S } else { 0 })
        | (if z { F_Z } else { 0 })
        | (y & F_Y)
        | (if h { F_H } else { 0 })
        | (x & F_X)
        | (if pv { F_PV } else { 0 })
        | (if n { F_N } else { 0 })
        | (if c { F_C } else { 0 })
}

// -------------------------------------------------------------------- loads

#[test]
fn ld_register_immediate_and_register_to_register() {
    let mut m = M::new(&[
        0x06, 0x12, 0x0E, 0x34, 0x16, 0x56, 0x1E, 0x78, 0x26, 0x9A, 0x2E, 0xBC, 0x3E, 0xDE,
        0x78, // LD A,B
    ]);
    for _ in 0..7 {
        assert_eq!(m.step(), 7);
    }
    assert_eq!(m.cpu.regs.bc, 0x1234);
    assert_eq!(m.cpu.regs.de, 0x5678);
    assert_eq!(m.cpu.regs.hl, 0x9ABC);
    assert_eq!(m.a(), 0xDE);
    assert_eq!(m.step(), 4);
    assert_eq!(m.a(), 0x12);
}

#[test]
fn ld_through_hl() {
    let mut m = M::new(&[0x21, 0x00, 0x40, 0x36, 0x5A, 0x7E, 0x46, 0x70]);
    assert_eq!(m.step(), 10); // LD HL,nn
    assert_eq!(m.step(), 10); // LD (HL),n
    assert_eq!(m.mem(0x4000), 0x5A);
    assert_eq!(m.step(), 7); // LD A,(HL)
    assert_eq!(m.a(), 0x5A);
    assert_eq!(m.step(), 7); // LD B,(HL)
    assert_eq!(m.b(), 0x5A);
    m.cpu.regs.bc = 0x7700;
    assert_eq!(m.step(), 7); // LD (HL),B
    assert_eq!(m.mem(0x4000), 0x77);
}

#[test]
fn ld_with_absolute_addresses() {
    let mut m = M::new(&[
        0x3A, 0x00, 0x40, // LD A,(4000)
        0x32, 0x01, 0x40, // LD (4001),A
        0x2A, 0x10, 0x40, // LD HL,(4010)
        0x22, 0x20, 0x40, // LD (4020),HL
    ]);
    m.set_mem(0x4000, 0x99);
    m.set_mem(0x4010, 0x34);
    m.set_mem(0x4011, 0x12);
    assert_eq!(m.step(), 13);
    assert_eq!(m.a(), 0x99);
    assert_eq!(m.step(), 13);
    assert_eq!(m.mem(0x4001), 0x99);
    assert_eq!(m.step(), 16);
    assert_eq!(m.cpu.regs.hl, 0x1234);
    assert_eq!(m.step(), 16);
    assert_eq!((m.mem(0x4020), m.mem(0x4021)), (0x34, 0x12));
}

#[test]
fn ld_bc_de_indirect_with_a() {
    let mut m = M::new(&[0x02, 0x12, 0x0A, 0x1A]);
    m.cpu.regs.bc = 0x4000;
    m.cpu.regs.de = 0x4001;
    m.cpu.regs.set_a(0xAB);
    m.step();
    m.step();
    assert_eq!((m.mem(0x4000), m.mem(0x4001)), (0xAB, 0xAB));
    m.set_mem(0x4000, 0x11);
    m.set_mem(0x4001, 0x22);
    m.step();
    assert_eq!(m.a(), 0x11);
    m.step();
    assert_eq!(m.a(), 0x22);
}

#[test]
fn push_and_pop_store_low_byte_at_the_lower_address() {
    let mut m = M::new(&[0x01, 0x34, 0x12, 0xC5, 0xD1]);
    m.step();
    assert_eq!(m.step(), 11); // PUSH BC
    assert_eq!(m.cpu.regs.sp, 0xEFFE);
    assert_eq!(m.mem(0xEFFE), 0x34);
    assert_eq!(m.mem(0xEFFF), 0x12);
    assert_eq!(m.step(), 10); // POP DE
    assert_eq!(m.cpu.regs.de, 0x1234);
    assert_eq!(m.cpu.regs.sp, 0xF000);
}

#[test]
fn push_pop_af_keeps_flags_byte() {
    let mut m = M::new(&[0xF5, 0xC1]); // PUSH AF, POP BC
    m.cpu.regs.af = 0xA5C3;
    m.run(2);
    assert_eq!(m.cpu.regs.bc, 0xA5C3);
    assert_eq!(m.mem(0xEFFE), 0xC3); // F at the lower address
    assert_eq!(m.mem(0xEFFF), 0xA5);
}

#[test]
fn exchange_instructions() {
    let mut m = M::new(&[0xEB, 0xD9, 0x08, 0xE3]);
    m.cpu.regs.de = 0x1111;
    m.cpu.regs.hl = 0x2222;
    m.step(); // EX DE,HL
    assert_eq!((m.cpu.regs.de, m.cpu.regs.hl), (0x2222, 0x1111));

    m.cpu.regs.bc = 0xAAAA;
    m.cpu.regs.bc_prime = 0xBBBB;
    m.step(); // EXX
    assert_eq!(m.cpu.regs.bc, 0xBBBB);
    assert_eq!(m.cpu.regs.bc_prime, 0xAAAA);
    assert_eq!(m.cpu.regs.de, 0);
    assert_eq!(m.cpu.regs.de_prime, 0x2222);

    m.cpu.regs.af = 0x1234;
    m.cpu.regs.af_prime = 0x5678;
    m.step(); // EX AF,AF'
    assert_eq!((m.cpu.regs.af, m.cpu.regs.af_prime), (0x5678, 0x1234));

    m.cpu.regs.hl = 0xABCD;
    m.set_mem(0xF000, 0x34);
    m.set_mem(0xF001, 0x12);
    assert_eq!(m.step(), 19); // EX (SP),HL
    assert_eq!(m.cpu.regs.hl, 0x1234);
    assert_eq!((m.mem(0xF000), m.mem(0xF001)), (0xCD, 0xAB));
}

#[test]
fn ld_16_bit_immediates_and_sp() {
    let mut m = M::new(&[0x01, 0x11, 0x11, 0x11, 0x22, 0x22, 0x21, 0x33, 0x33, 0x31, 0x44, 0x44, 0xF9]);
    m.run(4);
    assert_eq!(m.cpu.regs.bc, 0x1111);
    assert_eq!(m.cpu.regs.de, 0x2222);
    assert_eq!(m.cpu.regs.hl, 0x3333);
    assert_eq!(m.cpu.regs.sp, 0x4444);
    assert_eq!(m.step(), 6); // LD SP,HL
    assert_eq!(m.cpu.regs.sp, 0x3333);
}

// -------------------------------------------------------------- control flow

#[test]
fn call_and_ret() {
    let mut m = M::new(&[0xCD, 0x10, 0x00]);
    m.set_mem(0x0010, 0xC9);
    assert_eq!(m.step(), 17);
    assert_eq!(m.cpu.regs.pc, 0x0010);
    assert_eq!(m.cpu.regs.sp, 0xEFFE);
    assert_eq!(m.mem(0xEFFE), 0x03); // return address low byte first
    assert_eq!(m.mem(0xEFFF), 0x00);
    assert_eq!(m.step(), 10);
    assert_eq!(m.cpu.regs.pc, 0x0003);
    assert_eq!(m.cpu.regs.sp, 0xF000);
}

#[test]
fn rst_pushes_return_address_and_jumps() {
    let mut m = M::new(&[0x00, 0xEF]); // NOP, RST 28
    m.step();
    assert_eq!(m.step(), 11);
    assert_eq!(m.cpu.regs.pc, 0x0028);
    assert_eq!((m.mem(0xEFFE), m.mem(0xEFFF)), (0x02, 0x00));
}

#[test]
fn conditional_return_timing_and_condition() {
    // RET NZ is taken when Z is clear
    let mut m = M::new(&[0xC0]);
    m.set_mem(0xF000, 0x34);
    m.set_mem(0xF001, 0x12);
    m.cpu.regs.set_f(0);
    assert_eq!(m.step(), 11);
    assert_eq!(m.cpu.regs.pc, 0x1234);

    // ... and is not taken when Z is set
    let mut m = M::new(&[0xC0]);
    m.cpu.regs.set_f(F_Z);
    assert_eq!(m.step(), 5);
    assert_eq!(m.cpu.regs.pc, 1);
    assert_eq!(m.cpu.regs.sp, 0xF000);

    // RET Z is taken when Z is set
    let mut m = M::new(&[0xC8]);
    m.set_mem(0xF000, 0x78);
    m.set_mem(0xF001, 0x56);
    m.cpu.regs.set_f(F_Z);
    assert_eq!(m.step(), 11);
    assert_eq!(m.cpu.regs.pc, 0x5678);
}

#[test]
fn all_conditions_for_jp() {
    // cc index: NZ Z NC C PO PE P M with the flag that makes it true
    let cases: [(u8, u8); 8] = [
        (0, 0),
        (1, F_Z),
        (2, 0),
        (3, F_C),
        (4, 0),
        (5, F_PV),
        (6, 0),
        (7, F_S),
    ];
    for (cc, true_flags) in cases {
        let op = 0xC2 | (cc << 3);
        // taken
        let mut m = M::new(&[op, 0x00, 0x40]);
        m.cpu.regs.set_f(true_flags);
        assert_eq!(m.step(), 10);
        assert_eq!(m.cpu.regs.pc, 0x4000, "cc {} should be taken", cc);
        // not taken: use the opposite flag state
        let opposite = match cc {
            0 => F_Z,
            1 => 0,
            2 => F_C,
            3 => 0,
            4 => F_PV,
            5 => 0,
            6 => F_S,
            _ => 0,
        };
        let mut m = M::new(&[op, 0x00, 0x40]);
        m.cpu.regs.set_f(opposite);
        assert_eq!(m.step(), 10);
        assert_eq!(m.cpu.regs.pc, 3, "cc {} should not be taken", cc);
    }
}

#[test]
fn call_cc_timing() {
    let mut m = M::new(&[0xCC, 0x00, 0x40]); // CALL Z,4000
    m.cpu.regs.set_f(F_Z);
    assert_eq!(m.step(), 17);
    assert_eq!(m.cpu.regs.pc, 0x4000);
    let mut m = M::new(&[0xCC, 0x00, 0x40]);
    m.cpu.regs.set_f(0);
    assert_eq!(m.step(), 10);
    assert_eq!(m.cpu.regs.pc, 3);
    assert_eq!(m.cpu.regs.sp, 0xF000);
}

#[test]
fn relative_jumps() {
    let mut m = M::new(&[0x18, 0x05]); // JR +5
    assert_eq!(m.step(), 12);
    assert_eq!(m.cpu.regs.pc, 7);
    let mut m = M::new(&[0x18, 0xFE]); // JR -2 (to itself)
    assert_eq!(m.step(), 12);
    assert_eq!(m.cpu.regs.pc, 0);
    // JR NZ: taken 12, not taken 7
    let mut m = M::new(&[0x20, 0x05]);
    m.cpu.regs.set_f(0);
    assert_eq!(m.step(), 12);
    assert_eq!(m.cpu.regs.pc, 7);
    let mut m = M::new(&[0x20, 0x05]);
    m.cpu.regs.set_f(F_Z);
    assert_eq!(m.step(), 7);
    assert_eq!(m.cpu.regs.pc, 2);
    // JR C / JR NC
    let mut m = M::new(&[0x38, 0x02]);
    m.cpu.regs.set_f(F_C);
    assert_eq!(m.step(), 12);
    assert_eq!(m.cpu.regs.pc, 4);
    let mut m = M::new(&[0x30, 0x02]);
    m.cpu.regs.set_f(F_C);
    assert_eq!(m.step(), 7);
}

#[test]
fn djnz_loops_b_times() {
    let mut m = M::new(&[0x06, 0x03, 0x10, 0xFE]); // LD B,3 / DJNZ $
    m.step();
    assert_eq!(m.step(), 13);
    assert_eq!(m.b(), 2);
    assert_eq!(m.step(), 13);
    assert_eq!(m.step(), 8);
    assert_eq!(m.b(), 0);
    assert_eq!(m.cpu.regs.pc, 4);
}

#[test]
fn jp_hl_and_jp_nn() {
    let mut m = M::new(&[0xE9]);
    m.cpu.regs.hl = 0x1234;
    assert_eq!(m.step(), 4);
    assert_eq!(m.cpu.regs.pc, 0x1234);
    let mut m = M::new(&[0xC3, 0x78, 0x56]);
    assert_eq!(m.step(), 10);
    assert_eq!(m.cpu.regs.pc, 0x5678);
}

// ------------------------------------------------------------- 8-bit arith

const ALU_BASE: [u8; 8] = [0x80, 0x88, 0x90, 0x98, 0xA0, 0xA8, 0xB0, 0xB8]; // ADD ADC SUB SBC AND XOR OR CP (B)

#[test]
fn alu_matches_reference_for_all_inputs() {
    let mut m = M::new(&[0]);
    for op in 0..8usize {
        m.sys.mem[0] = ALU_BASE[op];
        for a in 0..=255u32 {
            for b in 0..=255u32 {
                for c in 0..=1u32 {
                    m.cpu.regs.pc = 0;
                    m.cpu.regs.af = ((a as u16) << 8) | if c == 1 { F_C as u16 } else { 0 };
                    m.cpu.regs.bc = (b as u16) << 8;
                    assert_eq!(m.step(), 4);

                    let (r, expect_f): (u32, u8) = match op {
                        0 | 1 => {
                            let cin = if op == 1 { c } else { 0 };
                            let sum = a + b + cin;
                            let r = sum & 0xFF;
                            let h = (a & 0xF) + (b & 0xF) + cin > 0xF;
                            let v = ((a ^ r) & (b ^ r) & 0x80) != 0;
                            (r, flag_byte(r & 0x80 != 0, r == 0, r as u8, h, r as u8, v, false, sum > 0xFF))
                        }
                        2 | 3 | 7 => {
                            let cin = if op == 3 { c } else { 0 };
                            let diff = a as i32 - b as i32 - cin as i32;
                            let r = (diff & 0xFF) as u32;
                            let h = (a & 0xF) as i32 - (b & 0xF) as i32 - (cin as i32) < 0;
                            let v = ((a ^ b) & (a ^ r) & 0x80) != 0;
                            let yx = if op == 7 { b as u8 } else { r as u8 };
                            (r, flag_byte(r & 0x80 != 0, r == 0, yx, h, yx, v, true, diff < 0))
                        }
                        4 => {
                            let r = a & b;
                            (r, flag_byte(r & 0x80 != 0, r == 0, r as u8, true, r as u8, parity_even(r as u8), false, false))
                        }
                        5 => {
                            let r = a ^ b;
                            (r, flag_byte(r & 0x80 != 0, r == 0, r as u8, false, r as u8, parity_even(r as u8), false, false))
                        }
                        _ => {
                            let r = a | b;
                            (r, flag_byte(r & 0x80 != 0, r == 0, r as u8, false, r as u8, parity_even(r as u8), false, false))
                        }
                    };
                    let expect_a = if op == 7 { a } else { r };
                    assert_eq!(m.a() as u32, expect_a, "op {} a={:02X} b={:02X} c={}", op, a, b, c);
                    assert_eq!(m.f(), expect_f, "flags op {} a={:02X} b={:02X} c={}", op, a, b, c);
                }
            }
        }
    }
}

#[test]
fn add_a_overflow_examples() {
    let mut m = M::new(&[0xC6, 0x01]); // ADD A,1
    m.cpu.regs.set_a(0x7F);
    assert_eq!(m.step(), 7);
    assert_eq!(m.a(), 0x80);
    assert_eq!(m.f() & DOC, F_S | F_H | F_PV);

    let mut m = M::new(&[0xC6, 0x01]);
    m.cpu.regs.set_a(0xFF);
    m.step();
    assert_eq!(m.a(), 0x00);
    assert_eq!(m.f() & DOC, F_Z | F_H | F_C);
}

#[test]
fn alu_with_memory_operand() {
    let mut m = M::new(&[0x86]); // ADD A,(HL)
    m.cpu.regs.hl = 0x4000;
    m.set_mem(0x4000, 0x22);
    m.cpu.regs.set_a(0x11);
    assert_eq!(m.step(), 7);
    assert_eq!(m.a(), 0x33);
}

#[test]
fn inc_dec_8_bit_flags_for_all_values() {
    let mut m = M::new(&[0x04]); // INC B
    for v in 0..=255u32 {
        for c in 0..=1u8 {
            // INC
            m.sys.mem[0] = 0x04;
            m.cpu.regs.pc = 0;
            m.cpu.regs.af = c as u16;
            m.cpu.regs.bc = (v as u16) << 8;
            assert_eq!(m.step(), 4);
            let r = (v + 1) & 0xFF;
            let expect = flag_byte(r & 0x80 != 0, r == 0, r as u8, v & 0xF == 0xF, r as u8, v == 0x7F, false, c == 1);
            assert_eq!(m.b() as u32, r);
            assert_eq!(m.f(), expect, "INC {:02X}", v);
            // DEC
            m.sys.mem[0] = 0x05;
            m.cpu.regs.pc = 0;
            m.cpu.regs.af = c as u16;
            m.cpu.regs.bc = (v as u16) << 8;
            m.step();
            let r = (v.wrapping_sub(1)) & 0xFF;
            let expect = flag_byte(r & 0x80 != 0, r == 0, r as u8, v & 0xF == 0, r as u8, v == 0x80, true, c == 1);
            assert_eq!(m.b() as u32, r);
            assert_eq!(m.f(), expect, "DEC {:02X}", v);
        }
    }
}

#[test]
fn inc_dec_memory_timing() {
    let mut m = M::new(&[0x34, 0x35]);
    m.cpu.regs.hl = 0x4000;
    m.set_mem(0x4000, 0x0F);
    assert_eq!(m.step(), 11);
    assert_eq!(m.mem(0x4000), 0x10);
    assert_eq!(m.step(), 11);
    assert_eq!(m.mem(0x4000), 0x0F);
}

#[test]
fn neg_flags() {
    let cases: [(u8, u8, u8); 4] = [
        (0x01, 0xFF, F_S | F_H | F_N | F_C),
        (0x80, 0x80, F_S | F_PV | F_N | F_C),
        (0x00, 0x00, F_Z | F_N),
        (0x10, 0xF0, F_S | F_N | F_C),
    ];
    for (a, result, flags) in cases {
        let mut m = M::new(&[0xED, 0x44]);
        m.cpu.regs.set_a(a);
        assert_eq!(m.step(), 8);
        assert_eq!(m.a(), result, "NEG {:02X}", a);
        assert_eq!(m.f() & DOC, flags, "NEG {:02X} flags", a);
    }
}

#[test]
fn cpl_scf_ccf() {
    let mut m = M::new(&[0x2F]); // CPL
    m.cpu.regs.set_a(0x55);
    m.cpu.regs.set_f(F_C | F_S);
    m.step();
    assert_eq!(m.a(), 0xAA);
    assert_eq!(m.f() & DOC, F_S | F_H | F_N | F_C); // S and C preserved

    let mut m = M::new(&[0x37]); // SCF
    m.cpu.regs.set_f(F_N | F_H | F_Z);
    m.step();
    assert_eq!(m.f() & DOC, F_Z | F_C);

    let mut m = M::new(&[0x3F]); // CCF with C set: H takes old C, C cleared
    m.cpu.regs.set_f(F_C | F_N);
    m.step();
    assert_eq!(m.f() & DOC, F_H);
    let mut m = M::new(&[0x3F]); // CCF with C clear: C set
    m.cpu.regs.set_f(0);
    m.step();
    assert_eq!(m.f() & DOC, F_C);
}

#[test]
fn daa_after_addition_and_subtraction_for_all_bcd_pairs() {
    fn bcd(v: u32) -> u8 {
        (((v / 10) << 4) | (v % 10)) as u8
    }
    let mut m = M::new(&[0]);
    for x in 0..100u32 {
        for y in 0..100u32 {
            // ADD then DAA
            m.load(&[0x80, 0x27]);
            m.cpu.regs.af = (bcd(x) as u16) << 8;
            m.cpu.regs.bc = (bcd(y) as u16) << 8;
            m.run(2);
            let sum = x + y;
            assert_eq!(m.a(), bcd(sum % 100), "{} + {}", x, y);
            assert_eq!(m.f() & F_C != 0, sum >= 100, "{} + {} carry", x, y);
            assert_eq!(m.f() & F_Z != 0, sum % 100 == 0);
            assert_eq!(m.f() & F_PV != 0, parity_even(bcd(sum % 100)));
            assert_eq!(m.f() & F_N, 0);

            // SUB then DAA
            m.load(&[0x90, 0x27]);
            m.cpu.regs.af = (bcd(x) as u16) << 8;
            m.cpu.regs.bc = (bcd(y) as u16) << 8;
            m.run(2);
            let diff = (x + 100 - y) % 100;
            assert_eq!(m.a(), bcd(diff), "{} - {}", x, y);
            assert_eq!(m.f() & F_C != 0, x < y, "{} - {} borrow", x, y);
            assert_ne!(m.f() & F_N, 0);
        }
    }
}

#[test]
fn daa_known_examples() {
    // 0x15 + 0x27 = 0x3C -> DAA -> 0x42
    let mut m = M::new(&[0xC6, 0x27, 0x27]);
    m.cpu.regs.set_a(0x15);
    m.run(2);
    assert_eq!(m.a(), 0x42);
    // 0x99 + 0x01 = 0x9A -> DAA -> 0x00 with carry
    let mut m = M::new(&[0xC6, 0x01, 0x27]);
    m.cpu.regs.set_a(0x99);
    m.run(2);
    assert_eq!(m.a(), 0x00);
    assert_ne!(m.f() & F_C, 0);
    assert_ne!(m.f() & F_Z, 0);
}

// ------------------------------------------------------------ 16-bit arith

#[test]
fn add_hl_rr() {
    let mut m = M::new(&[0x09]); // ADD HL,BC
    m.cpu.regs.hl = 0x0FFF;
    m.cpu.regs.bc = 0x0001;
    m.cpu.regs.set_f(F_S | F_Z | F_PV | F_N);
    assert_eq!(m.step(), 11);
    assert_eq!(m.cpu.regs.hl, 0x1000);
    assert_eq!(m.f() & DOC, F_S | F_Z | F_PV | F_H); // S Z PV kept, H set, N and C clear

    let mut m = M::new(&[0x19]); // ADD HL,DE
    m.cpu.regs.hl = 0xFFFF;
    m.cpu.regs.de = 0x0001;
    m.cpu.regs.set_f(0);
    m.step();
    assert_eq!(m.cpu.regs.hl, 0);
    assert_eq!(m.f() & DOC, F_H | F_C);

    let mut m = M::new(&[0x29]); // ADD HL,HL
    m.cpu.regs.hl = 0x4000;
    m.step();
    assert_eq!(m.cpu.regs.hl, 0x8000);
    assert_eq!(m.f() & DOC, 0);

    let mut m = M::new(&[0x39]); // ADD HL,SP
    m.cpu.regs.hl = 1;
    m.cpu.regs.sp = 0x0002;
    m.step();
    assert_eq!(m.cpu.regs.hl, 3);
}

#[test]
fn adc_and_sbc_hl() {
    // ADC HL,DE: 0x7FFF + 0 + 1 = 0x8000 (signed overflow)
    let mut m = M::new(&[0xED, 0x5A]);
    m.cpu.regs.hl = 0x7FFF;
    m.cpu.regs.de = 0;
    m.cpu.regs.set_f(F_C);
    assert_eq!(m.step(), 15);
    assert_eq!(m.cpu.regs.hl, 0x8000);
    assert_eq!(m.f() & DOC, F_S | F_H | F_PV);

    // SBC HL,BC: 0 - 1 = 0xFFFF with borrow
    let mut m = M::new(&[0xED, 0x42]);
    m.cpu.regs.hl = 0;
    m.cpu.regs.bc = 1;
    m.cpu.regs.set_f(0);
    assert_eq!(m.step(), 15);
    assert_eq!(m.cpu.regs.hl, 0xFFFF);
    assert_eq!(m.f() & DOC, F_S | F_H | F_N | F_C);

    // SBC HL,BC: 0x8000 - 1 = 0x7FFF (signed overflow)
    let mut m = M::new(&[0xED, 0x42]);
    m.cpu.regs.hl = 0x8000;
    m.cpu.regs.bc = 1;
    m.cpu.regs.set_f(0);
    m.step();
    assert_eq!(m.cpu.regs.hl, 0x7FFF);
    assert_eq!(m.f() & DOC, F_H | F_PV | F_N);

    // SBC HL,HL: result depends only on the carry
    let mut m = M::new(&[0xED, 0x62]);
    m.cpu.regs.hl = 0x1234;
    m.cpu.regs.set_f(0);
    m.step();
    assert_eq!(m.cpu.regs.hl, 0);
    assert_eq!(m.f() & DOC, F_Z | F_N);
    let mut m = M::new(&[0xED, 0x62]);
    m.cpu.regs.hl = 0x1234;
    m.cpu.regs.set_f(F_C);
    m.step();
    assert_eq!(m.cpu.regs.hl, 0xFFFF);
}

#[test]
fn inc_dec_16_bit_do_not_touch_flags() {
    let mut m = M::new(&[0x03, 0x1B, 0x23, 0x33]);
    m.cpu.regs.bc = 0xFFFF;
    m.cpu.regs.de = 0x0000;
    m.cpu.regs.hl = 0x00FF;
    m.cpu.regs.sp = 0x1234;
    m.cpu.regs.set_f(0xFF);
    assert_eq!(m.step(), 6);
    assert_eq!(m.cpu.regs.bc, 0);
    m.step();
    assert_eq!(m.cpu.regs.de, 0xFFFF);
    m.step();
    assert_eq!(m.cpu.regs.hl, 0x0100);
    m.step();
    assert_eq!(m.cpu.regs.sp, 0x1235);
    assert_eq!(m.f(), 0xFF);
}

// --------------------------------------------------------- rotates and CB

#[test]
fn accumulator_rotates() {
    let mut m = M::new(&[0x07]); // RLCA
    m.cpu.regs.set_a(0x85);
    m.cpu.regs.set_f(F_S | F_Z | F_PV | F_H | F_N);
    assert_eq!(m.step(), 4);
    assert_eq!(m.a(), 0x0B);
    assert_eq!(m.f() & DOC, F_S | F_Z | F_PV | F_C);

    let mut m = M::new(&[0x0F]); // RRCA
    m.cpu.regs.set_a(0x01);
    m.step();
    assert_eq!(m.a(), 0x80);
    assert_eq!(m.f() & DOC, F_C);

    let mut m = M::new(&[0x17]); // RLA, carry in
    m.cpu.regs.set_a(0x80);
    m.cpu.regs.set_f(F_C);
    m.step();
    assert_eq!(m.a(), 0x01);
    assert_eq!(m.f() & DOC, F_C);

    let mut m = M::new(&[0x1F]); // RRA, carry in
    m.cpu.regs.set_a(0x01);
    m.cpu.regs.set_f(F_C);
    m.step();
    assert_eq!(m.a(), 0x80);
    assert_eq!(m.f() & DOC, F_C);

    let mut m = M::new(&[0x1F]); // RRA, no carry in
    m.cpu.regs.set_a(0x02);
    m.step();
    assert_eq!(m.a(), 0x01);
    assert_eq!(m.f() & DOC, 0);
}

fn cb_reference(op: u8, v: u8, carry: bool) -> (u8, u8) {
    let x = op >> 6;
    let y = (op >> 3) & 7;
    match x {
        0 => {
            let (r, c) = match y {
                0 => (v.rotate_left(1), v & 0x80 != 0),
                1 => (v.rotate_right(1), v & 1 != 0),
                2 => ((v << 1) | carry as u8, v & 0x80 != 0),
                3 => ((v >> 1) | ((carry as u8) << 7), v & 1 != 0),
                4 => (v << 1, v & 0x80 != 0),
                5 => (((v as i8) >> 1) as u8, v & 1 != 0),
                6 => ((v << 1) | 1, v & 0x80 != 0),
                _ => (v >> 1, v & 1 != 0),
            };
            (r, flag_byte(r & 0x80 != 0, r == 0, r, false, r, parity_even(r), false, c))
        }
        1 => {
            let set = v & (1 << y) != 0;
            let f = flag_byte(y == 7 && set, !set, v, true, v, !set, false, carry);
            (v, f)
        }
        2 => (v & !(1 << y), 0xFF), // flags unchanged: checked separately
        _ => (v | (1 << y), 0xFF),
    }
}

#[test]
fn cb_register_operations_match_reference_for_all_inputs() {
    let mut m = M::new(&[0xCB, 0x00]);
    // All 256 CB opcodes with register B (z = 0 -> opcodes where op & 7 == 0)
    for op in (0..=255u16).filter(|o| o & 7 == 0) {
        let op = op as u8;
        for v in 0..=255u16 {
            for carry in [false, true] {
                let v = v as u8;
                m.sys.mem[1] = op;
                m.cpu.regs.pc = 0;
                m.cpu.regs.bc = (v as u16) << 8;
                m.cpu.regs.af = if carry { F_C as u16 } else { 0 };
                assert_eq!(m.step(), 8);
                let (r, f) = cb_reference(op, v, carry);
                assert_eq!(m.b(), r, "CB {:02X} on {:02X}", op, v);
                if f != 0xFF {
                    assert_eq!(m.f(), f, "flags CB {:02X} on {:02X} carry {}", op, v, carry);
                } else {
                    assert_eq!(m.f(), if carry { F_C } else { 0 }, "RES/SET must not change flags");
                }
            }
        }
    }
}

#[test]
fn cb_works_on_every_register() {
    // SET 0,r for r = B C D E H L (HL) A
    for z in 0..8u8 {
        let mut m = M::new(&[0xCB, 0xC0 | z]);
        m.cpu.regs.bc = 0;
        m.cpu.regs.de = 0;
        m.cpu.regs.hl = 0x4000;
        m.cpu.regs.set_a(0);
        let t = m.step();
        assert_eq!(t, if z == 6 { 15 } else { 8 });
        let got = match z {
            0 => m.b(),
            1 => m.cpu.regs.bc as u8,
            2 => (m.cpu.regs.de >> 8) as u8,
            3 => m.cpu.regs.de as u8,
            4 => (m.cpu.regs.hl >> 8) as u8,
            5 => m.cpu.regs.hl as u8,
            6 => m.mem(0x4000),
            _ => m.a(),
        };
        // H and L are changed by the test itself, so only check bit 0 is set
        assert_eq!(got & 1, 1, "register index {}", z);
    }
}

#[test]
fn cb_memory_timing_and_bit_preserves_carry() {
    let mut m = M::new(&[0xCB, 0x46, 0xCB, 0x86, 0xCB, 0xC6]); // BIT 0,(HL) / RES 0,(HL) / SET 0,(HL)
    m.cpu.regs.hl = 0x4000;
    m.set_mem(0x4000, 0x01);
    m.cpu.regs.set_f(F_C);
    assert_eq!(m.step(), 12);
    assert_eq!(m.f() & DOC, F_H | F_C); // bit set: Z clear, carry kept
    assert_eq!(m.step(), 15);
    assert_eq!(m.mem(0x4000), 0x00);
    assert_eq!(m.step(), 15);
    assert_eq!(m.mem(0x4000), 0x01);
}

#[test]
fn srl_h_regression() {
    // CB 3C was decoded as BIT instead of SRL H, which hung the ROM key scan
    let mut m = M::new(&[0xCB, 0x3C]);
    m.cpu.regs.hl = 0x0300;
    m.step();
    assert_eq!(m.cpu.regs.hl, 0x0100);
    assert_ne!(m.f() & F_C, 0);
    let mut m = M::new(&[0xCB, 0x3C]);
    m.cpu.regs.hl = 0x0200;
    m.step();
    assert_eq!(m.cpu.regs.hl, 0x0100);
    assert_eq!(m.f() & F_C, 0);
}

#[test]
fn sll_undocumented_sets_bit_zero() {
    let mut m = M::new(&[0xCB, 0x30]);
    m.cpu.regs.bc = 0x8000;
    m.step();
    assert_eq!(m.b(), 0x01);
    assert_ne!(m.f() & F_C, 0);
}

#[test]
fn bit_7_sets_sign_only_when_the_bit_is_set() {
    let mut m = M::new(&[0xCB, 0x78]); // BIT 7,B
    m.cpu.regs.bc = 0x8000;
    m.step();
    assert_eq!(m.f() & DOC, F_S | F_H);
    let mut m = M::new(&[0xCB, 0x78]);
    m.cpu.regs.bc = 0x0000;
    m.step();
    assert_eq!(m.f() & DOC, F_Z | F_PV | F_H);
}

// --------------------------------------------------------------------- IX/IY

#[test]
fn ix_loads_and_displacements() {
    let mut m = M::new(&[
        0xDD, 0x21, 0x00, 0x40, // LD IX,4000
        0xDD, 0x7E, 0x05, // LD A,(IX+5)
        0xDD, 0x46, 0xFF, // LD B,(IX-1)
        0xDD, 0x36, 0x02, 0x42, // LD (IX+2),42
        0xDD, 0x77, 0x03, // LD (IX+3),A
    ]);
    m.set_mem(0x4005, 0x77);
    m.set_mem(0x3FFF, 0x66);
    assert_eq!(m.step(), 14);
    assert_eq!(m.cpu.regs.ix, 0x4000);
    assert_eq!(m.step(), 19);
    assert_eq!(m.a(), 0x77);
    assert_eq!(m.step(), 19);
    assert_eq!(m.b(), 0x66);
    assert_eq!(m.step(), 19);
    assert_eq!(m.mem(0x4002), 0x42);
    assert_eq!(m.step(), 19);
    assert_eq!(m.mem(0x4003), 0x77);
}

#[test]
fn iy_uses_the_fd_prefix() {
    let mut m = M::new(&[0xFD, 0x21, 0x00, 0x50, 0xFD, 0x7E, 0x01]);
    m.set_mem(0x5001, 0x5A);
    m.run(2);
    assert_eq!(m.cpu.regs.iy, 0x5000);
    assert_eq!(m.a(), 0x5A);
    assert_eq!(m.cpu.regs.ix, 0);
}

#[test]
fn ix_arithmetic_and_stack() {
    let mut m = M::new(&[0xDD, 0x34, 0x01, 0xDD, 0x09, 0xDD, 0xE5, 0xDD, 0xE1, 0xDD, 0xF9, 0xDD, 0xE9]);
    m.cpu.regs.ix = 0x4000;
    m.set_mem(0x4001, 0x0F);
    assert_eq!(m.step(), 23); // INC (IX+1)
    assert_eq!(m.mem(0x4001), 0x10);
    m.cpu.regs.bc = 0x0100;
    assert_eq!(m.step(), 15); // ADD IX,BC
    assert_eq!(m.cpu.regs.ix, 0x4100);
    assert_eq!(m.step(), 15); // PUSH IX
    assert_eq!((m.mem(0xEFFE), m.mem(0xEFFF)), (0x00, 0x41));
    m.cpu.regs.ix = 0;
    assert_eq!(m.step(), 14); // POP IX
    assert_eq!(m.cpu.regs.ix, 0x4100);
    assert_eq!(m.step(), 10); // LD SP,IX
    assert_eq!(m.cpu.regs.sp, 0x4100);
    assert_eq!(m.step(), 8); // JP (IX)
    assert_eq!(m.cpu.regs.pc, 0x4100);
}

#[test]
fn ix_absolute_loads() {
    let mut m = M::new(&[0xDD, 0x2A, 0x00, 0x40, 0xDD, 0x22, 0x10, 0x40]);
    m.set_mem(0x4000, 0x78);
    m.set_mem(0x4001, 0x56);
    assert_eq!(m.step(), 20);
    assert_eq!(m.cpu.regs.ix, 0x5678);
    assert_eq!(m.step(), 20);
    assert_eq!((m.mem(0x4010), m.mem(0x4011)), (0x78, 0x56));
}

#[test]
fn ixh_ixl_undocumented_registers() {
    let mut m = M::new(&[0xDD, 0x44, 0xDD, 0x4D, 0xDD, 0x26, 0x99, 0xDD, 0x84]);
    m.cpu.regs.ix = 0x1234;
    m.step(); // LD B,IXH
    assert_eq!(m.b(), 0x12);
    m.step(); // LD C,IXL
    assert_eq!(m.cpu.regs.bc & 0xFF, 0x34);
    m.step(); // LD IXH,99
    assert_eq!(m.cpu.regs.ix, 0x9934);
    m.cpu.regs.set_a(0x01);
    m.step(); // ADD A,IXH
    assert_eq!(m.a(), 0x9A);
}

#[test]
fn ld_h_from_ix_displacement_loads_the_real_h() {
    let mut m = M::new(&[0xDD, 0x66, 0x01]); // LD H,(IX+1)
    m.cpu.regs.ix = 0x4000;
    m.set_mem(0x4001, 0xAB);
    m.step();
    assert_eq!(m.cpu.regs.hl, 0xAB00);
    assert_eq!(m.cpu.regs.ix, 0x4000);
}

#[test]
fn ex_sp_ix() {
    let mut m = M::new(&[0xDD, 0xE3]);
    m.cpu.regs.ix = 0x1111;
    m.set_mem(0xF000, 0x22);
    m.set_mem(0xF001, 0x33);
    assert_eq!(m.step(), 23);
    assert_eq!(m.cpu.regs.ix, 0x3322);
    assert_eq!((m.mem(0xF000), m.mem(0xF001)), (0x11, 0x11));
}

#[test]
fn indexed_cb_operations() {
    // RLC (IX+1) / BIT 0,(IX+1) / SET 7,(IX+1) / RLC (IX+1),B (undocumented copy)
    let mut m = M::new(&[
        0xDD, 0xCB, 0x01, 0x06, 0xDD, 0xCB, 0x01, 0x46, 0xDD, 0xCB, 0x01, 0xFE, 0xDD, 0xCB, 0x01, 0x00,
    ]);
    m.cpu.regs.ix = 0x4000;
    m.set_mem(0x4001, 0x81);
    assert_eq!(m.step(), 23);
    assert_eq!(m.mem(0x4001), 0x03);
    assert_ne!(m.f() & F_C, 0);
    assert_eq!(m.step(), 20);
    assert_eq!(m.f() & F_Z, 0); // bit 0 is set
    assert_eq!(m.step(), 23);
    assert_eq!(m.mem(0x4001), 0x83);
    assert_eq!(m.step(), 23);
    assert_eq!(m.mem(0x4001), 0x07);
    assert_eq!(m.b(), 0x07);
}

#[test]
fn double_prefix_uses_the_last_one() {
    let mut m = M::new(&[0xDD, 0xFD, 0x21, 0x34, 0x12]); // DD FD LD IY,nn
    m.step();
    assert_eq!(m.cpu.regs.iy, 0x1234);
    assert_eq!(m.cpu.regs.ix, 0);
}

// ------------------------------------------------------------------------ ED

#[test]
fn ed_16_bit_loads() {
    let mut m = M::new(&[
        0xED, 0x43, 0x00, 0x40, // LD (4000),BC
        0xED, 0x53, 0x02, 0x40, // LD (4002),DE
        0xED, 0x73, 0x04, 0x40, // LD (4004),SP
        0xED, 0x4B, 0x10, 0x40, // LD BC,(4010)
        0xED, 0x5B, 0x12, 0x40, // LD DE,(4012)
        0xED, 0x7B, 0x14, 0x40, // LD SP,(4014)
        0xED, 0x63, 0x06, 0x40, // LD (4006),HL (ED form)
        0xED, 0x6B, 0x16, 0x40, // LD HL,(4016)
    ]);
    m.cpu.regs.bc = 0x1234;
    m.cpu.regs.de = 0x5678;
    m.cpu.regs.hl = 0x9ABC;
    for (addr, v) in [(0x4010u16, 0x1111u16), (0x4012, 0x2222), (0x4014, 0x3333), (0x4016, 0x4444)] {
        m.set_mem(addr, v as u8);
        m.set_mem(addr + 1, (v >> 8) as u8);
    }
    for _ in 0..8 {
        assert_eq!(m.step(), 20);
    }
    assert_eq!((m.mem(0x4000), m.mem(0x4001)), (0x34, 0x12));
    assert_eq!((m.mem(0x4002), m.mem(0x4003)), (0x78, 0x56));
    assert_eq!((m.mem(0x4004), m.mem(0x4005)), (0x00, 0xF0)); // SP was 0xF000
    assert_eq!((m.mem(0x4006), m.mem(0x4007)), (0xBC, 0x9A));
    assert_eq!(m.cpu.regs.bc, 0x1111);
    assert_eq!(m.cpu.regs.de, 0x2222);
    assert_eq!(m.cpu.regs.sp, 0x3333);
    assert_eq!(m.cpu.regs.hl, 0x4444);
}

#[test]
fn interrupt_mode_instructions() {
    let mut m = M::new(&[0xED, 0x46, 0xED, 0x56, 0xED, 0x5E]);
    assert_eq!(m.step(), 8);
    assert_eq!(m.cpu.regs.im, 0);
    m.step();
    assert_eq!(m.cpu.regs.im, 1);
    m.step();
    assert_eq!(m.cpu.regs.im, 2);
}

#[test]
fn ld_i_a_and_ld_a_i() {
    let mut m = M::new(&[0xED, 0x47, 0xAF, 0xED, 0x57]); // LD I,A / XOR A / LD A,I
    m.cpu.regs.set_a(0x80);
    m.cpu.regs.iff2 = true;
    assert_eq!(m.step(), 9);
    assert_eq!(m.cpu.regs.i, 0x80);
    m.step();
    assert_eq!(m.step(), 9);
    assert_eq!(m.a(), 0x80);
    assert_eq!(m.f() & DOC, F_S | F_PV); // PV follows IFF2
}

#[test]
fn ld_a_r_and_r_counter() {
    let mut m = M::new(&[0x00, 0x00, 0xDD, 0x23, 0xED, 0x5F]);
    m.step();
    m.step();
    assert_eq!(m.cpu.regs.r, 2);
    m.step(); // DD 23 = two opcode fetches
    assert_eq!(m.cpu.regs.r, 4);
    m.step(); // LD A,R (two fetches, value read after both)
    assert_eq!(m.a(), 6);
    // Bit 7 of R is preserved when it counts
    let mut m = M::new(&[0x00]);
    m.cpu.regs.r = 0xFF;
    m.step();
    assert_eq!(m.cpu.regs.r, 0x80);
}

#[test]
fn rrd_and_rld() {
    let mut m = M::new(&[0xED, 0x67, 0xED, 0x6F]);
    m.cpu.regs.hl = 0x4000;
    m.set_mem(0x4000, 0x20);
    m.cpu.regs.set_a(0x84);
    assert_eq!(m.step(), 18); // RRD
    assert_eq!(m.a(), 0x80);
    assert_eq!(m.mem(0x4000), 0x42);

    let mut m = M::new(&[0xED, 0x6F]);
    m.cpu.regs.hl = 0x4000;
    m.set_mem(0x4000, 0x31);
    m.cpu.regs.set_a(0x7A);
    assert_eq!(m.step(), 18); // RLD
    assert_eq!(m.a(), 0x73);
    assert_eq!(m.mem(0x4000), 0x1A);
}

#[test]
fn ldir_copies_a_block() {
    let mut m = M::new(&[0xED, 0xB0]);
    m.cpu.regs.hl = 0x4000;
    m.cpu.regs.de = 0x5000;
    m.cpu.regs.bc = 3;
    for i in 0..3 {
        m.set_mem(0x4000 + i, 0x10 + i as u8);
    }
    assert_eq!(m.step(), 21);
    assert_eq!(m.cpu.regs.pc, 0); // repeats
    assert_eq!(m.step(), 21);
    assert_eq!(m.step(), 16);
    assert_eq!(m.cpu.regs.pc, 2);
    assert_eq!(m.cpu.regs.bc, 0);
    assert_eq!(m.cpu.regs.hl, 0x4003);
    assert_eq!(m.cpu.regs.de, 0x5003);
    assert_eq!((m.mem(0x5000), m.mem(0x5001), m.mem(0x5002)), (0x10, 0x11, 0x12));
    assert_eq!(m.f() & F_PV, 0);
}

#[test]
fn ldi_sets_pv_while_bc_is_nonzero() {
    let mut m = M::new(&[0xED, 0xA0]);
    m.cpu.regs.hl = 0x4000;
    m.cpu.regs.de = 0x5000;
    m.cpu.regs.bc = 2;
    m.set_mem(0x4000, 0xAA);
    assert_eq!(m.step(), 16);
    assert_ne!(m.f() & F_PV, 0);
    assert_eq!(m.cpu.regs.bc, 1);
    assert_eq!(m.cpu.regs.pc, 2); // LDI does not repeat
}

#[test]
fn lddr_copies_backwards() {
    let mut m = M::new(&[0xED, 0xB8]);
    m.cpu.regs.hl = 0x4002;
    m.cpu.regs.de = 0x5002;
    m.cpu.regs.bc = 3;
    for i in 0..3 {
        m.set_mem(0x4000 + i, 0x20 + i as u8);
    }
    m.run(3);
    assert_eq!((m.mem(0x5000), m.mem(0x5001), m.mem(0x5002)), (0x20, 0x21, 0x22));
    assert_eq!(m.cpu.regs.hl, 0x3FFF);
    assert_eq!(m.cpu.regs.bc, 0);
}

#[test]
fn cpir_finds_a_byte() {
    let mut m = M::new(&[0xED, 0xB1]);
    m.cpu.regs.hl = 0x4000;
    m.cpu.regs.bc = 10;
    m.cpu.regs.set_a(0x42);
    m.set_mem(0x4002, 0x42);
    m.run(3);
    assert_eq!(m.cpu.regs.pc, 2);
    assert_eq!(m.cpu.regs.hl, 0x4003);
    assert_eq!(m.cpu.regs.bc, 7);
    assert_ne!(m.f() & F_Z, 0);
    assert_ne!(m.f() & F_PV, 0); // BC is not zero
    assert_ne!(m.f() & F_N, 0);
}

#[test]
fn cpi_does_not_change_carry() {
    let mut m = M::new(&[0xED, 0xA1]);
    m.cpu.regs.hl = 0x4000;
    m.cpu.regs.bc = 1;
    m.cpu.regs.set_a(0x10);
    m.set_mem(0x4000, 0x20);
    m.cpu.regs.set_f(F_C);
    m.step();
    assert_ne!(m.f() & F_C, 0);
    assert_eq!(m.f() & F_Z, 0);
    assert_eq!(m.f() & F_PV, 0); // BC reached zero
}

#[test]
fn otir_writes_a_block_to_a_port() {
    let mut m = M::new(&[0xED, 0xB3]);
    m.cpu.regs.hl = 0x4000;
    m.cpu.regs.bc = 0x03FE;
    for i in 0..3 {
        m.set_mem(0x4000 + i, 1 + i as u8);
    }
    m.run(3);
    // B is decremented before it is placed on the address bus
    assert_eq!(m.sys.outs, vec![(0x02FE, 1), (0x01FE, 2), (0x00FE, 3)]);
    assert_eq!(m.b(), 0);
    assert_ne!(m.f() & F_Z, 0);
    assert_eq!(m.cpu.regs.pc, 2);
}

#[test]
fn inir_reads_a_block_from_a_port() {
    let mut m = M::new(&[0xED, 0xB2]);
    m.cpu.regs.hl = 0x4000;
    m.cpu.regs.bc = 0x02FE;
    m.sys.in_value = 0x55;
    m.run(2);
    // IN uses B before it is decremented
    assert_eq!(m.sys.ins, vec![0x02FE, 0x01FE]);
    assert_eq!((m.mem(0x4000), m.mem(0x4001)), (0x55, 0x55));
    assert_eq!(m.cpu.regs.hl, 0x4002);
    assert_eq!(m.b(), 0);
}

// ------------------------------------------------------------------------ IO

#[test]
fn in_and_out_with_immediate_port_use_a_as_the_high_byte() {
    let mut m = M::new(&[0xD3, 0xFE, 0xDB, 0xFE]);
    m.cpu.regs.set_a(0x12);
    m.sys.in_value = 0xAB;
    assert_eq!(m.step(), 11);
    assert_eq!(m.sys.outs, vec![(0x12FE, 0x12)]);
    assert_eq!(m.step(), 11);
    assert_eq!(m.sys.ins, vec![0x12FE]);
    assert_eq!(m.a(), 0xAB);
}

#[test]
fn in_and_out_through_c() {
    let mut m = M::new(&[0xED, 0x78, 0xED, 0x41, 0xED, 0x70, 0xED, 0x71]);
    m.cpu.regs.bc = 0x7FFE;
    m.sys.in_value = 0x00;
    m.cpu.regs.set_f(F_C);
    assert_eq!(m.step(), 12); // IN A,(C)
    assert_eq!(m.sys.ins, vec![0x7FFE]);
    assert_eq!(m.a(), 0x00);
    assert_eq!(m.f() & DOC, F_Z | F_PV | F_C); // zero, even parity, carry kept
    m.cpu.regs.bc = 0x7F10;
    assert_eq!(m.step(), 12); // OUT (C),B
    assert_eq!(m.sys.outs, vec![(0x7F10, 0x7F)]);
    m.sys.in_value = 0x80;
    m.cpu.regs.set_a(0x55);
    assert_eq!(m.step(), 12); // IN F,(C): only flags change
    assert_eq!(m.a(), 0x55);
    assert_ne!(m.f() & F_S, 0);
    assert_eq!(m.step(), 12); // OUT (C),0
    assert_eq!(m.sys.outs.last(), Some(&(0x7F10, 0)));
}

#[test]
fn in_r_c_sets_the_target_register() {
    let mut m = M::new(&[0xED, 0x40, 0xED, 0x68]); // IN B,(C) / IN L,(C)
    m.cpu.regs.bc = 0x00FE;
    m.sys.in_value = 0x21;
    m.step();
    assert_eq!(m.b(), 0x21);
    m.step();
    assert_eq!(m.cpu.regs.hl & 0xFF, 0x21);
}

// ----------------------------------------------------------------- interrupts

#[test]
fn im1_interrupt_pushes_pc_and_jumps_to_0038() {
    let mut m = M::new(&[0x00]);
    m.cpu.regs.pc = 0x1000;
    m.cpu.regs.iff1 = true;
    m.cpu.regs.iff2 = true;
    m.cpu.regs.im = 1;
    m.cpu.request_interrupt();
    assert_eq!(m.step(), 13);
    assert_eq!(m.cpu.regs.pc, 0x0038);
    assert_eq!(m.cpu.regs.sp, 0xEFFE);
    assert_eq!((m.mem(0xEFFE), m.mem(0xEFFF)), (0x00, 0x10));
    assert!(!m.cpu.regs.iff1);
    assert!(!m.cpu.regs.iff2);
    assert!(!m.cpu.interrupt_pending);
}

#[test]
fn interrupt_is_ignored_while_disabled_and_stays_pending() {
    let mut m = M::new(&[0x00, 0x00]);
    m.cpu.regs.iff1 = false;
    m.cpu.request_interrupt();
    assert_eq!(m.step(), 4);
    assert_eq!(m.cpu.regs.pc, 1);
    assert!(m.cpu.interrupt_pending);
}

#[test]
fn ei_enables_interrupts_after_the_next_instruction() {
    let mut m = M::new(&[0xFB, 0x00, 0x00]); // EI / NOP / NOP
    m.cpu.regs.im = 1;
    m.cpu.request_interrupt();
    m.step(); // EI
    assert!(m.cpu.regs.iff1);
    assert_eq!(m.cpu.regs.pc, 1);
    m.step(); // NOP runs before the interrupt is taken
    assert_eq!(m.cpu.regs.pc, 2);
    m.step(); // now the interrupt is accepted
    assert_eq!(m.cpu.regs.pc, 0x0038);
    assert_eq!((m.mem(0xEFFE), m.mem(0xEFFF)), (0x02, 0x00));
}

#[test]
fn di_clears_both_flip_flops() {
    let mut m = M::new(&[0xF3]);
    m.cpu.regs.iff1 = true;
    m.cpu.regs.iff2 = true;
    m.step();
    assert!(!m.cpu.regs.iff1 && !m.cpu.regs.iff2);
}

#[test]
fn halt_waits_for_an_interrupt() {
    let mut m = M::new(&[0x76, 0x00]);
    m.cpu.regs.im = 1;
    m.cpu.regs.iff1 = true;
    m.step(); // HALT
    assert!(m.cpu.regs.halt);
    assert_eq!(m.cpu.regs.pc, 1);
    for _ in 0..5 {
        assert_eq!(m.step(), 4);
        assert_eq!(m.cpu.regs.pc, 1);
    }
    m.cpu.request_interrupt();
    assert_eq!(m.step(), 13);
    assert!(!m.cpu.regs.halt);
    assert_eq!(m.cpu.regs.pc, 0x0038);
    // The return address is the instruction after HALT
    assert_eq!((m.mem(0xEFFE), m.mem(0xEFFF)), (0x01, 0x00));
}

#[test]
fn im2_uses_the_vector_table() {
    let mut m = M::new(&[0x00]);
    m.cpu.regs.pc = 0x1000;
    m.cpu.regs.iff1 = true;
    m.cpu.regs.im = 2;
    m.cpu.regs.i = 0x80;
    m.set_mem(0x80FF, 0x00);
    m.set_mem(0x8100, 0x90);
    m.cpu.request_interrupt();
    assert_eq!(m.step(), 19);
    assert_eq!(m.cpu.regs.pc, 0x9000);
}

#[test]
fn reti_and_retn_return_and_restore_iff1() {
    for op in [0x45u8, 0x4D] {
        let mut m = M::new(&[0xED, op]);
        m.cpu.regs.iff1 = false;
        m.cpu.regs.iff2 = true;
        m.set_mem(0xF000, 0x34);
        m.set_mem(0xF001, 0x12);
        assert_eq!(m.step(), 14);
        assert_eq!(m.cpu.regs.pc, 0x1234);
        assert_eq!(m.cpu.regs.sp, 0xF002);
        assert!(m.cpu.regs.iff1);
    }
}

// ------------------------------------------------------------------- timing

#[test]
fn instruction_timings() {
    // (code, expected T-states). HL = 0x4000, IX = 0x4000, SP = 0xF000.
    let table: &[(&[u8], u32)] = &[
        (&[0x00], 4),
        (&[0x3E, 0x05], 7),
        (&[0x36, 0x00], 10),
        (&[0x01, 0x00, 0x00], 10),
        (&[0x09], 11),
        (&[0x23], 6),
        (&[0x34], 11),
        (&[0x04], 4),
        (&[0xC5], 11),
        (&[0xC1], 10),
        (&[0xCD, 0x00, 0x01], 17),
        (&[0xC9], 10),
        (&[0xC3, 0x00, 0x01], 10),
        (&[0x18, 0x00], 12),
        (&[0xE9], 4),
        (&[0xF9], 6),
        (&[0xE3], 19),
        (&[0x3A, 0x00, 0x40], 13),
        (&[0x22, 0x00, 0x40], 16),
        (&[0xC7], 11),
        (&[0xDB, 0xFE], 11),
        (&[0xD3, 0xFE], 11),
        (&[0xCB, 0x00], 8),
        (&[0xCB, 0x06], 15),
        (&[0xCB, 0x46], 12),
        (&[0xCB, 0xC6], 15),
        (&[0xDD, 0x21, 0x00, 0x00], 14),
        (&[0xDD, 0x7E, 0x05], 19),
        (&[0xDD, 0x36, 0x05, 0x00], 19),
        (&[0xDD, 0x34, 0x05], 23),
        (&[0xDD, 0x09], 15),
        (&[0xDD, 0xE5], 15),
        (&[0xDD, 0xCB, 0x05, 0x06], 23),
        (&[0xDD, 0xCB, 0x05, 0x46], 20),
        (&[0xED, 0x44], 8),
        (&[0xED, 0x4A], 15),
        (&[0xED, 0x43, 0x00, 0x40], 20),
        (&[0xED, 0x4B, 0x00, 0x40], 20),
        (&[0xED, 0x57], 9),
        (&[0xED, 0x67], 18),
        (&[0x27], 4),
        (&[0x78], 4),
        (&[0x7E], 7),
        (&[0x70], 7),
        (&[0x86], 7),
        (&[0xC6, 0x01], 7),
        (&[0x08], 4),
        (&[0xD9], 4),
        (&[0xEB], 4),
        (&[0x2F], 4),
    ];
    for (code, expected) in table {
        let mut m = M::new(code);
        m.cpu.regs.hl = 0x4000;
        m.cpu.regs.ix = 0x4000;
        m.cpu.regs.sp = 0xF000;
        m.cpu.regs.bc = 0x4200;
        m.cpu.regs.de = 0x4100;
        assert_eq!(m.step(), *expected, "timing of {:02X?}", code);
    }
}

#[test]
fn a_whole_frame_of_nops_takes_69888_t_states() {
    let mut m = M::new(&[]);
    let start = m.cpu.t_states;
    for _ in 0..(69888 / 4) {
        m.step();
        if m.cpu.regs.pc == 0xFFFF {
            break;
        }
    }
    assert_eq!(m.cpu.t_states - start, 69888);
}

// ---------------------------------------------------------------- integration

#[test]
fn small_program_sums_numbers_with_a_loop() {
    // Sum 1..=10 into A:  LD B,10 / XOR A / loop: ADD A,B / DJNZ loop / HALT
    let mut m = M::new(&[0x06, 0x0A, 0xAF, 0x80, 0x10, 0xFD, 0x76]);
    for _ in 0..100 {
        if m.cpu.regs.halt {
            break;
        }
        m.step();
    }
    assert!(m.cpu.regs.halt);
    assert_eq!(m.a(), 55);
}

#[test]
fn small_program_with_subroutine_and_stack() {
    // CALL double / CALL double / HALT   with double: ADD A,A / RET
    let mut m = M::new(&[0xCD, 0x10, 0x00, 0xCD, 0x10, 0x00, 0x76]);
    m.set_mem(0x10, 0x87);
    m.set_mem(0x11, 0xC9);
    m.cpu.regs.set_a(3);
    for _ in 0..100 {
        if m.cpu.regs.halt {
            break;
        }
        m.step();
    }
    assert_eq!(m.a(), 12);
    assert_eq!(m.cpu.regs.sp, 0xF000);
}
