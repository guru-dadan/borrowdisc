//! Interrupt controller registers, I_STAT and I_MASK.
//!
//! Source: <https://psx-spx.consoledev.net/interrupts/>

pub const VBLANK: u16 = 1 << 0;
pub const GPU: u16 = 1 << 1;
pub const CDROM: u16 = 1 << 2;
pub const DMA: u16 = 1 << 3;
pub const TIMER0: u16 = 1 << 4;
pub const SIO0: u16 = 1 << 7;
pub const SPU: u16 = 1 << 9;
const ALL: u16 = 0x07FF;

#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct Irq {
    pub status: u16,
    pub mask: u16,
}

impl Irq {
    pub fn raise(&mut self, sources: u16) {
        self.status |= sources;
    }

    /// Writing 0 acknowledges a bit, writing 1 leaves it unchanged.
    pub fn acknowledge(&mut self, value: u16) {
        self.status &= value;
    }

    pub fn set_mask(&mut self, value: u16) {
        self.mask = value & ALL;
    }

    pub fn pending(&self) -> bool {
        self.status & self.mask != 0
    }
}
