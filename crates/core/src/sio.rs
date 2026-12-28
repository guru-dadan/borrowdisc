//! SIO0: the serial port shared by the controllers and memory cards.
//!
//! Source: <https://psx-spx.consoledev.net/controllersandmemorycards/>

mod memcard;
mod pad;
#[cfg(test)]
mod tests;

use crate::irq::{self, Irq};
pub use memcard::MemCard;
use memcard::Transfer;
use pad::Pad;

/// Buttons of a controller, as bits of its switch halfword.
pub mod button {
    pub const SELECT: u16 = 1 << 0;
    /// The stick buttons, only reported in analog mode.
    pub const L3: u16 = 1 << 1;
    pub const R3: u16 = 1 << 2;
    pub const START: u16 = 1 << 3;
    pub const UP: u16 = 1 << 4;
    pub const RIGHT: u16 = 1 << 5;
    pub const DOWN: u16 = 1 << 6;
    pub const LEFT: u16 = 1 << 7;
    pub const L2: u16 = 1 << 8;
    pub const R2: u16 = 1 << 9;
    pub const L1: u16 = 1 << 10;
    pub const R1: u16 = 1 << 11;
    pub const TRIANGLE: u16 = 1 << 12;
    pub const CIRCLE: u16 = 1 << 13;
    pub const CROSS: u16 = 1 << 14;
    pub const SQUARE: u16 = 1 << 15;
}

const TX_ENABLE: u16 = 1 << 0;
const SELECT: u16 = 1 << 1;
const ACKNOWLEDGE: u16 = 1 << 4;
const RESET: u16 = 1 << 6;
const ACK_IRQ_ENABLE: u16 = 1 << 12;
const SECOND_PORT: u16 = 1 << 13;

/// Cycles from the end of a byte until the device pulls /ACK low.
/// UNVERIFIED approximation: psx-spx gives about 1500 cycles from the first
/// bit for memory cards.
const ACK_DELAY: u32 = 400;
/// How long /ACK stays low.
const ACK_LENGTH: u32 = 100;
const FIFO_LENGTH: usize = 8;

/// The device talking on the selected port.
#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
enum Device {
    /// Waiting for the address byte.
    #[default]
    Idle,
    Pad(pad::Transfer),
    Card(Transfer),
    /// Nothing answers until the port is released.
    Silent,
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct Sio {
    control: u16,
    mode: u16,
    baud: u16,
    /// Byte being sent and the cycles left until it is done.
    sending: Option<(u8, u32)>,
    received: std::collections::VecDeque<u8>,
    /// Cycles until /ACK goes low.
    ack_in: u32,
    /// Cycles for which /ACK stays low.
    ack_low: u32,
    interrupt: bool,
    device: Device,
    /// The controller in each port; `None` is unplugged.
    pads: [Option<Pad>; 2],
    #[serde(skip)]
    pub cards: [Option<MemCard>; 2],
}

impl Sio {
    /// Sets the pressed buttons of the controller in a port (0 or 1), or
    /// unplugs it.
    pub fn set_pad(&mut self, port: usize, pressed: Option<u16>) {
        self.pads[port] = pressed.map(|buttons| Pad {
            buttons,
            ..self.pads[port].unwrap_or_default()
        });
    }

    /// Sets the sticks of a plugged in controller: right x and y, then left x
    /// and y, with 80h in the middle and 0 to the left and up.
    pub fn set_sticks(&mut self, port: usize, sticks: [u8; 4]) {
        if let Some(pad) = &mut self.pads[port] {
            pad.sticks = sticks;
        }
    }

    /// Presses the Analog button. Software may have locked the mode.
    pub fn toggle_analog(&mut self, port: usize) {
        if let Some(pad) = &mut self.pads[port] {
            pad.toggle_analog();
        }
    }

    /// Whether the controller is in analog mode (its red light).
    pub fn analog(&self, port: usize) -> bool {
        self.pads[port].is_some_and(|pad| pad.analog)
    }

    /// How hard the small and the large motor of the controller run.
    pub fn motors(&self, port: usize) -> [u8; 2] {
        self.pads[port].map_or([0; 2], |pad| pad.motors)
    }

    fn port(&self) -> usize {
        usize::from(self.control & SECOND_PORT != 0)
    }

