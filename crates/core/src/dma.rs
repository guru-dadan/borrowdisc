//! DMA controller registers. The transfers themselves are run by the bus.
//!
//! Source: <https://psx-spx.consoledev.net/dmachannels/>

pub const MDEC_IN: usize = 0;
pub const MDEC_OUT: usize = 1;
pub const GPU: usize = 2;
pub const CDROM: usize = 3;
pub const SPU: usize = 4;
pub const OTC: usize = 6;

const CHCR_START: u32 = 1 << 24;
const CHCR_TRIGGER: u32 = 1 << 28;

#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub struct Channel {
    pub madr: u32,
    pub bcr: u32,
    pub chcr: u32,
}

impl Channel {
    /// SyncMode: 0 burst, 1 slice, 2 linked list.
    pub fn sync_mode(self) -> u32 {
        (self.chcr >> 9) & 3
    }

    pub fn from_ram(self) -> bool {
        self.chcr & 1 != 0
    }

    pub fn step(self) -> u32 {
        if self.chcr & 2 != 0 {
            4_u32.wrapping_neg()
        } else {
            4
        }
    }

    /// Words to move in burst and slice modes.
    pub fn words(self) -> u32 {
        let size = |value: u32| if value == 0 { 0x1_0000 } else { value };
        let block = size(self.bcr & 0xFFFF);
        if self.sync_mode() == 1 {
            block.saturating_mul(size(self.bcr >> 16))
        } else {
            block
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Dma {
    pub channels: [Channel; 7],
    dpcr: u32,
    dicr: u32,
}

impl Default for Dma {
    fn default() -> Self {
        Self {
            channels: [Channel::default(); 7],
            dpcr: 0x0765_4321,
            dicr: 0,
        }
    }
}

impl Dma {
    /// Whether a transfer was started on the channel and has not ended.
    pub fn busy(&self, n: usize) -> bool {
        self.channels[n].chcr & CHCR_START != 0
    }

    fn master_flag(&self) -> bool {
        self.dicr & (1 << 15) != 0 || (self.dicr & (1 << 23) != 0 && self.dicr & 0x7F00_0000 != 0)
    }

    /// The first channel that is allowed to run now. `device` says whether the
    /// device on a channel takes or has data.
    pub fn ready(&self, mut device: impl FnMut(usize) -> bool) -> Option<usize> {
        (0..7).find(|&n| {
            let chcr = self.channels[n].chcr;
            let enabled = self.dpcr & (8 << (4 * n)) != 0;
            // The ordering table clear has no device request: it needs the
            // manual trigger.
            enabled && chcr & CHCR_START != 0 && (n != OTC || chcr & CHCR_TRIGGER != 0) && device(n)
        })
    }

    /// Marks a channel done. Returns whether the DMA interrupt must be raised.
    pub fn complete(&mut self, n: usize) -> bool {
        let before = self.master_flag();
        self.channels[n].chcr &= !(CHCR_START | CHCR_TRIGGER);
        if self.dicr & (1 << 23) != 0 && self.dicr & (1 << (16 + n)) != 0 {
            self.dicr |= 1 << (24 + n);
        }
        !before && self.master_flag()
    }

    /// `offset` is relative to 0x1F801080.
    pub fn read(&self, offset: u32) -> u32 {
        let n = (offset >> 4) as usize;
        match (n, offset & 0xC) {
            (0..7, 0x0) => self.channels[n].madr,
            (0..7, 0x4) => self.channels[n].bcr,
            (0..7, 0x8) => self.channels[n].chcr,
            (7, 0x0) => self.dpcr,
            (7, 0x4) => self.dicr | u32::from(self.master_flag()) << 31,
            _ => 0,
        }
    }

    /// Writes the bits selected by `mask` (for byte and halfword accesses).
    /// Returns whether the DMA interrupt must be raised.
    pub fn write(&mut self, offset: u32, value: u32, mask: u32) -> bool {
        let before = self.master_flag();
        let merge = |old: u32| (old & !mask) | (value & mask);
        let n = (offset >> 4) as usize;
        match (n, offset & 0xC) {
            (0..7, 0x0) => self.channels[n].madr = merge(self.channels[n].madr) & 0x00FF_FFFF,
            (0..7, 0x4) => self.channels[n].bcr = merge(self.channels[n].bcr),
            (0..7, 0x8) => {
                let chcr = merge(self.channels[n].chcr);
                // Only a few bits of the ordering table channel are writable.
                self.channels[n].chcr = if n == OTC {
                    (chcr & 0x5100_0000) | 2
                } else {
                    chcr
                };
            }
            (7, 0x0) => self.dpcr = merge(self.dpcr),
            (7, 0x4) => {
                let acknowledged = value & mask & 0x7F00_0000;
                let flags = self.dicr & 0x7F00_0000 & !acknowledged;
                self.dicr = (merge(self.dicr) & 0x00FF_807F) | flags;
            }
            _ => {}
        }
        !before && self.master_flag()
    }
}
