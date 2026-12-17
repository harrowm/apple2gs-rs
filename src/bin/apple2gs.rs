//! Windowed front end: `cargo run --release --features gui --bin apple2gs -- roms/ROM3.bin [disk.2mg|disk.po]`
//!
//! Runs the emulator in real time, shows the 720x480 frame (640x400 picture and border), forwards typed keys, and plays audio.
use apple2gs_rs::machine::debug::Stop;
use apple2gs_rs::machine::{FloppySlot, Gs, clock, video};
use apple2gs_rs::settings::Settings;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use eframe::egui;
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

struct App {
    gs: Gs,
    texture: Option<egui::TextureHandle>,
    audio: Arc<Mutex<Vec<f32>>>,
    last: std::time::Instant,
    debt: f64,
    frames: u64,
    _stream: Option<cpal::Stream>,
    paused: bool,
    /// Instructions to run on the next frame while paused (the Step menu item).
    step_pending: u32,
    speed: f64,
    /// Run flat out: use the whole frame budget instead of pacing to real time.
    max_speed: bool,
    breakpoints: BTreeSet<u32>,
    bp_text: String,
    mem_text: String,
    mem_addr: u32,
    show_regs: bool,
    show_dis: bool,
    show_mem: bool,
    show_bp: bool,
    show_hw: bool,
    status: String,
    muted: bool,
    /// Play through a stereo card on the J25 connector instead of the built-in mono jack.
    stereo: bool,
    volume: f32,
    integer_scaling: bool,
    /// Letters typed are made upper case, and the modifier register shows Caps Lock.
    caps_lock: bool,
    fullscreen: bool,
    quick_state: Option<Vec<u8>>,
    about_open: bool,
    mouse_captured: bool,
    /// F9 released the mouse while the pointer is still over the screen: stay released until it leaves.
    capture_suppressed: bool,
    /// Where the pointer was last frame while captured, to turn its motion into counts.
    last_pointer: Option<egui::Pos2>,
    /// The pointer was just captured: the emulated pointer is being pushed into the top-left corner
    /// (the toolbox clamps it there) so it can then be moved to where the host pointer is.
    syncing_pointer: bool,
    /// Host-pointer motion not yet turned into whole mouse counts.
    mouse_rem: (f32, f32),
    /// Mouse counts per host point of motion.
    mouse_speed: f32,
    /// The settings as last written to disk (see `save_settings_if_changed`).
    saved_settings: Settings,
    /// Where the emulated screen was drawn last frame, and its size in host points per canvas pixel.
    screen_rect: Option<egui::Rect>,
    display_scale: f32,
    /// Height of the menu bar as last drawn, for sizing the window.
    /// Window size minus the room the picture gets, measured each frame (menu bar, margins, borders).
    chrome: egui::Vec2,
    /// File name of the floppy last put in the 3.5" drive, for the Disk menu.
    floppy_name: Option<String>,
    /// Arrow keys act as a joystick on the game port (Option and Command are its buttons).
    joystick: bool,
    /// The same for the two 5.25" drives.
    floppy525_names: [Option<String>; 2],
}

/// Space around the screen, so it clears the window's rounded corners.
const BORDER: f32 = 12.0;
/// Canvas rows per mouse count vertically: the picture is 200 lines drawn double height (400 rows),
/// so one count moves the emulated pointer two canvas rows.
const LINE_SCALE: f32 = 2.0;

/// Screen height the desktop keeps for itself: the system menu bar, the Dock and this window's title bar.
/// (A 934 pt screen held at most an 842 pt window.)
const SCREEN_RESERVE: f32 = 130.0;

/// Menu bar height used for the first window, before the real one has been measured.
const MENU_HEIGHT_GUESS: f32 = 34.0;

/// Window size that shows the 720x480 screen at `scale` with `chrome` (everything around the picture)
/// around it. A little slack keeps integer scaling from rounding the picture down a whole step.
fn window_size(scale: f32, chrome: egui::Vec2) -> [f32; 2] {
    [
        video::WIDTH as f32 * scale + chrome.x + 1.0,
        video::HEIGHT as f32 * scale + chrome.y + 1.0,
    ]
}

fn parse_hex(s: &str) -> Option<u32> {
    u32::from_str_radix(
        s.trim().trim_start_matches('$').trim_start_matches("0x"),
        16,
    )
    .ok()
}

impl App {
    /// The settings as they are now.
    fn settings(&self) -> Settings {
        Settings {
            ram_kb: self.gs.hw.ram_kb(),
            speed: self.speed,
            max_speed: self.max_speed,
            volume: self.volume,
            muted: self.muted,
            integer_scaling: self.integer_scaling,
            caps_lock: self.caps_lock,
            mouse_speed: self.mouse_speed,
            ntsc: self.gs.hw.ntsc,
            stereo: self.stereo,
        }
    }

    /// Write the settings out when they have changed.
    fn save_settings_if_changed(&mut self) {
        let now = self.settings();
        if now != self.saved_settings {
            if let Err(message) = now.save() {
                self.status = format!("Cannot save the settings: {message}");
            }
            self.saved_settings = now; // even on failure, so it does not retry every frame
        }
    }

    /// Capture the mouse: hide the host pointer and feed its motion to the emulated ADB mouse. This
    /// happens by itself while the pointer is over the screen and ends when it leaves. The ADB mouse
    /// reports *relative* motion and the IIGS draws its own pointer, so there is no way to map absolute
    /// positions: the host pointer is taken over while you use the emulated one. It is not locked, so
    /// moving it off the screen is what releases it.
    fn set_mouse_capture(&mut self, ctx: &egui::Context, on: bool) {
        if on == self.mouse_captured {
            return;
        }
        self.mouse_captured = on;
        self.mouse_rem = (0.0, 0.0);
        self.last_pointer = None;
        self.syncing_pointer = on;
        if on {
            // The ADB mouse only reports motion, so the emulated pointer could be anywhere. Slam it
            // into the top-left corner; `sync_pointer` then moves it to the host pointer's position.
            self.gs.hw.adb.mouse_move(-2048, -2048);
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::CursorVisible(!on));
        if !on {
            self.gs.hw.adb.mouse_button(false);
        }
    }

