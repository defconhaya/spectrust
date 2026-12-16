//! Z80 Disassembler for debugging

use std::env;
use std::fs;

#[derive(Debug, Clone)]
struct Instruction {
    bytes: Vec<u8>,
    mnemonic: String,
    operands: String,
    length: usize,
}

struct Disassembler {
    data: Vec<u8>,
    pc: usize,
}

impl Disassembler {
    fn new(data: Vec<u8>) -> Self {
        Self { data, pc: 0 }
    }
    
    fn read_byte(&mut self) -> Option<u8> {
        if self.pc >= self.data.len() {
            return None;
        }
        let b = self.data[self.pc];
        self.pc += 1;
        Some(b)
    }
    
    fn read_word(&mut self) -> Option<u16> {
        let lo = self.read_byte()?;
        let hi = self.read_byte()?;
        Some(u16::from_le_bytes([lo, hi]))
    }
    
    fn disassemble_one(&mut self) -> Option<Instruction> {
        let start_pc = self.pc;
        let opcode = self.read_byte()?;
        
        // Main instruction table (unprefixed)
        let instr = self.decode_unprefixed(opcode);
        
        let length = self.pc - start_pc;
        Some(Instruction {
            bytes: self.data[start_pc..self.pc].to_vec(),
            mnemonic: instr.0,
            operands: instr.1,
            length,
        })
    }
    
