//! What the debugging tools look at. Nothing here changes the console: reading
//! a register this way does not acknowledge or clear anything.

use crate::system::System;

/// The registers of one part of the console.
pub struct Group {
    pub name: &'static str,
    pub registers: Vec<(String, u32)>,
}

/// A memory the CPU can address, and where it sees it.
pub struct Region {
    pub name: &'static str,
    pub base: u32,
}

pub const REGIONS: [Region; 3] = [
    Region {
        name: "RAM",
        base: 0x8000_0000,
    },
    Region {
        name: "Scratchpad",
        base: 0x1F80_0000,
    },
    Region {
        name: "BIOS",
        base: 0xBFC0_0000,
    },
];

pub const CPU_NAMES: [&str; 32] = [
    "zero", "at", "v0", "v1", "a0", "a1", "a2", "a3", "t0", "t1", "t2", "t3", "t4", "t5", "t6",
    "t7", "s0", "s1", "s2", "s3", "s4", "s5", "s6", "s7", "t8", "t9", "k0", "k1", "gp", "sp", "fp",
    "ra",
];

fn group<N: Into<String>>(name: &'static str, registers: Vec<(N, u32)>) -> Group {
    let registers = registers
        .into_iter()
        .map(|(name, value)| (name.into(), value))
        .collect();
    Group { name, registers }
}

impl System {
    /// Keeps the commands of the GPU and the CD-ROM in their logs, or stops.
    pub fn set_tracing(&mut self, on: bool) {
        self.bus.gpu.trace.set(on);
        self.bus.cdrom.trace.set(on);
    }

    /// A byte of RAM, the scratchpad or the BIOS. Hardware registers are not
    /// read, as reading some of them changes them.
    pub fn peek(&self, address: u32) -> Option<u8> {
        let physical = address & 0x1FFF_FFFF;
        match physical {
            0..0x0080_0000 => self.bus.ram().get(physical as usize % 0x0020_0000),
            0x1F80_0000..0x1F80_0400 => self.bus.scratchpad.get(physical as usize & 0x3FF),
            0x1FC0_0000..0x1FC8_0000 => self.bus.bios.get(physical as usize & 0x7_FFFF),
            _ => None,
        }
        .copied()
    }

    /// The word at an aligned address, as [`peek`](Self::peek) reads it.
    pub fn peek_word(&self, address: u32) -> Option<u32> {
        let mut bytes = [0; 4];
        for (n, byte) in bytes.iter_mut().enumerate() {
            *byte = self.peek(address.wrapping_add(n as u32))?;
        }
        Some(u32::from_le_bytes(bytes))
    }

    /// Changes a byte of RAM or the scratchpad. Returns whether it could.
    pub fn poke_memory(&mut self, address: u32, value: u8) -> bool {
        let physical = address & 0x1FFF_FFFF;
        let writable = matches!(physical, 0..0x0080_0000 | 0x1F80_0000..0x1F80_0400);
        writable
            && self
                .bus
                .write(address, crate::bus::Width::Byte, u32::from(value))
                .is_ok()
    }

    /// The bytes of the region at this place in [`REGIONS`].
    pub fn region(&self, index: usize) -> &[u8] {
        match index {
            0 => self.bus.ram(),
            1 => &self.bus.scratchpad,
            _ => &self.bus.bios,
        }
    }

    pub fn registers(&self) -> Vec<Group> {
        let cpu = &self.cpu;
        let mut main = vec![("pc", cpu.pc()), ("hi", cpu.hi), ("lo", cpu.lo)];
        main.extend((0..32).map(|n| (CPU_NAMES[n], cpu.reg(n))));
        let bus = &self.bus;
        let cop0 = &cpu.cop0;
        let system = vec![
            ("SR", cop0.sr),
            ("CAUSE", cop0.cause(bus.irq_pending())),
            ("EPC", cop0.epc),
            ("BadVaddr", cop0.bad_vaddr),
            ("I_STAT", u32::from(bus.irq.status)),
            ("I_MASK", u32::from(bus.irq.mask)),
        ];
        let mut dma: Vec<(String, u32)> = Vec::new();
        for (n, channel) in bus.dma.channels.iter().enumerate() {
            dma.push((format!("D{n}_MADR"), channel.madr));
            dma.push((format!("D{n}_BCR"), channel.bcr));
            dma.push((format!("D{n}_CHCR"), channel.chcr));
        }
        dma.push(("DPCR".into(), bus.dma.read(0x70)));
        dma.push(("DICR".into(), bus.dma.read(0x74)));
        let mut timers: Vec<(String, u32)> = Vec::new();
        for n in 0..3 {
            let [counter, mode, target] = bus.timers.peek(n);
            timers.push((format!("T{n}_COUNT"), counter));
            timers.push((format!("T{n}_MODE"), mode));
            timers.push((format!("T{n}_TARGET"), target));
        }
        let spu = [
            ("SPUCNT", 0x1AA),
            ("SPUSTAT", 0x1AE),
            ("MainVol L", 0x180),
            ("MainVol R", 0x182),
            ("CD Vol L", 0x1B0),
            ("CD Vol R", 0x1B2),
            ("Xfer addr", 0x1A6),
        ]
        .map(|(name, offset)| (name, u32::from(bus.spu.read(offset))))
        .to_vec();
        let mut video = vec![("GPUSTAT", bus.gpu.status())];
        video.push(("frames", bus.gpu.frames() as u32));
        vec![
            group("CPU", main),
            group("System", system),
            group("DMA", dma),
            group("Timers", timers),
            group("GPU", video),
            group("CD-ROM", bus.cdrom.peek().to_vec()),
            group("SPU", spu),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looking_changes_nothing() {
        let system = System::without_bios();
        let before = system.save_state();
        let groups = system.registers();
        assert_eq!(groups[0].registers[0], ("pc".into(), system.cpu.pc()));
        assert_eq!(system.region(0).len(), 2 * 1024 * 1024);
        assert_eq!(system.region(1).len(), 1024);
        assert_eq!(system.region(2).len(), 512 * 1024);
        assert_eq!(system.save_state(), before);
    }
}
