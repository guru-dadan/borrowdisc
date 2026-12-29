//! The viewer: a window of its own with the debugging tools.

use std::fmt::Write;
use std::time::Duration;

use borrowdisc_core::debug::Debugger;
use borrowdisc_core::inspect::REGIONS;
use borrowdisc_core::system::System;
use eframe::egui::{self, RichText, Ui};

use crate::{debugger, theme};

const VRAM: [usize; 2] = [1024, 512];
const ROW: usize = 16;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Tab {
    #[default]
    Memory,
    Video,
    Registers,
    Commands,
    Debugger,
}

#[derive(Default)]
pub struct Viewer {
    tab: Tab,
    region: usize,
    /// As typed: a hexadecimal address.
    address: String,
    /// The row to scroll to, once.
    jump: Option<usize>,
    video: Option<egui::TextureHandle>,
    /// The CD-ROM is shown, not the GPU.
    drive: bool,
    /// The lines as they were when the list was held still.
    held: Option<Vec<String>>,
    code: debugger::Panel,
}

impl Viewer {
    /// Whether the console has to keep its command logs.
    pub fn wants_commands(&self) -> bool {
        self.tab == Tab::Commands
    }

    /// Whether the debugger has to drive the console.
    pub fn wants_debugger(&self) -> bool {
        self.tab == Tab::Debugger
    }

    /// Draws the window. Returns `false` once the user has closed it.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        mut system: Option<&mut System>,
        debugger: &mut Debugger,
    ) -> bool {
        let builder = egui::ViewportBuilder::default()
            .with_title("BorrowDisc viewer")
            .with_inner_size([1060.0, 640.0]);
        let id = egui::ViewportId::from_hash_of("viewer");
        ctx.show_viewport_immediate(id, builder, |ui, _| {
            let frame = egui::Frame::NONE.fill(theme::PAGE).inner_margin(16);
            egui::CentralPanel::default().frame(frame).show(ui, |ui| {
                ui.visuals_mut().override_text_color = Some(theme::INK);
                ui.horizontal(|ui| {
                    for (tab, name) in [
                        (Tab::Memory, "Memory"),
                        (Tab::Video, "Video memory"),
                        (Tab::Registers, "Registers"),
                        (Tab::Commands, "Commands"),
                        (Tab::Debugger, "Debugger"),
                    ] {
                        ui.selectable_value(&mut self.tab, tab, name);
                    }
                });
                ui.separator();
                let Some(system) = system.as_deref_mut() else {
                    ui.label("Start the console to see inside it.");
                    return;
                };
                match self.tab {
                    Tab::Memory => self.memory(ui, system),
                    Tab::Video => self.video(ui, system),
                    Tab::Registers => registers(ui, system),
                    Tab::Commands => self.commands(ui, system),
                    Tab::Debugger => self.code.show(ui, system, debugger),
                }
            });
            ui.ctx().request_repaint_after(Duration::from_millis(100));
            !ui.input(|input| input.viewport().close_requested())
        })
    }

    fn memory(&mut self, ui: &mut Ui, system: &System) {
        ui.horizontal(|ui| {
            for (at, region) in REGIONS.iter().enumerate() {
                if ui
                    .selectable_value(&mut self.region, at, region.name)
                    .clicked()
                {
                    self.jump = Some(0);
                }
            }
            ui.label("Go to (hex)");
            let field = egui::TextEdit::singleline(&mut self.address).desired_width(100.0);
            let entered =
                ui.add(field).lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            if (ui.button("Go").clicked() || entered)
                && let Some((region, offset)) = locate(&self.address, self.region)
            {
                self.region = region;
                self.jump = Some(offset / ROW);
            }
        });
        let bytes = system.region(self.region);
        let base = REGIONS[self.region].base;
        let height = ui.text_style_height(&egui::TextStyle::Monospace);
        let mut area = egui::ScrollArea::vertical()
            .id_salt(self.region)
            .auto_shrink(false);
        if let Some(row) = self.jump.take() {
            let spacing = ui.spacing().item_spacing.y;
            area = area.vertical_scroll_offset(row as f32 * (height + spacing));
        }
        area.show_rows(ui, height, bytes.len().div_ceil(ROW), |ui, rows| {
            for row in rows {
                let at = row * ROW;
                let line = dump(base + at as u32, &bytes[at..bytes.len().min(at + ROW)]);
                ui.label(RichText::new(line).monospace());
            }
        });
    }

    fn commands(&mut self, ui: &mut Ui, system: &System) {
        let log = if self.drive {
            &system.bus.cdrom.trace
        } else {
            &system.bus.gpu.trace
        };
        let entries = log.entries();
        let count = self.held.as_ref().map_or(entries.len(), Vec::len);
        ui.horizontal(|ui| {
            for (drive, name) in [(false, "GPU"), (true, "CD-ROM")] {
                if ui.selectable_value(&mut self.drive, drive, name).clicked() {
                    self.held = None;
                }
            }
            let mut held = self.held.is_some();
            if ui.checkbox(&mut held, "Hold still").changed() {
                self.held = held.then(|| entries.iter().map(|entry| entry.describe()).collect());
            }
            if ui.button("Copy all").clicked() {
                let lines = self
                    .held
                    .clone()
                    .unwrap_or_else(|| entries.iter().map(|entry| entry.describe()).collect());
                ui.ctx().copy_text(lines.join("\n"));
            }
            ui.label(RichText::new(format!("{count} lines, frame first")).color(theme::MUTED));
        });
        let height = ui.text_style_height(&egui::TextStyle::Monospace);
        egui::ScrollArea::vertical()
            .id_salt(("commands", self.drive))
            .auto_shrink(false)
            .stick_to_bottom(true)
            .show_rows(ui, height, count, |ui, rows| {
                for row in rows {
                    let line = match &self.held {
                        Some(lines) => lines.get(row).cloned(),
                        None => entries.get(row).map(|entry| entry.describe()),
                    };
                    ui.label(RichText::new(line.unwrap_or_default()).monospace());
                }
            });
    }

    fn video(&mut self, ui: &mut Ui, system: &System) {
        let pixels: Vec<egui::Color32> = system
            .bus
            .gpu
            .vram()
            .iter()
            .map(|&pixel| {
                let channel = |shift: u16| {
                    let five = (pixel >> shift) as u8 & 0x1F;
                    five << 3 | five >> 2
                };
                egui::Color32::from_rgb(channel(0), channel(5), channel(10))
            })
            .collect();
        let image = egui::ColorImage::new(VRAM, pixels);
        let options = egui::TextureOptions::NEAREST;
        match &mut self.video {
            Some(texture) => texture.set(image, options),
            None => self.video = Some(ui.ctx().load_texture("vram", image, options)),
        }
        let Some(texture) = &self.video else {
            return;
        };
        let space = ui.available_size() - egui::vec2(0.0, 24.0);
        let scale = (space.x / VRAM[0] as f32)
            .min(space.y / VRAM[1] as f32)
            .max(0.1);
        let size = egui::vec2(VRAM[0] as f32, VRAM[1] as f32) * scale;
        let picture = ui.add(egui::Image::new((texture.id(), size)).sense(egui::Sense::hover()));
        let at = picture
            .hover_pos()
            .map(|pointer| (pointer - picture.rect.min) / scale);
        let text = match at {
            Some(at) => {
                let (x, y) = (at.x as usize, at.y as usize);
                let value = system.bus.gpu.vram_pixel(x, y);
                format!("x {x}, y {y}: {value:04X}")
            }
            None => "Point at the picture to read a pixel.".into(),
        };
        ui.label(RichText::new(text).color(theme::MUTED));
    }
}

