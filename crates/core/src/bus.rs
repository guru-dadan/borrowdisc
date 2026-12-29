//! Physical memory map and I/O dispatch.
//!
//! Source: <https://psx-spx.consoledev.net/memorymap/>

use crate::cdrom::Cdrom;
use crate::dma::{self, Dma};
use crate::gpu::Gpu;
use crate::irq::{self, Irq};
use crate::mdec::Mdec;
use crate::sio::Sio;
use crate::spu::Spu;
use crate::timers::Timers;

pub const RAM_SIZE: usize = 2 * 1024 * 1024;
pub const BIOS_SIZE: usize = 512 * 1024;
const SCRATCHPAD_SIZE: usize = 1024;
const IO_SIZE: usize = 4 * 1024;

const IO_BASE: u32 = 0x1F80_1000;
const I_STAT: u32 = IO_BASE + 0x070;
const I_MASK: u32 = IO_BASE + 0x074;
const SIO_START: u32 = IO_BASE + 0x040;
const SIO_END: u32 = IO_BASE + 0x050;
const DMA_START: u32 = IO_BASE + 0x080;
const DMA_END: u32 = IO_BASE + 0x100;
const TIMER_START: u32 = IO_BASE + 0x100;
const TIMER_END: u32 = IO_BASE + 0x130;
const GP0: u32 = IO_BASE + 0x810;
const GP1: u32 = IO_BASE + 0x814;
const CDROM_START: u32 = IO_BASE + 0x800;
const CDROM_END: u32 = IO_BASE + 0x804;
const MDEC_START: u32 = IO_BASE + 0x820;
const MDEC_END: u32 = IO_BASE + 0x828;
const SPU_START: u32 = IO_BASE + 0xC00;
const SPU_END: u32 = IO_BASE + 0x1000;
const CACHE_CONTROL: u32 = 0xFFFE_0130;

/// What a word of a sliced sound transfer takes.
// UNVERIFIED: psx-spx gives 4 cycles but calls the figure unknown. The bounds
// of ps1-tests `spu/memory-transfer`, which passes on a console, ask for 6.4
// to 68 cycles.
const SPU_CYCLES_PER_WORD: u32 = 16;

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