    fn decode_unprefixed(&mut self, op: u8) -> (String, String) {
        match op {
            0x00 => ("NOP".into(), "".into()),
            0x01 => ("LD".into(), format!("BC,${:04X}", self.read_word().unwrap())),
            0x02 => ("LD".into(), "(BC),A".into()),
            0x03 => ("INC".into(), "BC".into()),
            0x04 => ("INC".into(), "B".into()),
            0x05 => ("DEC".into(), "B".into()),
            0x06 => ("LD".into(), format!("B,${:02X}", self.read_byte().unwrap())),
            0x07 => ("RLCA".into(), "".into()),
            0x08 => ("EX".into(), "AF,AF'".into()),
            0x09 => ("ADD".into(), "HL,BC".into()),
            0x0A => ("LD".into(), "A,(BC)".into()),
            0x0B => ("DEC".into(), "BC".into()),
            0x0C => ("INC".into(), "C".into()),
            0x0D => ("DEC".into(), "C".into()),
            0x0E => ("LD".into(), format!("C,${:02X}", self.read_byte().unwrap())),
            0x0F => ("RRCA".into(), "".into()),
            
            0x10 => ("DJNZ".into(), format!("${:04X}", self.pc as i32 + self.read_byte().unwrap() as i8 as i32)),
            0x11 => ("LD".into(), format!("DE,${:04X}", self.read_word().unwrap())),
            0x12 => ("LD".into(), "(DE),A".into()),
            0x13 => ("INC".into(), "DE".into()),
            0x14 => ("INC".into(), "D".into()),
            0x15 => ("DEC".into(), "D".into()),
            0x16 => ("LD".into(), format!("D,${:02X}", self.read_byte().unwrap())),
            0x17 => ("RLA".into(), "".into()),
            0x18 => ("JR".into(), format!("${:04X}", self.pc as i32 + self.read_byte().unwrap() as i8 as i32)),
            0x19 => ("ADD".into(), "HL,DE".into()),
            0x1A => ("LD".into(), "A,(DE)".into()),
            0x1B => ("DEC".into(), "DE".into()),
            0x1C => ("INC".into(), "E".into()),
            0x1D => ("DEC".into(), "E".into()),
            0x1E => ("LD".into(), format!("E,${:02X}", self.read_byte().unwrap())),
            0x1F => ("RRA".into(), "".into()),
            
            0x20 => ("JR NZ".into(), format!("${:04X}", self.pc as i32 + self.read_byte().unwrap() as i8 as i32)),
            0x21 => ("LD".into(), format!("HL,${:04X}", self.read_word().unwrap())),
            0x22 => ("LD".into(), format!("(${:04X}),HL", self.read_word().unwrap())),
            0x23 => ("INC".into(), "HL".into()),
            0x24 => ("INC".into(), "H".into()),
            0x25 => ("DEC".into(), "H".into()),
            0x26 => ("LD".into(), format!("H,${:02X}", self.read_byte().unwrap())),
            0x27 => ("DAA".into(), "".into()),
            0x28 => ("JR Z".into(), format!("${:04X}", self.pc as i32 + self.read_byte().unwrap() as i8 as i32)),
            0x29 => ("ADD".into(), "HL,HL".into()),
            0x2A => ("LD".into(), format!("HL,(${:04X})", self.read_word().unwrap())),
            0x2B => ("DEC".into(), "HL".into()),
            0x2C => ("INC".into(), "L".into()),
            0x2D => ("DEC".into(), "L".into()),
            0x2E => ("LD".into(), format!("L,${:02X}", self.read_byte().unwrap())),
            0x2F => ("CPL".into(), "".into()),
            
            0x30 => ("JR NC".into(), format!("${:04X}", self.pc as i32 + self.read_byte().unwrap() as i8 as i32)),
            0x31 => ("LD".into(), format!("SP,${:04X}", self.read_word().unwrap())),
            0x32 => ("LD".into(), format!("(${:04X}),A", self.read_word().unwrap())),
            0x33 => ("INC".into(), "SP".into()),
            0x34 => ("INC".into(), "(HL)".into()),
            0x35 => ("DEC".into(), "(HL)".into()),
            0x36 => ("LD".into(), format!("(HL),${:02X}", self.read_byte().unwrap())),
            0x37 => ("SCF".into(), "".into()),
            0x38 => ("JR C".into(), format!("${:04X}", self.pc as i32 + self.read_byte().unwrap() as i8 as i32)),
            0x39 => ("ADD".into(), "HL,SP".into()),
            0x3A => ("LD".into(), format!("A,(${:04X})", self.read_word().unwrap())),
            0x3B => ("DEC".into(), "SP".into()),
            0x3C => ("INC".into(), "A".into()),
            0x3D => ("DEC".into(), "A".into()),
            0x3E => ("LD".into(), format!("A,${:02X}", self.read_byte().unwrap())),
            0x3F => ("CCF".into(), "".into()),
            
            // 0x40-0x7F: LD r,r'
            0x40..=0x7F => {
                let dst = (op >> 3) & 7;
                let src = op & 7;
                if dst == 6 && src == 6 {
                    ("HALT".into(), "".into())
                } else {
                    let dst_name = reg8_name(dst);
                    let src_name = reg8_name(src);
                    ("LD".into(), format!("{},{}", dst_name, src_name))
                }
            }
            
            // 0x80-0xBF: ALU operations
            0x80..=0x87 => ("ADD".into(), format!("A,{}", reg8_name(op & 7))),
            0x88..=0x8F => ("ADC".into(), format!("A,{}", reg8_name(op & 7))),
            0x90..=0x97 => ("SUB".into(), format!("{}", reg8_name(op & 7))),
            0x98..=0x9F => ("SBC".into(), format!("A,{}", reg8_name(op & 7))),
            0xA0..=0xA7 => ("AND".into(), format!("{}", reg8_name(op & 7))),
            0xA8..=0xAF => ("XOR".into(), format!("{}", reg8_name(op & 7))),
            0xB0..=0xB7 => ("OR".into(), format!("{}", reg8_name(op & 7))),
            0xB8..=0xBF => ("CP".into(), format!("{}", reg8_name(op & 7))),
            
            // 0xC0-0xFF: Control flow and misc
            0xC0 => ("RET NZ".into(), "".into()),
            0xC1 => ("POP".into(), "BC".into()),
            0xC2 => ("JP NZ".into(), format!("${:04X}", self.read_word().unwrap())),
            0xC3 => ("JP".into(), format!("${:04X}", self.read_word().unwrap())),
            0xC4 => ("CALL NZ".into(), format!("${:04X}", self.read_word().unwrap())),
            0xC5 => ("PUSH".into(), "BC".into()),
            0xC6 => ("ADD".into(), format!("A,${:02X}", self.read_byte().unwrap())),
            0xC7 => ("RST".into(), "00H".into()),
            0xC8 => ("RET Z".into(), "".into()),
            0xC9 => ("RET".into(), "".into()),
            0xCA => ("JP Z".into(), format!("${:04X}", self.read_word().unwrap())),
            0xCB => return self.decode_cb(),
            0xCC => ("CALL Z".into(), format!("${:04X}", self.read_word().unwrap())),
            0xCD => ("CALL".into(), format!("${:04X}", self.read_word().unwrap())),
            0xCE => ("ADC".into(), format!("A,${:02X}", self.read_byte().unwrap())),
            0xCF => ("RST".into(), "08H".into()),
            0xD0 => ("RET NC".into(), "".into()),
            0xD1 => ("POP".into(), "DE".into()),
            0xD2 => ("JP NC".into(), format!("${:04X}", self.read_word().unwrap())),
            0xD3 => ("OUT".into(), format!("(${:02X}),A", self.read_byte().unwrap())),
            0xD4 => ("CALL NC".into(), format!("${:04X}", self.read_word().unwrap())),
            0xD5 => ("PUSH".into(), "DE".into()),
            0xD6 => ("SUB".into(), format!("${:02X}", self.read_byte().unwrap())),
            0xD7 => ("RST".into(), "10H".into()),
            0xD8 => ("RET C".into(), "".into()),
            0xD9 => ("EXX".into(), "".into()),
            0xDA => ("JP C".into(), format!("${:04X}", self.read_word().unwrap())),
            0xDB => ("IN".into(), format!("A,(${:02X})", self.read_byte().unwrap())),
            0xDC => ("CALL C".into(), format!("${:04X}", self.read_word().unwrap())),
            0xDD => return self.decode_dd(),
            0xDE => ("SBC".into(), format!("A,${:02X}", self.read_byte().unwrap())),
            0xDF => ("RST".into(), "18H".into()),
            0xE0 => ("RET PO".into(), "".into()),
            0xE1 => ("POP".into(), "HL".into()),
            0xE2 => ("JP PO".into(), format!("${:04X}", self.read_word().unwrap())),
            0xE3 => ("EX".into(), "(SP),HL".into()),
            0xE4 => ("CALL PO".into(), format!("${:04X}", self.read_word().unwrap())),
            0xE5 => ("PUSH".into(), "HL".into()),
            0xE6 => ("AND".into(), format!("${:02X}", self.read_byte().unwrap())),
            0xE7 => ("RST".into(), "20H".into()),
            0xE8 => ("RET PE".into(), "".into()),
            0xE9 => ("JP".into(), "(HL)".into()),
            0xEA => ("JP PE".into(), format!("${:04X}", self.read_word().unwrap())),
            0xEB => ("EX".into(), "DE,HL".into()),
            0xEC => ("CALL PE".into(), format!("${:04X}", self.read_word().unwrap())),
            0xED => return self.decode_ed(),
            0xEE => ("XOR".into(), format!("${:02X}", self.read_byte().unwrap())),
            0xEF => ("RST".into(), "28H".into()),
            0xF0 => ("RET P".into(), "".into()),
            0xF1 => ("POP".into(), "AF".into()),
            0xF2 => ("JP P".into(), format!("${:04X}", self.read_word().unwrap())),
            0xF3 => ("DI".into(), "".into()),
            0xF4 => ("CALL P".into(), format!("${:04X}", self.read_word().unwrap())),
            0xF5 => ("PUSH".into(), "AF".into()),
            0xF6 => ("OR".into(), format!("${:02X}", self.read_byte().unwrap())),
            0xF7 => ("RST".into(), "30H".into()),
            0xF8 => ("RET M".into(), "".into()),
            0xF9 => ("LD".into(), "SP,HL".into()),
            0xFA => ("JP M".into(), format!("${:04X}", self.read_word().unwrap())),
            0xFB => ("EI".into(), "".into()),
            0xFC => ("CALL M".into(), format!("${:04X}", self.read_word().unwrap())),
            0xFD => return self.decode_fd(),
            0xFE => ("CP".into(), format!("${:02X}", self.read_byte().unwrap())),
            0xFF => ("RST".into(), "38H".into()),
        }
    }
    
