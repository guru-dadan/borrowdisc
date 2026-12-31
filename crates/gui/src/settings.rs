//! The Settings page: the kinds of settings on the left, one of them on the
//! right.

use borrowdisc_data::BUILT_IN_BIOS;
use std::net::IpAddr;

use eframe::egui::{self, RichText, Ui, vec2};

use crate::controls::Controls;
use crate::input::Input;
use crate::netplay::{DELAYS, Member, PORT};
use crate::netplay_app::Request;
use crate::prefs::{Prefs, STATE_SLOTS};
use crate::{theme, update};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Category {
    #[default]
    Controls,
    Video,
    Audio,
    Netplay,
    System,
    Folders,
}

const CATEGORIES: [(Category, &str); 6] = [
    (Category::Controls, "Controls"),
    (Category::Video, "Video"),
    (Category::Audio, "Audio"),
    (Category::Netplay, "Netplay"),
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
    /// What the netplay session is doing, if there is one.
    pub netplay: Option<String>,
    pub netplay_ended: Option<String>,
    /// The host: everyone in the netplay game.
    pub netplay_members: Vec<Member>,
    /// The address of this computer, while there is a session.
    pub address: Option<IpAddr>,
    pub covers: Option<String>,
    pub covers_busy: bool,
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
    pub netplay: Option<Request>,
    /// The host gave a member a controller, or had them watch.
    pub netplay_seat: Option<(u32, Option<usize>)>,
    pub covers: bool,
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
                                let before = prefs.multitap;
                                changes.controls =
                                    self.controls.show(ui, input, &mut prefs.multitap);
                                changes.prefs |= prefs.multitap != before;
                            }
                            Category::Video => changes.prefs = video(ui, prefs),
                            Category::Audio => changes.prefs = audio(ui, prefs),
                            Category::Netplay => netplay_page(ui, prefs, about, &mut changes),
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
    ui.label("Drawn by");
    ui.horizontal(|ui| {
        ui.selectable_value(&mut prefs.graphics_card, false, "The processor");
        ui.selectable_value(&mut prefs.graphics_card, true, "The graphics card (new)");
    });
    ui.label("Resolution");
    let note = if prefs.graphics_card {
        ui.horizontal(|ui| {
            for scale in crate::prefs::CARD_SCALES {
                ui.selectable_value(&mut prefs.card_scale, scale, format!("{scale}x"));
            }
        });
        "Finer pictures than the processor can draw. Not tried with many games."
    } else {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut prefs.upscale, false, "As on the console");
            ui.selectable_value(&mut prefs.upscale, true, "Twice as fine (2x)");
        });
        "Smoother edges on 3D shapes. Needs more of the processor."
    };
    ui.label(RichText::new(note).color(theme::MUTED));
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

fn netplay_page(ui: &mut Ui, prefs: &mut Prefs, about: &About, changes: &mut Changes) {
    let before = prefs.clone();
    title(ui, "Netplay");
    ui.label(
        RichText::new(
            "A host and up to seven guests on one network, with the same BorrowDisc \
             and BIOS. Each player uses their own Controller 1, and all play with \
             the host's memory cards. A guest without the host's disc gets it for \
             as long as they play; it is kept in memory and never saved. Share only \
             games you may. The host opens and closes the lid for all, and chooses \
             who holds a controller and who watches.",
        )
        .color(theme::MUTED),
    );
    if let Some(status) = &about.netplay {
        ui.label(RichText::new(status).strong());
        if let Some(address) = about.address {
            ui.label(format!("Address of this computer: {address}"));
        }
        if ui.button("Leave").clicked() {
            changes.netplay = Some(Request::Leave);
        }
        if !about.netplay_members.is_empty() {
            members(ui, prefs.multitap, about, changes);
        }
        return;
    }
    ui.separator();
    ui.add(egui::Slider::new(&mut prefs.netplay_delay, DELAYS).text("Input delay in frames"));
    ui.label(
        RichText::new("The host's choice counts. It is how late the host's own buttons act.")
            .color(theme::MUTED),
    );
    if ui.button("Host a game").clicked() {
        changes.netplay = Some(Request::Host);
    }
    ui.separator();
    ui.label("Address of the host");
    let field = ui.add(
        egui::TextEdit::singleline(&mut prefs.netplay_address)
            .hint_text(format!("192.168.1.5 (port {PORT})"))
            .desired_width(260.0),
    );
    let ready = !prefs.netplay_address.trim().is_empty();
    if ui.add_enabled(ready, egui::Button::new("Join")).clicked() {
        changes.netplay = Some(Request::Join);
    }
    if let Some(reason) = &about.netplay_ended {
        ui.label(RichText::new(reason).strong());
    }
    // Saved once typed or dragged, not at every step.
    let busy = field.has_focus() || ui.input(|input| input.pointer.any_down());
    changes.prefs = *prefs != before && !busy || field.lost_focus() || changes.netplay.is_some();
}

