//! SIO0: the serial port shared by the controllers and memory cards.
//!
//! Source: <https://psx-spx.consoledev.net/controllersandmemorycards/>

mod memcard;
mod pad;
mod tap;
#[cfg(test)]
mod tests;

use crate::irq::{self, Irq};
pub use memcard::MemCard;
use memcard::Transfer;
use pad::Pad;
use tap::Tap;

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
/// Controllers that can be connected at once: a multitap in both ports.
pub const PLAYERS: usize = 2 * tap::SLOTS;

/// The device talking on the selected port.
#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
enum Device {
    /// Waiting for the address byte.
    #[default]
    Idle,
    /// The controller in a slot of the port; only a multitap has more than one.
    Pad(u8, pad::Transfer),
    /// A multitap answering for all its controllers.
    Tap(tap::Transfer),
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
    /// The controllers of each port; `None` is unplugged. Without a multitap
    /// only the first of a port is connected.
    pads: [[Option<Pad>; tap::SLOTS]; 2],
    /// The multitap in each port, if there is one.
    taps: [Option<Tap>; 2],
    #[serde(skip)]
    pub cards: [Option<MemCard>; 2],
}

impl Sio {
    /// Puts a multitap in a port, or takes it out with the controllers that
    /// were only there through it.
    pub fn set_multitap(&mut self, port: usize, present: bool) {
        if present == self.taps[port].is_some() {
            return;
        }
        self.taps[port] = present.then(Tap::default);
        self.pads[port][1..].fill(None);
    }

    pub fn multitap(&self, port: usize) -> bool {
        self.taps[port].is_some()
    }

    /// How many controllers can be connected: one for a port, four for one
    /// with a multitap.
    pub fn players(&self) -> usize {
        (0..2).map(|port| self.slots(port)).sum()
    }

    fn slots(&self, port: usize) -> usize {
        if self.multitap(port) { tap::SLOTS } else { 1 }
    }

    /// The port and slot of a player, counted through the ports: without a
    /// multitap, players 0 and 1 are in ports 0 and 1.
    fn seat(&self, player: usize) -> Option<(usize, usize)> {
        let first = self.slots(0);
        if player < first {
            Some((0, player))
        } else {
            (player - first < self.slots(1)).then(|| (1, player - first))
        }
    }

    fn pad(&self, player: usize) -> Option<Pad> {
        let (port, slot) = self.seat(player)?;
        self.pads[port][slot]
    }

    fn pad_mut(&mut self, player: usize) -> Option<&mut Pad> {
        let (port, slot) = self.seat(player)?;
        self.pads[port][slot].as_mut()
    }

    /// Sets the pressed buttons of a player's controller, or unplugs it.
    pub fn set_pad(&mut self, player: usize, pressed: Option<u16>) {
        if let Some((port, slot)) = self.seat(player) {
            let pad = &mut self.pads[port][slot];
            *pad = pressed.map(|buttons| Pad {
                buttons,
                ..pad.unwrap_or_default()
            });
        }
    }

    /// Sets the sticks of a plugged in controller: right x and y, then left x
    /// and y, with 80h in the middle and 0 to the left and up.
    pub fn set_sticks(&mut self, player: usize, sticks: [u8; 4]) {
        if let Some(pad) = self.pad_mut(player) {
            pad.sticks = sticks;
        }
    }

    /// Presses the Analog button. Software may have locked the mode.
    pub fn toggle_analog(&mut self, player: usize) {
        if let Some(pad) = self.pad_mut(player) {
            pad.toggle_analog();
        }
    }

    /// Whether the controller is in analog mode (its red light).
    pub fn analog(&self, player: usize) -> bool {
        self.pad(player).is_some_and(|pad| pad.analog)
    }

    /// How hard the small and the large motor of the controller run.
    pub fn motors(&self, player: usize) -> [u8; 2] {
        self.pad(player).map_or([0; 2], |pad| pad.motors)
    }

    /// What the first byte of a conversation selects.
    fn address(&mut self, byte: u8) -> (Device, bool) {
        let port = self.port();
        let device = match byte {
            0x01 => {
                // A multitap answers for all four if the last read asked for
                // it. UNVERIFIED: psx-spx says a second long answer in a row
                // is garbage; here nothing answers then.
                if let Some(tap) = &mut self.taps[port] {
                    let asked = std::mem::take(&mut tap.requested);
                    let again = asked && tap.long;
                    tap.long = asked && !again;
                    if again {
                        return (Device::Silent, false);
                    }
                    if tap.long {
                        return (Device::Tap(tap::Transfer::default()), true);
                    }
                }
                self.controller(port, 0)
            }
            0x02..=0x04 if self.multitap(port) => self.controller(port, byte - 1),
            // Of the cards of a multitap only the first is there.
            0x81 if self.cards[port].is_some() => Device::Card(Transfer::default()),
            _ => Device::Silent,
        };
        (device, !matches!(device, Device::Silent))
    }

    fn controller(&self, port: usize, slot: u8) -> Device {
        match self.pads[port][usize::from(slot)] {
            Some(_) => Device::Pad(slot, pad::Transfer::default()),
            None => Device::Silent,
        }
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
                let (device, more) = self.address(byte);
                self.device = device;
                (0xFF, more)
            }
            Device::Pad(slot, mut transfer) => {
                let Some(pad) = &mut self.pads[port][usize::from(slot)] else {
                    return (0xFF, false);
                };
                if transfer.at_request()
                    && slot == 0
                    && let Some(tap) = &mut self.taps[port]
                {
                    tap.requested = byte == 1;
                }
                let (reply, more) = transfer.exchange(pad, byte);
                self.device = if more {
                    Device::Pad(slot, transfer)
                } else {
                    Device::Silent
                };
                (reply, more)
            }
            Device::Tap(mut transfer) => {
                let (reply, more, asked) = transfer.exchange(&mut self.pads[port], byte);
                if let (Some(asked), Some(tap)) = (asked, &mut self.taps[port]) {
                    tap.requested = asked;
                }
                self.device = if more {
                    Device::Tap(transfer)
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
