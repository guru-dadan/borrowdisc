//! The first start: where the data folder should be.

use std::path::PathBuf;

use borrowdisc_data::{choose_folder, data_folder_in, needs_choice, suggested_folder};
use eframe::egui::{self, RichText};

use crate::{theme, view};

pub struct Setup {
    folder: PathBuf,
    error: Option<String>,
}

impl Setup {
    /// `None` once the user has chosen, or if there is nothing to suggest.
    pub fn if_needed() -> Option<Self> {
        let folder = suggested_folder().filter(|_| needs_choice())?;
        Some(Self {
            folder,
            error: None,
        })
    }

    /// Draws the question. Returns true once the folder is ready.
    pub fn show(&mut self, ui: &mut egui::Ui) -> bool {
        let mut done = false;
        let frame = egui::Frame::NONE.fill(theme::PAGE).inner_margin(24);
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            ui.visuals_mut().override_text_color = Some(theme::INK);
            ui.add_space((ui.available_height() / 2.0 - 220.0).max(0.0));
            ui.vertical_centered(|ui| {
                ui.set_max_width(620.0);
                view::logo(ui, 64.0);
                ui.add_space(16.0);
                ui.label(
                    RichText::new("Where should BorrowDisc keep your files?")
                        .font(theme::heading(28.0)),
                );
                ui.add_space(8.0);
                ui.label(
                    RichText::new(
                        "Your games, memory cards, settings and BIOS files live in this folder.",
                    )
                    .size(17.0),
                );
                ui.add_space(20.0);
                egui::Frame::NONE
                    .fill(theme::SCREEN)
                    .corner_radius(12)
                    .inner_margin(16)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let path = self.folder.display().to_string();
                        ui.label(RichText::new(path).size(17.0).color(theme::ON_SCREEN));
                    });
                ui.add_space(8.0);
                ui.label("Files that are already in another folder are not moved.");
                ui.add_space(20.0);
                done = self.buttons(ui);
                if let Some(error) = &self.error {
                    ui.add_space(8.0);
                    ui.label(error);
                }
            });
        });
        done
    }

    fn buttons(&mut self, ui: &mut egui::Ui) -> bool {
        let wide = egui::vec2(280.0, 48.0);
        let next = view::button("Use this folder", theme::INK, egui::Color32::WHITE).min_size(wide);
        if ui.add(next).clicked() {
            match choose_folder(&self.folder) {
                Ok(()) => return true,
                Err(error) => self.error = Some(format!("Cannot use this folder: {error}")),
            }
        }
        ui.add_space(8.0);
        let browse = view::button(
            "Choose another folder…",
            egui::Color32::TRANSPARENT,
            theme::INK,
        )
        .stroke(egui::Stroke::new(1.5, theme::INK))
        .min_size(wide);
        if ui.add(browse).clicked()
            && let Some(picked) = rfd::FileDialog::new().pick_folder()
        {
            self.folder = data_folder_in(&picked);
            self.error = None;
        }
        false
    }
}
