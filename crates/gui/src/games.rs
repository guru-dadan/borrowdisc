//! The Games page: every disc in the games folder, with a search.

use std::path::Path;

use eframe::egui::{self, RichText, Ui};

use crate::deck::Disc;
use crate::{theme, view};

#[derive(Default)]
pub struct Games {
    search: String,
}

impl Games {
    /// Returns the disc the user wants in the deck.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        discs: &[Disc],
        folder: Option<&Path>,
        in_deck: Option<&Disc>,
        cover: &mut dyn FnMut(&Disc) -> Option<egui::TextureHandle>,
    ) -> Option<Disc> {
        let mut picked = None;
        egui::Frame::NONE
            .fill(theme::CARD)
            .corner_radius(16)
            .inner_margin(20)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.set_min_height(ui.available_height());
                ui.spacing_mut().item_spacing.y = 10.0;
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Games").font(theme::heading(22.0)));
                    let search = egui::TextEdit::singleline(&mut self.search)
                        .hint_text("Search")
                        .desired_width(260.0);
                    ui.add(search);
                });
                if discs.is_empty() {
                    ui.label(
                        "No games yet. Put .cue, .chd, .bin, .iso or .m3u files in the \
                         games folder, then press Rescan on the Play page.",
                    );
                    return;
                }
                let wanted = self.search.to_lowercase();
                egui::Grid::new("games")
                    .striped(true)
                    .num_columns(5)
                    .spacing([28.0, 12.0])
                    .show(ui, |ui| {
                        for title in ["", "Name", "Format", "Kind", ""] {
                            ui.label(RichText::new(title).color(theme::MUTED));
                        }
                        ui.end_row();
                        for disc in discs {
                            if !disc.name.to_lowercase().contains(&wanted) {
                                continue;
                            }
                            let file = disc.file.as_deref().unwrap_or_default();
                            let size = egui::vec2(48.0, 48.0);
                            let (place, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                            if let Some(picture) = cover(disc) {
                                view::box_art(ui.painter(), place, &picture);
                            }
                            let name = ui.label(RichText::new(&disc.name).strong());
                            if let Some(folder) = folder {
                                name.on_hover_text(folder.join(file).display().to_string());
                            }
                            ui.label(format(disc));
                            ui.label(if disc.cheat { "Cheat disc" } else { "Game" });
                            if in_deck.is_some_and(|d| d.name == disc.name && d.set == disc.set) {
                                ui.label(RichText::new("In the deck").color(theme::MUTED));
                            } else if ui.button("Insert").clicked() {
                                picked = Some(disc.clone());
                            }
                            ui.end_row();
                        }
                    });
            });
        picked
    }
}

/// The kind of image, and for a multi-disc game how many there are.
fn format(disc: &Disc) -> String {
    let file = disc.file.as_deref().unwrap_or_default();
    let kind = file
        .rsplit_once('.')
        .map_or(String::new(), |(_, end)| end.to_uppercase());
    match disc.set.len() {
        0 => kind,
        count => format!("{kind}, {count} discs"),
    }
}