    /// Once the corner reset has been read, move the emulated pointer to where the host pointer is.
    fn sync_pointer(&mut self, ctx: &egui::Context) {
        if !self.syncing_pointer || !self.gs.hw.adb.mouse_idle() {
            return;
        }
        self.syncing_pointer = false;
        let pos = ctx.input(|i| i.pointer.latest_pos());
        if let (Some(pos), Some(rect)) = (pos, self.screen_rect) {
            let k = self.mouse_speed / self.display_scale;
            // The rect includes the border; the emulated pointer's 0,0 is the picture's corner.
            let (bx, by) = (
                video::BORDER_X as f32 * self.display_scale,
                video::BORDER_Y as f32 * self.display_scale,
            );
            let dx = (pos.x - rect.min.x - bx).max(0.0) * k;
            let dy = (pos.y - rect.min.y - by).max(0.0) * k / LINE_SCALE;
            self.gs
                .hw
                .adb
                .mouse_move(dx.round() as i32, dy.round() as i32);
        }
        self.last_pointer = pos;
    }

    // ---- Save states ----------------------------------------------------------------------

    fn quick_save(&mut self) {
        self.status = match self.gs.save_state() {
            Ok(state) => {
                self.quick_state = Some(state);
                "Quick-saved (F7 to restore)".to_string()
            }
            Err(e) => format!("Cannot save state: {e}"),
        };
    }

    fn quick_load(&mut self) {
        let Some(state) = self.quick_state.clone() else {
            self.status = "Nothing quick-saved yet (F6 saves)".to_string();
            return;
        };
        self.restore(&state, "Quick-saved state restored");
    }

    fn restore(&mut self, state: &[u8], ok: &str) {
        self.status = match self.gs.load_state(state) {
            Ok(()) => {
                self.audio.lock().unwrap().clear();
                self.debt = 0.0;
                ok.to_string()
            }
            Err(e) => format!("Cannot load state: {e}"),
        };
    }

    fn save_state_file(&mut self) {
        let picked = rfd::FileDialog::new()
            .set_title("Save state")
            .add_filter("Apple IIGS saved states", &["a2gsstate"])
            .set_file_name("apple2gs.a2gsstate")
            .save_file();
        let Some(path) = picked else { return };
        self.status = match self
            .gs
            .save_state()
            .and_then(|state| std::fs::write(&path, state).map_err(|e| e.to_string()))
        {
            Ok(()) => format!("Saved state to {}", path.display()),
            Err(e) => format!("Cannot save state: {e}"),
        };
    }

    fn load_state_file(&mut self) {
        let picked = rfd::FileDialog::new()
            .set_title("Load state")
            .add_filter("Apple IIGS saved states", &["a2gsstate"])
            .pick_file();
        let Some(path) = picked else { return };
        match std::fs::read(&path) {
            Ok(state) => self.restore(&state, &format!("Restored {}", path.display())),
            Err(e) => self.status = format!("Cannot read {}: {e}", path.display()),
        }
    }