    fn decode_cb(&mut self) -> (String, String) {
        let op = self.read_byte().unwrap();
        let bit = (op >> 3) & 7;
        let reg = op & 7;
        let reg_name = if reg == 6 { "(HL)".into() } else { reg8_name(reg) };
        
        match op >> 6 {
            0 => {
                let ops = ["RLC", "RRC", "RL", "RR", "SLA", "SRA", "SLL", "SRL"];
                (ops[bit as usize].into(), reg_name)
            }
            1 => {
                // BIT b, r
                ("BIT".into(), format!("{},{}", bit, reg_name))
            }
            2 => {
                // RES b, r
                ("RES".into(), format!("{},{}", bit, reg_name))
            }
            3 => {
                // SET b, r
                ("SET".into(), format!("{},{}", bit, reg_name))
            }
            _ => unreachable!(),
        }
    }
    
    fn decode_ed(&mut self) -> (String, String) {
        let op = self.read_byte().unwrap();
        match op {
            0x40..=0x4F => {
                let ops = ["IN B,(C)", "OUT (C),B", "SBC HL,BC", "LD (nn),BC",
                           "NEG", "RETN", "IM 0", "LD I,A",
                           "IN C,(C)", "OUT (C),C", "ADC HL,BC", "LD BC,(nn)",
                           "NEG", "RETI", "IM 0", "LD R,A"];
                (ops[(op & 0xF) as usize].into(), "".into())
            }
            0x50..=0x5F => {
                let ops = ["IN D,(C)", "OUT (C),D", "SBC HL,DE", "LD (nn),DE",
                           "NEG", "RETN", "IM 1", "LD A,I",
                           "IN E,(C)", "OUT (C),E", "ADC HL,DE", "LD DE,(nn)",
                           "NEG", "RETI", "IM 2", "LD A,R"];
                (ops[(op & 0xF) as usize].into(), "".into())
            }
            0x60..=0x6F => {
                let ops = ["IN H,(C)", "OUT (C),H", "SBC HL,HL", "LD (nn),HL",
                           "NEG", "RETN", "IM 0", "RRD",
                           "IN L,(C)", "OUT (C),L", "ADC HL,HL", "LD HL,(nn)",
                           "NEG", "RETI", "IM 0", "RLD"];
                (ops[(op & 0xF) as usize].into(), "".into())
            }
            0x70..=0x7F => {
                let ops = ["IN (C)", "OUT (C),0", "SBC HL,SP", "LD (nn),SP",
                           "NEG", "RETN", "IM 1", "NOP",
                           "IN A,(C)", "OUT (C),A", "ADC HL,SP", "LD SP,(nn)",
                           "NEG", "RETI", "IM 2", "NOP"];
                (ops[(op & 0xF) as usize].into(), "".into())
            }
            0xA0..=0xA7 => {
                let ops = ["LDI", "CPI", "INI", "OUTI",
                           "LDD", "CPD", "IND", "OUTD"];
                (ops[(op & 7) as usize].into(), "".into())
            }
            0xB0..=0xB7 => {
                let ops = ["LDIR", "CPIR", "INIR", "OTIR",
                           "LDDR", "CPDR", "INDR", "OTDR"];
                (ops[(op & 7) as usize].into(), "".into())
            }
            _ => ("DB".into(), format!("ED {:02X}", op)),
        }
    }
    
