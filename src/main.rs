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
use spectrust::hud::{self, Hud, Overlay, TapeStatus, WINDOW_H, WINDOW_W};
#[cfg(feature = "video")]
use spectrust::monitor::{Input as MonitorInput, Key as MonitorKey, Monitor, WIN_H as MONITOR_H, WIN_W as MONITOR_W};
#[cfg(feature = "video")]
use sdl3::rect::Rect;
#[cfg(feature = "video")]
use sdl3::render::{BlendMode, ScaleMode};

#[cfg(feature = "video")]
use sdl3::event::{Event, WindowEvent};
#[cfg(feature = "video")]
use sdl3::mouse::MouseButton;
#[cfg(feature = "video")]
use sdl3::video::WindowPos;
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
    let mut mcp_port: Option<u16> = None;
    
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
            "--mcp-port" => match args.get(i + 1).and_then(|p| p.parse::<u16>().ok()) {
                Some(p) => {
                    mcp_port = Some(p);
                    i += 1;
                }
                None => {
                    eprintln!("--mcp-port needs a port number, for example --mcp-port 8765");
                    std::process::exit(1);
                }
            },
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
    
    #[cfg(not(feature = "mcp"))]
    if mcp_port.is_some() {
        eprintln!("This build has no MCP server. Build with --features mcp.");
        std::process::exit(1);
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
        // The memory monitor keeps its poke file next to the game file
        let game = files.snapshot.or(files.tape).map(|p| p.to_string());
        run_with_sdl(bus, notes, game, mcp_port);
    }
    
    #[cfg(not(feature = "video"))]
    {
        let _ = mcp_port;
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
    println!("  --mcp-port N           Start an MCP server on 127.0.0.1:N (needs a build with --features mcp)");
    println!("  --no-autoload          Do not type LOAD \"\" when a tape is given");
    println!("  --help, -h             Show this help");
}

/// Write the recorded keys to `keylog-<start time>.txt` in the current folder and return its name
#[cfg(feature = "video")]
fn save_key_log(bus: &Bus) -> std::io::Result<String> {
    let started = bus.recording_started();
    let path = format!("keylog-{}.txt", started.replace(':', "").replace('-', ""));
    let text = format!(
        "# Spectrust key log, recording started {}\n# columns: frame, milliseconds, key, down|up (frame and ms count from the start)\n{}",
        started,
        bus.key_log()
    );
    fs::write(&path, text)?;
    Ok(path)
}

