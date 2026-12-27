//! SIO0: the serial port shared by the controllers and memory cards.
//!
//! Source: <https://psx-spx.consoledev.net/controllersandmemorycards/>

mod memcard;
#[cfg(test)]
mod tests;

use crate::irq::{self, Irq};
pub use memcard::MemCard;
use memcard::Transfer;

/// Buttons of a digital controller, as bits of its switch halfword.
pub mod button {
    pub const SELECT: u16 = 1 << 0;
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
#[derive(Clone, Copy, Default)]
enum Device {
    /// Waiting for the address byte.
    #[default]
    Idle,
    /// The next byte of the controller reply, counted from 1.
    Pad(u8),
    Card(Transfer),
    /// Nothing answers until the port is released.
    Silent,
}

#[derive(Default)]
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
    /// Pressed buttons of the controller in each port; `None` is unplugged.
    pads: [Option<u16>; 2],
    pub cards: [Option<MemCard>; 2],
}

impl Sio {
    /// Sets the pressed buttons of the controller in a port (0 or 1), or
    /// unplugs it.
    pub fn set_pad(&mut self, port: usize, pressed: Option<u16>) {
        self.pads[port] = pressed;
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
                    0x01 if self.pads[port].is_some() => Device::Pad(1),
                    0x81 if self.cards[port].is_some() => Device::Card(Transfer::default()),
                    _ => Device::Silent,
                };
                (0xFF, !matches!(self.device, Device::Silent))
            }
            Device::Pad(step) => {
                // Released buttons read as ones.
                let switches = !self.pads[port].unwrap_or(0);
                let (reply, more) = match step {
                    1 => (0x41, byte == 0x42),
                    2 => (0x5A, true),
                    3 => (switches as u8, true),
                    _ => ((switches >> 8) as u8, false),
                };
                self.device = if more {
                    Device::Pad(step + 1)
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