/// The host: who holds which controller.
fn members(ui: &mut Ui, taps: [bool; 2], about: &About, changes: &mut Changes) {
    ui.separator();
    let players: usize = taps.iter().map(|&tap| if tap { 4 } else { 1 }).sum();
    for member in &about.netplay_members {
        ui.horizontal_wrapped(|ui| {
            ui.label(&member.name);
            for seat in 0..players {
                let label = format!("P{}", seat + 1);
                if ui
                    .selectable_label(member.seat == Some(seat), label)
                    .clicked()
                {
                    changes.netplay_seat = Some((member.id, Some(seat)));
                }
            }
            if ui
                .selectable_label(member.seat.is_none(), "Watching")
                .clicked()
            {
                changes.netplay_seat = Some((member.id, None));
            }
        });
    }
    let hint = if taps[0] {
        "A multitap is in port 1, so P2 is on it. A game without multitap support \
         does not see P2: for two players, turn the multitap off under Controls."
    } else {
        "For more than two players, turn on a multitap under Controls."
    };
    ui.label(RichText::new(hint).color(theme::MUTED));
}

fn system(ui: &mut Ui, prefs: &mut Prefs, about: &About, changes: &mut Changes) {
    let before = prefs.clone();
    title(ui, "System");
    ui.horizontal(|ui| {
        ui.label("BIOS");
        let mut chosen = about.bios.clone();
        let built_in = "Built-in (BorrowBios)";
        let shown = match chosen.as_deref() {
            None => "Automatic",
            Some(BUILT_IN_BIOS) => built_in,
            Some(name) => name,
        };
        egui::ComboBox::from_id_salt("bios")
            .selected_text(shown)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut chosen, None, "Automatic");
                let own = Some(BUILT_IN_BIOS.to_owned());
                ui.selectable_value(&mut chosen, own, built_in);
                for name in &about.bios_files {
                    ui.selectable_value(&mut chosen, Some(name.clone()), name);
                }
            });
        if chosen != about.bios {
            changes.bios = Some(chosen);
        }
    });
    ui.label(
        RichText::new(
            "Automatic takes your BIOS file, or the built-in one if you have none. The \
             built-in one is new: if a game does not run with it, use your own. A new \
             choice is used from the next start.",
        )
        .color(theme::MUTED),
    );
    ui.separator();
    ui.label("Memory cards");
    for (slot, inside) in prefs.cards.iter_mut().enumerate() {
        ui.checkbox(inside, format!("Card in slot {}", slot + 1));
    }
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
    ui.label("Covers");
    let button = egui::Button::new("Download covers");
    changes.covers = ui.add_enabled(!about.covers_busy, button).clicked();
    if let Some(status) = &about.covers {
        ui.label(status);
    }
    ui.label(
        RichText::new(
            "Box art for your games, from the libretro collection on the internet; \
             the names of your games are used to find it. It goes to the covers \
             folder, where you can also put your own PNG files, named as the game.",
        )
        .color(theme::MUTED),
    );
    ui.separator();
    ui.label(format!("BorrowDisc {}", update::CURRENT));
    let button = egui::Button::new("Check for updates");
    changes.check_update = ui.add_enabled(!about.updating, button).clicked();
}