    fn decode_dd(&mut self) -> (String, String) {
        let op = self.read_byte().unwrap();
        match op {
            0x21 => ("LD".into(), format!("IX,${:04X}", self.read_word().unwrap())),
            0x22 => ("LD".into(), format!("(${:04X}),IX", self.read_word().unwrap())),
            0x23 => ("INC".into(), "IX".into()),
            0x2A => ("LD".into(), format!("IX,(${:04X})", self.read_word().unwrap())),
            0x2B => ("DEC".into(), "IX".into()),
            0x34 => ("INC".into(), "(IX+d)".into()), // simplified
            0x35 => ("DEC".into(), "(IX+d)".into()),
            0x36 => ("LD".into(), format!("(IX+d),${:02X}", self.read_byte().unwrap())),
            0xCB => return self.decode_dd_cb(),
            0xE1 => ("POP".into(), "IX".into()),
            0xE3 => ("EX".into(), "(SP),IX".into()),
            0xE5 => ("PUSH".into(), "IX".into()),
            0xE9 => ("JP".into(), "(IX)".into()),
            0xF9 => ("LD".into(), "SP,IX".into()),
            _ => {
                // Many DD instructions mirror HL ops with IX
                if op >= 0x40 && op <= 0x7F {
                    let dst = (op >> 3) & 7;
                    let src = op & 7;
                    let dst_name = if dst == 6 { "IXH".into() } else if dst == 7 { "IXL".into() } else { reg8_name(dst) };
                    let src_name = if src == 6 { "IXH".into() } else if src == 7 { "IXL".into() } else { reg8_name(src) };
                    return ("LD".into(), format!("{},{}", dst_name, src_name));
                }
                ("DB".into(), format!("DD {:02X}", op))
            }
        }
    }
    
