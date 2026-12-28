//! The memory card manager: a window of its own with two cards side by side,
//! to copy, move, delete, import and export their saves.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use borrowdisc_core::sio::MemCard;
use borrowdisc_data::DataDir;
use borrowdisc_data::saves::{self, Save};
use eframe::egui::{self, RichText, Ui};

use crate::theme;

/// The game may save while the window is open.
const REREAD: Duration = Duration::from_secs(1);
/// How long each picture of an animated icon is shown.
const ICON_TIME: f64 = 0.3;

const CARD_FILES: [&str; 5] = ["mcr", "mcd", "mc", "gme", "vmp"];
const SAVE_FILES: [&str; 2] = ["mcs", "psv"];

#[derive(Clone, PartialEq, Eq)]
enum Source {
    Slot(usize),
    File(PathBuf),
}

impl Source {
    fn path(&self, data: &DataDir) -> PathBuf {
        match self {
            Self::Slot(slot) => data.card_path(*slot),
            Self::File(path) => path.clone(),
        }
    }
}

struct Loaded {
    image: Vec<u8>,
    /// A plain image, which can be written back.
    writable: bool,
    saves: Vec<Save>,
    icons: Vec<Vec<egui::TextureHandle>>,
}

struct Pane {
    source: Source,
    card: Result<Loaded, String>,
    /// The first block of the chosen save.
    chosen: Option<usize>,
    /// Delete was pressed once.
    deleting: bool,
}

impl Pane {
    fn new(source: Source) -> Self {
        Self {
            source,
            card: Err(String::new()),
            chosen: None,
            deleting: false,
        }
    }

    fn read(&mut self, ctx: &egui::Context, data: &DataDir) {
        let file = fs::read(self.source.path(data));
        let card = match file {
            Ok(file) => saves::card_from_file(&file)
                .ok_or_else(|| "This is not a memory card file.".to_string()),
            Err(error) => Err(error.to_string()),
        };
        let (image, writable) = match card {
            Ok(card) => card,
            Err(error) => {
                self.card = Err(error);
                return;
            }
        };
        if matches!(&self.card, Ok(old) if old.image == image) {
            return;
        }
        let saves = saves::saves(&image);
        let icons = saves.iter().map(|save| textures(ctx, save)).collect();
        if !saves.iter().any(|save| Some(save.block) == self.chosen) {
            self.chosen = None;
        }
        self.deleting = false;
        self.card = Ok(Loaded {
            image,
            writable,
            saves,
            icons,
        });
    }
}

fn textures(ctx: &egui::Context, save: &Save) -> Vec<egui::TextureHandle> {
    save.icons
        .iter()
        .map(|rgba| {
            let image = egui::ColorImage::from_rgba_unmultiplied([16, 16], rgba);
            ctx.load_texture("save-icon", image, egui::TextureOptions::NEAREST)
        })
        .collect()
}

/// A change of a card, asked for in the window. The numbers are panes.
enum Change {
    Copy { from: usize },
    Move { from: usize },
    Delete { side: usize },
    Import { side: usize, file: PathBuf },
}

pub struct Manager {
    panes: [Pane; 2],
    read: Option<Instant>,
    change: Option<Change>,
    message: String,
}

impl Default for Manager {
    fn default() -> Self {
        Self {
            panes: [Pane::new(Source::Slot(0)), Pane::new(Source::Slot(1))],
            read: None,
            change: None,
            message: String::new(),
        }
    }
}

impl Manager {
    /// Whether [`Manager::apply`] has something to do. The console's cards must
    /// be on disk before it is called.
    pub fn pending(&self) -> bool {
        self.change.is_some()
    }

    pub fn refuse(&mut self) {
        self.change = None;
        self.message = "Nothing was changed: the card in use could not be saved.".into();
    }

    /// Makes the change that was asked for. Returns the slots whose files were
    /// written, so that the console can read them again.
    pub fn apply(&mut self, data: &DataDir) -> [bool; 2] {
        let mut written = [false; 2];
        let Some(change) = self.change.take() else {
            return written;
        };
        // The cards are read again next time, whatever happens.
        self.read = None;
        match self.make(change, data, &mut written) {
            Ok(done) => self.message = done,
            Err(error) => self.message = error,
        }
        written
    }

