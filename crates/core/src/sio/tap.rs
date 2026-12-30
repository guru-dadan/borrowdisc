//! The multitap: four controllers on one port.
//!
//! Address 01h to 04h picks one of them. A read of the first that asks for it
//! with its third byte makes the next one answer for all four.
//!
//! Source: <https://psx-spx.consoledev.net/controllersandmemorycards/>,
//! "Controller and Memory Card Multitap Adaptor".

use super::pad::{self, Pad};

pub(super) const SLOTS: usize = 4;
/// Bytes each controller has in the long answer.
const BLOCK: u8 = 8;
/// The two bytes that say what answers, and then the four blocks.
const LENGTH: u8 = 2 + SLOTS as u8 * BLOCK;

/// What the adaptor remembers from one conversation to the next.
#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Tap {
    /// The third byte of the last read was 1.
    pub(super) requested: bool,
    /// The last read was answered for all four.
    pub(super) long: bool,
}

/// The long answer, from the command byte on.
#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Transfer {
    step: u8,
    /// The conversation with the controller whose block this is.
    pad: pad::Transfer,
    /// Whether that controller has nothing more to say.
    done: bool,
}

impl Transfer {
    /// Returns the reply to `byte`, whether more is expected, and whether this
    /// byte asks for the long answer again.
    pub fn exchange(
        &mut self,
        pads: &mut [Option<Pad>; SLOTS],
        byte: u8,
    ) -> (u8, bool, Option<bool>) {
        let step = self.step;
        self.step += 1;
        let more = self.step < LENGTH;
        match step {
            0 => (0x80, byte == 0x42, None),
            1 => (0x5A, true, Some(byte == 1)),
            _ => {
                let at = step - 2;
                let slot = usize::from(at / BLOCK);
                if at.is_multiple_of(BLOCK) {
                    self.pad = pad::Transfer::default();
                    self.done = false;
                }
                let reply = match &mut pads[slot] {
                    Some(pad) if !self.done => {
                        // The first byte of a block is the command, which
                        // hosts may leave at zero.
                        let byte = if at.is_multiple_of(BLOCK) && byte == 0 {
                            0x42
                        } else {
                            byte
                        };
                        let (reply, more) = self.pad.exchange(pad, byte);
                        self.done = !more;
                        reply
                    }
                    _ => 0xFF,
                };
                (reply, more, None)
            }
        }
    }
}
