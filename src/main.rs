//! Sinclair Spectrum Emulator
//!
//! Uses SDL3 for video and audio output.

use std::env;
use std::fs;
use std::io::Write;
#[cfg(feature = "video")]
use std::time::{Duration, Instant};
use spectrust::{snapshot, tape, Bus};
#[cfg(feature = "video")]
use spectrust::hud::{self, Hud, TapeStatus, WINDOW_H, WINDOW_W};
#[cfg(feature = "video")]
use sdl3::rect::Rect;
#[cfg(feature = "video")]
use sdl3::render::{BlendMode, ScaleMode};

#[cfg(feature = "video")]
use sdl3::event::Event;
#[cfg(feature = "video")]
use sdl3::keyboard::Keycode;
#[cfg(feature = "video")]
use sdl3::pixels::PixelFormat;
#[cfg(feature = "video")]
use sdl3::audio::{AudioFormat, AudioSpec};
#[cfg(feature = "video")]
use spectrust::{SAMPLES_PER_FRAME, SAMPLE_RATE};

#[cfg(feature = "video")]
const TARGET_FRAME_TIME: Duration = Duration::from_micros(20_000); // 50Hz = 20ms per frame

fn main() {
    let args: Vec<String> = env::args().collect();
    
    // Check for --capture flag
    let mut capture = false;
    let mut capture_dir = "captures".to_string();
    let mut capture_frames = 10u32;
    let mut files = Files::default();
    
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--capture" => {
                capture = true;
                if i + 1 < args.len() && !args[i + 1].starts_with("--") {
                    capture_dir = args[i + 1].clone();
                    i += 1;
                }
            }
            "--capture-frames" => {
                if i + 1 < args.len() {
                    capture_frames = args[i + 1].parse().unwrap_or(10);
                    i += 1;
                }
            }
            "--help" | "-h" => {
                print_usage();
                return;
            }
            "--no-fast-load" => files.no_fast_load = true,
            "--no-autoload" => files.no_autoload = true,
            "--mute-tape" => files.mute_tape = true,
            _ if !args[i].starts_with("--") => {
                if snapshot::is_snapshot_path(&args[i]) {
                    files.snapshot = Some(args[i].as_str());
                } else if tape::is_tape_path(&args[i]) {
                    files.tape = Some(args[i].as_str());
                } else {
                    files.rom = Some(args[i].as_str());
                }
            }
            _ => {}
        }
        i += 1;
    }
    
    let bus = new_bus(&files);

    if capture {
        run_capture(bus, &capture_dir, capture_frames);
        return;
    }
    
    #[cfg(feature = "video")]
    {
        // Messages for the HUD to show at the start
        let mut notes = Vec::new();
        if let Some(path) = files.snapshot {
            notes.push(format!("Snapshot: {}", hud::file_name(path)));
        }
        run_with_sdl(bus, notes);
    }
    
    #[cfg(not(feature = "video"))]
    {
        run_headless(bus);
    }
}

fn print_usage() {
    println!("Spectrust: a ZX Spectrum 48K emulator");
    println!("Usage: spectrust [options] [rom_file] [snapshot.sna|snapshot.z80] [tape.tap|tape.tzx]");
    println!("A .sna or .z80 file is loaded as a snapshot. A .tap or .tzx file is a tape.");
    println!("Any other file is the ROM.");
    println!("A tape starts when the ROM loads. The emulator types LOAD \"\" for you.");
    println!("Without a ROM file, ZXS48.ROM in the current folder is used.");
    println!("Options:");
    println!("  --capture [dir]        Capture frames to PPM files in dir (default: captures/)");
    println!("  --capture-frames N     Number of frames to capture (default: 10)");
    println!("  --no-fast-load         Play tape blocks in real time (shows the loading stripes)");
    println!("  --mute-tape            Do not play the tape signal through the speaker");
    println!("  --no-autoload          Do not type LOAD \"\" when a tape is given");
    println!("  --help, -h             Show this help");
}

