//! The keyboard as the controller in port 1.

use borrowdisc_core::sio::button;
use eframe::egui::{self, Key};

const KEYS: [(Key, u16); 14] = [
    (Key::ArrowUp, button::UP),
    (Key::ArrowDown, button::DOWN),
    (Key::ArrowLeft, button::LEFT),
    (Key::ArrowRight, button::RIGHT),
    (Key::X, button::CROSS),
    (Key::C, button::CIRCLE),
    (Key::Z, button::SQUARE),
    (Key::S, button::TRIANGLE),
    (Key::Q, button::L1),
    (Key::E, button::R1),
    (Key::Num1, button::L2),
    (Key::Num3, button::R2),
    (Key::Enter, button::START),
    (Key::Backspace, button::SELECT),
];

/// The buttons held down right now.
pub fn pressed(ctx: &egui::Context) -> u16 {
    ctx.input(|input| {
        KEYS.iter()
            .filter(|(key, _)| input.key_down(*key))
            .fold(0, |buttons, (_, button)| buttons | button)
    })
}