fn registers(ui: &mut Ui, system: &System) {
    egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
        ui.horizontal_top(|ui| {
            for group in system.registers() {
                ui.vertical(|ui| {
                    ui.label(RichText::new(group.name).strong());
                    egui::Grid::new(group.name).show(ui, |ui| {
                        for (name, value) in &group.registers {
                            ui.label(name);
                            ui.label(RichText::new(format!("{value:08X}")).monospace());
                            ui.end_row();
                        }
                    });
                });
                ui.add_space(12.0);
            }
        });
    });
}

/// The region and offset an address names. A small number is an offset into the
/// region shown.
fn locate(text: &str, shown: usize) -> Option<(usize, usize)> {
    let text = text.trim();
    let digits = text.strip_prefix("0x").unwrap_or(text);
    let address = u32::from_str_radix(digits, 16).ok()?;
    // The same memory is seen at several addresses.
    let physical = address & 0x1FFF_FFFF;
    let (region, offset) = match physical {
        0x1F80_0000..0x1F80_0400 => (1, physical - 0x1F80_0000),
        0x1FC0_0000..0x1FC8_0000 => (2, physical - 0x1FC0_0000),
        0..0x0080_0000 if address >= 0x0080_0000 => (0, physical % 0x0020_0000),
        _ => (shown, address),
    };
    Some((region, offset as usize))
}

/// One line of the dump: address, bytes in hex, and as text.
fn dump(address: u32, bytes: &[u8]) -> String {
    let mut line = format!("{address:08X} ");
    for (n, byte) in bytes.iter().enumerate() {
        let gap = if n == ROW / 2 { " " } else { "" };
        // Writing to a string cannot fail.
        let _ = write!(line, " {gap}{byte:02X}");
    }
    line.push_str("  ");
    line.extend(bytes.iter().map(|&byte| match byte {
        0x20..0x7F => byte as char,
        _ => '.',
    }));
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_finds_its_memory() {
        assert_eq!(locate("80010000", 2), Some((0, 0x1_0000)));
        assert_eq!(locate("0xBFC00100", 0), Some((2, 0x100)));
        assert_eq!(locate("1F800010", 0), Some((1, 0x10)));
        assert_eq!(locate("200", 2), Some((2, 0x200)));
        assert_eq!(locate("zz", 0), None);
        assert_eq!(dump(0, b"A\0"), "00000000  41 00  A.");
    }
}
