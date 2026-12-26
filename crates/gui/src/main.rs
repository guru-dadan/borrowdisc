//! The BorrowDisc window: boots the BIOS from the data folder and shows the
//! picture.

// Release builds are started from a shortcut: no console window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::io::Write;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use borrowdisc_core::system::System;
use borrowdisc_data::{BiosChoice, DataDir};
use eframe::egui;

/// UNVERIFIED for PAL: games are paced at the NTSC rate (psx-spx: 59.826 Hz).
const FRAME_TIME: Duration = Duration::from_nanos(16_715_000);

struct App {
    /// `None` if booting failed; `error` then says why.
    system: Option<System>,
    texture: Option<egui::TextureHandle>,
    next_frame: Instant,
    /// Why there is no picture, or why it stopped.
    error: Option<String>,
}

impl App {
    fn emulate_frame(&mut self) {
        let Some(system) = &mut self.system else {
            return;
        };
        if let Err(stop) = system.run_frame() {
            self.error = Some(format!(
                "Not implemented yet: opcode {:#010x} at {:#010x}",
                stop.opcode, stop.pc
            ));
        }
        let text = system.take_tty();
        // Losing console output must not stop the emulator.
        let _ = std::io::stdout().write_all(&text);
    }

    fn update_texture(&mut self, ctx: &egui::Context) {
        let Some(system) = &self.system else {
            return;
        };
        let frame = system.bus.gpu.frame();
        let image =
            egui::ColorImage::from_rgba_unmultiplied([frame.width, frame.height], &frame.rgba);
        let options = egui::TextureOptions::LINEAR;
        match &mut self.texture {
            Some(texture) => texture.set(image, options),
            None => self.texture = Some(ctx.load_texture("screen", image, options)),
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if self.error.is_some() {
            return;
        }
        let now = Instant::now();
        if now >= self.next_frame {
            self.emulate_frame();
            self.update_texture(ctx);
            // Do not try to catch up after a stall.
            self.next_frame = (self.next_frame + FRAME_TIME).max(now);
        }
        ctx.request_repaint_after(self.next_frame.saturating_duration_since(Instant::now()));
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let black = egui::Frame::NONE.fill(egui::Color32::BLACK);
        egui::CentralPanel::default().frame(black).show(ui, |ui| {
            if let Some(error) = &self.error {
                ui.colored_label(egui::Color32::LIGHT_RED, error);
            }
            if let Some(texture) = &self.texture {
                // The picture fills a 4:3 screen whatever its resolution.
                let room = ui.available_size();
                let width = room.x.min(room.y * 4.0 / 3.0);
                let size = egui::vec2(width, width * 3.0 / 4.0);
                ui.centered_and_justified(|ui| {
                    ui.add(egui::Image::new((texture.id(), size)));
                });
            }
        });
    }
}

fn boot() -> Result<System, String> {
    let data = DataDir::default_location().ok_or("cannot find your documents folder")?;
    let fail = |error| format!("{}: {error}", data.root().display());
    data.create().map_err(fail)?;
    let folder = data.bios_dir();
    let folder = folder.display();
    let path = match data.bios().map_err(fail)? {
        BiosChoice::Found(path) => path,
        BiosChoice::Missing => {
            return Err(format!("no BIOS found: copy your 512 KB dump to {folder}"));
        }
        BiosChoice::Ambiguous(names) => {
            return Err(format!(
                "several BIOS files in {folder} ({}): set `bios` in settings.ini",
                names.join(", ")
            ));
        }
    };
    let image = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    System::with_bios(&image).map_err(|e| format!("{}: {e:?}", path.display()))
}

fn main() -> ExitCode {
    // Shown in the window: a shortcut has no console to print to.
    let (system, error) = match boot() {
        Ok(system) => (Some(system), None),
        Err(message) => (None, Some(format!("{message}\n\nThen restart BorrowDisc."))),
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([960.0, 720.0]),
        ..Default::default()
    };
    let app = App {
        system,
        texture: None,
        next_frame: Instant::now(),
        error,
    };
    match eframe::run_native("BorrowDisc", options, Box::new(|_| Ok(Box::new(app)))) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("cannot open the window: {error}");
            ExitCode::FAILURE
        }
    }
}