    /// Reads a register by its offset from 1F801040h.
    pub fn read(&mut self, offset: u32) -> u32 {
        match offset {
            0x0 => u32::from(self.received.pop_front().unwrap_or(0xFF)),
            0x4 => self.status(),
            0x8 => u32::from(self.mode),
            0xA => u32::from(self.control),
            0xE => u32::from(self.baud),
            _ => 0,
        }
    }

    fn status(&self) -> u32 {
        let idle = self.sending.is_none();
        u32::from(idle)
            | u32::from(!self.received.is_empty()) << 1
            | u32::from(idle) << 2
            | u32::from(self.ack_low > 0) << 7
            | u32::from(self.interrupt) << 9
    }

    pub fn write(&mut self, offset: u32, value: u16) {
        match offset {
            0x0 => self.send(value as u8),
            0x8 => self.mode = value,
            0xA => self.write_control(value),
            0xE => self.baud = value,
            _ => {}
        }
    }

    fn write_control(&mut self, value: u16) {
        if value & RESET != 0 {
            self.control = 0;
            self.mode = 0;
            self.baud = 0;
            self.sending = None;
            self.received.clear();
            self.interrupt = false;
            self.release();
            return;
        }
        let port = self.port();
        self.control = value & !(ACKNOWLEDGE | RESET);
        if value & ACKNOWLEDGE != 0 {
            self.interrupt = false;
        }
        // Dropping /CS or switching ports ends the conversation.
        if value & SELECT == 0 || self.port() != port {
            self.release();
        }
    }

    fn release(&mut self) {
        self.device = Device::Idle;
        self.ack_in = 0;
        self.ack_low = 0;
    }

    fn send(&mut self, byte: u8) {
        if self.control & TX_ENABLE != 0 {
            // Eight bits of `baud` cycles each (reload factor 1).
            let cycles = 8 * u32::from(self.baud.max(1));
            self.sending = Some((byte, cycles));
        }
    }

    /// Passes a byte to the selected device. Returns its reply and whether it
    /// pulls /ACK to ask for more.
    fn exchange(&mut self, byte: u8) -> (u8, bool) {
        if self.control & SELECT == 0 {
            return (0xFF, false);
        }
        let port = self.port();
        match self.device {
            Device::Idle => {
                self.device = match byte {
                    0x01 if self.pads[port].is_some() => Device::Pad(pad::Transfer::default()),
                    0x81 if self.cards[port].is_some() => Device::Card(Transfer::default()),
                    _ => Device::Silent,
                };
                (0xFF, !matches!(self.device, Device::Silent))
            }
            Device::Pad(mut transfer) => {
                let Some(pad) = &mut self.pads[port] else {
                    return (0xFF, false);
                };
                let (reply, more) = transfer.exchange(pad, byte);
                self.device = if more {
                    Device::Pad(transfer)
                } else {
                    Device::Silent
                };
                (reply, more)
            }
            Device::Card(mut transfer) => {
                let Some(card) = &mut self.cards[port] else {
                    return (0xFF, false);
                };
                let (reply, more) = transfer.exchange(card, byte);
                self.device = if more {
                    Device::Card(transfer)
                } else {
                    Device::Silent
                };
                (reply, more)
            }
            Device::Silent => (0xFF, false),
        }
    }

    pub fn tick(&mut self, cycles: u32, irq: &mut Irq) {
        if self.ack_low > 0 {
            self.ack_low = self.ack_low.saturating_sub(cycles);
        }
        if self.ack_in > 0 {
            self.ack_in = self.ack_in.saturating_sub(cycles);
            if self.ack_in == 0 {
                self.ack_low = ACK_LENGTH;
                if self.control & ACK_IRQ_ENABLE != 0 {
                    self.interrupt = true;
                    irq.raise(irq::SIO0);
                }
            }
        }
        if let Some((byte, left)) = self.sending {
            if left > cycles {
                self.sending = Some((byte, left - cycles));
                return;
            }
            self.sending = None;
            let (reply, more) = self.exchange(byte);
            if self.received.len() == FIFO_LENGTH {
                self.received.pop_front();
            }
            self.received.push_back(reply);
            if more {
                self.ack_in = ACK_DELAY;
            }
        }
    }
}