#[cfg(feature = "video")]
fn run_with_sdl(mut bus: Bus, notes: Vec<String>) {
    let sdl_context = match sdl3::init() {
        Ok(ctx) => ctx,
        Err(e) => {
            eprintln!("Failed to initialize SDL3: {}", e);
            run_headless(bus);
            return;
        }
    };
    
    let video_subsystem = match sdl_context.video() {
        Ok(v) => v,
        Err(e) => {
            eprintln!("Failed to initialize video subsystem: {}", e);
            run_headless(bus);
            return;
        }
    };
    
    let window = match video_subsystem
        .window("Spectrust", WINDOW_W as u32, WINDOW_H as u32)
        .position_centered()
        .resizable()
        .build()
    {
        Ok(w) => w,
        Err(e) => {
            eprintln!("Failed to create window: {}", e);
            run_headless(bus);
            return;
        }
    };
    
    // Create renderer - window.into_canvas() returns Canvas<Window> directly
    let mut canvas = window.into_canvas();
    // Draw in window-size coordinates whatever the real window size is. A resized
    // window scales the frame and the picture together and keeps their shape.
    if let Err(e) = canvas.set_logical_size(
        WINDOW_W as u32,
        WINDOW_H as u32,
        sdl3::sys::render::SDL_LOGICAL_PRESENTATION_LETTERBOX,
    ) {
        eprintln!("Cannot set the logical size: {}", e);
    }

    // Get event pump for polling events
    let mut event_pump = match sdl_context.event_pump() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("Failed to get event pump: {}", e);
            return;
        }
    };
    
    // Create texture once for streaming video
    let texture_creator = canvas.texture_creator();
    let mut texture = texture_creator
        .create_texture_streaming(PixelFormat::RGB24, 256 + 96, 192 + 96)
        .unwrap();
    // Sharp pixels when the window is scaled
    texture.set_scale_mode(ScaleMode::Nearest);

    // Audio: one mono 16-bit stream, fed once per emulated frame
    let audio_stream = open_audio(&sdl_context);

    let mut frame_count = 0u64;
    let mut fps = 0u32;
    let mut last_fps_time = Instant::now();

    // HUD: the CRT frame. The whole overlay is uploaded once. After that only the
    // parts that changed are uploaded.
    let mut hud = Hud::new();
    for note in &notes {
        hud.push_toast(note);
    }
    let mut hud_texture = texture_creator
        .create_texture_streaming(PixelFormat::RGBA32, WINDOW_W as u32, WINDOW_H as u32)
        .unwrap();
    hud_texture.set_blend_mode(BlendMode::Blend);
    hud_texture.set_scale_mode(ScaleMode::Nearest);
    {
        let o = hud.overlay();
        let _ = hud_texture.update(None, &o.pixels, o.width * 4);
    }
    
    // Main emulation loop
    loop {
        let frame_start = Instant::now();
        
        // Handle events
        let mut quit = false;
        for event in event_pump.poll_iter() {
            match event {
                Event::Quit { .. } => quit = true,
                Event::KeyDown { keycode: Some(Keycode::Escape), .. } => quit = true,
                Event::KeyDown { keycode: Some(keycode), .. } => {
                    bus.key_down(keycode);
                }
                Event::KeyUp { keycode: Some(keycode), .. } => {
                    bus.key_up(keycode);
                }
                _ => {}
            }
        }
        if quit {
            break;
        }
        
        // Run one frame (~69888 T-states)
        bus.frame();
        
        // Send this frame's audio to the output device
        let samples = bus.audio.take_samples();
        if let Some(stream) = &audio_stream {
            // Skip a frame of audio if more than 4 frames are already queued (keeps latency low)
            let queued = stream.queued_bytes().unwrap_or(0) as usize;
            if queued < 4 * SAMPLES_PER_FRAME * 2 {
                let _ = stream.put_data_i16(&samples);
            }
        }
        
        // Update the HUD from this frame
        for event in bus.take_events() {
            hud.on_event(event);
        }
        hud.tick();
        hud.set_fps(fps);
        hud.set_tape(bus.tape.as_ref().map(|t| TapeStatus::of(t, bus.fast_load)));
        hud.set_peak(samples.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0));

        // Render the picture, then the frame on top
        render_frame(&mut canvas, &mut texture, &bus.video);
        draw_hud(&mut canvas, &mut hud_texture, &mut hud);
        canvas.present();

        // Frame timing
        frame_count += 1;
        let elapsed = frame_start.elapsed();
        if elapsed < TARGET_FRAME_TIME {
            std::thread::sleep(TARGET_FRAME_TIME - elapsed);
        }
        
        // Show the frame rate in the window title once per second
        if last_fps_time.elapsed() >= Duration::from_secs(1) {
            let _ = canvas
                .window_mut()
                .set_title(&format!("Spectrust - {} FPS", frame_count));
            fps = frame_count as u32;
            frame_count = 0;
            last_fps_time = Instant::now();
        }
    }
    
    println!("\nExiting... Total T-states: {}", bus.cpu.t_states);
}

