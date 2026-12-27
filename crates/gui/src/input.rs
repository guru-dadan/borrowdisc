//! The keyboard and the gamepads as the controller in port 1.

use borrowdisc_core::sio::button;
use eframe::egui::{self, Key};
use gilrs::ff::{BaseEffect, BaseEffectType, Effect, EffectBuilder, Repeat};
use gilrs::{Axis, Button, EventType, GamepadId, Gilrs};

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

/// The Analog button on the keyboard.
pub const ANALOG_KEY: Key = Key::A;

/// Face buttons are matched by where they sit, not by their letter.
const PAD: [(Button, u16); 16] = [
    (Button::DPadUp, button::UP),
    (Button::DPadDown, button::DOWN),
    (Button::DPadLeft, button::LEFT),
    (Button::DPadRight, button::RIGHT),
    (Button::South, button::CROSS),
    (Button::East, button::CIRCLE),
    (Button::West, button::SQUARE),
    (Button::North, button::TRIANGLE),
    (Button::LeftTrigger, button::L1),
    (Button::RightTrigger, button::R1),
    (Button::LeftTrigger2, button::L2),
    (Button::RightTrigger2, button::R2),
    (Button::LeftThumb, button::L3),
    (Button::RightThumb, button::R3),
    (Button::Start, button::START),
    (Button::Select, button::SELECT),
];

/// What the player is doing right now.
pub struct State {
    pub buttons: u16,
    /// Right x and y, then left x and y, as the controller sends them.
    pub sticks: [u8; 4],
    /// The Analog button was pressed.
    pub analog: bool,
}

pub struct Input {
    /// `None` where gamepads cannot be read.
    gilrs: Option<Gilrs>,
    /// The gamepad used last.
    active: Option<GamepadId>,
    /// The rumble playing now, and the motor strengths it was made for.
    rumble: Option<(Effect, [u8; 2])>,
}

impl Input {
    pub fn new() -> Self {
        Self {
            gilrs: Gilrs::new().ok(),
            active: None,
            rumble: None,
        }
    }

    pub fn read(&mut self, ctx: &egui::Context) -> State {
        let (mut buttons, mut analog) = ctx.input(|input| {
            let held = KEYS
                .iter()
                .filter(|(key, _)| input.key_down(*key))
                .fold(0, |buttons, (_, button)| buttons | button);
            (held, input.key_pressed(ANALOG_KEY))
        });
        let mut sticks = [0x80; 4];
        if let Some(gilrs) = &mut self.gilrs {
            while let Some(event) = gilrs.next_event() {
                match event.event {
                    EventType::ButtonPressed(button, _) => {
                        self.active = Some(event.id);
                        analog |= button == Button::Mode;
                    }
                    EventType::Connected => self.active = self.active.or(Some(event.id)),
                    EventType::Disconnected if self.active == Some(event.id) => {
                        self.active = None;
                        self.rumble = None;
                    }
                    _ => {}
                }
            }
            let first = || gilrs.gamepads().next().map(|(id, _)| id);
            self.active = self.active.or_else(first);
            if let Some(pad) = self.active.and_then(|id| gilrs.connected_gamepad(id)) {
                for (from, to) in PAD {
                    if pad.is_pressed(from) {
                        buttons |= to;
                    }
                }
                sticks = [
                    axis(pad.value(Axis::RightStickX)),
                    axis(-pad.value(Axis::RightStickY)),
                    axis(pad.value(Axis::LeftStickX)),
                    axis(-pad.value(Axis::LeftStickY)),
                ];
            }
        }
        State {
            buttons,
            sticks,
            analog,
        }
    }

    /// Runs the motors of the gamepad, which has a small and a large one.
    pub fn rumble(&mut self, motors: [u8; 2]) {
        if self.rumble.as_ref().map_or([0; 2], |(_, now)| *now) == motors {
            return;
        }
        // Dropping an effect stops it.
        self.rumble = None;
        let (Some(gilrs), Some(id)) = (&mut self.gilrs, self.active) else {
            return;
        };
        if motors == [0; 2] {
            return;
        }
        let [small, large] = motors.map(|strength| u16::from(strength) * 0x101);
        let effect = EffectBuilder::new()
            .add_effect(BaseEffect {
                kind: BaseEffectType::Strong { magnitude: large },
                ..Default::default()
            })
            .add_effect(BaseEffect {
                kind: BaseEffectType::Weak { magnitude: small },
                ..Default::default()
            })
            .repeat(Repeat::Infinitely)
            .gamepads(&[id])
            .finish(gilrs);
        // A gamepad without motors refuses the effect.
        if let Ok(effect) = effect
            && effect.play().is_ok()
        {
            self.rumble = Some((effect, motors));
        }
    }
}

/// A stick position from -1 to 1 as the byte the controller sends.
fn axis(value: f32) -> u8 {
    ((value.clamp(-1.0, 1.0) + 1.0) * 127.5).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stick_spans_the_whole_byte() {
        assert_eq!([axis(-1.0), axis(0.0), axis(1.0)], [0x00, 0x80, 0xFF]);
    }
}