    fn about_window(&mut self, ctx: &egui::Context) {
        if !self.about_open {
            return;
        }
        let mut close = false;
        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of("about"),
            egui::ViewportBuilder::default()
                .with_title("About apple2gs-rs")
                .with_inner_size([520.0, 480.0]),
            |ui, _class| {
                close = ui.input(|i| i.viewport().close_requested());
                egui::CentralPanel::default().show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, about_contents);
                });
            },
        );
        self.about_open &= !close;
    }

    fn menus(&mut self, root: &mut egui::Ui) {
        egui::Panel::top("menu").show(root, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                ui.menu_button("File", |ui| {
                    if ui.button("Save state...").clicked() {
                        self.save_state_file();
                        ui.close();
                    }
                    if ui.button("Load state...").clicked() {
                        self.load_state_file();
                        ui.close();
                    }
                    if ui.button("Quick save (F6)").clicked() {
                        self.quick_save();
                        ui.close();
                    }
                    if ui
                        .add_enabled(
                            self.quick_state.is_some(),
                            egui::Button::new("Quick load (F7)"),
                        )
                        .clicked()
                    {
                        self.quick_load();
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Quit").clicked() {
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
                ui.menu_button("Run", |ui| {
                    if ui.button("Reset (F12)").clicked() {
                        self.gs.reset();
                        self.paused = false;
                        ui.close();
                    }
                    let label = if self.paused { "Resume" } else { "Pause" };
                    if ui.button(label).clicked() {
                        self.paused = !self.paused;
                        ui.close();
                    }
                    if ui
                        .add_enabled(self.paused, egui::Button::new("Step instruction"))
                        .clicked()
                    {
                        self.step_pending += 1;
                    }
                    ui.horizontal(|ui| {
                        ui.add_enabled(
                            !self.max_speed,
                            egui::Slider::new(&mut self.speed, 0.1..=32.0)
                                .logarithmic(true)
                                .text("speed"),
                        );
                        if ui.button("1x").clicked() {
                            self.speed = 1.0;
                            self.max_speed = false;
                        }
                        ui.toggle_value(&mut self.max_speed, "Max");
                    });
                });
                ui.menu_button("Disk", |ui| {
                    let name = |n: &Option<String>, has: bool| match (has, n) {
                        (true, Some(n)) => n.clone(),
                        (true, None) => "disk".to_string(),
                        (false, _) => "empty".to_string(),
                    };
                    ui.label(format!(
                        "3.5\" drive: {}",
                        name(&self.floppy_name, self.gs.hw.iwm.drives[0].disk.is_some())
                    ));
                    for d in 0..2 {
                        ui.label(format!(
                            "5.25\" drive {}: {}",
                            d + 1,
                            name(
                                &self.floppy525_names[d],
                                self.gs.hw.iwm.drives525[d].disk.is_some()
                            )
                        ));
                    }
                    for (i, u) in self.gs.hw.smartport.units.iter().enumerate() {
                        let name = u.path.as_ref().and_then(|p| p.file_name()).map_or(
                            "(unnamed)".to_string(),
                            |n| n.to_string_lossy().into_owned(),
                        );
                        ui.label(format!("Unit {}: {name}", i + 1));
                    }
                    ui.separator();
                    if ui
                        .button("Insert floppy (3.5\" or 5.25\", read-only)...")
                        .on_hover_text(
                            "Real drive: the ROM's own driver reads it. Reset to boot it.",
                        )
                        .clicked()
                    {
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter(
                                "Floppy images",
                                &["po", "2mg", "2img", "dsk", "do", "nib", "woz"],
                            )
                            .pick_file()
                        {
                            let file = path.file_name().map(|n| n.to_string_lossy().into_owned());
                            self.status = match self.gs.insert_floppy(&path) {
                                Ok(slot) => {
                                    let which = match slot {
                                        FloppySlot::ThreeFive => {
                                            self.floppy_name = file;
                                            "3.5\" drive".to_string()
                                        }
                                        FloppySlot::FiveTwentyFive(d) => {
                                            self.floppy525_names[d] = file;
                                            format!("5.25\" drive {}", d + 1)
                                        }
                                    };
                                    format!("Floppy in the {which} (Reset to boot): {}", path.display())
                                }
                                Err(e) => format!("{}: {e}", path.display()),
                            };
                        }
                        ui.close();
                    }
                    if ui.button("Insert disk images...").clicked() {
                        // Several can be selected at once; each becomes the next unit, in the
                        // order chosen. GS/OS only looks for devices at start-up, so Reset after.
                        if let Some(paths) = rfd::FileDialog::new()
                            .add_filter("Disk images", &["po", "2mg", "2img", "hdv"])
                            .pick_files()
                        {
                            let mut messages = Vec::new();
                            for path in &paths {
                                match self.gs.insert_disk(path, true) {
                                    Ok(()) => messages.push(format!("{}", path.display())),
                                    Err(e) => messages.push(format!("{}: {e:?}", path.display())),
                                }
                            }
                            self.status = format!(
                                "Inserted {} image(s), now {} unit(s) (Reset to boot): {}",
                                paths.len(),
                                self.gs.hw.smartport.units.len(),
                                messages.join(", ")
                            );
                        }
                        ui.close();
                    }
                    if ui.button("New blank 32 MB volume...").clicked() {
                        if let Some(path) =
                            rfd::FileDialog::new().set_file_name("Blank.po").save_file()
                        {
                            let name = path
                                .file_stem()
                                .map_or(String::new(), |s| s.to_string_lossy().into());
                            let mut image =
                                apple2gs_rs::machine::smartport::blank_prodos_volume(&name, 65_535);
                            // Make it bootable by borrowing the boot blocks of the disk in unit 1.
                            if let Some(boot) = self.gs.hw.smartport.boot_blocks() {
                                image[..1024].copy_from_slice(boot);
                            }
                            self.status = match std::fs::write(&path, &image)
                                .map_err(|e| e.to_string())
                                .and_then(|()| {
                                    self.gs
                                        .insert_disk(&path, true)
                                        .map_err(|e| format!("{e:?}"))
                                }) {
                                Ok(()) => format!("Created and inserted {}", path.display()),
                                Err(e) => format!("{}: {e}", path.display()),
                            };
                        }
                        ui.close();
                    }
                });
                ui.menu_button("Sound", |ui| {
                    if self._stream.is_none() {
                        ui.label("No audio device available");
                    }
                    ui.checkbox(&mut self.muted, "Mute");
                    ui.add(egui::Slider::new(&mut self.volume, 0.0..=1.0).text("volume"));
                    ui.checkbox(&mut self.stereo, "Stereo")
                        .on_hover_text(
                            "Oscillators on even channels play left and odd ones right, as with a stereo card on the \
                             sound connector. Off: the built-in mono jack, everything summed.",
                        );
                    ui.label("Sound plays at normal speed or slower.");
                });
                ui.menu_button("Hardware", |ui| {
                    if ui.button("Power cycle").on_hover_text("Restart as if switched off and on; a floppy the program ejected is put back").clicked() {
                        self.gs.power_cycle();
                        self.paused = false;
                        ui.close();
                    }
                    ui.checkbox(&mut self.gs.hw.ntsc, "NTSC colour (composite artifacts)")
                        .on_hover_text(
                            "Draw hi-res and double hi-res as a composite colour monitor does: \
                             dithered dots blend into new colours. Off: plain RGB colours.",
                        );
                    ui.menu_button("Memory", |ui| {
                        // 256 KB: ROM 00/01 base. 1 MB: ROM 03 base. Up to 4 MB more on a memory
                        // card gives 5 MB; the architecture allows 8 MB of fast RAM.
                        let current = self.gs.hw.ram_kb();
                        for (label, kb) in [
                            ("256 KB (ROM 01 stock)", 256),
                            ("512 KB", 512),
                            ("1 MB (ROM 03 stock)", 1024),
                            ("1.25 MB (ROM 03 + 256 KB card)", 1280),
                            ("1.5 MB (ROM 03 + 512 KB card)", 1536),
                            ("2 MB (ROM 03 + 1 MB card)", 2048),
                            ("4 MB", 4096),
                            ("5 MB (ROM 03 + 4 MB card)", 5120),
                            ("8 MB (maximum)", 8192),
                        ] {
                            if ui.radio(current == kb, label).clicked() && current != kb {
                                self.status = match self.gs.set_ram_kb(kb) {
                                    Ok(()) => format!("RAM set to {kb} KB; restarted"),
                                    Err(e) => format!("{e:?}"),
                                };
                                self.paused = false;
                                ui.close();
                            }
                        }
                        ui.label("Changing it restarts the machine (RAM is cleared).");
                    });
                });
                ui.menu_button("Input", |ui| {
                    ui.add(
                        egui::Slider::new(&mut self.mouse_speed, 0.25..=4.0)
                            .logarithmic(true)
                            .text("mouse speed"),
                    );
                    ui.separator();
                    ui.checkbox(&mut self.caps_lock, "Caps Lock")
                        .on_hover_text("Type capital letters, as most Apple II software expects. The host's own Caps Lock cannot be read.");
                    ui.checkbox(&mut self.joystick, "Arrow keys are a joystick")
                        .on_hover_text("Game port axes 0 and 1; Open Apple (Command) and Option are buttons 0 and 1.");
                });
                ui.menu_button("View", |ui| {
                    for (label, scale) in [("Window size 1x", 1.0), ("Window size 2x", 2.0)] {
                        // With whole-number scaling a size the screen cannot hold would show a smaller
                        // picture than it says, so it is greyed out. 
                        let fits = !self.integer_scaling
                            || ui.ctx().input(|i| i.viewport().monitor_size).is_none_or(|m| {
                                window_size(scale, self.chrome)[1] + SCREEN_RESERVE <= m.y
                            });
                        if ui.add_enabled(fits, egui::Button::new(label)).clicked() {
                            let [w, h] = window_size(scale, self.chrome);
                            ui.ctx().send_viewport_cmd(egui::ViewportCommand::InnerSize(
                                egui::vec2(w, h),
                            ));
                            ui.close();
                        }
                    }
                    ui.separator();
                    if ui
                        .checkbox(&mut self.integer_scaling, "Integer scaling")
                        .changed()
                        && self.integer_scaling
                    {
                        // Snapping down to a whole step: shrink the window to fit the picture.
                        let scale = self.display_scale.floor().max(1.0);
                        let [w, h] = window_size(scale, self.chrome);
                        ui.ctx()
                            .send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(w, h)));
                    }
                    let mut full = self.fullscreen;
                    if ui.checkbox(&mut full, "Full screen (F11)").changed() {
                        self.fullscreen = full;
                        ui.ctx()
                            .send_viewport_cmd(egui::ViewportCommand::Fullscreen(full));
                    }
                });
                ui.menu_button("Debug", |ui| {
                    ui.checkbox(&mut self.show_regs, "CPU and controls");
                    ui.checkbox(&mut self.show_dis, "Disassembly");
                    ui.checkbox(&mut self.show_mem, "Memory");
                    ui.checkbox(&mut self.show_bp, "Breakpoints");
                    ui.checkbox(&mut self.show_hw, "Chip registers");
                });
                ui.menu_button("Help", |ui| {
                    if ui.button("About apple2gs-rs").clicked() {
                        self.about_open = true;
                        ui.close();
                    }
                });
                ui.label(&self.status);
            });
        });
    }

    fn windows(&mut self, ctx: &egui::Context) {
        let mut open = self.show_regs;
        egui::Window::new("Registers").open(&mut open).show(ctx, |ui| {
            let r = &self.gs.cpu.regs;
            ui.monospace(format!(
                "PC {:02X}:{:04X}  P {:02X} {}\nA {:04X}  X {:04X}  Y {:04X}\nS {:04X}  D {:04X}  DBR {:02X}  E {}",
                r.pbr, r.pc, r.p, flags(r.p), r.a, r.x, r.y, r.s, r.d, r.dbr, r.e as u8
            ));
            ui.monospace(format!("time {} ticks, {:.3} s", self.gs.hw.time, self.gs.hw.time as f64 / clock::MASTER_HZ));
        });
        self.show_regs = open;

        let mut open = self.show_dis;
        egui::Window::new("Disassembly")
            .open(&mut open)
            .show(ctx, |ui| {
                let pc = self.gs.cpu.regs.pc24();
                for l in self.gs.disassemble(pc, 16) {
                    let bytes: String = l.bytes.iter().map(|b| format!("{b:02X} ")).collect();
                    let mark = if self.breakpoints.contains(&l.addr) {
                        "*"
                    } else {
                        " "
                    };
                    let cur = if l.addr == pc { ">" } else { " " };
                    ui.monospace(format!("{cur}{mark}{:06X}  {bytes:<12} {}", l.addr, l.text));
                }
            });
        self.show_dis = open;

        let mut open = self.show_mem;
        egui::Window::new("Memory").open(&mut open).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("Address (hex)");
                if ui.text_edit_singleline(&mut self.mem_text).lost_focus()
                    && let Some(a) = parse_hex(&self.mem_text)
                {
                    self.mem_addr = a & 0xFF_FFF0;
                }
            });
            for row in 0..16u32 {
                let a = self.mem_addr + row * 16;
                let bytes: Vec<u8> = (0..16).map(|i| self.gs.hw.peek(a + i)).collect();
                let hex: String = bytes.iter().map(|b| format!("{b:02X} ")).collect();
                let asc: String = bytes
                    .iter()
                    .map(|&b| {
                        if (0x20..0x7F).contains(&b) {
                            b as char
                        } else {
                            '.'
                        }
                    })
                    .collect();
                ui.monospace(format!("{a:06X}  {hex} {asc}"));
            }
        });
        self.show_mem = open;

        let mut open = self.show_bp;
        egui::Window::new("Breakpoints")
            .open(&mut open)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.text_edit_singleline(&mut self.bp_text);
                    if ui.button("Add").clicked()
                        && let Some(a) = parse_hex(&self.bp_text)
                    {
                        self.breakpoints.insert(a & 0xFF_FFFF);
                    }
                });
                let mut remove = None;
                for &a in &self.breakpoints {
                    ui.horizontal(|ui| {
                        ui.monospace(format!("${a:06X}"));
                        if ui.small_button("remove").clicked() {
                            remove = Some(a);
                        }
                    });
                }
                if let Some(a) = remove {
                    self.breakpoints.remove(&a);
                }
            });
        self.show_bp = open;

        let mut open = self.show_hw;
        egui::Window::new("Hardware state").open(&mut open).show(ctx, |ui| {
            let hw = &self.gs.hw;
            ui.monospace(format!(
                "speed reg {:02X}  shadow {:02X}  newvideo {:02X}\nstate reg {:02X}  border {:02X}  text/bg {:02X}",
                hw.speed, hw.shadow.0, hw.newvideo, hw.sw.state_register(), hw.border, hw.tbcolor
            ));
        });
        self.show_hw = open;
    }
}

