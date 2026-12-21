//! The MCP tools: what each one takes, and what it does to the machine.
//!
//! A tool gets the machine (`Bus`) and the `Control` flags, and gives back MCP
//! content blocks or an error message. Nothing here touches the network.

use std::sync::atomic::Ordering;

use serde_json::{json, Value};

use super::{screenshot, Control};
use crate::bus::Bus;
use crate::disasm::Disassembler;
use crate::{snapshot, tape};

const MAX_READ: usize = 4096;
const MAX_TYPE: usize = 256;
const MAX_STEPS: u64 = 1_000_000;
const MAX_FRAMES: u64 = 500;
const MAX_DISASM: usize = 64;

type Content = Vec<Value>;

fn text(s: impl Into<String>) -> Content {
    vec![json!({ "type": "text", "text": s.into() })]
}

fn tool(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": { "type": "object", "properties": properties, "required": required },
    })
}

/// The list answered to `tools/list`
pub fn list() -> Vec<Value> {
    let addr = json!({ "type": "string", "description": "Address: a number, or hex as \"0x4000\"" });
    vec![
        tool("get_state", "Show whether the emulator is paused, the PC, the breakpoints and the last breakpoint hit.", json!({}), &[]),
        tool("read_memory", "Read bytes from the 64K address space as a hex dump. At most 4096 bytes.",
            json!({ "addr": addr, "len": { "type": "integer", "description": "Number of bytes (1 to 4096)" } }), &["addr", "len"]),
        tool("write_memory", "Write bytes into RAM (0x4000 to 0xFFFF). The ROM cannot be written.",
            json!({ "addr": addr, "bytes": { "type": "string", "description": "Hex bytes, for example \"3E 01 C9\"" } }), &["addr", "bytes"]),
        tool("get_registers", "Show all the Z80 registers.", json!({}), &[]),
        tool("set_registers", "Set Z80 registers. Give only the ones to change: af bc de hl af_ bc_ de_ hl_ (the alternate set) sp pc ix iy (16 bit), i r im (8 bit), iff1 iff2 (true or false).",
            json!({ "registers": { "type": "object", "description": "For example {\"pc\": \"0x8000\", \"a\": 5}" } }), &["registers"]),
        tool("disassemble", "Disassemble Z80 instructions from memory. At most 64.",
            json!({ "addr": addr, "count": { "type": "integer", "description": "Number of instructions (default 10)" } }), &["addr"]),
        tool("pause", "Stop the emulation. The window stays open.", json!({}), &[]),
        tool("resume", "Continue the emulation.", json!({}), &[]),
        tool("step", "Run N instructions (default 1) while paused. Stops at a breakpoint.",
            json!({ "n": { "type": "integer", "description": "Number of instructions (1 to 1000000)" } }), &[]),
        tool("run_frames", "Run N frames (1/50 s each) while paused. Stops at a breakpoint. Queued key presses advance with the frames.",
            json!({ "n": { "type": "integer", "description": "Number of frames (1 to 500)" } }), &["n"]),
        tool("reset", "Reset the machine. The ROM stays loaded.", json!({}), &[]),
        tool("set_breakpoint", "Stop the emulation when the PC reaches this address. The emulator pauses by itself.",
            json!({ "addr": addr }), &["addr"]),
        tool("clear_breakpoint", "Remove a breakpoint. Without an address, remove all of them.",
            json!({ "addr": addr }), &[]),
        tool("list_breakpoints", "List the breakpoints.", json!({}), &[]),
        tool("press_keys", "Press keys together, for some frames. Key names: a letter, a digit, ENTER, SPACE, CAPS, SYMBOL. Keys are queued and need the emulation to run (or run_frames).",
            json!({
                "keys": { "type": "array", "items": { "type": "string" }, "description": "For example [\"CAPS\", \"1\"]" },
                "hold_frames": { "type": "integer", "description": "Frames to hold (default 5, at most 100)" },
            }), &["keys"]),
        tool("type_text", "Type text as key presses, one after the other. This is the keyboard, not ASCII: in keyword mode the key P gives PRINT. Newline is ENTER. At most 256 characters. Needs the emulation to run (or run_frames).",
            json!({ "text": { "type": "string" } }), &["text"]),
        tool("load_file", "Load a snapshot (.sna, .z80) or insert a tape (.tap, .tzx). With a tape, LOAD \"\" is typed unless autoload is false.",
            json!({ "path": { "type": "string" }, "autoload": { "type": "boolean" } }), &["path"]),
        tool("save_snapshot", "Save the machine as a 48K .sna snapshot.",
            json!({ "path": { "type": "string", "description": "A path that ends in .sna" } }), &["path"]),
        tool("screenshot", "Take a picture of the screen with its border, as a PNG.", json!({}), &[]),
        tool("screen_text", "Read the screen as 24 lines of 32 characters, by matching the ROM font. Cells that are not characters show as #.", json!({}), &[]),
        tool("get_key_log", "Read the keys the user pressed in the window while recording (F10 in the window starts and stops it). One line per event: frame, milliseconds of real time, key, down or up. Keys sent by this server are not recorded.", json!({}), &[]),
    ]
}