#[cfg(feature = "video")]
fn run_with_sdl(bus: Bus, notes: Vec<String>, game: Option<String>, mcp_port: Option<u16>) {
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
    
    // Memory monitor: it lives for the whole run, so frozen values stay frozen
    // when its window is closed. F9 opens and closes the window.
    let mut monitor = Monitor::new();
    monitor.set_game_file(game.as_deref());
    monitor.load_if_exists();
    let text_input = video_subsystem.text_input();
    let main_id = canvas.window().id();
    let mut monitor_window: Option<MonitorWindow> = None;

    // The machine is shared with the MCP server thread, when there is one. The loop
    // below holds the lock for the work of a frame and lets go of it while it sleeps.
    let shared = std::sync::Arc::new(std::sync::Mutex::new(bus));
    let control = std::sync::Arc::new(spectrust::control::Control::default());
    let mut was_paused = false;
    if let Some(port) = mcp_port {
        #[cfg(feature = "mcp")]
        match spectrust::mcp::start(port, shared.clone(), control.clone()) {
            Ok(addr) => {
                println!("MCP server: http://{}/mcp", addr);
                hud.push_toast(&format!("MCP server on port {}", addr.port()));
            }
            Err(e) => eprintln!("{}", e),
        }
        #[cfg(not(feature = "mcp"))]
        let _ = port;
    }

    // Main emulation loop
    loop {
        let frame_start = Instant::now();
        let mut bus = shared.lock().unwrap_or_else(|e| e.into_inner());

        // Handle events. The two windows share one event queue, so each event is
        // sent to the window it belongs to.
        let mut quit = false;
        let mut toggle_monitor = false;
        let mut toggle_recording = false;
        let mut close_monitor = false;
        let monitor_id = monitor_window.as_ref().map(|m| m.id);
        for event in event_pump.poll_iter() {
            let for_monitor = |id: u32| Some(id) == monitor_id;
            match event {
                Event::Quit { .. } => quit = true,
                Event::KeyDown { keycode: Some(Keycode::F9), repeat: false, .. } => toggle_monitor = true,
                Event::KeyDown { keycode: Some(Keycode::F9), .. } | Event::KeyUp { keycode: Some(Keycode::F9), .. } => {}
                // F10 starts and stops the key recorder
                Event::KeyDown { keycode: Some(Keycode::F10), repeat: false, .. } => toggle_recording = true,
                Event::KeyDown { keycode: Some(Keycode::F10), .. } | Event::KeyUp { keycode: Some(Keycode::F10), .. } => {}
                Event::Window { window_id, win_event: WindowEvent::CloseRequested, .. } => {
                    if window_id == main_id {
                        quit = true;
                    } else if for_monitor(window_id) {
                        close_monitor = true;
                    }
                }
                // Keys for the monitor window never reach the Spectrum
                Event::KeyDown { window_id, keycode: Some(keycode), .. } if for_monitor(window_id) => {
                    let key = match keycode {
                        Keycode::Backspace => Some(MonitorKey::Backspace),
                        Keycode::Return | Keycode::KpEnter => Some(MonitorKey::Enter),
                        Keycode::Escape => Some(MonitorKey::Escape),
                        _ => None,
                    };
                    if let Some(key) = key {
                        monitor.input(MonitorInput::Key(key), &mut bus.memory);
                    }
                }
                Event::KeyUp { window_id, .. } if for_monitor(window_id) => {}
                Event::TextInput { window_id, text, .. } if for_monitor(window_id) => {
                    monitor.input(MonitorInput::Text(text), &mut bus.memory);
                }
                Event::MouseButtonDown { window_id, mouse_btn: MouseButton::Left, x, y, .. } if for_monitor(window_id) => {
                    monitor.input(MonitorInput::Click { x: x as i32, y: y as i32 }, &mut bus.memory);
                }
                Event::MouseButtonUp { window_id, mouse_btn: MouseButton::Left, .. } if for_monitor(window_id) => {
                    monitor.input(MonitorInput::Release, &mut bus.memory);
                }
                Event::MouseMotion { window_id, mousestate, x, y, .. } if for_monitor(window_id) => {
                    if mousestate.left() {
                        monitor.input(MonitorInput::Drag { x: x as i32, y: y as i32 }, &mut bus.memory);
                    }
                }
                Event::MouseWheel { window_id, mouse_x, mouse_y, y, .. } if for_monitor(window_id) => {
                    let dy = if y > 0.0 { 1 } else if y < 0.0 { -1 } else { 0 };
                    monitor.input(MonitorInput::Wheel { x: mouse_x as i32, y: mouse_y as i32, dy }, &mut bus.memory);
                }
                Event::KeyDown { window_id, keycode: Some(Keycode::Escape), .. } if window_id == main_id => quit = true,
                Event::KeyDown { window_id, keycode: Some(keycode), .. } if window_id == main_id => {
                    bus.key_down(keycode);
                }
                Event::KeyUp { window_id, keycode: Some(keycode), .. } if window_id == main_id => {
                    bus.key_up(keycode);
                }
                _ => {}
            }
        }
        if toggle_recording {
            if bus.is_recording() {
                let n = bus.stop_recording();
                match save_key_log(&bus) {
                    Ok(path) => {
                        println!("Key log saved: {} ({} events)", path, n);
                        hud.push_toast(&format!("Keys saved: {}", path));
                    }
                    Err(e) => {
                        eprintln!("Cannot save the key log: {}", e);
                        hud.push_toast("Cannot save the key log");
                    }
                }
            } else {
                bus.start_recording();
                println!("Recording keys (F10 stops)");
                hud.push_toast("Recording keys (F10 stops)");
            }
        }
        if quit {
            // A recording in progress is saved too
            if bus.is_recording() {
                bus.stop_recording();
                if let Ok(path) = save_key_log(&bus) {
                    println!("Key log saved: {}", path);
                }
            }
            break;
        }
        if close_monitor || (toggle_monitor && monitor_window.is_some()) {
            monitor_window = None;
        } else if toggle_monitor {
            monitor_window = MonitorWindow::open(&video_subsystem, canvas.window(), &text_input);
        }

        // Run one frame (~69888 T-states), unless the MCP server paused the machine.
        // Frozen values are written back after it.
        let paused = control.paused.load(std::sync::atomic::Ordering::SeqCst);
        if paused != was_paused {
            hud.push_toast(if paused { "Paused" } else { "Running" });
            was_paused = paused;
        }
        if !paused {
            bus.frame();
            monitor.apply_frozen(&mut bus.memory);
            // A breakpoint stops the run
            if bus.break_hit.is_some() {
                control.paused.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        }
        monitor.tick();
        hud.set_frozen(monitor.frozen_count() > 0);

        // Send this frame's audio to the output device
        let samples = bus.audio.take_samples();
        if let Some(stream) = &audio_stream {
            // Skip a frame of audio if more than 4 frames are already queued (keeps latency low)
            let queued = stream.queued_bytes().unwrap_or(0) as usize;
            if queued < 4 * SAMPLES_PER_FRAME * 2 && !samples.is_empty() {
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

        // The monitor window: stay next to the main window, then draw
        if let Some(mon) = monitor_window.as_mut() {
            mon.follow(canvas.window());
            monitor.draw(&mut mon.overlay, &bus.memory, &bus.cpu.regs);
            mon.show(&event_pump);
        }

        // Let go of the machine while sleeping, so the MCP server can use it
        drop(bus);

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
    
    let t_states = shared.lock().unwrap_or_else(|e| e.into_inner()).cpu.t_states;
    println!("\nExiting... Total T-states: {}", t_states);
}

/// The second window, with the memory monitor. It has no renderer: the pixels of
/// the overlay are copied to the window surface.
#[cfg(feature = "video")]
struct MonitorWindow {
    window: sdl3::video::Window,
    id: u32,
    overlay: Overlay,
    /// Where the window was put last, to move it only when the main window moves
    placed_at: (i32, i32),
}

#[cfg(feature = "video")]
impl MonitorWindow {
    /// Gap between the two windows, in pixels
    const GAP: i32 = 8;

    /// Open the window to the right of the main window
    fn open(video: &sdl3::VideoSubsystem, main: &sdl3::video::Window, text_input: &sdl3::keyboard::TextInputUtil) -> Option<MonitorWindow> {
        let at = Self::place_next_to(main);
        let window = match video.window("Spectrust memory monitor", MONITOR_W as u32, MONITOR_H as u32).position(at.0, at.1).build() {
            Ok(w) => w,
            Err(e) => {
                eprintln!("Cannot open the monitor window: {}", e);
                return None;
            }
        };
        // Typed text goes to this window as TextInput events
        text_input.start(&window);
        Some(MonitorWindow { id: window.id(), window, overlay: Overlay::new(MONITOR_W, MONITOR_H), placed_at: at })
    }

    fn place_next_to(main: &sdl3::video::Window) -> (i32, i32) {
        let (x, y) = main.position();
        let (w, _) = main.size();
        (x + w as i32 + Self::GAP, y)
    }

    /// Move along when the main window moves or changes size
    fn follow(&mut self, main: &sdl3::video::Window) {
        let at = Self::place_next_to(main);
        if at != self.placed_at {
            self.window.set_position(WindowPos::Positioned(at.0), WindowPos::Positioned(at.1));
            self.placed_at = at;
        }
    }

    /// Copy the overlay to the window
    fn show(&mut self, pump: &sdl3::EventPump) {
        let Ok(mut surface) = self.window.surface(pump) else { return };
        let (w, h) = (self.overlay.width as u32, self.overlay.height as u32);
        if let Ok(mut source) = sdl3::surface::Surface::from_data(&mut self.overlay.pixels, w, h, w * 4, PixelFormat::RGBA32) {
            // Copy the pixels as they are, so the rounded corners are not blended
            let _ = source.set_blend_mode(sdl3::render::BlendMode::None);
            let _ = source.blit(None, &mut surface, None);
        }
        let _ = surface.update_window();
    }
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
    texture
        .with_lock(None, |buffer: &mut [u8], pitch: usize| video.compose_rgb(buffer, pitch))
        .unwrap();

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