fn flags(p: u8) -> String {
    "NVMXDIZC"
        .chars()
        .enumerate()
        .map(|(i, c)| if p & (0x80 >> i) != 0 { c } else { '.' })
        .collect()
}

fn open_audio(queue: Arc<Mutex<Vec<f32>>>) -> Option<cpal::Stream> {
    let device = cpal::default_host().default_output_device()?;
    let config = cpal::StreamConfig {
        channels: 2,
        sample_rate: 48_000,
        buffer_size: cpal::BufferSize::Default,
    };
    let mut last = 0.0f32;
    let stream = device
        .build_output_stream(
            config,
            move |out: &mut [f32], _| {
                let mut q = queue.lock().unwrap();
                let n = out.len().min(q.len());
                out[..n].copy_from_slice(&q[..n]);
                q.drain(..n);
                // Underrun: fade out from the last sample rather than cutting to silence, which
                // would be a click.
                for o in &mut out[n..] {
                    last *= 0.995;
                    *o = last;
                }
                if n > 0 {
                    last = out[n - 1];
                }
            },
            |e| eprintln!("audio: {e}"),
            None,
        )
        .ok()?;
    stream.play().ok()?;
    Some(stream)
}

impl App {
    /// Write the BRAM out when the program has changed it.
    fn save_bram_if_changed(&mut self) {
        if let Some(bram) = self.gs.hw.rtc.take_bram_if_changed()
            && let Some(path) = Settings::bram_path()
        {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Err(e) = std::fs::write(&path, bram) {
                eprintln!("apple2gs: cannot save {}: {e}", path.display());
            }
        }
    }
}

