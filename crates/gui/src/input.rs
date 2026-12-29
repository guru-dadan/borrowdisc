//! The keyboard and the gamepads as the controller in port 1.

use eframe::egui::{self, Key};
use gilrs::ff::{BaseEffect, BaseEffectType, Effect, EffectBuilder, Repeat};
use gilrs::{Axis, Button, EventType, Gamepad, GamepadId, Gilrs};

use crate::bindings::{ACTIONS, ANALOG, PORTS, PadButton, Ports, RESERVED_KEYS};

/// What the player is doing right now.
#[derive(Clone, Copy)]
pub struct State {
    pub buttons: u16,
    /// Right x and y, then left x and y, as the controller sends them.
    pub sticks: [u8; 4],
    /// The Analog button was pressed.
    pub analog: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            buttons: 0,
            sticks: [0x80; 4],
            analog: false,
        }
    }
}

/// An action waiting to be given a key or a gamepad button.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Capture {
    pub port: usize,
    pub action: usize,
    pub gamepad: bool,
    /// Carry on with the next action afterwards.
    pub all: bool,
}

pub struct Input {
    pub ports: Ports,
    pub capture: Option<Capture>,
    /// `None` where gamepads cannot be read.
    gilrs: Option<Gilrs>,
    /// The gamepad of each port: they are filled in the order found.
    pads: [Option<GamepadId>; PORTS],
    /// The rumble playing on each port, and the motor strengths it was made
    /// for.
    rumble: [Option<(Effect, [u8; 2])>; PORTS],
    /// Gamepads that came or went, for the log.
    news: Vec<String>,
}

impl Input {
    pub fn new() -> Self {
        Self {
            ports: Ports::default(),
            capture: None,
            gilrs: Gilrs::new().ok(),
            pads: [None; PORTS],
            rumble: [None, None],
            news: Vec::new(),
        }
    }

    /// Takes in what the gamepads did, and returns the buttons newly pressed.
    fn poll(&mut self) -> Vec<(GamepadId, PadButton)> {
        let mut pressed = Vec::new();
        let Some(gilrs) = &mut self.gilrs else {
            return pressed;
        };
        while let Some(event) = gilrs.next_event() {
            if let EventType::ButtonPressed(button, code) = event.event {
                let button = match button {
                    Button::Unknown => PadButton::Raw(code.into_u32()),
                    known => PadButton::Standard(known),
                };
                pressed.push((event.id, button));
            }
        }
        // Unplugged gamepads free their port, new ones take a free port.
        for (port, slot) in self.pads.iter_mut().enumerate() {
            if slot.is_some_and(|id| gilrs.connected_gamepad(id).is_none()) {
                *slot = None;
                self.news
                    .push(format!("gamepad of controller {} unplugged", port + 1));
                self.rumble[port] = None;
            }
        }
        for (id, pad) in gilrs.gamepads() {
            if !self.pads.contains(&Some(id))
                && let Some(port) = self.pads.iter().position(Option::is_none)
            {
                self.pads[port] = Some(id);
                let name = pad.name();
                self.news
                    .push(format!("gamepad {name} is controller {}", port + 1));
            }
        }
        pressed
    }

    /// What happened to the gamepads since the last call.
    pub fn take_news(&mut self) -> Vec<String> {
        std::mem::take(&mut self.news)
    }

