//! System control coprocessor: status, exceptions and interrupts.
//!
//! Source: <https://psx-spx.consoledev.net/cpuspecifications/>

const SR_IEC: u32 = 1 << 0;
const SR_KUC: u32 = 1 << 1;
const SR_ISC: u32 = 1 << 16;
const SR_BEV: u32 = 1 << 22;
/// SR bits that always read as zero.
const SR_ZERO: u32 = 0x0D80_00C0;

const CAUSE_SOFTWARE: u32 = 0x0300;
const CAUSE_HARDWARE: u32 = 0x0400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exception {
    Interrupt = 0x00,
    AddressLoad = 0x04,
    AddressStore = 0x05,
    BusInstruction = 0x06,
    BusData = 0x07,
    Syscall = 0x08,
    Breakpoint = 0x09,
    Reserved = 0x0A,
    CoprocessorUnusable = 0x0B,
    Overflow = 0x0C,
}

/// Where the faulting instruction was.
#[derive(Clone, Copy, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Location {
    pub pc: u32,
    pub in_delay_slot: bool,
    pub branch_taken: bool,
    pub branch_target: u32,
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct Cop0 {
    /// Breakpoint registers 3, 5, 7, 9 and 11 are stored but have no effect.
    breakpoints: [u32; 16],
    tar: u32,
    pub bad_vaddr: u32,
    pub sr: u32,
    cause: u32,
    pub epc: u32,
}

impl Cop0 {
    pub fn new() -> Self {
        Self {
            sr: SR_BEV,
            ..Self::default()
        }
    }

    pub fn cause(&self, irq_pending: bool) -> u32 {
        // The hardware interrupt bit is not latched.
        self.cause | if irq_pending { CAUSE_HARDWARE } else { 0 }
    }

    pub fn cache_isolated(&self) -> bool {
        self.sr & SR_ISC != 0
    }

    pub fn user_mode(&self) -> bool {
        self.sr & SR_KUC != 0
    }

    /// Whether coprocessor `number` may be used now.
    pub fn usable(&self, number: u32) -> bool {
        self.sr & (1 << (28 + number)) != 0 || (number == 0 && !self.user_mode())
    }

    pub fn interrupt_ready(&self, irq_pending: bool) -> bool {
        self.sr & SR_IEC != 0 && self.cause(irq_pending) & self.sr & 0xFF00 != 0
    }

    /// Reads a register. `None` means the access is a reserved instruction.
    pub fn read(&self, register: usize, irq_pending: bool) -> Option<u32> {
        Some(match register {
            3 | 5 | 7 | 9 | 11 => self.breakpoints[register],
            6 => self.tar,
            8 => self.bad_vaddr,
            12 => self.sr,
            13 => self.cause(irq_pending),
            14 => self.epc,
            15 => 0x0000_0002,
            // Garbage on real hardware.
            16..32 => 0,
            _ => return None,
        })
    }

    pub fn write(&mut self, register: usize, value: u32) {
        match register {
            3 | 5 | 7 | 9 | 11 => self.breakpoints[register] = value,
            12 => self.sr = value & !SR_ZERO,
            13 => self.cause = (self.cause & !CAUSE_SOFTWARE) | (value & CAUSE_SOFTWARE),
            _ => {}
        }
    }

    /// Records an exception and returns the handler address.
    pub fn enter(&mut self, exception: Exception, at: Location, coprocessor: u32) -> u32 {
        // Push the interrupt enable / mode stack.
        self.sr = (self.sr & !0x3F) | ((self.sr << 2) & 0x3F);
        self.cause &= CAUSE_SOFTWARE;
        self.cause |= (exception as u32) << 2 | coprocessor << 28;
        if at.in_delay_slot {
            self.cause |= 1 << 31 | u32::from(at.branch_taken) << 30;
            self.epc = at.pc.wrapping_sub(4);
            if at.branch_taken {
                self.tar = at.branch_target;
            }
        } else {
            self.epc = at.pc;
        }
        if self.sr & SR_BEV != 0 {
            0xBFC0_0180
        } else {
            0x8000_0080
        }
    }

    /// `rfe`: pops the interrupt enable / mode stack.
    pub fn return_from_exception(&mut self) {
        self.sr = (self.sr & !0x0F) | ((self.sr >> 2) & 0x0F);
    }
}