impl eframe::App for App {
    fn on_exit(&mut self) {
        self.save_bram_if_changed();
        self.save_settings_if_changed();
    }

    fn ui(&mut self, root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = root.ctx().clone();
        let ctx = &ctx;
        // Run as much emulated time as real time has passed (capped so a stall cannot spiral).
        let now = std::time::Instant::now();
        let dt = now.duration_since(self.last).as_secs_f64().min(0.1);
        self.last = now;
        self.debt += dt * clock::MASTER_HZ;
        let mut ticks = (self.debt * self.speed) as u64;
        self.debt = 0.0;
        self.save_bram_if_changed();
        // Let the audio device set the pace at 1x: keep about 50-200 ms queued so that frame-time
        // jitter never starves it (an underrun is a click).
        if self._stream.is_some() && self.speed == 1.0 && !self.max_speed && !self.paused {
            // The queue holds left and right values alternately: two per sample.
            const LOW: usize = 2400;
            const HIGH: usize = 9600;
            let queued = self.audio.lock().unwrap().len() / 2;
            if queued < LOW {
                ticks += ((LOW - queued) as f64 / 48_000.0 * clock::MASTER_HZ) as u64;
            } else if queued > HIGH {
                ticks = 0;
            }
        }
        // A stalled frame must not run more than a second of emulated time at once.
        ticks = ticks.min(clock::MASTER_HZ as u64);

        let mut capture: Option<bool> = None;
        // A click on a menu (or any egui widget drawn over the screen) must not capture the mouse.
        let over_ui = ctx.input(|i| i.pointer.interact_pos()).is_some_and(|p| {
            ctx.layer_id_at(p)
                .is_some_and(|l| l.order != egui::Order::Background)
        }) || ctx.any_popup_open();
        // Is the pointer over the emulated screen, with nothing (a menu) in front of it?
        let over_screen = !over_ui
            && ctx
                .input(|i| i.focused.then(|| i.pointer.latest_pos()).flatten())
                .is_some_and(|p| self.screen_rect.is_some_and(|r| r.contains(p)));
        if !over_screen {
            self.capture_suppressed = false;
        }
        let mut typed = false;
        ctx.input(|i| {
            for e in &i.events {
                typed |= matches!(
                    e,
                    egui::Event::Text(_) | egui::Event::Key { pressed: true, .. }
                );
                match e {
                    egui::Event::Text(t) => {
                        for b in t.bytes().filter(u8::is_ascii) {
                            self.gs.hw.adb.key_down(if self.caps_lock {
                                b.to_ascii_uppercase()
                            } else {
                                b
                            });
                        }
                    }
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } => {
                        let ctrl = modifiers.ctrl && !modifiers.mac_cmd;
                        if let Some(code) = adb_key_for(*key, ctrl, self.joystick) {
                            self.gs.hw.adb.key_down(code);
                        }
                    }
                    _ => {}
                }
            }
            // The any-key-down flag follows the physical keys. A key pressed and released inside one
            // frame still shows as down for that frame, so the program sees it.
            if !typed && i.keys_down.is_empty() {
                self.gs.hw.adb.key_up();
            }
            let gp = &mut self.gs.hw.gameport;
            gp.connected = self.joystick;
            let axis = |lo: egui::Key, hi: egui::Key| match (i.key_down(lo), i.key_down(hi)) {
                (true, false) => 0,
                (false, true) => 255,
                _ => 127,
            };
            gp.axes[0] = axis(egui::Key::ArrowLeft, egui::Key::ArrowRight);
            gp.axes[1] = axis(egui::Key::ArrowUp, egui::Key::ArrowDown);
            // Open Apple is Command on a Mac and Alt elsewhere; Option is the Mac's Option key.
            let open_apple = i.modifiers.mac_cmd || (!cfg!(target_os = "macos") && i.modifiers.alt);
            let option = cfg!(target_os = "macos") && i.modifiers.alt;
            self.gs.hw.adb.buttons[0] = open_apple;
            self.gs.hw.adb.buttons[1] = option;
            // The modifier register: Command, Option, then Control and Shift in the low bits.
            self.gs.hw.adb.modifiers = u8::from(open_apple) << 7
                | u8::from(option) << 6
                | u8::from(self.caps_lock) << 2
                | u8::from(i.modifiers.ctrl && !i.modifiers.mac_cmd) << 1
                | u8::from(i.modifiers.shift);
            for e in &i.events {
                match e {
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        ..
                    } => {
                        if self.mouse_captured {
                            self.gs.hw.adb.mouse_button(*pressed);
                        } else if *pressed
                            && !over_ui
                            && self.screen_rect.is_some_and(|r| r.contains(*pos))
                        {
                            capture = Some(true); // the click that captures is not passed on
                            self.capture_suppressed = false;
                        }
                    }
                    egui::Event::PointerMoved(pos)
                        if self.mouse_captured && self.syncing_pointer =>
                    {
                        self.last_pointer = Some(*pos);
                    }
                    egui::Event::PointerMoved(pos) if self.mouse_captured => {
                        // The pointer is not locked, so the motion is the change in its position.
                        if let Some(last) = self.last_pointer.replace(*pos) {
                            let k = self.mouse_speed / self.display_scale;
                            self.mouse_rem.0 += (pos.x - last.x) * k;
                            self.mouse_rem.1 += (pos.y - last.y) * k / LINE_SCALE;
                            let (dx, dy) = (self.mouse_rem.0.trunc(), self.mouse_rem.1.trunc());
                            self.mouse_rem.0 -= dx;
                            self.mouse_rem.1 -= dy;
                            self.gs.hw.adb.mouse_move(dx as i32, dy as i32);
                        }
                    }
                    egui::Event::Key {
                        key: egui::Key::F9,
                        pressed: true,
                        ..
                    } => {
                        capture = Some(!self.mouse_captured);
                        // Let go for good until the pointer has left the screen and come back.
                        self.capture_suppressed = self.mouse_captured;
                    }
                    _ => {}
                }
            }
            if !i.focused && self.mouse_captured {
                capture = Some(false);
            }
        });
        if capture.is_none() {
            if !self.mouse_captured && over_screen && !self.capture_suppressed {
                capture = Some(true);
            } else if self.mouse_captured && !over_screen {
                capture = Some(false);
            }
        }
        if let Some(on) = capture {
            self.set_mouse_capture(ctx, on);
        }
        self.sync_pointer(ctx);

        if !self.paused {
            // Max: run flat out for most of a frame, in 1/60 s slices of emulated time.
            let started = std::time::Instant::now();
            let slice = (clock::MASTER_HZ / 60.0) as u64;
            // Normal speed runs the whole frame at once; a fast setting (or Max) runs in slices until
            // the 12 ms budget is spent, so the window stays responsive and the readout shows what
            // the machine can really do.
            let mut left = ticks;
            // Max spends most of the frame emulating (drawing and presenting cost about as much as
            // 12 ms of emulation, which held it near 20x); the slider keeps the window lively.
            let budget_ms = if self.max_speed { 60 } else { 12 };
            loop {
                let n = if self.max_speed {
                    slice
                } else {
                    left.min(slice * 2)
                };
                left = left.saturating_sub(n);
                if let Stop::Breakpoint(a) = self.gs.run_until(n, &self.breakpoints) {
                    self.paused = true;
                    self.status = format!("Breakpoint at ${a:06X}");
                    break;
                }
                let done = if self.max_speed { false } else { left == 0 };
                if done || started.elapsed().as_millis() >= budget_ms {
                    break;
                }
            }
        } else {
            for _ in 0..std::mem::take(&mut self.step_pending) {
                self.gs.step();
            }
        }
        self.frames += 1;
        // Not while a mouse button is down, so dragging a slider does not write a file every
        // frame: it is saved when the button is let go.
        if !ctx.input(|i| i.pointer.any_down()) {
            self.save_settings_if_changed();
        }
        let gain = if self.muted { 0.0 } else { self.volume };
        // Always two channels to the device: the built-in jack is mono, so both sides get the same.
        let pairs: Vec<(f32, f32)> = if self.stereo {
            self.gs.take_audio_stereo()
        } else {
            self.gs.take_audio().into_iter().map(|s| (s, s)).collect()
        };
        if self.speed <= 1.0 && !self.max_speed && !self.paused {
            self.audio
                .lock()
                .unwrap()
                .extend(pairs.iter().flat_map(|&(l, r)| [l * gain, r * gain]));
        }

        let frame = self
            .gs
            .hw
            .render_frame((self.frames / 30).is_multiple_of(2));
        let mut rgba = Vec::with_capacity(frame.pixels.len() * 4);
        for p in &frame.pixels {
            rgba.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8, 255]);
        }
        // Crisp pixels at whole-number scales; smooth (bilinear) otherwise, where nearest-neighbour
        // shows moire in dithered patterns such as the Tour's blue-and-white backgrounds.
        let filter = if self.integer_scaling {
            egui::TextureOptions::NEAREST
        } else {
            egui::TextureOptions::LINEAR
        };
        let image = egui::ColorImage::from_rgba_unmultiplied([video::WIDTH, video::HEIGHT], &rgba);
        match &mut self.texture {
            Some(t) => t.set(image, filter),
            None => self.texture = Some(ctx.load_texture("gs", image, filter)),
        }
        if ctx.input(|i| i.key_pressed(egui::Key::F12)) {
            self.gs.reset();
            self.paused = false;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::F11)) {
            self.fullscreen = !self.fullscreen;
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
        }
        if ctx.input(|i| i.key_pressed(egui::Key::F6)) {
            self.quick_save();
        }
        if ctx.input(|i| i.key_pressed(egui::Key::F7)) {
            self.quick_load();
        }
        self.menus(root);
        self.about_window(ctx);
        self.windows(ctx);
        let frame = egui::Frame::central_panel(&ctx.global_style()).inner_margin(BORDER);
        egui::CentralPanel::default().frame(frame).show(root, |ui| {
            if let Some(t) = &self.texture {
                let avail = ui.available_size();
                self.chrome = ctx.content_rect().size() - avail;
                let mut scale = (avail.x / video::WIDTH as f32).min(avail.y / video::HEIGHT as f32);
                if self.integer_scaling {
                    scale = scale.floor().max(1.0);
                }
                let response = ui.image((
                    t.id(),
                    egui::vec2(video::WIDTH as f32, video::HEIGHT as f32) * scale,
                ));
                self.screen_rect = Some(response.rect);
                self.display_scale = scale;
            }
        });
        ctx.request_repaint();
    }
}