#[cfg(feature = "video")]
fn open_audio(sdl_context: &sdl3::Sdl) -> Option<sdl3::audio::AudioStreamOwner> {
    let audio = match sdl_context.audio() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("Audio disabled: cannot start the audio subsystem: {}", e);
            return None;
        }
    };
    let spec = AudioSpec {
        freq: Some(SAMPLE_RATE as i32),
        channels: Some(1),
        format: Some(AudioFormat::S16LE),
    };
    match audio.default_playback_device().open_device_stream(Some(&spec)) {
        Ok(stream) => {
            // Start with two frames of silence so the first frames do not underrun
            let _ = stream.put_data_i16(&vec![0i16; SAMPLES_PER_FRAME * 2]);
            if let Err(e) = stream.resume() {
                eprintln!("Audio disabled: cannot start playback: {}", e);
                return None;
            }
            Some(stream)
        }
        Err(e) => {
            eprintln!("Audio disabled: cannot open the output device: {}", e);
            None
        }
    }
}

#[cfg(feature = "video")]
fn render_frame(canvas: &mut sdl3::render::WindowCanvas, texture: &mut sdl3::render::Texture, video: &spectrust::Video) {
    const SCREEN_W: u32 = 256;
    const SCREEN_H: u32 = 192;
    const BORDER: u32 = spectrust::emulator::BORDER_SIZE as u32;
    const TOTAL_W: u32 = SCREEN_W + BORDER * 2;
    const TOTAL_H: u32 = SCREEN_H + BORDER * 2;
    
    let fb = &video.framebuffer;
    let pixels = &fb.pixels;
    
    texture.with_lock(None, |buffer: &mut [u8], pitch: usize| {
        for y in 0..TOTAL_H as usize {
            // The border colour can change from row to row (tape loading stripes)
            let bc = fb.colors[(video.border_rows[y] & 7) as usize];
            let border_color = [(bc >> 16) as u8, (bc >> 8) as u8, bc as u8];
            for x in 0..TOTAL_W as usize {
                let idx = y * pitch + x * 3;
                
                if x < BORDER as usize 
                    || x >= (BORDER + SCREEN_W) as usize
                    || y < BORDER as usize
                    || y >= (BORDER + SCREEN_H) as usize {
                    buffer[idx] = border_color[0];
                    buffer[idx + 1] = border_color[1];
                    buffer[idx + 2] = border_color[2];
                } else {
                    let sx = x - BORDER as usize;
                    let sy = y - BORDER as usize;
                    let pixel_idx = (sy * SCREEN_W as usize + sx) * 3;
                    
                    if pixel_idx + 2 < pixels.len() {
                        buffer[idx] = pixels[pixel_idx];
                        buffer[idx + 1] = pixels[pixel_idx + 1];
                        buffer[idx + 2] = pixels[pixel_idx + 2];
                    } else {
                        buffer[idx] = 0;
                        buffer[idx + 1] = 0;
                        buffer[idx + 2] = 0;
                    }
                }
            }
        }
    }).unwrap();
    
    // The picture goes into the opening of the frame, one window pixel per picture pixel
    let screen = hud::screen_region();
    let opening = Rect::new(screen.x as i32, screen.y as i32, screen.w as u32, screen.h as u32);
    canvas.clear();
    canvas.copy(texture, None, Some(opening.into())).unwrap();
}

