//! The Settings page: the kinds of settings on the left, one of them on the
//! right.

use eframe::egui::{self, RichText, Ui, vec2};

use crate::controls::Controls;
use crate::input::Input;
use crate::prefs::{Prefs, STATE_SLOTS};
use crate::{theme, update};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Category {
    #[default]
    Controls,
    Video,
    Audio,
    System,
    Folders,
}

const CATEGORIES: [(Category, &str); 5] = [
    (Category::Controls, "Controls"),
    (Category::Video, "Video"),
    (Category::Audio, "Audio"),
    (Category::System, "System"),
    (Category::Folders, "Folders and update"),
];

/// What the page needs to know about the data folder.
pub struct About {
    pub folder: Option<String>,
    pub bios_files: Vec<String>,
    /// The file named in the settings; `None` picks the only one there.
    pub bios: Option<String>,
    pub updating: bool,
}

/// What the user did that the window has to act on.
#[derive(Default)]
pub struct Changes {
    pub controls: bool,
    pub prefs: bool,
    pub bios: Option<Option<String>>,
    pub open_folder: bool,
    pub rescan: bool,
    pub check_update: bool,
}

#[derive(Default)]
pub struct Settings {
    pub category: Category,
    controls: Controls,
}

impl Settings {
    pub fn show(
        &mut self,
        ui: &mut Ui,
        input: &mut Input,
        prefs: &mut Prefs,
        about: &About,
    ) -> Changes {
        let mut changes = Changes::default();
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(170.0);
                ui.spacing_mut().item_spacing.y = 6.0;
                for (category, name) in CATEGORIES {
                    let chosen = self.category == category;
                    let button = egui::Button::new(RichText::new(name).size(16.0))
                        .selected(chosen)
                        .min_size(vec2(170.0, 40.0));
                    if ui.add(button).clicked() {
                        self.category = category;
                        input.capture = None;
                    }
                }
            });
            ui.add_space(12.0);
            egui::Frame::NONE
                .fill(theme::CARD)
                .corner_radius(16)
                .inner_margin(20)
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.set_min_width(ui.available_width());
                        ui.set_min_height(ui.available_height());
                        ui.spacing_mut().item_spacing.y = 10.0;
                        match self.category {
                            Category::Controls => {
                                changes.controls = self.controls.show(ui, input);
                            }
                            Category::Video => changes.prefs = video(ui, prefs),
                            Category::Audio => changes.prefs = audio(ui, prefs),
                            Category::System => system(ui, prefs, about, &mut changes),
                            Category::Folders => folders(ui, about, &mut changes),
                        }
                    });
                });
        });
        changes
    }
}

fn title(ui: &mut Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .font(theme::heading(22.0))
            .color(theme::INK),
    );
}

fn video(ui: &mut Ui, prefs: &mut Prefs) -> bool {
    let before = prefs.clone();
    title(ui, "Video");
    ui.label("Shape of the picture");
    ui.horizontal(|ui| {
        ui.selectable_value(&mut prefs.stretch, false, "4:3, as on a television");
        ui.selectable_value(&mut prefs.stretch, true, "Fill the screen");
    });
    ui.label("Pixels");
    ui.horizontal(|ui| {
        ui.selectable_value(&mut prefs.sharp, false, "Smooth");
        ui.selectable_value(&mut prefs.sharp, true, "Sharp");
    });
    ui.checkbox(&mut prefs.start_full_screen, "Start in full screen");
    *prefs != before
}

fn audio(ui: &mut Ui, prefs: &mut Prefs) -> bool {
    title(ui, "Audio");
    let muted = ui.checkbox(&mut prefs.muted, "Mute").changed();
    let slider = egui::Slider::new(&mut prefs.volume, 0..=100)
        .suffix(" %")
        .text("Volume");
    let response = ui.add_enabled(!prefs.muted, slider);
    // A drag is saved once it ends.
    muted || response.drag_stopped() || (response.changed() && !response.dragged())
}

fn system(ui: &mut Ui, prefs: &mut Prefs, about: &About, changes: &mut Changes) {
    let before = prefs.clone();
    title(ui, "System");
    ui.horizontal(|ui| {
        ui.label("BIOS");
        let mut chosen = about.bios.clone();
        egui::ComboBox::from_id_salt("bios")
            .selected_text(chosen.as_deref().unwrap_or("Automatic"))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut chosen, None, "Automatic");
                for name in &about.bios_files {
                    ui.selectable_value(&mut chosen, Some(name.clone()), name);
                }
            });
        if chosen != about.bios {
            changes.bios = Some(chosen);
        }
    });
    ui.label(RichText::new("A new BIOS is used from the next start.").color(theme::MUTED));
    ui.separator();
    ui.label("Memory cards");
    for (slot, inside) in prefs.cards.iter_mut().enumerate() {
        ui.checkbox(inside, format!("Card in slot {}", slot + 1));
    }
    ui.checkbox(&mut prefs.memory_manager, "Memory card manager window");
    ui.separator();
    ui.label("Save state slot, for Save (F5) and Load (F8)");
    ui.horizontal(|ui| {
        for slot in 1..=STATE_SLOTS {
            ui.selectable_value(&mut prefs.state_slot, slot, format!("Slot {slot}"));
        }
    });
    ui.separator();
    ui.checkbox(&mut prefs.rewind, "Rewind");
    ui.label(
        RichText::new(
            "Hold F7 to go back up to a minute. Uses up to 128 MB of memory, \
             and starts over when the disc changes.",
        )
        .color(theme::MUTED),
    );
    ui.separator();
    ui.checkbox(&mut prefs.cheat_scanner, "Cheat scanner window");
    ui.label(
        RichText::new("Lists the codes of a GameShark disc while the console runs it.")
            .color(theme::MUTED),
    );
    ui.checkbox(&mut prefs.viewer, "Viewer and debugger window");
    ui.label(
        RichText::new("Memory, video memory, registers, command logs and a CPU debugger.")
            .color(theme::MUTED),
    );
    ui.checkbox(&mut prefs.gdb_server, "GDB server");
    ui.label(
        RichText::new(format!(
            "GDB on this computer can connect to port {}. The game runs on the Play page.",
            crate::gdb::PORT
        ))
        .color(theme::MUTED),
    );
    changes.prefs = *prefs != before;
}

fn folders(ui: &mut Ui, about: &About, changes: &mut Changes) {
    title(ui, "Folders and update");
    ui.label("Games, BIOS, saves and settings are in:");
    ui.label(RichText::new(about.folder.as_deref().unwrap_or("No folder")).strong());
    ui.horizontal(|ui| {
        changes.open_folder = ui.button("Open data folder").clicked();
        changes.rescan = ui.button("Rescan games").clicked();
    });
    ui.separator();
    ui.label(format!("BorrowDisc {}", update::CURRENT));
    let button = egui::Button::new("Check for updates");
    changes.check_update = ui.add_enabled(!about.updating, button).clicked();
}
