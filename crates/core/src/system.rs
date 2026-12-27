//! The whole machine: CPU, bus and the hooks around them.

use crate::bus::{Bus, Width};
use crate::cpu::{Cpu, Unimplemented};
use crate::exe::Exe;

/// UNVERIFIED (common emulator convention): the BIOS jumps here to start its
/// shell, after the kernel has been set up.
const SHELL_ENTRY: u32 = 0x8003_0000;

/// Where programs started without a BIOS get their stack.
const DEFAULT_STACK: u32 = 0x801F_FF00;

const JR_RA: u32 = 0x03E0_0008;

/// UNVERIFIED approximation: the average cost of an instruction, standing in for
/// memory wait states until timing is emulated.
const CYCLES_PER_INSTRUCTION: u32 = 2;

#[derive(Debug, PartialEq, Eq)]
pub enum LoadError {
    /// A BIOS image must be exactly 512 KB.
    BiosSize,
    /// The program does not fit in memory.
    OutOfRange,
}

pub struct System {
    pub cpu: Cpu,
    pub bus: Bus,
    /// Return from the BIOS shell at once, so that the kernel boots the disc
    /// without the intro. The intro needs the GTE.
    pub skip_intro: bool,
    /// Text printed through the BIOS `putchar` and `puts` calls.
    tty: Vec<u8>,
}

impl System {
    /// Boots the given BIOS image from the reset vector.
    pub fn with_bios(image: &[u8]) -> Result<Self, LoadError> {
        let mut bus = Bus::new();
        if !bus.load_bios(image) {
            return Err(LoadError::BiosSize);
        }
        Ok(Self {
            cpu: Cpu::new(),
            bus,
            skip_intro: false,
            tty: Vec::new(),
        })
    }

    /// A machine with no BIOS, for running self-contained programs. The BIOS
    /// call vectors just return, so only the TTY calls do anything.
    pub fn without_bios() -> Self {
        let mut bus = Bus::new();
        for vector in [0xA0, 0xB0, 0xC0] {
            // The word after `jr ra` is zero, which is a `nop`.
            bus.write(vector, Width::Word, JR_RA)
                .expect("the vectors are in RAM");
        }
        let mut cpu = Cpu::new();
        cpu.set_reg(29, DEFAULT_STACK);
        Self {
            cpu,
            bus,
            skip_intro: false,
            tty: Vec::new(),
        }
    }

    /// Whether the BIOS has finished setting up and a program can be loaded.
    pub fn at_shell_entry(&self) -> bool {
        self.cpu.pc() == SHELL_ENTRY
    }

    /// Copies a program into RAM and points the CPU at it.
    pub fn load_exe(&mut self, exe: &Exe) -> Result<(), LoadError> {
        for (offset, &byte) in exe.data.iter().enumerate() {
            self.poke(exe.load_address.wrapping_add(offset as u32), byte)?;
        }
        for offset in 0..exe.bss_size {
            self.poke(exe.bss_address.wrapping_add(offset), 0)?;
        }
        self.cpu.set_reg(28, exe.gp);
        if let Some(sp) = exe.sp {
            self.cpu.set_reg(29, sp);
            self.cpu.set_reg(30, sp);
        }
        self.cpu.jump_to(exe.pc);
        Ok(())
    }

    fn poke(&mut self, address: u32, byte: u8) -> Result<(), LoadError> {
        self.bus
            .write(address, Width::Byte, u32::from(byte))
            .map_err(|_| LoadError::OutOfRange)
    }

    /// Executes one instruction.
    pub fn step(&mut self) -> Result<(), Unimplemented> {
        if self.skip_intro && self.at_shell_entry() {
            self.cpu.jump_to(self.cpu.reg(31));
        }
        self.watch_tty();
        self.cpu.step(&mut self.bus)?;
        self.bus.tick(CYCLES_PER_INSTRUCTION);
        Ok(())
    }

    /// Runs until the next VBlank.
    pub fn run_frame(&mut self) -> Result<(), Unimplemented> {
        let frame = self.bus.gpu.frames();
        while self.bus.gpu.frames() == frame {
            self.step()?;
        }
        Ok(())
    }

    /// Returns and clears the text printed so far.
    pub fn take_tty(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.tty)
    }

    /// Watches for the BIOS calls that print. The function number is in r9 and
    /// the first argument in r4.
    fn watch_tty(&mut self) {
        let function = self.cpu.reg(9);
        let argument = self.cpu.reg(4);
        match (self.cpu.pc() & 0x1FFF_FFFF, function) {
            (0xA0, 0x3C) | (0xB0, 0x3D) => self.tty.push(argument as u8),
            // UNVERIFIED: assumes the BIOS `puts` does not call `putchar`
            // through these vectors, which would print the text twice.
            (0xA0, 0x3E) | (0xB0, 0x3F) => self.puts(argument),
            _ => {}
        }
    }

    fn puts(&mut self, address: u32) {
        if address == 0 {
            self.tty.extend_from_slice(b"<NULL>");
            return;
        }
        // Bounded so that a missing terminator cannot hang the emulator.
        for offset in 0..4096 {
            match self.bus.read(address.wrapping_add(offset), Width::Byte) {
                Ok(0) | Err(_) => break,
                Ok(byte) => self.tty.push(byte as u8),
            }
        }
    }
}