// ---------------------------------------------------------------- arguments

fn number(v: &Value) -> Result<u32, String> {
    match v {
        Value::Number(n) => n.as_u64().filter(|n| *n <= u32::MAX as u64).map(|n| n as u32).ok_or_else(|| format!("{} is not a valid number", v)),
        Value::String(s) => {
            let s = s.trim();
            let parsed = match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).or_else(|| s.strip_prefix('$')) {
                Some(hex) => u32::from_str_radix(hex, 16),
                None => s.parse(),
            };
            parsed.map_err(|_| format!("{:?} is not a number", s))
        }
        _ => Err(format!("{} is not a number", v)),
    }
}

fn arg<'a>(args: &'a Value, name: &str) -> Result<&'a Value, String> {
    args.get(name).ok_or_else(|| format!("missing argument '{}'", name))
}

fn addr_arg(args: &Value, name: &str) -> Result<u16, String> {
    let n = number(arg(args, name)?)?;
    u16::try_from(n).map_err(|_| format!("address {} is above 0xFFFF", n))
}

fn count_arg(args: &Value, name: &str, default: Option<u64>, max: u64) -> Result<u64, String> {
    let n = match args.get(name) {
        Some(v) => number(v)? as u64,
        None => default.ok_or_else(|| format!("missing argument '{}'", name))?,
    };
    if n == 0 || n > max {
        return Err(format!("'{}' must be from 1 to {}", name, max));
    }
    Ok(n)
}

fn string_arg<'a>(args: &'a Value, name: &str) -> Result<&'a str, String> {
    arg(args, name)?.as_str().ok_or_else(|| format!("'{}' must be a string", name))
}

// ---------------------------------------------------------------- helpers

fn hex_dump(bus: &Bus, addr: u16, len: usize) -> String {
    let mut out = String::new();
    for line in 0..len.div_ceil(16) {
        let start = line * 16;
        let n = (len - start).min(16);
        out.push_str(&format!("{:04X}  ", addr as usize + start));
        let mut ascii = String::new();
        for i in 0..16 {
            if i < n {
                let b = bus.memory.read((addr as usize + start + i) as u16);
                out.push_str(&format!("{:02X} ", b));
                ascii.push(if (0x20..0x7F).contains(&b) { b as char } else { '.' });
            } else {
                out.push_str("   ");
            }
        }
        out.push_str(&format!(" {}\n", ascii));
    }
    out
}

fn registers_json(bus: &Bus) -> Value {
    let r = &bus.cpu.regs;
    json!({
        "af": format!("{:04X}", r.af), "bc": format!("{:04X}", r.bc),
        "de": format!("{:04X}", r.de), "hl": format!("{:04X}", r.hl),
        "af_": format!("{:04X}", r.af_prime), "bc_": format!("{:04X}", r.bc_prime),
        "de_": format!("{:04X}", r.de_prime), "hl_": format!("{:04X}", r.hl_prime),
        "sp": format!("{:04X}", r.sp), "pc": format!("{:04X}", r.pc),
        "ix": format!("{:04X}", r.ix), "iy": format!("{:04X}", r.iy),
        "i": format!("{:02X}", r.i), "r": format!("{:02X}", r.r), "im": r.im,
        "iff1": r.iff1, "iff2": r.iff2, "halt": r.halt,
        "flags": flags(r.f()),
        "t_states": bus.cpu.t_states,
    })
}

