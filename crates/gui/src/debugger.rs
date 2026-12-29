//! The Debugger tab of the viewer: the code around the CPU, breakpoints and the
//! call stack.

use borrowdisc_core::debug::{Access, Breakpoint, Debugger, Stop};
use borrowdisc_core::disasm::disassemble;
use borrowdisc_core::inspect::CPU_NAMES;
use borrowdisc_core::system::System;
use eframe::egui::{self, RichText, Ui};

use crate::theme;

/// Instructions listed, and how many of them come before the CPU's place.
const LINES: u32 = 32;
const BEFORE: u32 = 8;
/// Registers shown beside the code; the Registers tab has them all.
const SHOWN: [usize; 8] = [2, 3, 4, 5, 6, 7, 29, 31];

#[derive(Default)]
pub struct Panel {
    /// As typed: the code to look at instead of the CPU's place.
    look: String,
    /// As typed: the address of a new breakpoint.
    address: String,
}

/// An address as typed, in hexadecimal.
fn parse(text: &str) -> Option<u32> {
    let text = text.trim();
    u32::from_str_radix(text.strip_prefix("0x").unwrap_or(text), 16).ok()
}

fn name(access: Access) -> &'static str {
    match access {
        Access::Execute => "run",
        Access::Read => "read",
        Access::Write => "write",
    }
}

fn mono(text: String) -> RichText {
    RichText::new(text).monospace()
}

impl Panel {
    pub fn show(&mut self, ui: &mut Ui, system: &mut System, debugger: &mut Debugger) {
        self.controls(ui, system, debugger);
        ui.separator();
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(520.0);
                self.code(ui, system, debugger);
            });
            ui.separator();
            egui::ScrollArea::vertical()
                .id_salt("debugger side")
                .auto_shrink(false)
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        self.breakpoints(ui, debugger);
                        ui.add_space(12.0);
                        calls(ui, debugger);
                        ui.add_space(12.0);
                        registers(ui, system);
                    });
                });
        });
    }

    fn controls(&mut self, ui: &mut Ui, system: &mut System, debugger: &mut Debugger) {
        ui.horizontal(|ui| {
            let stopped = debugger.stopped();
            if stopped.is_some() {
                if ui.button("Continue").clicked() {
                    debugger.resume();
                }
            } else if ui.button("Pause").clicked() {
                debugger.pause();
            }
            let idle = stopped.is_some();
            if ui.add_enabled(idle, egui::Button::new("Step")).clicked() {
                debugger.step(system);
            }
            if ui
                .add_enabled(idle, egui::Button::new("Step over"))
                .clicked()
            {
                debugger.step_over(system);
            }
            let inside = idle && !debugger.calls().is_empty();
            if ui
                .add_enabled(inside, egui::Button::new("Step out"))
                .clicked()
            {
                debugger.step_out();
            }
            let state = match debugger.stopped() {
                None => "Running".to_owned(),
                Some(Stop::Breakpoint(hit)) => {
                    format!("Stopped: {} {:08X}", name(hit.access), hit.address)
                }
                Some(Stop::Step | Stop::Pause) => "Stopped".to_owned(),
            };
            ui.label(RichText::new(state).color(theme::MUTED));
        });
    }

    fn code(&mut self, ui: &mut Ui, system: &System, debugger: &mut Debugger) {
        ui.horizontal(|ui| {
            ui.label("Look at (hex)");
            ui.add(egui::TextEdit::singleline(&mut self.look).desired_width(100.0));
            if ui.button("Follow the CPU").clicked() {
                self.look.clear();
            }
        });
        let pc = system.cpu.pc();
        let start = match parse(&self.look) {
            Some(address) => address & !3,
            None => pc.wrapping_sub(4 * BEFORE),
        };
        ui.label(RichText::new("Click a line to stop there.").color(theme::MUTED));
        egui::ScrollArea::vertical()
            .id_salt("debugger code")
            .auto_shrink(false)
            .show(ui, |ui| {
                // Code reads best with its lines close together.
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.spacing_mut().button_padding.y = 0.0;
                ui.spacing_mut().interact_size.y = 0.0;
                for n in 0..LINES {
                    let address = start.wrapping_add(4 * n);
                    let here = Breakpoint {
                        address,
                        access: Access::Execute,
                    };
                    let set = debugger.breakpoints().contains(&here);
                    let text = match system.peek_word(address) {
                        Some(opcode) => {
                            format!("{opcode:08X}  {}", disassemble(address, opcode))
                        }
                        None => "????????".to_owned(),
                    };
                    let mark = if set { "*" } else { " " };
                    let arrow = if address == pc { ">" } else { " " };
                    let line = mono(format!("{mark}{arrow} {address:08X}  {text}"));
                    if ui.selectable_label(address == pc, line).clicked() {
                        debugger.toggle(here);
                    }
                }
            });
    }

    fn breakpoints(&mut self, ui: &mut Ui, debugger: &mut Debugger) {
        ui.label(RichText::new("Breakpoints").strong());
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.address).desired_width(90.0));
            for (label, access) in [
                ("On run", Access::Execute),
                ("On read", Access::Read),
                ("On write", Access::Write),
            ] {
                if ui.button(label).clicked()
                    && let Some(address) = parse(&self.address)
                {
                    debugger.add(Breakpoint { address, access });
                }
            }
        });
        let mut removed = None;
        for &breakpoint in debugger.breakpoints() {
            ui.horizontal(|ui| {
                ui.label(mono(format!(
                    "{:08X}  {}",
                    breakpoint.address,
                    name(breakpoint.access)
                )));
                if ui.small_button("Remove").clicked() {
                    removed = Some(breakpoint);
                }
            });
        }
        if let Some(breakpoint) = removed {
            debugger.remove(breakpoint);
        }
    }
}

fn calls(ui: &mut Ui, debugger: &Debugger) {
    ui.label(RichText::new("Call stack").strong());
    if debugger.calls().is_empty() {
        ui.label(RichText::new("Calls made from now on appear here.").color(theme::MUTED));
    }
    for call in debugger.calls().iter().rev() {
        ui.label(mono(format!("{:08X}  from {:08X}", call.to, call.from)));
    }
}

fn registers(ui: &mut Ui, system: &System) {
    ui.label(RichText::new("Registers").strong());
    egui::Grid::new("debugger registers").show(ui, |ui| {
        for pair in SHOWN.chunks(2) {
            for &n in pair {
                ui.label(CPU_NAMES[n]);
                ui.label(mono(format!("{:08X}", system.cpu.reg(n))));
            }
            ui.end_row();
        }
    });
}
