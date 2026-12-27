//! The BorrowDisc window: the emulator screen, the disc deck and the shelf.

// Release builds are started from a shortcut: no console window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod deck;
mod view;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::{Duration, Instant};

use borrowdisc_core::system::System;
use borrowdisc_data::{BiosChoice, DataDir};
use eframe::egui;

use crate::deck::{Deck, Disc, Effect, Phase};

/// UNVERIFIED for PAL: games are paced at the NTSC rate (psx-spx: 59.826 Hz).
const FRAME_TIME: Duration = Duration::from_nanos(16_715_000);

/// What the user asked for.
enum Action {
    Boot,
    StartOver,
    ToggleLid,
    Insert(Disc),
    CodesChosen,
    OpenFolder,
    Rescan,
}

/// What the data folder holds, read at start and on request.
struct Library {
    data: Option<DataDir>,
    /// The BIOS to boot, or why there is none.
    bios: Result<PathBuf, String>,
    games: Vec<String>,
}

impl Library {
    fn scan() -> Self {
        let Some(data) = DataDir::default_location() else {
            return Self {
                data: None,
                bios: Err("Cannot find your Documents folder.".to_owned()),
                games: Vec::new(),
            };
        };
        let bios = find_bios(&data);
        let games = data.games().unwrap_or_default();
        Self {
            data: Some(data),
            bios,
            games,
        }
    }
}

fn find_bios(data: &DataDir) -> Result<PathBuf, String> {
    let fail = |error| format!("{}: {error}", data.root().display());
    data.create().map_err(fail)?;
    let folder = data.bios_dir();
    let folder = folder.display();
    match data.bios().map_err(fail)? {
        BiosChoice::Found(path) => Ok(path),
        BiosChoice::Missing => Err(format!("No BIOS found. Copy your 512 KB dump to {folder}")),
        BiosChoice::Ambiguous(names) => Err(format!(
            "Several BIOS files in {folder} ({}). Set `bios` in settings.ini.",
            names.join(", ")
        )),
    }
}

fn boot(bios: &Path) -> Result<System, String> {
    let image = std::fs::read(bios).map_err(|e| format!("{}: {e}", bios.display()))?;
    System::with_bios(&image).map_err(|e| format!("{}: {e:?}", bios.display()))
}

/// Shows a folder in the system file manager.
fn open_folder(path: &Path) -> std::io::Result<()> {
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    Command::new(program).arg(path).spawn().map(drop)
}

struct App {
    library: Library,
    deck: Deck,
    /// Which cheat codes are ticked.
    codes: [bool; 4],
    /// `None` while the console is off.
    system: Option<System>,
    texture: Option<egui::TextureHandle>,
    next_frame: Instant,
    /// Emulation stopped on something it cannot do yet.
    halted: bool,
    error: Option<String>,
}

impl App {
    fn new() -> Self {
        Self {
            library: Library::scan(),
            deck: Deck::default(),
            codes: [true, false, true, false],
            system: None,
            texture: None,
            next_frame: Instant::now(),
            halted: false,
            error: None,
        }
    }

    /// Turns the console off and forgets its picture and errors.
    fn power_off(&mut self) {
        self.system = None;
        self.texture = None;
        self.halted = false;
        self.error = None;
    }

    fn follow(&mut self, effect: Effect) {
        match effect {
            Effect::None => {}
            Effect::PowerOff => self.power_off(),
            Effect::Boot => {
                self.power_off();
                let result = match &self.library.bios {
                    Ok(path) => boot(path),
                    Err(message) => Err(message.clone()),
                };
                match result {
                    Ok(system) => {
                        self.system = Some(system);
                        self.next_frame = Instant::now();
                    }
                    Err(message) => self.error = Some(message),
                }
            }
        }
    }