const USAGE: &str = "Usage: apple2gs ROM.bin [--floppy FLOPPY_IMAGE] [--doc-wrap keep|restart] [DISK_IMAGE...]

  ROM.bin      the Apple IIGS ROM 03 image (256 KB), e.g. roms/ROM3.bin
  DISK_IMAGE   .po, .hdv, .2mg or .2img images; the first is the boot disk
  --floppy F   put a floppy image in a drive, read-only: 800K/400K in the built-in 3.5\" drive, or
               a 140K .dsk/.do/.po, .nib or .woz in the 5.25\" drive (a second one goes in drive 2).
               The ROM's own disk driver reads it: for demos and games that load raw tracks
  --doc-wrap M experiment for the sound chip: what a free-running oscillator does when it reaches the
               end of its table. keep (the default) carries the overshoot into the next loop; restart
               begins again at the first byte, so every loop is the same. Which one the chip does is
               not known (see docs/verify.md)

  -h, --help      show this help
  -V, --version   show the version";

/// The value of `--doc-wrap`: true for `restart`, false for `keep`, nothing for anything else.
fn doc_wrap(value: &str) -> Option<bool> {
    match value {
        "keep" => Some(false),
        "restart" => Some(true),
        _ => None,
    }
}

/// Handle `--help`, `--version` and unknown options before any window is opened. Returns the exit
/// status if the program should stop.
fn command_line_exit(args: &[String]) -> Option<i32> {
    let mut value_of: Option<&str> = None;
    for a in args {
        if let Some(option) = value_of.take() {
            if option == "--doc-wrap" && doc_wrap(a).is_none() {
                eprintln!("apple2gs: --doc-wrap takes keep or restart, not {a}\n\n{USAGE}");
                return Some(2);
            }
            continue;
        }
        match a.as_str() {
            "--floppy" | "--doc-wrap" => value_of = Some(a.as_str()),
            "-h" | "--help" => {
                println!("{USAGE}");
                return Some(0);
            }
            "-V" | "--version" => {
                println!("apple2gs {}", env!("CARGO_PKG_VERSION"));
                return Some(0);
            }
            o if o.starts_with('-') => {
                eprintln!("apple2gs: unknown option {o}\n\n{USAGE}");
                return Some(2);
            }
            _ => {}
        }
    }
    if args.is_empty() {
        eprintln!("{USAGE}");
        return Some(2);
    }
    None
}