    fn decode_dd_cb(&mut self) -> (String, String) {
        let d = self.read_byte().unwrap() as i8; // displacement
        let op = self.read_byte().unwrap();
        let bit = (op >> 3) & 7;
        let reg = op & 7;
        let reg_name = if reg == 6 { "(HL)".into() } else { reg8_name(reg) };
        
        match op >> 6 {
            0 => {
                let ops = ["RLC", "RRC", "RL", "RR", "SLA", "SRA", "SLL", "SRL"];
                let disp_str = if d >= 0 { format!("+{}", d) } else { format!("{}", d) };
                (format!("{} (IX{}),{}", ops[bit as usize], disp_str, reg_name), "".into())
            }
            1 => {
                let disp_str = if d >= 0 { format!("+{}", d) } else { format!("{}", d) };
                ("BIT".into(), format!("{},(IX{})", bit, disp_str))
            }
            2 => {
                let disp_str = if d >= 0 { format!("+{}", d) } else { format!("{}", d) };
                ("RES".into(), format!("{},(IX{})", bit, disp_str))
            }
            3 => {
                let disp_str = if d >= 0 { format!("+{}", d) } else { format!("{}", d) };
                ("SET".into(), format!("{},(IX{})", bit, disp_str))
            }
            _ => unreachable!(),
        }
    }
    
