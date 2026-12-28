//! The cheat scanner: a window of its own that lists the codes of the
//! GameShark disc while the console runs it.

use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

use borrowdisc_core::system::System;
use borrowdisc_data::DataDir;
use eframe::egui::{self, RichText, Ui};

use crate::cheats::{self, Game};
use crate::theme;

const PAUSE: Duration = Duration::from_secs(2);

#[derive(Default)]
pub struct Scanner {
    games: Vec<Game>,
    chosen: Option<usize>,
    filter: String,
    /// As typed: a signed hexadecimal number.
    shift: String,
    scanned: Option<Instant>,
    message: String,
}

impl Scanner {
    /// Draws the window. Returns `false` once the user has closed it.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        system: Option<&System>,
        data: Option<&DataDir>,
    ) -> bool {
        // The list is only there while the disc's own program runs, so it is
        // picked up as soon as it shows.
        if let Some(system) = system
            && self.scanned.is_none_or(|at| at.elapsed() >= PAUSE)
        {
            self.scan(system);
        }
        let builder = egui::ViewportBuilder::default()
            .with_title("BorrowDisc cheat scanner")
            .with_inner_size([760.0, 560.0]);
        let id = egui::ViewportId::from_hash_of("cheat-scanner");
        ctx.show_viewport_immediate(id, builder, |ui, _| {
            let frame = egui::Frame::NONE.fill(theme::PAGE).inner_margin(16);
            egui::CentralPanel::default().frame(frame).show(ui, |ui| {
                ui.visuals_mut().override_text_color = Some(theme::INK);
                self.page(ui, system, data);
            });
            !ui.input(|input| input.viewport().close_requested())
        })
    }

    /// Keeps the longest list seen: a game loading over it leaves only pieces.
    fn scan(&mut self, system: &System) {
        self.scanned = Some(Instant::now());
        let found = cheats::scan(system.bus.ram());
        let count = |games: &[Game]| games.iter().map(|game| game.cheats.len()).sum::<usize>();
        if count(&found) > count(&self.games) {
            let chosen = self.chosen.map(|at| self.games[at].name.clone());
            self.games = found;
            self.chosen =
                chosen.and_then(|name| self.games.iter().position(|game| game.name == name));
        }
    }

    /// The typed offset; nothing typed means none.
    fn offset(&self) -> Option<i32> {
        let text = self.shift.trim();
        if text.is_empty() {
            return Some(0);
        }
        let (sign, digits) = match text.strip_prefix('-') {
            Some(digits) => (-1, digits),
            None => (1, text.strip_prefix('+').unwrap_or(text)),
        };
        let digits = digits.strip_prefix("0x").unwrap_or(digits);
        i32::from_str_radix(digits, 16).ok().map(|n| sign * n)
    }

    fn page(&mut self, ui: &mut Ui, system: Option<&System>, data: Option<&DataDir>) {
        if self.games.is_empty() {
            ui.label(RichText::new("No code list found yet.").strong());
            ui.label(
                "Start the console with a GameShark disc and open its list of games. \
                 Tested with a disc running CDX 3.",
            );
            return;
        }
        let offset = self.offset();
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("{} games", self.games.len()));
            let again = egui::Button::new("Scan again");
            if ui.add_enabled(system.is_some(), again).clicked()
                && let Some(system) = system
            {
                self.games.clear();
                self.chosen = None;
                self.scan(system);
            }
            ui.label("Shift addresses by (hex)");
            ui.add(egui::TextEdit::singleline(&mut self.shift).desired_width(70.0));
            if offset.is_none() {
                ui.label(RichText::new("Not a hex number").color(theme::MUTED));
            }
        });
        let offset = offset.unwrap_or(0);
        ui.horizontal_wrapped(|ui| {
            let chosen = self.chosen.and_then(|at| self.games.get(at));
            if ui
                .add_enabled(chosen.is_some(), egui::Button::new("Copy"))
                .clicked()
                && let Some(game) = chosen
            {
                ui.ctx().copy_text(game.text(offset));
                self.message = format!("Copied {}.", game.name);
            }
            let save = egui::Button::new("Save game");
            if ui
                .add_enabled(chosen.is_some() && data.is_some(), save)
                .clicked()
                && let (Some(game), Some(data)) = (chosen, data)
            {
                self.message = report(export(data.root(), &game.name, &game.text(offset)));
            }
            let save = egui::Button::new("Save all games");
            if ui.add_enabled(data.is_some(), save).clicked()
                && let Some(data) = data
            {
                let all: Vec<String> = self.games.iter().map(|game| game.text(offset)).collect();
                self.message = report(export(data.root(), "All games", &all.join("\n")));
            }
            ui.label(RichText::new(&self.message).color(theme::MUTED));
        });
        ui.separator();
        let height = ui.available_height();
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(260.0);
                let search = egui::TextEdit::singleline(&mut self.filter).hint_text("Search");
                ui.add(search);
                let wanted = self.filter.to_lowercase();
                egui::ScrollArea::vertical()
                    .id_salt("games")
                    .max_height(height - 32.0)
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        for (at, game) in self.games.iter().enumerate() {
                            if game.name.to_lowercase().contains(&wanted)
                                && ui
                                    .selectable_label(self.chosen == Some(at), &game.name)
                                    .clicked()
                            {
                                self.chosen = Some(at);
                            }
                        }
                    });
            });
            ui.separator();
            egui::ScrollArea::vertical()
                .id_salt("cheats")
                .auto_shrink(false)
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        let Some(game) = self.chosen.and_then(|at| self.games.get(at)) else {
                            ui.label(RichText::new("Choose a game.").color(theme::MUTED));
                            return;
                        };
                        for cheat in &game.cheats {
                            ui.label(RichText::new(&cheat.name).strong());
                            for code in &cheat.codes {
                                let code = code.shifted(offset);
                                let line = format!("    {:08X} {:04X}", code.address, code.value);
                                ui.label(RichText::new(line).monospace());
                            }
                        }
                    })
                });
        });
    }
}

fn report(result: std::io::Result<String>) -> String {
    match result {
        Ok(file) => format!("Saved to cheats/{file}."),
        Err(error) => format!("Not saved: {error}"),
    }
}

/// Writes `text` into the data folder's `cheats`, under a name not yet taken.
fn export(root: &Path, title: &str, text: &str) -> std::io::Result<String> {
    let folder = root.join("cheats");
    std::fs::create_dir_all(&folder)?;
    let safe: String = title
        .chars()
        .map(|c| match c {
            c if c.is_alphanumeric() || " -_&'()".contains(c) => c,
            _ => '_',
        })
        .collect();
    let safe = safe.trim();
    for number in 1.. {
        let file = match number {
            1 => format!("{safe}.txt"),
            _ => format!("{safe} ({number}).txt"),
        };
        let open = std::fs::File::create_new(folder.join(&file));
        match open {
            Ok(mut open) => {
                open.write_all(text.as_bytes())?;
                return Ok(file);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    unreachable!("there is always a free number")
}