/// Draw the frame over the picture. Only the parts of the HUD that changed since
/// the last frame are uploaded to the texture.
#[cfg(feature = "video")]
fn draw_hud(canvas: &mut sdl3::render::WindowCanvas, texture: &mut sdl3::render::Texture, hud: &mut Hud) {
    for region in hud.update() {
        let bytes = hud.overlay().region_bytes(region);
        let rect = Rect::new(region.x as i32, region.y as i32, region.w as u32, region.h as u32);
        let _ = texture.update(rect, &bytes, region.w * 4);
    }
    let _ = canvas.copy(texture, None, None);
}

fn run_capture(mut bus: Bus, output_dir: &str, frames: u32) {
    println!("Capturing {} frames to {}", frames, output_dir);

    fs::create_dir_all(output_dir).expect("Failed to create output directory");

    for frame in 0..frames {
        bus.frame();
        let filename = format!("{}/frame_{:04}.ppm", output_dir, frame);
        save_ppm(&filename, &bus.video.framebuffer.pixels, 256, 192).expect("Failed to save PPM");
    }

    println!("Done: {} frames saved to {}", frames, output_dir);
}

fn save_ppm(path: &str, pixels: &[u8], width: u32, height: u32) -> std::io::Result<()> {
    let mut file = fs::File::create(path)?;
    writeln!(file, "P6\n{} {}\n255", width, height)?;
    file.write_all(pixels)?;
    Ok(())
}

fn run_headless(mut bus: Bus) {
    const FRAMES: u32 = 100;
    println!("Running {} frames without a window", FRAMES);

    for _ in 0..FRAMES {
        bus.frame();
    }
    println!("Done: PC=0x{:04X}, {} T-states", bus.cpu.regs.pc, bus.cpu.t_states);
}

/// ROM file used when none is given on the command line
const DEFAULT_ROM: &str = "ZXS48.ROM";

/// Look for the default ROM in the current folder, then next to the program,
/// then in the folders above the program (the project folder for `cargo run`)
fn find_default_rom() -> Option<std::path::PathBuf> {
    let mut folders = vec![std::path::PathBuf::from(".")];
    if let Ok(exe) = std::env::current_exe() {
        folders.extend(exe.ancestors().skip(1).take(4).map(|p| p.to_path_buf()));
    }
    folders
        .into_iter()
        .map(|dir| dir.join(DEFAULT_ROM))
        .find(|path| path.is_file())
}

/// Files named on the command line
#[derive(Default)]
struct Files<'a> {
    rom: Option<&'a str>,
    snapshot: Option<&'a str>,
    tape: Option<&'a str>,
    no_fast_load: bool,
    no_autoload: bool,
    mute_tape: bool,
}

/// Build the machine: load the ROM, then the snapshot if there is one
fn new_bus(files: &Files) -> Bus {
    let mut bus = Bus::new();

    let rom = match files.rom {
        Some(path) => path.to_string(),
        None => match find_default_rom() {
            Some(path) => path.to_string_lossy().into_owned(),
            None => {
                eprintln!(
                    "No ROM found. Name a ROM file or put {} in the current folder.",
                    DEFAULT_ROM
                );
                std::process::exit(1);
            }
        },
    };
    load_rom(&mut bus.memory, &rom);

    if let Some(path) = files.snapshot {
        match snapshot::load_file(&mut bus, path) {
            Ok(()) => println!("Loaded snapshot: {}", path),
            Err(e) => {
                eprintln!("Cannot load snapshot: {}", e);
                std::process::exit(1);
            }
        }
    }

    if let Some(path) = files.tape {
        match tape::load_file(path) {
            Ok(t) => {
                println!("Loaded tape: {}", path);
                bus.insert_tape(t);
                bus.fast_load = !files.no_fast_load;
                bus.tape_sound = !files.mute_tape;
                // With a snapshot the machine is already running. Otherwise type LOAD "".
                if files.snapshot.is_none() && !files.no_autoload {
                    bus.type_load_command();
                }
            }
            Err(e) => {
                eprintln!("Cannot load tape: {}", e);
                std::process::exit(1);
            }
        }
    }
    bus
}

fn load_rom(memory: &mut spectrust::Memory, path: &str) {
    match fs::read(path) {
        Ok(data) => {
            memory.set_rom(data);
            println!("Loaded ROM: {} ({} bytes)", path, memory.rom.len());
        }
        Err(e) => {
            eprintln!("Cannot load ROM '{}': {}", path, e);
            std::process::exit(1);
        }
    }
}