    fn decode_fd(&mut self) -> (String, String) {
        let op = self.read_byte().unwrap();
        match op {
            0x21 => ("LD".into(), format!("IY,${:04X}", self.read_word().unwrap())),
            0x22 => ("LD".into(), format!("(${:04X}),IY", self.read_word().unwrap())),
            0x23 => ("INC".into(), "IY".into()),
            0x2A => ("LD".into(), format!("IY,(${:04X})", self.read_word().unwrap())),
            0x2B => ("DEC".into(), "IY".into()),
            0xCB => return self.decode_fd_cb(),
            0xE1 => ("POP".into(), "IY".into()),
            0xE3 => ("EX".into(), "(SP),IY".into()),
            0xE5 => ("PUSH".into(), "IY".into()),
            0xE9 => ("JP".into(), "(IY)".into()),
            0xF9 => ("LD".into(), "SP,IY".into()),
            _ => {
                if op >= 0x40 && op <= 0x7F {
                    let dst = (op >> 3) & 7;
                    let src = op & 7;
                    let dst_name = if dst == 6 { "IYH".into() } else if dst == 7 { "IYL".into() } else { reg8_name(dst) };
                    let src_name = if src == 6 { "IYH".into() } else if src == 7 { "IYL".into() } else { reg8_name(src) };
                    return ("LD".into(), format!("{},{}", dst_name, src_name));
                }
                ("DB".into(), format!("FD {:02X}", op))
            }
        }
    }
    
    fn decode_fd_cb(&mut self) -> (String, String) {
        let d = self.read_byte().unwrap() as i8;
        let op = self.read_byte().unwrap();
        let bit = (op >> 3) & 7;
        let _reg = op & 7; // register copy of an indexed CB result (undocumented), not shown
        
        match op >> 6 {
            0 => {
                let ops = ["RLC", "RRC", "RL", "RR", "SLA", "SRA", "SLL", "SRL"];
                let disp_str = if d >= 0 { format!("+{}", d) } else { format!("{}", d) };
                (format!("{} (IY{})", ops[bit as usize], disp_str), "".into())
            }
            1 => {
                let disp_str = if d >= 0 { format!("+{}", d) } else { format!("{}", d) };
                ("BIT".into(), format!("{},(IY{})", bit, disp_str))
            }
            2 => {
                let disp_str = if d >= 0 { format!("+{}", d) } else { format!("{}", d) };
                ("RES".into(), format!("{},(IY{})", bit, disp_str))
            }
            3 => {
                let disp_str = if d >= 0 { format!("+{}", d) } else { format!("{}", d) };
                ("SET".into(), format!("{},(IY{})", bit, disp_str))
            }
            _ => unreachable!(),
        }
    }
}

fn reg8_name(reg: u8) -> String {
    match reg {
        0 => "B".into(),
        1 => "C".into(),
        2 => "D".into(),
        3 => "E".into(),
        4 => "H".into(),
        5 => "L".into(),
        6 => "(HL)".into(),
        7 => "A".into(),
        _ => format!("REG{}", reg),
    }
}

fn main() {
    let args: Vec<String> = env::args().collect();
    
    if args.len() < 2 {
        eprintln!("Usage: disasm <rom_file> [start_addr] [length]");
        eprintln!("  start_addr: hex address (default 0x0000)");
        eprintln!("  length: number of bytes to disassemble (default: all)");
        std::process::exit(1);
    }
    
    let filename = &args[1];
    let start_addr = args.get(2).and_then(|s| u16::from_str_radix(s.trim_start_matches("0x"), 16).ok()).unwrap_or(0);
    let length = args.get(3).and_then(|s| usize::from_str_radix(s.trim_start_matches("0x"), 16).ok());
    
    let data = fs::read(filename).expect("Failed to read ROM file");
    
    let start = start_addr as usize;
    let end = length.map(|l| start + l).unwrap_or(data.len()).min(data.len());
    
    let mut disasm = Disassembler::new(data[start..end].to_vec());
    disasm.pc = 0;
    
    println!("Disassembly of {} from 0x{:04X} ({} bytes)", filename, start_addr, end - start);
    println!("{:-<80}", "");
    
    while let Some(instr) = disasm.disassemble_one() {
        let addr = start + disasm.pc - instr.length;
        let bytes_str = instr.bytes.iter().map(|b| format!("{:02X}", b)).collect::<Vec<_>>().join(" ");
        println!("{:04X}  {:<24} {:<10} {}", addr, bytes_str, instr.mnemonic, instr.operands);
    }
}