    fn gamepad(&self, port: usize) -> Option<Gamepad<'_>> {
        self.gilrs.as_ref()?.connected_gamepad(self.pads[port]?)
    }

    /// The name of the gamepad in a port.
    pub fn gamepad_name(&self, port: usize) -> Option<String> {
        self.gamepad(port).map(|pad| pad.name().to_owned())
    }

    /// Gives each controller the gamepad of the other.
    pub fn swap_gamepads(&mut self) {
        self.rumble = [None, None];
        self.pads.swap(0, 1);
    }

    /// The first controller is always plugged in, the second one once it has
    /// a gamepad or a key.
    fn plugged(&self, port: usize) -> bool {
        port == 0
            || self.gamepad(port).is_some()
            || self.ports.0[port].keys.iter().any(Option::is_some)
    }

    /// What is held right now.
    pub fn state(&self, ctx: &egui::Context, port: usize) -> State {
        let bindings = &self.ports.0[port];
        let mut state = State::default();
        ctx.input(|input| {
            for (action, (.., bit)) in ACTIONS.iter().enumerate() {
                let Some(key) = bindings.keys[action] else {
                    continue;
                };
                if input.key_down(key) {
                    state.buttons |= bit;
                }
                state.analog |= action == ANALOG && input.key_pressed(key);
            }
        });
        let Some(pad) = self.gamepad(port) else {
            return state;
        };
        for (action, (.., bit)) in ACTIONS.iter().enumerate() {
            if bindings.pad[action].is_some_and(|button| held(&pad, button)) {
                state.buttons |= bit;
            }
        }
        state.sticks = [
            axis(pad.value(Axis::RightStickX)),
            axis(-pad.value(Axis::RightStickY)),
            axis(pad.value(Axis::LeftStickX)),
            axis(-pad.value(Axis::LeftStickY)),
        ];
        state
    }

    /// The controllers for this frame; `None` is unplugged.
    pub fn read(&mut self, ctx: &egui::Context) -> [Option<State>; PORTS] {
        let pressed = self.poll();
        std::array::from_fn(|port| {
            let mut state = self.plugged(port).then(|| self.state(ctx, port))?;
            let analog = self.ports.0[port].pad[ANALOG];
            state.analog |= pressed
                .iter()
                .any(|&(id, button)| Some(id) == self.pads[port] && Some(button) == analog);
            Some(state)
        })
    }

    /// Starts waiting for every gamepad button of a controller in turn.
    pub fn capture_all(&mut self, port: usize) {
        // Only what is pressed from here on shows as set.
        self.ports.0[port].chosen = [false; ACTIONS.len()];
        self.capture = Some(Capture {
            port,
            action: 0,
            gamepad: true,
            all: true,
        });
    }

    /// Goes on to the next action, or stops.
    pub fn next_capture(&mut self) {
        self.capture = self.capture.and_then(|capture| {
            let action = capture.action + 1;
            (capture.all && action < ACTIONS.len()).then_some(Capture { action, ..capture })
        });
    }

    /// Waits for the key or button the captured action is to get. Returns
    /// whether the bindings changed. Escape gives up.
    pub fn finish_capture(&mut self, ctx: &egui::Context) -> bool {
        let pressed = self.poll();
        let Some(capture) = self.capture else {
            return false;
        };
        let key = ctx.input(|input| {
            input.events.iter().find_map(|event| match event {
                egui::Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    ..
                } => Some(*key),
                _ => None,
            })
        });
        if key == Some(Key::Escape) {
            self.capture = None;
            return false;
        }
        if capture.gamepad {
            // Only the gamepad of this port, if it has one.
            let own = self.pads[capture.port];
            let Some(&(_, button)) = pressed
                .iter()
                .find(|(id, _)| own.is_none_or(|own| own == *id))
            else {
                return false;
            };
            self.ports.0[capture.port].set_pad(capture.action, button);
        } else {
            let Some(key) = key.filter(|key| !RESERVED_KEYS.contains(key)) else {
                return false;
            };
            self.ports.set_key(capture.port, capture.action, key);
        }
        self.next_capture();
        true
    }

    /// Runs the motors of a gamepad, which has a small and a large one.
    pub fn rumble(&mut self, port: usize, motors: [u8; 2]) {
        if self.rumble[port].as_ref().map_or([0; 2], |(_, now)| *now) == motors {
            return;
        }
        // Dropping an effect stops it.
        self.rumble[port] = None;
        let (Some(gilrs), Some(id)) = (&mut self.gilrs, self.pads[port]) else {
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
            self.rumble[port] = Some((effect, motors));
        }
    }
}

fn held(pad: &Gamepad<'_>, button: PadButton) -> bool {
    match button {
        PadButton::Standard(button) => pad.is_pressed(button),
        PadButton::Raw(raw) => pad
            .state()
            .buttons()
            .any(|(code, data)| code.into_u32() == raw && data.is_pressed()),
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