fn flags(f: u8) -> String {
    "SZ5H3PNC".chars().enumerate().map(|(i, c)| if f & (0x80 >> i) != 0 { c } else { '-' }).collect()
}

fn set_registers(bus: &mut Bus, regs: &Value) -> Result<String, String> {
    let map = regs.as_object().ok_or("'registers' must be an object")?;
    // Check everything first: a bad name must not leave a half-changed machine
    let known = [
        "af", "bc", "de", "hl", "af_", "bc_", "de_", "hl_", "sp", "pc", "ix", "iy", "a", "f", "b", "c", "d", "e", "h", "l",
        "i", "r", "im", "iff1", "iff2",
    ];
    for (name, v) in map {
        if !known.contains(&name.as_str()) {
            return Err(format!("unknown register '{}'", name));
        }
        if name.starts_with("iff") {
            v.as_bool().ok_or_else(|| format!("'{}' must be true or false", name))?;
        } else {
            let n = number(v)?;
            let max = if matches!(name.as_str(), "i" | "r" | "a" | "f" | "b" | "c" | "d" | "e" | "h" | "l") { 0xFF } else if name == "im" { 2 } else { 0xFFFF };
            if n > max {
                return Err(format!("{} is too big for '{}' (at most {})", n, name, max));
            }
        }
    }
    let r = &mut bus.cpu.regs;
    for (name, v) in map {
        if name.starts_with("iff") {
            let b = v.as_bool().unwrap();
            if name == "iff1" { r.iff1 = b } else { r.iff2 = b }
            continue;
        }
        let n = number(v)?;
        let (w, b) = (n as u16, n as u8);
        let hi = |reg: &mut u16| *reg = (*reg & 0x00FF) | ((b as u16) << 8);
        let lo = |reg: &mut u16| *reg = (*reg & 0xFF00) | b as u16;
        match name.as_str() {
            "af" => r.af = w, "bc" => r.bc = w, "de" => r.de = w, "hl" => r.hl = w,
            "af_" => r.af_prime = w, "bc_" => r.bc_prime = w, "de_" => r.de_prime = w, "hl_" => r.hl_prime = w,
            "sp" => r.sp = w, "pc" => r.pc = w, "ix" => r.ix = w, "iy" => r.iy = w,
            "a" => hi(&mut r.af), "f" => lo(&mut r.af), "b" => hi(&mut r.bc), "c" => lo(&mut r.bc),
            "d" => hi(&mut r.de), "e" => lo(&mut r.de), "h" => hi(&mut r.hl), "l" => lo(&mut r.hl),
            "i" => r.i = b, "r" => r.r = b, "im" => r.im = b,
            _ => {}
        }
    }
    Ok(format!("{} register(s) set", map.len()))
}

fn parse_hex_bytes(s: &str) -> Result<Vec<u8>, String> {
    let cleaned: String = s.chars().filter(|c| !c.is_whitespace() && *c != ',').collect();
    let cleaned = cleaned.replace("0x", "").replace("0X", "");
    if cleaned.len() % 2 != 0 || !cleaned.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("'bytes' must be hex digits in pairs, for example \"3E 01 C9\"".into());
    }
    Ok((0..cleaned.len()).step_by(2).map(|i| u8::from_str_radix(&cleaned[i..i + 2], 16).unwrap()).collect())
}

fn check_extension(path: &str, allowed: &[&str]) -> Result<(), String> {
    let lower = path.to_ascii_lowercase();
    if allowed.iter().any(|ext| lower.ends_with(ext)) {
        Ok(())
    } else {
        Err(format!("the file must end in one of: {}", allowed.join(" ")))
    }
}

/// Run frames and drop their audio: nobody plays it
fn run_frames(bus: &mut Bus, n: u64) -> u64 {
    for done in 0..n {
        bus.frame();
        bus.audio.take_samples();
        if bus.break_hit.is_some() {
            return done + 1;
        }
    }
    n
}

