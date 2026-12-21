//! Z80 Disassembler for debugging

use spectrust::disasm::Disassembler;
use std::env;
use std::fs;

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
    disasm.base = start;
    
    println!("Disassembly of {} from 0x{:04X} ({} bytes)", filename, start_addr, end - start);
    println!("{:-<80}", "");
    
    while let Some(instr) = disasm.disassemble_one() {
        let addr = start + disasm.pc - instr.length;
        let bytes_str = instr.bytes.iter().map(|b| format!("{:02X}", b)).collect::<Vec<_>>().join(" ");
        println!("{:04X}  {:<24} {:<10} {}", addr, bytes_str, instr.mnemonic, instr.operands);
    }
}