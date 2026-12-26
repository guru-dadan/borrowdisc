//! Physical memory map and I/O dispatch.
//!
//! Source: <https://psx-spx.consoledev.net/memorymap/>

pub const RAM_SIZE: usize = 2 * 1024 * 1024;
pub const BIOS_SIZE: usize = 512 * 1024;
const SCRATCHPAD_SIZE: usize = 1024;
const IO_SIZE: usize = 4 * 1024;

const IO_BASE: u32 = 0x1F80_1000;
const I_STAT: u32 = IO_BASE + 0x070;
const I_MASK: u32 = IO_BASE + 0x074;
const GPUSTAT: u32 = IO_BASE + 0x814;
const CACHE_CONTROL: u32 = 0xFFFE_0130;

/// Access width in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Width {
    Byte = 1,
    Half = 2,
    Word = 4,
}

/// The address is not mapped to anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BusError;

pub struct Bus {
    ram: Box<[u8]>,
    scratchpad: [u8; SCRATCHPAD_SIZE],
    bios: Box<[u8]>,
    /// Placeholder backing store for I/O registers that are not emulated yet:
    /// reads return the last value written.
    io: [u8; IO_SIZE],
    cache_control: u32,
    pub irq_status: u16,
    pub irq_mask: u16,
}

fn read_le(memory: &[u8], offset: usize, width: Width) -> u32 {
    let mut bytes = [0; 4];
    let len = width as usize;
    bytes[..len].copy_from_slice(&memory[offset..offset + len]);
    u32::from_le_bytes(bytes)
}

fn write_le(memory: &mut [u8], offset: usize, width: Width, value: u32) {
    let len = width as usize;
    memory[offset..offset + len].copy_from_slice(&value.to_le_bytes()[..len]);
}

/// Translates a virtual address to a physical one.
fn translate(address: u32) -> Result<u32, BusError> {
    match address >> 29 {
        // KUSEG: only the first 512 MB are mapped.
        0 => Ok(address),
        // KSEG0 and KSEG1.
        4 | 5 => Ok(address & 0x1FFF_FFFF),
        _ => Err(BusError),
    }
}

impl Default for Bus {
    fn default() -> Self {
        Self::new()
    }
}

impl Bus {
    pub fn new() -> Self {
        Self {
            ram: vec![0; RAM_SIZE].into_boxed_slice(),
            scratchpad: [0; SCRATCHPAD_SIZE],
            bios: vec![0; BIOS_SIZE].into_boxed_slice(),
            io: [0; IO_SIZE],
            cache_control: 0,
            irq_status: 0,
            irq_mask: 0,
        }
    }

    /// Copies a BIOS image into ROM. It must be exactly [`BIOS_SIZE`] bytes.
    pub fn load_bios(&mut self, image: &[u8]) -> bool {
        if image.len() != BIOS_SIZE {
            return false;
        }
        self.bios.copy_from_slice(image);
        true
    }

    pub fn irq_pending(&self) -> bool {
        self.irq_status & self.irq_mask != 0
    }

    /// Reads a naturally aligned value.
    pub fn read(&self, address: u32, width: Width) -> Result<u32, BusError> {
        debug_assert_eq!(address % width as u32, 0);
        if address & !3 == CACHE_CONTROL {
            return Ok(self.cache_control);
        }
        let physical = translate(address)?;
        let value = match physical {
            0x0000_0000..0x0080_0000 => read_le(&self.ram, physical as usize % RAM_SIZE, width),
            // Nothing is plugged into the expansion ports.
            // UNVERIFIED: open bus reads as all ones (not stated by psx-spx).
            0x1F00_0000..0x1F80_0000 | 0x1F80_2000..0x1F80_4000 => u32::MAX,
            0x1F80_0000..0x1F80_0400 if address >> 29 != 5 => {
                read_le(&self.scratchpad, (physical - 0x1F80_0000) as usize, width)
            }
            IO_BASE..0x1F80_2000 => self.read_io(physical, width),
            0x1FC0_0000..0x1FC8_0000 => {
                read_le(&self.bios, (physical - 0x1FC0_0000) as usize, width)
            }
            _ => return Err(BusError),
        };
        Ok(value & (u32::MAX >> (32 - 8 * width as u32)))
    }

    /// Writes a naturally aligned value. `value` is the full source register;
    /// only the low `width` bytes reach memory.
    pub fn write(&mut self, address: u32, width: Width, value: u32) -> Result<(), BusError> {
        debug_assert_eq!(address % width as u32, 0);
        if address & !3 == CACHE_CONTROL {
            self.cache_control = value;
            return Ok(());
        }
        let physical = translate(address)?;
        match physical {
            0x0000_0000..0x0080_0000 => {
                write_le(&mut self.ram, physical as usize % RAM_SIZE, width, value);
            }
            0x1F00_0000..0x1F80_0000 | 0x1F80_2000..0x1F80_4000 => {}
            0x1F80_0000..0x1F80_0400 if address >> 29 != 5 => {
                let offset = (physical - 0x1F80_0000) as usize;
                write_le(&mut self.scratchpad, offset, width, value);
            }
            IO_BASE..0x1F80_2000 => self.write_io(physical, width, value),
            // ROM ignores writes.
            0x1FC0_0000..0x1FC8_0000 => {}
            _ => return Err(BusError),
        }
        Ok(())
    }

    fn read_io(&self, physical: u32, width: Width) -> u32 {
        let shift = 8 * (physical & 3);
        match physical & !3 {
            I_STAT => u32::from(self.irq_status) >> shift,
            I_MASK => u32::from(self.irq_mask) >> shift,
            // UNVERIFIED: stub reporting "ready" until the GPU exists (Phase 2).
            GPUSTAT => 0x1C00_0000 >> shift,
            _ => read_le(&self.io, (physical - IO_BASE) as usize, width),
        }
    }

    fn write_io(&mut self, physical: u32, width: Width, value: u32) {
        match physical {
            // Writing 0 acknowledges a bit, writing 1 leaves it unchanged.
            I_STAT => self.irq_status &= value as u16,
            I_MASK => self.irq_mask = value as u16 & 0x07FF,
            _ => write_le(&mut self.io, (physical - IO_BASE) as usize, width, value),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ram_is_mirrored_across_segments() {
        let mut bus = Bus::new();
        bus.write(0x0000_0100, Width::Word, 0x1234_5678).unwrap();
        for address in [0x8000_0100, 0xA000_0100, 0x0020_0100, 0x8060_0100] {
            assert_eq!(bus.read(address, Width::Word), Ok(0x1234_5678));
        }
        assert_eq!(bus.read(0x8000_0102, Width::Half), Ok(0x1234));
    }

    #[test]
    fn scratchpad_is_not_visible_in_kseg1() {
        let mut bus = Bus::new();
        bus.write(0x9F80_0000, Width::Byte, 0xAB).unwrap();
        assert_eq!(bus.read(0x1F80_0000, Width::Byte), Ok(0xAB));
        assert_eq!(bus.read(0xBF80_0000, Width::Byte), Err(BusError));
    }

    #[test]
    fn unmapped_addresses_fail() {
        let bus = Bus::new();
        for address in [0x1000_0000, 0x2000_0000, 0xC000_0000] {
            assert_eq!(bus.read(address, Width::Word), Err(BusError));
        }
    }

    #[test]
    fn writing_zero_acknowledges_an_interrupt() {
        let mut bus = Bus::new();
        bus.irq_status = 0b101;
        bus.write(I_STAT, Width::Word, !0b001).unwrap();
        assert_eq!(bus.irq_status, 0b100);
    }
}