/// The Apple II keyboard-register code for a host key that arrives as a key event rather than as
/// text: the editing keys, Tab, the arrows (unless they are the joystick) and Control-letter.
fn adb_key_for(key: egui::Key, ctrl: bool, joystick: bool) -> Option<u8> {
    use egui::Key;
    let name = key.name();
    let letter = name.len() == 1 && name.as_bytes()[0].is_ascii_uppercase();
    match key {
        Key::Enter => Some(0x0D),
        // The IIgs "delete" key (where a Mac has its delete key) sends $7F; a Mac's forward delete,
        // fn+delete, does the same.
        Key::Backspace | Key::Delete => Some(0x7F),
        Key::Escape => Some(0x1B),
        Key::Tab => Some(0x09),
        Key::ArrowLeft if !joystick => Some(0x08),
        Key::ArrowRight if !joystick => Some(0x15),
        Key::ArrowUp if !joystick => Some(0x0B),
        Key::ArrowDown if !joystick => Some(0x0A),
        _ if ctrl && letter => Some(name.as_bytes()[0] - b'A' + 1),
        _ => None,
    }
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(status) = command_line_exit(&args) {
        std::process::exit(status);
    }
    let mut args = args.into_iter();
    let rom_path = std::path::PathBuf::from(args.next().expect("checked above"));
    let rom = match std::fs::read(&rom_path) {
        Ok(rom) => rom,
        Err(e) => {
            eprintln!("apple2gs: cannot read the ROM: {e}");
            std::process::exit(1);
        }
    };
    let (settings, settings_problem) = Settings::load();
    let mut gs = Gs::new(rom.clone(), settings.ram_kb)
        .unwrap_or_else(|_| Gs::new(rom, 1024).expect("ROM size"));
    gs.hw.ntsc = settings.ntsc;
    gs.hw.rtc.set_from_host();
    // The BRAM (Control Panel settings) is remembered between runs.
    if let Some(saved) = Settings::bram_path().and_then(|p| std::fs::read(p).ok()) {
        gs.hw.rtc.load_bram(&saved);
    }
    // An optional character generator beside the ROM (see examples/charrom_from_dealer_disk.rs).
    if let Ok(bytes) = std::fs::read(rom_path.with_file_name("charrom.bin"))
        && !gs.hw.set_chargen(&bytes)
    {
        eprintln!("apple2gs: charrom.bin is not 1280 bytes; using the built-in font");
    }
    // An optional dump of the ADB microcontroller's ROM (4096 bytes from $1000, or 3072 from $1400).
    if let Ok(bytes) = std::fs::read(rom_path.with_file_name("adbrom.bin"))
        && !gs.hw.adb.load_micro_rom(&bytes)
    {
        eprintln!("apple2gs: adbrom.bin is not 4096 or 3072 bytes; ignoring it");
    }
    let mut floppy_name = None;
    let mut floppy525_names: [Option<String>; 2] = [None, None];
    while let Some(path) = args.next() {
        if path == "--doc-wrap" {
            match args.next().as_deref().and_then(doc_wrap) {
                Some(restart) => gs.hw.sound.doc.restart_on_wrap = restart,
                None => {
                    eprintln!("apple2gs: --doc-wrap takes keep or restart\n\n{USAGE}");
                    std::process::exit(2);
                }
            }
        } else if path == "--floppy" {
            let Some(file) = args.next() else {
                eprintln!("apple2gs: --floppy needs a file\n\n{USAGE}");
                std::process::exit(2);
            };
            let name = std::path::Path::new(&file)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned());
            match gs.insert_floppy(std::path::Path::new(&file)) {
                Ok(FloppySlot::ThreeFive) => floppy_name = name,
                Ok(FloppySlot::FiveTwentyFive(d)) => floppy525_names[d] = name,
                Err(e) => eprintln!("{file}: {e}"),
            }
        } else if let Err(e) = gs.insert_disk(std::path::Path::new(&path), true) {
            eprintln!("{path}: {e:?}");
        }
    }
    let audio = Arc::new(Mutex::new(Vec::new()));
    let stream = open_audio(audio.clone());
    let app = App {
        gs,
        texture: None,
        audio,
        last: std::time::Instant::now(),
        debt: 0.0,
        frames: 0,
        _stream: stream,
        paused: false,
        step_pending: 0,
        speed: settings.speed,
        max_speed: settings.max_speed,
        breakpoints: BTreeSet::new(),
        bp_text: String::new(),
        mem_text: String::from("0"),
        mem_addr: 0,
        show_regs: false,
        show_dis: false,
        show_mem: false,
        show_bp: false,
        show_hw: false,
        status: settings_problem.unwrap_or_default(),
        muted: settings.muted,
        stereo: settings.stereo,
        volume: settings.volume,
        integer_scaling: settings.integer_scaling,
        caps_lock: settings.caps_lock,
        fullscreen: false,
        quick_state: None,
        about_open: false,
        mouse_captured: false,
        syncing_pointer: false,
        capture_suppressed: false,
        last_pointer: None,
        mouse_rem: (0.0, 0.0),
        mouse_speed: settings.mouse_speed,
        saved_settings: settings,
        screen_rect: None,
        display_scale: 1.0,
        chrome: egui::vec2(2.0 * BORDER, MENU_HEIGHT_GUESS + 2.0 * BORDER),
        floppy_name,
        joystick: false,
        floppy525_names,
    };
    eframe::run_native(
        "Apple IIGS",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default().with_inner_size(window_size(
                1.0,
                egui::vec2(2.0 * BORDER, MENU_HEIGHT_GUESS + 2.0 * BORDER),
            )),
            ..Default::default()
        },
        Box::new(|_| Ok(Box::new(app))),
    )
}