    fn apply(&mut self, action: Action) {
        match action {
            Action::Boot => {
                let effect = self.deck.power_on();
                self.follow(effect);
            }
            Action::ToggleLid => {
                let effect = self.deck.toggle_lid();
                self.follow(effect);
            }
            Action::Insert(disc) => self.deck.insert(disc),
            Action::CodesChosen => self.deck.codes_chosen(),
            Action::StartOver => {
                self.power_off();
                self.deck = Deck::default();
            }
            Action::Rescan => {
                self.error = None;
                self.library = Library::scan();
            }
            Action::OpenFolder => {
                if let Some(data) = &self.library.data
                    && let Err(error) = open_folder(data.root())
                {
                    self.error = Some(format!("Cannot open the folder: {error}"));
                }
            }
        }
    }

    /// The console runs while it is on and the lid is closed.
    fn emulating(&self) -> bool {
        self.system.is_some() && !self.deck.lid_open && !self.halted
    }

    fn emulate_frame(&mut self) {
        let Some(system) = &mut self.system else {
            return;
        };
        if let Err(stop) = system.run_frame() {
            self.halted = true;
            self.error = Some(format!(
                "Not supported yet: opcode {:#010x} at {:#010x}",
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

    fn header(&self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("BorrowDisc")
                    .size(34.0)
                    .strong()
                    .color(view::INK),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mut add = |ui: &mut egui::Ui, label: &str, enabled: bool, action: Action| {
                    let button = view::button(label, egui::Color32::TRANSPARENT, view::INK)
                        .stroke(egui::Stroke::new(1.5, view::INK))
                        .min_size(egui::vec2(0.0, 40.0));
                    if ui.add_enabled(enabled, button).clicked() {
                        actions.push(action);
                    }
                };
                add(ui, "Start over", true, Action::StartOver);
                add(ui, "Data folder", true, Action::OpenFolder);
                add(ui, "Rescan", true, Action::Rescan);
                add(ui, "Boot BIOS", self.library.bios.is_ok(), Action::Boot);
            });
        });
    }

    fn screen(&mut self, ui: &mut egui::Ui, size: egui::Vec2, actions: &mut Vec<Action>) {
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        ui.painter()
            .rect_filled(rect, egui::CornerRadius::same(22), view::SCREEN);
        match self.deck.phase {
            Phase::Idle => view::on_screen(ui, rect, |ui| {
                ui.add_space(ui.available_height() / 2.0 - 40.0);
                ui.vertical_centered(|ui| {
                    view::title(ui, "No disc", 32.0);
                    view::muted(ui, "Pick a disc from the shelf, then close the lid.");
                });
            }),
            Phase::Codes => view::on_screen(ui, rect, |ui| {
                if view::codes_panel(ui, &mut self.codes) {
                    actions.push(Action::CodesChosen);
                }
            }),
            Phase::Swap => view::on_screen(ui, rect, |ui| {
                view::swap_panel(ui, &self.deck, &self.codes);
            }),
            Phase::Game => self.game(ui, rect),
        }
        if let Some(message) = self.error.as_ref().or(self.library.bios.as_ref().err()) {
            let builder = egui::UiBuilder::new()
                .max_rect(rect.shrink(16.0))
                .layout(egui::Layout::bottom_up(egui::Align::Min));
            ui.new_child(builder).colored_label(view::ORANGE, message);
        }
    }