    fn make(
        &mut self,
        change: Change,
        data: &DataDir,
        written: &mut [bool; 2],
    ) -> Result<String, String> {
        let chosen = |side: usize| self.panes[side].chosen.ok_or("Choose a save first.");
        let open = |side: usize| -> Result<Vec<u8>, String> {
            let file = fs::read(self.panes[side].source.path(data)).map_err(text)?;
            match saves::card_from_file(&file) {
                Some((image, true)) => Ok(image),
                Some(_) => Err("This card file is read only. Use \"Save card as\".".into()),
                None => Err("This is not a memory card file.".into()),
            }
        };
        let mut store = |side: usize, image: &[u8]| -> Result<(), String> {
            let source = &self.panes[side].source;
            let path = source.path(data);
            back_up(data, &path).map_err(text)?;
            replace(&path, image).map_err(text)?;
            if let Source::Slot(slot) = source {
                written[*slot] = true;
            }
            Ok(())
        };
        match change {
            Change::Copy { from } | Change::Move { from } => {
                let to = 1 - from;
                if self.panes[from].source.path(data) == self.panes[to].source.path(data) {
                    return Err("Both sides show the same card.".into());
                }
                let block = chosen(from)?;
                let moving = matches!(change, Change::Move { .. });
                let mut source = open(from)?;
                let mut target = open(to)?;
                saves::import(&mut target, &saves::export(&source, block)).map_err(text)?;
                // The copy is on disk before the original is deleted.
                store(to, &target)?;
                if !moving {
                    return Ok("Copied.".into());
                }
                saves::delete(&mut source, block);
                store(from, &source)?;
                Ok("Moved.".into())
            }
            Change::Delete { side } => {
                let mut card = open(side)?;
                saves::delete(&mut card, chosen(side)?);
                store(side, &card)?;
                Ok("Deleted. The card as it was is in memcards/backup.".into())
            }
            Change::Import { side, file } => {
                let file = fs::read(file).map_err(text)?;
                let save = saves::save_from_file(&file).ok_or("This is not a save file.")?;
                let mut card = open(side)?;
                saves::import(&mut card, &save).map_err(text)?;
                store(side, &card)?;
                Ok("Imported.".into())
            }
        }
    }

    /// Draws the window. Returns `false` once the user has closed it.
    pub fn show(&mut self, ctx: &egui::Context, data: &DataDir) -> bool {
        let builder = egui::ViewportBuilder::default()
            .with_title("BorrowDisc memory cards")
            .with_inner_size([860.0, 600.0]);
        let id = egui::ViewportId::from_hash_of("memory-cards");
        ctx.show_viewport_immediate(id, builder, |ui, _| {
            if self.read.is_none_or(|at| at.elapsed() >= REREAD) {
                self.read = Some(Instant::now());
                for pane in &mut self.panes {
                    pane.read(ui.ctx(), data);
                }
            }
            let frame = egui::Frame::NONE.fill(theme::PAGE).inner_margin(16);
            egui::CentralPanel::default().frame(frame).show(ui, |ui| {
                ui.visuals_mut().override_text_color = Some(theme::INK);
                ui.label(RichText::new(&self.message).color(theme::MUTED));
                ui.columns(2, |columns| {
                    for (side, ui) in columns.iter_mut().enumerate() {
                        ui.push_id(side, |ui| self.side(ui, side, data));
                    }
                });
            });
            ui.ctx().request_repaint_after(Duration::from_millis(100));
            !ui.input(|input| input.viewport().close_requested())
        })
    }