const REPOSITORY: &str = "https://github.com/harrowm/apple2gs-rs";

fn about_contents(ui: &mut egui::Ui) {
    use egui::RichText;
    ui.heading("apple2gs-rs");
    ui.label(format!("Version {}", env!("CARGO_PKG_VERSION")));
    ui.label(
        "A cycle-accurate emulator of the Apple IIGS (1986), written in Rust as a testbed for the \
         m65c816 CPU crate.",
    );
    ui.hyperlink_to("github.com/harrowm/apple2gs-rs", REPOSITORY);
    ui.separator();

    ui.label(RichText::new("Licence").strong());
    ui.label(
        "MIT or Apache-2.0, at your option. This is a clean-room implementation: it was written \
         from published documentation and from observing the ROM run, without reading the source \
         of any other Apple IIGS emulator.",
    );
    ui.separator();

    ui.label(RichText::new("Credits").strong());
    for (name, what) in [
        (
            "Apple Computer",
            "the Apple IIgs Hardware Reference, the main source for the memory map, the video and the I/O.",
        ),
        (
            "Ensoniq",
            "the 5503 DOC datasheet, from which the sound chip is built.",
        ),
        (
            "whatisthe2gs.apple2.org.za",
            "background on the machine and its documentation.",
        ),
        (
            "m65c816",
            "the 65C816 CPU crate this emulator exists to exercise.",
        ),
    ] {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(name).strong());
            ui.label(what);
        });
    }
    ui.separator();

    ui.label(RichText::new("The IIGS's ROM").strong());
    ui.label(
        "The ROM image is not part of this project's licence and is not its authors' work: it is \
         Apple's firmware (copyright Apple Computer). You must supply your own copy; it is not \
         distributed here.",
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delete_keys_send_7f_and_control_letters_send_control_codes() {
        assert_eq!(adb_key_for(egui::Key::Backspace, false, false), Some(0x7F));
        assert_eq!(adb_key_for(egui::Key::Delete, false, false), Some(0x7F));
        assert_eq!(adb_key_for(egui::Key::Tab, false, false), Some(0x09));
        assert_eq!(adb_key_for(egui::Key::C, true, false), Some(0x03));
        assert_eq!(adb_key_for(egui::Key::Z, true, false), Some(0x1A));
        assert_eq!(
            adb_key_for(egui::Key::C, false, false),
            None,
            "plain letters come as text"
        );
    }

    #[test]
    fn doc_wrap_takes_keep_or_restart() {
        assert_eq!(doc_wrap("keep"), Some(false));
        assert_eq!(doc_wrap("restart"), Some(true));
        assert_eq!(doc_wrap("Restart"), None);
        assert_eq!(doc_wrap(""), None);
    }

    #[test]
    fn the_command_line_checks_the_doc_wrap_value_and_lets_the_rest_through() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            command_line_exit(&args(&["rom", "--doc-wrap", "restart"])),
            None
        );
        assert_eq!(
            command_line_exit(&args(&["--doc-wrap", "keep", "rom"])),
            None
        );
        assert_eq!(
            command_line_exit(&args(&["rom", "--doc-wrap", "loop"])),
            Some(2)
        );
        assert_eq!(
            command_line_exit(&args(&["rom", "--floppy", "--doc-wrap"])),
            None,
            "a value is a value, even one that looks like an option"
        );
    }

    #[test]
    fn arrows_are_the_joystick_when_it_is_on() {
        assert_eq!(adb_key_for(egui::Key::ArrowLeft, false, false), Some(0x08));
        assert_eq!(adb_key_for(egui::Key::ArrowLeft, false, true), None);
    }
}