/// Main, video and sound memory.
pub(crate) type Memories = (Box<[u8]>, Box<[u16]>, Box<[u8]>);

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Bus {
    ram: Box<[u8]>,
    #[serde(with = "serde_big_array::BigArray")]
    pub(crate) scratchpad: [u8; SCRATCHPAD_SIZE],
    #[serde(skip)]
    pub(crate) bios: Box<[u8]>,
    /// Placeholder backing store for I/O registers that are not emulated yet:
    /// reads return the last value written.
    #[serde(with = "serde_big_array::BigArray")]
    io: [u8; IO_SIZE],
    cache_control: u32,
    pub irq: Irq,
    pub gpu: Gpu,
    pub cdrom: Cdrom,
    pub sio: Sio,
    pub spu: Spu,
    pub mdec: Mdec,
    pub(crate) timers: Timers,
    pub(crate) dma: Dma,
    /// CPU cycles until the sound transfer under way ends, or zero.
    spu_dma_left: u32,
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
    /// Takes over what a save state leaves out: the BIOS, the disc and the
    /// memory cards.
    pub(crate) fn keep_media(&mut self, from: &mut Bus) {
        self.bios = std::mem::take(&mut from.bios);
        self.cdrom.take_disc(&mut from.cdrom);
        self.sio.cards = std::mem::take(&mut from.sio.cards);
    }

    /// Whether the memories of a loaded state are as large as the machine's.
    pub(crate) fn memory_has_its_size(&self) -> bool {
        self.ram.len() == RAM_SIZE && self.gpu.has_its_memory() && self.spu.has_its_memory()
    }

    /// Takes the main, video and sound memory out, leaving none.
    pub(crate) fn take_memories(&mut self) -> Memories {
        (
            std::mem::take(&mut self.ram),
            self.gpu.swap_memory(Box::default()),
            self.spu.swap_memory(Box::default()),
        )
    }

    pub(crate) fn put_memories(&mut self, (ram, vram, sound): Memories) {
        self.ram = ram;
        self.gpu.swap_memory(vram);
        self.spu.swap_memory(sound);
    }

    /// The main memory, for tools that only look at it.
    pub fn ram(&self) -> &[u8] {
        &self.ram
    }

    pub fn new() -> Self {
        Self {
            ram: vec![0; RAM_SIZE].into_boxed_slice(),
            scratchpad: [0; SCRATCHPAD_SIZE],
            bios: vec![0; BIOS_SIZE].into_boxed_slice(),
            io: [0; IO_SIZE],
            cache_control: 0,
            irq: Irq::default(),
            gpu: Gpu::default(),
            cdrom: Cdrom::default(),
            sio: Sio::default(),
            spu: Spu::default(),
            mdec: Mdec::default(),
            timers: Timers::default(),
            dma: Dma::default(),
            spu_dma_left: 0,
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
        self.irq.pending()
    }

    /// Advances the hardware by `cycles` CPU cycles.
    pub fn tick(&mut self, cycles: u32) {
        let video = self.gpu.tick(cycles, &mut self.irq);
        if video.vblank_started {
            self.gpu.trace.frame = self.gpu.frames();
            self.cdrom.trace.frame = self.gpu.frames();
        }
        self.timers.tick(cycles, video, &mut self.irq);
        self.cdrom.tick(cycles, &mut self.irq);
        self.sio.tick(cycles, &mut self.irq);
        self.spu.tick(cycles, &mut self.irq, &mut self.cdrom.audio);
        if self.spu_dma_left != 0 {
            self.spu_dma_left = self.spu_dma_left.saturating_sub(cycles);
            if self.spu_dma_left == 0 {
                if self.dma.complete(dma::SPU) {
                    self.irq.raise(irq::DMA);
                }
                self.run_dma();
            }
        }
    }

    /// Reads a naturally aligned value.
    pub fn read(&mut self, address: u32, width: Width) -> Result<u32, BusError> {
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

    fn read_io(&mut self, physical: u32, width: Width) -> u32 {
        if (CDROM_START..CDROM_END).contains(&physical) {
            return self.read_cdrom(physical - CDROM_START, width);
        }
        if (SIO_START..SIO_END).contains(&physical) {
            // Status is one 32-bit register; the others are bytes and halves.
            let offset = physical - SIO_START;
            return match offset & !3 {
                0x4 => self.sio.read(0x4) >> (8 * (offset & 3)),
                0x8 if width == Width::Word => self.sio.read(0x8) | self.sio.read(0xA) << 16,
                0xC if width == Width::Word => self.sio.read(0xE) << 16,
                _ => self.sio.read(offset),
            };
        }
        if (SPU_START..SPU_END).contains(&physical) {
            let offset = physical - SPU_START;
            let low = u32::from(self.spu.read(offset)) >> (8 * (offset & 1));
            return match width {
                Width::Word => low | u32::from(self.spu.read(offset + 2)) << 16,
                _ => low,
            };
        }
        if (MDEC_START..MDEC_END).contains(&physical) {
            let offset = physical - MDEC_START;
            let value = self.mdec.read(offset & !3) >> (8 * (offset & 3));
            // Reading may have made room for more.
            self.run_dma();
            return value;
        }
        let shift = 8 * (physical & 3);
        match physical & !3 {
            I_STAT => u32::from(self.irq.status) >> shift,
            I_MASK => u32::from(self.irq.mask) >> shift,
            DMA_START..DMA_END => self.dma.read((physical & !3) - DMA_START) >> shift,
            TIMER_START..TIMER_END => self.timers.read((physical & !3) - TIMER_START) >> shift,
            GP0 => self.gpu.read() >> shift,
            GP1 => self.gpu.status() >> shift,
            _ => read_le(&self.io, (physical - IO_BASE) as usize, width),
        }
    }

    /// The drive has byte registers. A wider read of the data port takes several
    /// bytes from the FIFO.
    fn read_cdrom(&mut self, port: u32, width: Width) -> u32 {
        (0..width as u32).fold(0, |value, index| {
            let port = if port == 2 { 2 } else { port + index };
            value | u32::from(self.cdrom.read(port)) << (8 * index)
        })
    }

    fn write_io(&mut self, physical: u32, width: Width, value: u32) {
        if (CDROM_START..CDROM_END).contains(&physical) {
            let port = physical - CDROM_START;
            self.cdrom.write(port, value as u8, &mut self.irq);
            return;
        }
        if (SIO_START..SIO_END).contains(&physical) {
            let offset = physical - SIO_START;
            self.sio.write(offset, value as u16);
            if offset == 0x8 && width == Width::Word {
                self.sio.write(0xA, (value >> 16) as u16);
            }
            return;
        }
        if (SPU_START..SPU_END).contains(&physical) {
            // The bus is 16 bits wide: a byte written to an odd address is
            // lost, one written to an even address counts as a halfword.
            let offset = physical - SPU_START;
            if offset & 1 == 0 {
                self.spu.write(offset, value as u16, &mut self.irq);
                if width == Width::Word {
                    self.spu
                        .write(offset + 2, (value >> 16) as u16, &mut self.irq);
                }
            }
            return;
        }
        if (MDEC_START..MDEC_END).contains(&physical) {
            self.mdec.write((physical - MDEC_START) & !3, value);
            self.run_dma();
            return;
        }
        let shift = 8 * (physical & 3);
        match physical & !3 {
            I_STAT if shift == 0 => self.irq.acknowledge(value as u16),
            I_MASK if shift == 0 => self.irq.set_mask(value as u16),
            DMA_START..DMA_END => {
                let mask = (u32::MAX >> (32 - 8 * width as u32)) << shift;
                let offset = (physical & !3) - DMA_START;
                if self.dma.write(offset, value << shift, mask) {
                    self.irq.raise(irq::DMA);
                }
                // The program may have stopped the sound transfer.
                if !self.dma.busy(dma::SPU) {
                    self.spu_dma_left = 0;
                }
                self.run_dma();
            }
            TIMER_START..TIMER_END if shift == 0 => {
                self.timers.write(physical - TIMER_START, value);
            }
            GP0 => self.gpu.gp0(value),
            GP1 => self.gpu.gp1(value),
            _ => write_le(&mut self.io, (physical - IO_BASE) as usize, width, value),
        }
    }

    /// Runs every DMA channel that was started. Transfers finish instantly.
    fn run_dma(&mut self) {
        while let Some(n) = self.dma.ready(|n| match n {
            dma::MDEC_OUT => self.mdec.output_requested(),
            dma::SPU => self.spu_dma_left == 0,
            _ => true,
        }) {
            match n {
                dma::MDEC_IN => self.dma_mdec_in(),
                // Waits for more data if the decoder runs dry.
                dma::MDEC_OUT if !self.dma_mdec_out() => continue,
                dma::MDEC_OUT => {}
                dma::GPU => self.dma_gpu(),
                dma::CDROM => self.dma_cdrom(),
                dma::SPU => {
                    self.dma_spu();
                    // In slices the CPU runs between the blocks, so the
                    // transfer takes time; a burst stops the CPU instead.
                    let channel = self.dma.channels[dma::SPU];
                    if channel.sync_mode() == 1 {
                        self.spu_dma_left = channel.words().saturating_mul(SPU_CYCLES_PER_WORD);
                        continue;
                    }
                }
                dma::OTC => self.dma_ordering_table(),
                // The other devices are not emulated: the data is dropped.
                _ => {}
            }
            if self.dma.complete(n) {
                self.irq.raise(irq::DMA);
            }
        }
    }

    fn ram_word(&self, address: u32) -> u32 {
        read_le(&self.ram, address as usize & (RAM_SIZE - 4), Width::Word)
    }

    fn set_ram_word(&mut self, address: u32, value: u32) {
        let offset = address as usize & (RAM_SIZE - 4);
        write_le(&mut self.ram, offset, Width::Word, value);
    }

    fn dma_gpu(&mut self) {
        let channel = self.dma.channels[dma::GPU];
        let mut address = channel.madr;
        if channel.sync_mode() == 2 {
            // Each node: next address in bits 0-23, word count above.
            // A list can loop back on itself. A console would draw it until
            // the program stepped in, which an instant transfer cannot wait
            // for, so it ends once a node repeats (found with Brent's method).
            // UNVERIFIED: seen in Metal Slug X; no hardware test covers it.
            let (mut mark, mut since, mut span) = (address, 0_u32, 1_u32);
            loop {
                let header = self.ram_word(address);
                for index in 0..header >> 24 {
                    let word = self.ram_word(address.wrapping_add(4 + 4 * index));
                    self.gpu.gp0(word);
                }
                address = header & 0x00FF_FFFF;
                // The end marker is FFFFFFh.
                if address & 0x0080_0000 != 0 || address == mark {
                    break;
                }
                since += 1;
                if since == span {
                    (mark, since, span) = (address, 0, span.saturating_mul(2));
                }
            }
        } else {
            for _ in 0..channel.words() {
                if channel.from_ram() {
                    let word = self.ram_word(address);
                    self.gpu.gp0(word);
                } else {
                    let word = self.gpu.read();
                    self.set_ram_word(address, word);
                }
                address = address.wrapping_add(channel.step());
            }
        }
        if channel.sync_mode() != 0 {
            self.dma.channels[dma::GPU].madr = address & 0x00FF_FFFF;
        }
    }

    fn dma_cdrom(&mut self) {
        let channel = self.dma.channels[dma::CDROM];
        let mut address = channel.madr;
        for _ in 0..channel.words() {
            let word = std::array::from_fn(|_| self.cdrom.read_data());
            self.set_ram_word(address, u32::from_le_bytes(word));
            address = address.wrapping_add(channel.step());
        }
    }

    fn dma_mdec_in(&mut self) {
        let channel = self.dma.channels[dma::MDEC_IN];
        let mut address = channel.madr;
        for _ in 0..channel.words() {
            let word = self.ram_word(address);
            self.mdec.write_data(word);
            address = address.wrapping_add(channel.step());
        }
        if channel.sync_mode() != 0 {
            self.dma.channels[dma::MDEC_IN].madr = address & 0x00FF_FFFF;
        }
    }

    /// Moves as many blocks as the decoder can fill. Returns whether the
    /// transfer is complete.
    fn dma_mdec_out(&mut self) -> bool {
        let channel = self.dma.channels[dma::MDEC_OUT];
        let mut address = channel.madr;
        let sliced = channel.sync_mode() == 1;
        // A block count of zero stands for 65536.
        let (size, mut blocks) = if sliced {
            let count = match channel.bcr >> 16 {
                0 => 0x1_0000,
                count => count,
            };
            (channel.words() / count, count)
        } else {
            (channel.words(), 1)
        };
        while blocks > 0 && self.mdec.has_output() {
            for _ in 0..size {
                let word = self.mdec.dma_read();
                self.set_ram_word(address, word);
                address = address.wrapping_add(channel.step());
            }
            blocks -= 1;
        }
        if sliced {
            let channel = &mut self.dma.channels[dma::MDEC_OUT];
            channel.madr = address & 0x00FF_FFFF;
            channel.bcr = (channel.bcr & 0xFFFF) | blocks << 16;
        }
        blocks == 0
    }

    fn dma_spu(&mut self) {
        let channel = self.dma.channels[dma::SPU];
        let mut address = channel.madr;
        for _ in 0..channel.words() {
            if channel.from_ram() {
                let word = self.ram_word(address);
                self.spu.dma_write(word, &mut self.irq);
            } else {
                let word = self.spu.dma_read(&mut self.irq);
                self.set_ram_word(address, word);
            }
            address = address.wrapping_add(channel.step());
        }
        if channel.sync_mode() != 0 {
            self.dma.channels[dma::SPU].madr = address & 0x00FF_FFFF;
        }
    }

    /// Builds an empty ordering table, from the end towards lower addresses.
    fn dma_ordering_table(&mut self) {
        let channel = self.dma.channels[dma::OTC];
        let words = channel.words();
        let mut address = channel.madr;
        for index in 0..words {
            let next = address.wrapping_sub(4);
            let value = if index + 1 == words {
                0x00FF_FFFF
            } else {
                next & 0x00FF_FFFF
            };
            self.set_ram_word(address, value);
            address = next;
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
        let mut bus = Bus::new();
        for address in [0x1000_0000, 0x2000_0000, 0xC000_0000] {
            assert_eq!(bus.read(address, Width::Word), Err(BusError));
        }
    }

    #[test]
    fn writing_zero_acknowledges_an_interrupt() {
        let mut bus = Bus::new();
        bus.irq.status = 0b101;
        bus.write(I_STAT, Width::Word, !0b001).unwrap();
        assert_eq!(bus.irq.status, 0b100);
    }

    #[test]
    fn a_looping_gpu_list_ends() {
        let mut bus = Bus::new();
        // Three empty nodes, the last pointing back to the second.
        for (address, next) in [(0x100, 0x200), (0x200, 0x300), (0x300, 0x200)] {
            bus.set_ram_word(address, next);
        }
        bus.write(IO_BASE + 0x0F0, Width::Word, 0x0000_0800)
            .unwrap();
        bus.write(IO_BASE + 0x0A0, Width::Word, 0x100).unwrap();
        bus.write(IO_BASE + 0x0A8, Width::Word, 0x0100_0401)
            .unwrap();
        // The channel is no longer busy.
        assert_eq!(bus.read(IO_BASE + 0x0A8, Width::Word), Ok(0x401));
    }

    #[test]
    fn a_sliced_sound_transfer_ends_later() {
        let mut bus = Bus::new();
        bus.write(IO_BASE + 0x0F0, Width::Word, 0x0008_0000)
            .unwrap();
        bus.write(IO_BASE + 0x0F4, Width::Word, 1 << 23 | 1 << 20)
            .unwrap();
        // Two blocks of four words, from RAM.
        bus.write(IO_BASE + 0x0C4, Width::Word, 2 << 16 | 4)
            .unwrap();
        bus.write(IO_BASE + 0x0C8, Width::Word, 0x0100_0201)
            .unwrap();
        bus.tick(8 * SPU_CYCLES_PER_WORD - 1);
        assert_eq!(bus.read(IO_BASE + 0x0C8, Width::Word), Ok(0x0100_0201));
        assert_eq!(bus.irq.status & irq::DMA, 0);
        bus.tick(1);
        assert_eq!(bus.read(IO_BASE + 0x0C8, Width::Word), Ok(0x0000_0201));
        assert_eq!(bus.irq.status & irq::DMA, irq::DMA);
    }

    #[test]
    fn dma_builds_an_ordering_table_and_raises_its_interrupt() {
        let mut bus = Bus::new();
        let dicr = IO_BASE + 0x0F4;
        bus.write(IO_BASE + 0x0F0, Width::Word, 0x0800_0000)
            .unwrap();
        bus.write(dicr, Width::Word, 1 << 23 | 1 << 22).unwrap();
        bus.write(IO_BASE + 0x0E0, Width::Word, 0x100C).unwrap();
        bus.write(IO_BASE + 0x0E4, Width::Word, 4).unwrap();
        bus.write(IO_BASE + 0x0E8, Width::Word, 0x1100_0002)
            .unwrap();
        let table: Vec<_> = (0..4).map(|n| bus.ram_word(0x1000 + 4 * n)).collect();
        assert_eq!(table, [0x00FF_FFFF, 0x1000, 0x1004, 0x1008]);
        assert_eq!(bus.irq.status, irq::DMA);
        assert_eq!(bus.read(IO_BASE + 0x0E8, Width::Word), Ok(2));
        // Writing 1 to the flag clears it.
        bus.write(dicr, Width::Word, 1 << 30 | 1 << 23).unwrap();
        assert_eq!(bus.read(dicr, Width::Word), Ok(1 << 23));
    }
}