    fn side(&mut self, ui: &mut Ui, side: usize, data: &DataDir) {
        let pane = &mut self.panes[side];
        let mut source = None;
        ui.horizontal_wrapped(|ui| {
            for slot in 0..2 {
                let shown = pane.source == Source::Slot(slot);
                if ui
                    .selectable_label(shown, format!("Slot {}", slot + 1))
                    .clicked()
                {
                    source = Some(Source::Slot(slot));
                }
            }
            if ui.button("Open file…").clicked()
                && let Some(file) = card_dialog(data).pick_file()
            {
                // A slot's own file is the slot, so that the console reads it
                // again after a change.
                source = Some(
                    (0..2)
                        .find(|&slot| same_file(&data.card_path(slot), &file))
                        .map_or(Source::File(file), Source::Slot),
                );
            }
            if ui.button("New card…").clicked()
                && let Some(file) = card_dialog(data).set_file_name("new.mcr").save_file()
            {
                match new_file(&file, MemCard::formatted().image()) {
                    Ok(()) => source = Some(Source::File(file)),
                    Err(error) => self.message = format!("No card was made: {error}"),
                }
            }
        });
        if let Some(source) = source {
            *pane = Pane::new(source);
            self.read = None;
        }
        let path = pane.source.path(data);
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let card = match &pane.card {
            Ok(card) => card,
            Err(error) => {
                ui.label(RichText::new(name.as_ref()).strong());
                ui.label(error);
                return;
            }
        };
        let free = saves::free_blocks(&card.image);
        let access = if card.writable { "" } else { ", read only" };
        ui.label(
            RichText::new(format!(
                "{name}: {free} of {} blocks free{access}",
                saves::BLOCKS
            ))
            .strong(),
        );

        let chosen = pane
            .chosen
            .and_then(|block| card.saves.iter().find(|save| save.block == block));
        let has_chosen = chosen.is_some();
        let mut change = None;
        let mut deleting = pane.deleting;
        let mut picked = None;
        ui.horizontal_wrapped(|ui| {
            let (copy, moving) = match side {
                0 => ("Copy →", "Move →"),
                _ => ("← Copy", "← Move"),
            };
            if ui
                .add_enabled(has_chosen, egui::Button::new(copy))
                .clicked()
            {
                change = Some(Change::Copy { from: side });
            }
            // Moving and deleting write to this card.
            let may_delete = has_chosen && card.writable;
            if ui
                .add_enabled(may_delete, egui::Button::new(moving))
                .clicked()
            {
                change = Some(Change::Move { from: side });
            }
            let delete = if deleting {
                "Delete for good?"
            } else {
                "Delete"
            };
            if ui
                .add_enabled(may_delete, egui::Button::new(delete))
                .clicked()
            {
                if deleting {
                    change = Some(Change::Delete { side });
                }
                deleting = !deleting;
            }
        });
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(has_chosen, egui::Button::new("Export…"))
                .clicked()
                && let Some(save) = chosen
                && let Some(file) = rfd::FileDialog::new()
                    .add_filter("Save", &["mcs"])
                    .set_file_name(format!("{}.mcs", file_name(&save.name)))
                    .save_file()
            {
                self.message = report(replace(&file, &saves::export(&card.image, save.block)));
            }
            if ui
                .add_enabled(card.writable, egui::Button::new("Import…"))
                .clicked()
                && let Some(file) = rfd::FileDialog::new()
                    .add_filter("Save", &SAVE_FILES)
                    .pick_file()
            {
                change = Some(Change::Import { side, file });
            }
            if ui.button("Save card as…").clicked()
                && let Some(file) = card_dialog(data).set_file_name("copy.mcr").save_file()
            {
                self.message = report(new_file(&file, &card.image));
            }
        });
        ui.separator();
        if card.saves.is_empty() {
            ui.label(RichText::new("No saves on this card.").color(theme::MUTED));
        }
        let frame = (ui.input(|input| input.time) / ICON_TIME) as usize;
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                for (save, icons) in card.saves.iter().zip(&card.icons) {
                    ui.horizontal(|ui| {
                        let size = egui::vec2(32.0, 32.0);
                        match icons.get(frame % icons.len().max(1)) {
                            Some(icon) => {
                                ui.add(egui::Image::new((icon.id(), size)));
                            }
                            None => {
                                ui.allocate_space(size);
                            }
                        }
                        ui.vertical(|ui| {
                            let selected = pane.chosen == Some(save.block);
                            let title = RichText::new(&save.title).strong();
                            if ui.selectable_label(selected, title).clicked() {
                                picked = Some(save.block);
                            }
                            let plural = if save.blocks == 1 { "" } else { "s" };
                            let line = format!("{}, {} block{plural}", save.name, save.blocks);
                            ui.label(RichText::new(line).size(12.0).color(theme::MUTED));
                        });
                    });
                }
            });
        pane.deleting = deleting;
        if let Some(block) = picked {
            pane.chosen = Some(block);
            pane.deleting = false;
        }
        if change.is_some() {
            self.change = change;
        }
    }
}