fn break_note(bus: &mut Bus, ctl: &Control) -> String {
    match bus.break_hit.take() {
        Some(pc) => {
            ctl.paused.store(true, Ordering::SeqCst);
            format!("\nStopped at breakpoint {:04X}.", pc)
        }
        None => String::new(),
    }
}

fn require_paused(ctl: &Control) -> Result<(), String> {
    if ctl.paused.load(Ordering::SeqCst) {
        Ok(())
    } else {
        Err("the emulator is running: call pause first".into())
    }
}

// ---------------------------------------------------------------- dispatch

/// Run one tool. The error text goes back to the client as a tool error.
pub fn call(name: &str, args: &Value, bus: &mut Bus, ctl: &Control) -> Result<Content, String> {
    match name {
        "get_state" => {
            let bps: Vec<String> = bus.breakpoints.iter().map(|a| format!("{:04X}", a)).collect();
            Ok(text(json!({
                "paused": ctl.paused.load(Ordering::SeqCst),
                "pc": format!("{:04X}", bus.cpu.regs.pc),
                "breakpoints": bps,
                "break_hit": bus.break_hit.map(|a| format!("{:04X}", a)),
                "tape": bus.tape.is_some(),
            }).to_string()))
        }
        "get_key_log" => {
            let log = bus.key_log();
            let state = if bus.is_recording() { "recording (F10 in the window stops it)" } else { "not recording" };
            if bus.recording_started().is_empty() {
                return Ok(text(format!("{}: nothing recorded yet. Press F10 in the emulator window to start.", state)));
            }
            Ok(text(format!(
                "# {}; recording started {}\n# columns: frame, milliseconds, key, down|up (counted from the start)\n{}",
                state, bus.recording_started(), log
            )))
        }
        "read_memory" => {
            let addr = addr_arg(args, "addr")?;
            let len = count_arg(args, "len", None, MAX_READ as u64)? as usize;
            if addr as usize + len > 0x10000 {
                return Err("the range goes past 0xFFFF".into());
            }
            Ok(text(hex_dump(bus, addr, len)))
        }
        "write_memory" => {
            let addr = addr_arg(args, "addr")?;
            let bytes = parse_hex_bytes(string_arg(args, "bytes")?)?;
            if bytes.is_empty() {
                return Err("no bytes to write".into());
            }
            if addr < 0x4000 {
                return Err("0x0000 to 0x3FFF is ROM and cannot be written".into());
            }
            if addr as usize + bytes.len() > 0x10000 {
                return Err("the range goes past 0xFFFF".into());
            }
            for (i, b) in bytes.iter().enumerate() {
                bus.memory.write(addr + i as u16, *b);
            }
            Ok(text(format!("wrote {} byte(s) at {:04X}", bytes.len(), addr)))
        }
        "get_registers" => Ok(text(registers_json(bus).to_string())),
        "set_registers" => {
            let done = set_registers(bus, arg(args, "registers")?)?;
            Ok(text(format!("{}\n{}", done, registers_json(bus))))
        }
        "disassemble" => {
            let addr = addr_arg(args, "addr")?;
            let count = count_arg(args, "count", Some(10), MAX_DISASM as u64)? as usize;
            // 4 bytes is the longest instruction. Stop at the end of memory.
            let len = (count * 4).min(0x10000 - addr as usize);
            let mut data: Vec<u8> = (0..len).map(|i| bus.memory.read(addr + i as u16)).collect();
            // An instruction cut off by the end of memory must not make the decoder fail
            data.extend([0u8; 3]);
            let mut d = Disassembler::new(data);
            d.base = addr as usize;
            let mut out = String::new();
            for _ in 0..count {
                let at = addr as usize + d.pc;
                if at > 0xFFFF {
                    break;
                }
                let Some(ins) = d.disassemble_one() else { break };
                let bytes = ins.bytes.iter().map(|b| format!("{:02X}", b)).collect::<Vec<_>>().join(" ");
                out.push_str(&format!("{:04X}  {:<12} {} {}\n", at, bytes, ins.mnemonic, ins.operands));
            }
            Ok(text(out))
        }
        "pause" => {
            ctl.paused.store(true, Ordering::SeqCst);
            Ok(text("paused"))
        }
        "resume" => {
            bus.break_hit = None;
            ctl.paused.store(false, Ordering::SeqCst);
            Ok(text("running"))
        }
        "step" => {
            require_paused(ctl)?;
            let n = count_arg(args, "n", Some(1), MAX_STEPS)?;
            let done = bus.run_instructions(n);
            let note = break_note(bus, ctl);
            Ok(text(format!("ran {} instruction(s), PC = {:04X}{}", done, bus.cpu.regs.pc, note)))
        }
        "run_frames" => {
            require_paused(ctl)?;
            let n = count_arg(args, "n", None, MAX_FRAMES)?;
            let done = run_frames(bus, n);
            let note = break_note(bus, ctl);
            Ok(text(format!("ran {} frame(s), PC = {:04X}{}", done, bus.cpu.regs.pc, note)))
        }
        "reset" => {
            bus.reset();
            Ok(text("reset"))
        }
        "set_breakpoint" => {
            let addr = addr_arg(args, "addr")?;
            if !bus.breakpoints.contains(&addr) {
                bus.breakpoints.push(addr);
            }
            Ok(text(format!("breakpoint at {:04X}", addr)))
        }
        "clear_breakpoint" => {
            if args.get("addr").is_some() {
                let addr = addr_arg(args, "addr")?;
                bus.breakpoints.retain(|a| *a != addr);
            } else {
                bus.breakpoints.clear();
            }
            Ok(text(format!("{} breakpoint(s) left", bus.breakpoints.len())))
        }
        "list_breakpoints" => {
            let list: Vec<String> = bus.breakpoints.iter().map(|a| format!("{:04X}", a)).collect();
            Ok(text(if list.is_empty() { "no breakpoints".to_string() } else { list.join(" ") }))
        }
        "press_keys" => {
            let keys: Vec<&str> = arg(args, "keys")?
                .as_array()
                .ok_or("'keys' must be a list of key names")?
                .iter()
                .map(|k| k.as_str().ok_or("each key must be a string"))
                .collect::<Result<_, _>>()?;
            if keys.is_empty() {
                return Err("'keys' is empty".into());
            }
            let hold = count_arg(args, "hold_frames", Some(5), 100)?;
            bus.press_keys(&keys, hold)?;
            Ok(text(format!("queued {} for {} frames", keys.join("+"), hold)))
        }
        "type_text" => {
            let s = string_arg(args, "text")?;
            if s.chars().count() > MAX_TYPE {
                return Err(format!("at most {} characters", MAX_TYPE));
            }
            let n = bus.type_text(s)?;
            Ok(text(format!("queued {} character(s)", n)))
        }
        "load_file" => {
            let path = string_arg(args, "path")?;
            check_extension(path, &[".sna", ".z80", ".tap", ".tzx"])?;
            if snapshot::is_snapshot_path(path) {
                snapshot::load_file(bus, path)?;
                Ok(text(format!("loaded snapshot {}", path)))
            } else {
                let t = tape::load_file(path)?;
                bus.insert_tape(t);
                if args.get("autoload").and_then(Value::as_bool).unwrap_or(true) {
                    bus.type_load_command();
                }
                Ok(text(format!("inserted tape {}", path)))
            }
        }
        "save_snapshot" => {
            let path = string_arg(args, "path")?;
            check_extension(path, &[".sna"])?;
            snapshot::save_sna(bus, path)?;
            Ok(text(format!("saved {}", path)))
        }
        "screenshot" => {
            use base64::Engine;
            let png = screenshot::png(&bus.video)?;
            Ok(vec![json!({
                "type": "image",
                "data": base64::engine::general_purpose::STANDARD.encode(png),
                "mimeType": "image/png",
            })])
        }
        "screen_text" => Ok(text(screenshot::text(&bus.memory))),
        _ => Err(format!("unknown tool '{}'", name)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(name: &str, args: Value, bus: &mut Bus, ctl: &Control) -> Result<String, String> {
        call(name, &args, bus, ctl).map(|c| c[0]["text"].as_str().unwrap_or("<image>").to_string())
    }

    #[test]
    fn memory_round_trip_and_limits() {
        let (mut bus, ctl) = (Bus::new(), Control::default());
        run("write_memory", json!({"addr": "0x8000", "bytes": "3E 01 C9"}), &mut bus, &ctl).unwrap();
        let dump = run("read_memory", json!({"addr": 0x8000, "len": 3}), &mut bus, &ctl).unwrap();
        assert!(dump.starts_with("8000  3E 01 C9"), "{}", dump);
        assert!(run("write_memory", json!({"addr": 0x100, "bytes": "00"}), &mut bus, &ctl).is_err());
        assert!(run("write_memory", json!({"addr": 0xFFFF, "bytes": "00 00"}), &mut bus, &ctl).is_err());
        assert!(run("read_memory", json!({"addr": 0, "len": 5000}), &mut bus, &ctl).is_err());
        assert!(run("read_memory", json!({"addr": 0xFFF0, "len": 32}), &mut bus, &ctl).is_err());
        assert!(run("read_memory", json!({"addr": "zz", "len": 1}), &mut bus, &ctl).is_err());
    }

    #[test]
    fn registers_set_and_validated() {
        let (mut bus, ctl) = (Bus::new(), Control::default());
        run("set_registers", json!({"registers": {"pc": "0x8000", "a": 5, "hl": 4660, "iff1": true}}), &mut bus, &ctl).unwrap();
        assert_eq!(bus.cpu.regs.pc, 0x8000);
        assert_eq!(bus.cpu.regs.a(), 5);
        assert_eq!(bus.cpu.regs.hl, 0x1234);
        assert!(bus.cpu.regs.iff1);
        // A bad register leaves the others alone
        assert!(run("set_registers", json!({"registers": {"pc": 1, "nope": 2}}), &mut bus, &ctl).is_err());
        assert_eq!(bus.cpu.regs.pc, 0x8000);
        assert!(run("set_registers", json!({"registers": {"im": 3}}), &mut bus, &ctl).is_err());
        assert!(run("set_registers", json!({"registers": {"a": 256}}), &mut bus, &ctl).is_err());
    }

    #[test]
    fn disassemble_reads_memory() {
        let (mut bus, ctl) = (Bus::new(), Control::default());
        run("write_memory", json!({"addr": 0x8000, "bytes": "3E 01 C9"}), &mut bus, &ctl).unwrap();
        let out = run("disassemble", json!({"addr": 0x8000, "count": 2}), &mut bus, &ctl).unwrap();
        assert!(out.contains("8000") && out.contains("3E 01") && out.contains("LD"), "{}", out);
        assert!(out.contains("8002") && out.contains("RET"), "{}", out);
    }


    #[test]
    fn disassemble_shows_real_jump_targets_and_survives_the_end_of_memory() {
        let (mut bus, ctl) = (Bus::new(), Control::default());
        run("write_memory", json!({"addr": "0x8000", "bytes": "28 FA 18 02"}), &mut bus, &ctl).unwrap();
        let out = run("disassemble", json!({"addr": 0x8000, "count": 2}), &mut bus, &ctl).unwrap();
        assert!(out.contains("JR Z $7FFC"), "{}", out); // 8002 - 6
        assert!(out.contains("JR $8006"), "{}", out); // 8004 + 2
        // JR with its offset byte missing, at the last address
        run("write_memory", json!({"addr": "0xFFFF", "bytes": "18"}), &mut bus, &ctl).unwrap();
        let out = run("disassemble", json!({"addr": 0xFFFF, "count": 3}), &mut bus, &ctl).unwrap();
        assert_eq!(out.lines().count(), 1, "{}", out);
    }
    #[test]
    fn stepping_needs_pause_and_stops_at_a_breakpoint() {
        let (mut bus, ctl) = (Bus::new(), Control::default());
        assert!(run("step", json!({}), &mut bus, &ctl).is_err());
        run("pause", json!({}), &mut bus, &ctl).unwrap();
        run("set_breakpoint", json!({"addr": 3}), &mut bus, &ctl).unwrap();
        let out = run("step", json!({"n": 100}), &mut bus, &ctl).unwrap();
        assert!(out.contains("3 instruction") && out.contains("breakpoint 0003"), "{}", out);
        assert_eq!(bus.cpu.regs.pc, 3);
        assert!(ctl.paused.load(Ordering::SeqCst));
        // Running on from the breakpoint does not stop on the same address at once
        let out = run("run_frames", json!({"n": 1}), &mut bus, &ctl).unwrap();
        assert!(out.contains("ran 1 frame"), "{}", out);
        run("clear_breakpoint", json!({}), &mut bus, &ctl).unwrap();
        assert!(bus.breakpoints.is_empty());
        assert!(run("step", json!({"n": 0}), &mut bus, &ctl).is_err());
        assert!(run("run_frames", json!({"n": 501}), &mut bus, &ctl).is_err());
    }

    #[test]
    fn key_log_shows_what_the_user_pressed() {
        let (mut bus, ctl) = (Bus::new(), Control::default());
        let out = run("get_key_log", json!({}), &mut bus, &ctl).unwrap();
        assert!(out.contains("nothing recorded yet") && out.contains("F10"), "{}", out);

        bus.start_recording();
        let x = crate::bus::key_by_name("X").unwrap();
        bus.user_key(x.0, x.1, true);
        bus.frame();
        bus.user_key(x.0, x.1, false);
        // Keys sent through the tools are not the user's keys
        run("press_keys", json!({"keys": ["ENTER"]}), &mut bus, &ctl).unwrap();
        let out = run("get_key_log", json!({}), &mut bus, &ctl).unwrap();
        assert!(out.contains("recording started 20") && out.starts_with("# recording"), "{}", out);
        let events: Vec<&str> = out.lines().filter(|l| !l.starts_with('#')).collect();
        assert_eq!(events.len(), 2, "{}", out);
        assert!(events[0].ends_with(" X down") && events[0].starts_with("0 "), "{}", out);
        assert!(events[1].ends_with(" X up") && events[1].starts_with("1 "), "{}", out);

        bus.stop_recording();
        let out = run("get_key_log", json!({}), &mut bus, &ctl).unwrap();
        assert!(out.starts_with("# not recording"), "{}", out);
        assert_eq!(out.lines().filter(|l| !l.starts_with('#')).count(), 2);
    }

    #[test]
    fn keys_and_text() {
        let (mut bus, ctl) = (Bus::new(), Control::default());
        assert!(run("press_keys", json!({"keys": ["CAPS", "1"]}), &mut bus, &ctl).is_ok());
        assert!(run("press_keys", json!({"keys": ["bogus"]}), &mut bus, &ctl).is_err());
        assert!(run("type_text", json!({"text": "PRINT 1"}), &mut bus, &ctl).is_ok());
        assert!(run("type_text", json!({"text": "é"}), &mut bus, &ctl).is_err());
        assert!(run("type_text", json!({"text": "x".repeat(257)}), &mut bus, &ctl).is_err());
    }

    #[test]
    fn files_need_the_right_extension() {
        let (mut bus, ctl) = (Bus::new(), Control::default());
        assert!(run("load_file", json!({"path": "notes.txt"}), &mut bus, &ctl).is_err());
        assert!(run("save_snapshot", json!({"path": "out.z80"}), &mut bus, &ctl).is_err());
        let path = std::env::temp_dir().join("spectrust_mcp_test.sna");
        let p = path.to_str().unwrap();
        run("save_snapshot", json!({"path": p}), &mut bus, &ctl).unwrap();
        run("load_file", json!({"path": p}), &mut bus, &ctl).unwrap();
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn screenshot_is_an_image_block() {
        let (mut bus, ctl) = (Bus::new(), Control::default());
        let c = call("screenshot", &json!({}), &mut bus, &ctl).unwrap();
        assert_eq!(c[0]["type"], "image");
        assert_eq!(c[0]["mimeType"], "image/png");
        assert!(call("nope", &json!({}), &mut bus, &ctl).is_err());
    }

    #[test]
    fn every_listed_tool_is_handled() {
        // A listed tool must not fall through to "unknown tool"
        let (mut bus, ctl) = (Bus::new(), Control::default());
        for t in list() {
            let name = t["name"].as_str().unwrap();
            if let Err(e) = call(name, &json!({}), &mut bus, &ctl) {
                assert!(!e.starts_with("unknown tool"), "{} is listed but not handled", name);
            }
        }
    }
}