    /// The picture of the running console inside the screen panel.
    fn game(&self, ui: &mut egui::Ui, rect: egui::Rect) {
        if let Some(texture) = &self.texture {
            // The picture fills a 4:3 screen whatever its resolution.
            let room = rect.shrink(16.0);
            let width = room.width().min(room.height() * 4.0 / 3.0);
            let picture =
                egui::Rect::from_center_size(room.center(), egui::vec2(width, width * 3.0 / 4.0));
            egui::Image::new((texture.id(), picture.size())).paint_at(ui, picture);
        }
        let notes = [
            self.deck
                .lid_open
                .then_some("Lid open. Close it to continue."),
            self.deck
                .running
                .is_some()
                .then_some("Reading discs is not supported yet: only the BIOS runs."),
        ];
        let mut top = rect.left_top() + egui::vec2(24.0, 22.0);
        for note in notes.into_iter().flatten() {
            let font = egui::FontId::proportional(15.0);
            let galley = ui
                .painter()
                .layout_no_wrap(note.to_owned(), font, view::ON_SCREEN);
            let back = egui::Rect::from_min_size(top, galley.size() + egui::vec2(32.0, 20.0));
            ui.painter()
                .rect_filled(back, egui::CornerRadius::same(10), view::SCREEN);
            ui.painter()
                .galley(top + egui::vec2(16.0, 10.0), galley, view::ON_SCREEN);
            top.y += back.height() + 8.0;
        }
    }

    fn deck_column(&self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        ui.vertical_centered(|ui| {
            if view::console(ui, &self.deck) {
                actions.push(Action::ToggleLid);
            }
            ui.add_space(18.0);
            let text = match &self.deck.disc {
                Some(disc) => format!("{} in the deck", disc.name),
                None => "The deck is empty".to_owned(),
            };
            ui.label(egui::RichText::new(text).size(16.0));
            let label = if self.deck.lid_open {
                "Close lid"
            } else {
                "Open lid"
            };
            let button = view::button(label, view::INK, egui::Color32::WHITE)
                .min_size(egui::vec2(340.0, 56.0));
            if ui.add(button).clicked() {
                actions.push(Action::ToggleLid);
            }
        });
    }

    fn page(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        self.header(ui, actions);
        ui.add_space(10.0);
        view::step_bar(ui, self.deck.step());
        ui.add_space(14.0);

        const DECK_WIDTH: f32 = 380.0;
        const ROW_HEIGHT: f32 = 560.0;
        let gap = 24.0;
        let screen_width = (ui.available_width() - DECK_WIDTH - gap).max(420.0);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            self.screen(ui, egui::vec2(screen_width, ROW_HEIGHT), actions);
            ui.allocate_ui(egui::vec2(DECK_WIDTH, ROW_HEIGHT), |ui| {
                self.deck_column(ui, actions);
            });
        });

        ui.add_space(14.0);
        ui.label(egui::RichText::new("Shelf").size(22.0).strong());
        let samples = self.library.games.is_empty();
        if samples {
            ui.label("Sample discs: put your own .cue, .iso or .chd files in the games folder.");
        }
        let discs: Vec<Disc> = if samples {
            view::SAMPLES.map(Disc::from_file_name).to_vec()
        } else {
            self.library
                .games
                .iter()
                .map(|file| Disc::from_file_name(file))
                .collect()
        };
        if let Some(disc) = view::shelf(ui, &discs, self.deck.disc.as_ref()) {
            actions.push(Action::Insert(disc));
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if !self.emulating() {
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
        let mut actions = Vec::new();
        let frame = egui::Frame::NONE.fill(view::PAGE).inner_margin(24);
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            ui.visuals_mut().override_text_color = Some(view::INK);
            egui::ScrollArea::vertical()
                .auto_shrink(false)
                .show(ui, |ui| {
                    // Keep clear of the scroll bar.
                    ui.set_width(ui.available_width() - 12.0);
                    self.page(ui, &mut actions);
                });
        });

        if !actions.is_empty() {
            for action in actions {
                self.apply(action);
            }
            ui.ctx().request_repaint();
        }
    }
}

fn main() -> ExitCode {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1280.0, 960.0]),
        ..Default::default()
    };
    let app = App::new();
    match eframe::run_native(
        "BorrowDisc",
        options,
        Box::new(|context| {
            context.egui_ctx.set_theme(egui::Theme::Light);
            Ok(Box::new(app))
        }),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("cannot open the window: {error}");
            ExitCode::FAILURE
        }
    }
}
