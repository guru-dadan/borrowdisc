//! A DualShock. It starts in digital mode, where it answers like the digital
//! controller.
//!
//! Source: <https://psx-spx.consoledev.net/controllersandmemorycards/>

use super::button;

const READ: u8 = 0x42;
const CONFIG: u8 = 0x43;
const CENTER: u8 = 0x80;

/// The state that outlives one conversation with the controller.
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub(super) struct Pad {
    /// Pressed buttons, as in [`button`].
    pub(super) buttons: u16,
    /// Right stick x and y, then left stick x and y.
    pub(super) sticks: [u8; 4],
    pub(super) analog: bool,
    /// Set by software to keep the Analog button from changing the mode.
    pub(super) locked: bool,
    pub(super) config: bool,
    /// Which motor each byte after the command and padding drives.
    pub(super) rumble_map: [u8; 6],
    /// Whether config commands were used, which turns off the old way to
    /// rumble.
    pub(super) configured: bool,
    /// Strength of the small and large motor.
    pub(super) motors: [u8; 2],
}

impl Default for Pad {
    fn default() -> Self {
        Self {
            buttons: 0,
            sticks: [CENTER; 4],
            analog: false,
            locked: false,
            config: false,
            rumble_map: [0xFF; 6],
            configured: false,
            motors: [0; 2],
        }
    }
}

impl Pad {
    /// The Analog button.
    pub fn toggle_analog(&mut self) {
        if !self.locked {
            self.analog = !self.analog;
        }
    }

    /// Switches and sticks as they are sent.
    fn state(&self) -> [u8; 6] {
        let mut pressed = self.buttons;
        // The stick buttons only exist in analog mode.
        if !self.analog && !self.config {
            pressed &= !(button::L3 | button::R3);
        }
        // Released buttons read as ones.
        let switches = (!pressed).to_le_bytes();
        let [right_x, right_y, left_x, left_y] = self.sticks;
        [switches[0], switches[1], right_x, right_y, left_x, left_y]
    }
}

/// One conversation, from the command byte on.
#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Transfer {
    /// Bytes exchanged after the address.
    step: u8,
    command: u8,
    /// The first data byte, which selects what some commands answer.
    selector: u8,
    /// The first data byte of the old way to rumble.
    old_rumble: u8,
}

impl Transfer {
    /// Whether the next byte is the one that asks a multitap for all four.
    pub fn at_request(&self) -> bool {
        self.step == 1
    }

    /// Returns the reply to `byte` and whether the controller expects another.
    pub fn exchange(&mut self, pad: &mut Pad, byte: u8) -> (u8, bool) {
        let step = self.step;
        self.step += 1;
        match step {
            0 => {
                self.command = byte;
                let known = match byte {
                    READ | CONFIG => true,
                    0x40..=0x4F => pad.config,
                    _ => false,
                };
                let id = if pad.config {
                    0xF3
                } else if pad.analog {
                    0x73
                } else {
                    0x41
                };
                (id, known)
            }
            1 => (0x5A, true),
            _ => {
                let index = usize::from(step - 2);
                let length = if pad.config || pad.analog { 6 } else { 2 };
                let reply = self.reply(pad, index);
                self.receive(pad, index, byte);
                let more = index + 1 < length;
                if !more && self.command == CONFIG {
                    // The new mode applies to the next conversation.
                    pad.config = self.selector == 1;
                    pad.configured |= pad.config;
                }
                (reply, more)
            }
        }
    }

    fn reply(&self, pad: &Pad, index: usize) -> u8 {
        let bytes = match self.command {
            READ => pad.state(),
            CONFIG if !pad.config => pad.state(),
            0x45 => [0x01, 0x02, u8::from(pad.analog), 0x02, 0x01, 0x00],
            0x46 => match self.selector {
                0 => [0, 0, 0x01, 0x02, 0x00, 0x0A],
                1 => [0, 0, 0x01, 0x01, 0x01, 0x14],
                _ => [0; 6],
            },
            0x47 => [0, 0, 0x02, 0, 0x01, 0],
            0x48 => [0, 0, 0, 0, u8::from(self.selector <= 1), 0],
            0x4C => match self.selector {
                0 => [0, 0, 0, 0x04, 0, 0],
                1 => [0, 0, 0, 0x07, 0, 0],
                _ => [0; 6],
            },
            0x4D => pad.rumble_map,
            _ => [0; 6],
        };
        bytes[index]
    }

    fn receive(&mut self, pad: &mut Pad, index: usize, byte: u8) {
        if index == 0 {
            self.selector = byte;
        }
        match self.command {
            READ => match pad.rumble_map[index] {
                0 => pad.motors[0] = if byte & 1 != 0 { 0xFF } else { 0 },
                1 => pad.motors[1] = byte,
                _ if !pad.configured => match index {
                    0 => self.old_rumble = byte,
                    1 => {
                        let on = self.old_rumble & 0xC0 == 0x40 && byte & 1 != 0;
                        pad.motors = [if on { 0xFF } else { 0 }, 0];
                    }
                    _ => {}
                },
                _ => {}
            },
            0x44 => match index {
                0 if byte <= 1 => pad.analog = byte == 1,
                1 => pad.locked = byte & 3 == 3,
                _ => {}
            },
            0x4D => pad.rumble_map[index] = byte,
            _ => {}
        }
    }
}
