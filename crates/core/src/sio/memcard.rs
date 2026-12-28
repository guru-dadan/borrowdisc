//! Memory card: 128 KB in sectors of 128 bytes.
//!
//! The image is the plain dump that other emulators call `.mcr` or `.mcd`.

const SECTOR: usize = 128;
const SECTORS: usize = 1024;

/// Set until the first write, so that games notice a newly inserted card.
const NOT_WRITTEN_YET: u8 = 0x08;
pub(super) const GOOD: u8 = 0x47;
pub(super) const BAD_CHECKSUM: u8 = 0x4E;
const BAD_SECTOR: u8 = 0xFF;

pub struct MemCard {
    data: Box<[u8]>,
    flag: u8,
    /// Written since the last call of [`MemCard::take_changes`].
    changed: bool,
}

impl MemCard {
    pub const SIZE: usize = SECTOR * SECTORS;

    /// Reads a card image. It must be exactly [`MemCard::SIZE`] bytes.
    pub fn from_image(image: &[u8]) -> Option<Self> {
        (image.len() == Self::SIZE).then(|| Self {
            data: image.into(),
            flag: NOT_WRITTEN_YET,
            changed: false,
        })
    }

    /// An empty card, formatted like a new one.
    pub fn formatted() -> Self {
        let mut data = vec![0u8; Self::SIZE].into_boxed_slice();
        for (number, frame) in data.chunks_mut(SECTOR).take(64).enumerate() {
            match number {
                // The header, and the frame used to test writing.
                0 | 63 => frame[..2].copy_from_slice(b"MC"),
                // Free directory entries with no next block.
                1..=15 => {
                    frame[0] = 0xA0;
                    frame[8..10].fill(0xFF);
                }
                // An empty list of broken sectors.
                16..=35 => {
                    frame[..4].fill(0xFF);
                    frame[8..10].fill(0xFF);
                }
                _ => {
                    frame.fill(0xFF);
                    continue;
                }
            }
            frame[SECTOR - 1] = frame[..SECTOR - 1].iter().fold(0, |sum, byte| sum ^ byte);
        }
        Self {
            data,
            flag: NOT_WRITTEN_YET,
            changed: false,
        }
    }

    pub fn image(&self) -> &[u8] {
        &self.data
    }

    /// Whether the card was written since the last call.
    pub fn take_changes(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }
}

/// The state of one read, write or identify command.
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub(super) struct Transfer {
    /// Bytes exchanged after the address byte.
    step: u16,
    command: u8,
    sector: u16,
    previous: u8,
    checksum: u8,
    #[serde(with = "serde_big_array::BigArray")]
    buffer: [u8; SECTOR],
}

impl Default for Transfer {
    fn default() -> Self {
        Self {
            step: 0,
            command: 0,
            sector: 0,
            previous: 0,
            checksum: 0,
            buffer: [0; SECTOR],
        }
    }
}

impl Transfer {
    /// Returns the reply and whether the card expects another byte.
    pub(super) fn exchange(&mut self, card: &mut MemCard, byte: u8) -> (u8, bool) {
        self.step += 1;
        let previous = std::mem::replace(&mut self.previous, byte);
        match (self.step, self.command) {
            (1, _) => {
                self.command = byte;
                (card.flag, matches!(byte, b'R' | b'W' | b'S'))
            }
            (2, _) => (0x5A, true),
            (3, _) => (0x5D, true),
            (_, b'R') => self.read(card, byte, previous),
            (_, b'W') => self.write(card, byte, previous),
            (step, _) => {
                let reply = [0x5C, 0x5D, 0x04, 0x00, 0x00, 0x80][usize::from(step - 4).min(5)];
                (reply, step < 9)
            }
        }
    }

    fn sector_data<'a>(&self, card: &'a mut MemCard) -> Option<&'a mut [u8]> {
        card.data.chunks_mut(SECTOR).nth(usize::from(self.sector))
    }

    fn address(&mut self, byte: u8) {
        self.sector = self.sector << 8 | u16::from(byte);
        self.checksum ^= byte;
    }

    fn read(&mut self, card: &mut MemCard, byte: u8, previous: u8) -> (u8, bool) {
        let valid = usize::from(self.sector) < SECTORS;
        match self.step {
            4 => {
                self.address(byte);
                (0x00, true)
            }
            5 => {
                self.address(byte);
                (previous, true)
            }
            6 => (0x5C, true),
            7 => (0x5D, true),
            8 => (
                if valid {
                    (self.sector >> 8) as u8
                } else {
                    0xFF
                },
                true,
            ),
            // A bad sector number ends the command here.
            9 => (if valid { self.sector as u8 } else { 0xFF }, valid),
            step @ 10..=137 => {
                let value = self
                    .sector_data(card)
                    .map_or(0xFF, |data| data[usize::from(step - 10)]);
                self.checksum ^= value;
                (value, true)
            }
            138 => (self.checksum, true),
            _ => (GOOD, false),
        }
    }

    fn write(&mut self, card: &mut MemCard, byte: u8, previous: u8) -> (u8, bool) {
        match self.step {
            4 => {
                self.address(byte);
                (0x00, true)
            }
            5 => {
                self.address(byte);
                (previous, true)
            }
            step @ 6..=133 => {
                self.buffer[usize::from(step - 6)] = byte;
                self.checksum ^= byte;
                (previous, true)
            }
            134 => {
                // Zero when the checksum sent matches.
                self.checksum ^= byte;
                (previous, true)
            }
            135 => (0x5C, true),
            136 => (0x5D, true),
            _ => {
                let buffer = self.buffer;
                let end = match self.sector_data(card) {
                    None => BAD_SECTOR,
                    Some(_) if self.checksum != 0 => BAD_CHECKSUM,
                    Some(data) => {
                        data.copy_from_slice(&buffer);
                        card.changed = true;
                        card.flag &= !NOT_WRITTEN_YET;
                        GOOD
                    }
                };
                (end, false)
            }
        }
    }
}