fn card_dialog(data: &DataDir) -> rfd::FileDialog {
    rfd::FileDialog::new()
        .add_filter("Memory card", &CARD_FILES)
        .set_directory(data.root().join("memcards"))
}

fn same_file(a: &Path, b: &Path) -> bool {
    matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// A save's name, made safe to use as a file name.
fn file_name(name: &str) -> String {
    name.chars()
        .map(|c| match c {
            c if c.is_ascii_alphanumeric() || c == '-' || c == '_' => c,
            _ => '_',
        })
        .collect()
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn report(result: io::Result<()>) -> String {
    match result {
        Ok(()) => "Saved.".into(),
        Err(error) => format!("Not saved: {error}"),
    }
}

/// Writes a file that must not exist yet: a card is never replaced by an empty
/// one or a copy.
fn new_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    fs::File::create_new(path)?.write_all(bytes)
}

/// Replaces a file in one step, so that a crash cannot leave half of it.
fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut new = path.as_os_str().to_owned();
    new.push(".new");
    fs::write(&new, bytes)?;
    fs::rename(new, path)
}

/// Keeps the card as it was before a change, in `memcards/backup`.
fn back_up(data: &DataDir, path: &Path) -> io::Result<()> {
    let folder = data.root().join("memcards").join("backup");
    fs::create_dir_all(&folder)?;
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    for number in 0.. {
        let copy = folder.join(format!("{stem}-{seconds}-{number}.mcr"));
        match fs::File::create_new(copy) {
            Ok(mut copy) => {
                io::copy(&mut fs::File::open(path)?, &mut copy)?;
                break;
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_move_between_cards_and_the_old_cards_are_kept() {
        let root = std::env::temp_dir().join(format!("borrowdisc-manager-{}", std::process::id()));
        let data = DataDir::at(&root);
        data.create().unwrap();
        let mut save = vec![0; 128 + 8192];
        save[0] = 0x51;
        save[10..13].copy_from_slice(b"ONE");
        save[128..130].copy_from_slice(b"SC");
        let mut first = MemCard::formatted().image().to_vec();
        saves::import(&mut first, &save).unwrap();
        fs::write(data.card_path(0), &first).unwrap();
        fs::write(data.card_path(1), MemCard::formatted().image()).unwrap();
        let count = |slot| saves::saves(&fs::read(data.card_path(slot)).unwrap()).len();

        let mut manager = Manager::default();
        manager.panes[0].chosen = Some(1);
        manager.change = Some(Change::Copy { from: 0 });
        assert_eq!(manager.apply(&data), [false, true]);
        assert_eq!((count(0), count(1)), (1, 1));

        // The other card has it already, so the original stays.
        manager.change = Some(Change::Move { from: 0 });
        assert_eq!(manager.apply(&data), [false, false]);
        assert_eq!((count(0), count(1)), (1, 1));

        manager.panes[1].chosen = Some(1);
        manager.change = Some(Change::Delete { side: 1 });
        assert_eq!(manager.apply(&data), [false, true]);
        manager.change = Some(Change::Move { from: 0 });
        assert_eq!(manager.apply(&data), [true, true]);
        assert_eq!((count(0), count(1)), (0, 1));

        let kept: Vec<Vec<u8>> = fs::read_dir(root.join("memcards/backup"))
            .unwrap()
            .map(|file| fs::read(file.unwrap().path()).unwrap())
            .collect();
        assert!(kept.contains(&first));
        fs::remove_dir_all(root).unwrap();
    }
}
