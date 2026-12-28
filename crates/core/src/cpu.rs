//! MIPS R3000A interpreter.
//!
//! Source: <https://psx-spx.consoledev.net/cpuspecifications/>
//!
//! Instruction caching and multiply/divide timing are not emulated.

use crate::bus::{Bus, Width};
use crate::cop0::{Cop0, Exception, Location};
use crate::gte::Gte;

#[derive(Clone, Copy)]
struct Instruction(u32);

impl Instruction {
    fn op(self) -> u32 {
        self.0 >> 26
    }
    fn rs(self) -> usize {
        (self.0 >> 21) as usize & 0x1F
    }
    fn rt(self) -> usize {
        (self.0 >> 16) as usize & 0x1F
    }
    fn rd(self) -> usize {
        (self.0 >> 11) as usize & 0x1F
    }
    fn shift(self) -> u32 {
        (self.0 >> 6) & 0x1F
    }
    fn funct(self) -> u32 {
        self.0 & 0x3F
    }
    fn imm(self) -> u32 {
        self.0 & 0xFFFF
    }
    fn signed_imm(self) -> u32 {
        self.0 as i16 as u32
    }
    fn target(self) -> u32 {
        self.0 & 0x03FF_FFFF
    }
}

/// A raised exception, with the coprocessor number for `CoprocessorUnusable`.
#[derive(Clone, Copy)]
struct Fault(Exception, u32);

impl From<Exception> for Fault {
    fn from(exception: Exception) -> Self {
        Self(exception, 0)
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Cpu {
    regs: [u32; 32],
    pub hi: u32,
    pub lo: u32,
    /// Address of the next instruction to execute.
    pc: u32,
    next_pc: u32,
    pub cop0: Cop0,
    pub gte: Gte,
    /// Load still in its delay slot: (register, value).
    load: Option<(usize, u32)>,
    /// Register write and new load made by the current instruction.
    write: Option<(usize, u32)>,
    new_load: Option<(usize, u32)>,
    /// Set by a branch: the next instruction is in its delay slot.
    branching: bool,
    taken: bool,
    current: Location,
}

impl Default for Cpu {
    fn default() -> Self {
        Self::new()
    }
}

impl Cpu {
    pub const RESET_VECTOR: u32 = 0xBFC0_0000;

    pub fn new() -> Self {
        Self {
            regs: [0; 32],
            hi: 0,
            lo: 0,
            pc: Self::RESET_VECTOR,
            next_pc: Self::RESET_VECTOR + 4,
            cop0: Cop0::new(),
            gte: Gte::default(),
            load: None,
            write: None,
            new_load: None,
            branching: false,
            taken: false,
            current: Location::default(),
        }
    }

    pub fn pc(&self) -> u32 {
        self.pc
    }

    /// Continues execution at `address`, dropping any pending branch.
    pub fn jump_to(&mut self, address: u32) {
        self.pc = address;
        self.next_pc = address.wrapping_add(4);
        self.branching = false;
        self.taken = false;
    }

    pub fn reg(&self, index: usize) -> u32 {
        self.regs[index]
    }

    pub fn set_reg(&mut self, index: usize, value: u32) {
        if index != 0 {
            self.regs[index] = value;
        }
    }

    /// Executes one instruction, or takes a pending interrupt.
    pub fn step(&mut self, bus: &mut Bus) {
        self.current = Location {
            pc: self.pc,
            in_delay_slot: self.branching,
            branch_taken: self.taken,
            branch_target: self.next_pc,
        };
        self.branching = false;
        self.taken = false;
        let pending = self.load.take();

        if self.cop0.interrupt_ready(bus.irq_pending()) && !self.next_is_gte_command(bus) {
            self.finish(pending);
            self.raise(Fault::from(Exception::Interrupt));
            return;
        }

        let opcode = match self.fetch(bus) {
            Ok(opcode) => opcode,
            Err(fault) => {
                self.finish(pending);
                self.raise(fault);
                return;
            }
        };
        self.pc = self.next_pc;
        self.next_pc = self.next_pc.wrapping_add(4);

        let result = self.execute(bus, Instruction(opcode), pending);
        self.finish(pending);
        if let Err(fault) = result {
            self.raise(fault);
        }
    }

    /// The hardware runs a GTE command even when an interrupt arrives on it,
    /// and the BIOS handler then skips it. Letting the command finish first and
    /// taking the interrupt afterwards has the same effect.
    fn next_is_gte_command(&self, bus: &mut Bus) -> bool {
        self.pc.is_multiple_of(4)
            && bus
                .read(self.pc, Width::Word)
                .is_ok_and(|opcode| opcode & 0xFE00_0000 == 0x4A00_0000)
    }

    /// Completes the delayed load from the previous instruction, then applies
    /// this instruction's own register write.
    fn finish(&mut self, pending: Option<(usize, u32)>) {
        let write = self.write.take();
        self.load = self.new_load.take();
        if let Some((register, value)) = pending {
            // UNVERIFIED: a second load to the same register discards the
            // first one (psx-spx does not describe cancellation).
            if self.load.is_none_or(|(next, _)| next != register) {
                self.set_reg(register, value);
            }
        }
        if let Some((register, value)) = write {
            self.set_reg(register, value);
        }
    }

    fn raise(&mut self, Fault(exception, coprocessor): Fault) {
        let handler = self.cop0.enter(exception, self.current, coprocessor);
        self.jump_to(handler);
    }

    fn fetch(&mut self, bus: &mut Bus) -> Result<u32, Fault> {
        let pc = self.pc;
        if !pc.is_multiple_of(4) || (self.cop0.user_mode() && pc >= 0x8000_0000) {
            self.cop0.bad_vaddr = pc;
            return Err(Exception::AddressLoad.into());
        }
        // The scratchpad is data only.
        if (pc & 0x7FFF_FC00) == 0x1F80_0000 {
            return Err(Exception::BusInstruction.into());
        }
        bus.read(pc, Width::Word)
            .map_err(|_| Exception::BusInstruction.into())
    }

    fn check_address(&mut self, address: u32, width: Width, error: Exception) -> Result<(), Fault> {
        if !address.is_multiple_of(width as u32)
            || (self.cop0.user_mode() && address >= 0x8000_0000)
        {
            self.cop0.bad_vaddr = address;
            return Err(error.into());
        }
        Ok(())
    }

    fn load_memory(&mut self, bus: &mut Bus, address: u32, width: Width) -> Result<u32, Fault> {
        self.check_address(address, width, Exception::AddressLoad)?;
        // The data cache is not emulated: isolated loads read as zero.
        if self.cop0.cache_isolated() {
            return Ok(0);
        }
        bus.read(address, width)
            .map_err(|_| Exception::BusData.into())
    }

    fn store_memory(
        &mut self,
        bus: &mut Bus,
        address: u32,
        width: Width,
        value: u32,
    ) -> Result<(), Fault> {
        self.check_address(address, width, Exception::AddressStore)?;
        // Isolated stores only touch the cache.
        if self.cop0.cache_isolated() {
            return Ok(());
        }
        bus.write(address, width, value)
            .map_err(|_| Exception::BusData.into())
    }

    fn branch(&mut self, condition: bool, target: u32) {
        self.branching = true;
        if condition {
            self.taken = true;
            self.next_pc = target;
        }
    }

    fn execute(
        &mut self,
        bus: &mut Bus,
        i: Instruction,
        pending: Option<(usize, u32)>,
    ) -> Result<(), Fault> {
        let s = self.regs[i.rs()];
        let t = self.regs[i.rt()];
        // At this point `pc` already points at the delay slot.
        let branch_target = self.pc.wrapping_add(i.signed_imm() << 2);
        let address = s.wrapping_add(i.signed_imm());

        match i.op() {
            0x00 => self.special(i, s, t)?,
            0x01 => {
                // UNVERIFIED for rt values other than 0x00, 0x01, 0x10 and 0x11:
                // bit 0 selects BGEZ, and rt & 0x1E == 0x10 links.
                let negative = (s as i32) < 0;
                let condition = negative != (i.rt() & 1 != 0);
                if i.rt() & 0x1E == 0x10 {
                    self.write = Some((31, self.pc.wrapping_add(4)));
                }
                self.branch(condition, branch_target);
            }
            0x02 | 0x03 => {
                if i.op() == 0x03 {
                    self.write = Some((31, self.pc.wrapping_add(4)));
                }
                self.branch(true, (self.pc & 0xF000_0000) | (i.target() << 2));
            }
            0x04 => self.branch(s == t, branch_target),
            0x05 => self.branch(s != t, branch_target),
            0x06 => self.branch(s as i32 <= 0, branch_target),
            0x07 => self.branch(s as i32 > 0, branch_target),
            0x08 => {
                let sum = (s as i32)
                    .checked_add(i.signed_imm() as i32)
                    .ok_or(Exception::Overflow)?;
                self.write = Some((i.rt(), sum as u32));
            }
            0x09 => self.write = Some((i.rt(), address)),
            0x0A => {
                let less = (s as i32) < (i.signed_imm() as i32);
                self.write = Some((i.rt(), u32::from(less)));
            }
            0x0B => self.write = Some((i.rt(), u32::from(s < i.signed_imm()))),
            0x0C => self.write = Some((i.rt(), s & i.imm())),
            0x0D => self.write = Some((i.rt(), s | i.imm())),
            0x0E => self.write = Some((i.rt(), s ^ i.imm())),
            0x0F => self.write = Some((i.rt(), i.imm() << 16)),
            0x10..=0x13 => self.coprocessor(bus, i, t)?,
            0x20 => {
                let value = self.load_memory(bus, address, Width::Byte)?;
                self.new_load = Some((i.rt(), value as i8 as u32));
            }
            0x21 => {
                let value = self.load_memory(bus, address, Width::Half)?;
                self.new_load = Some((i.rt(), value as i16 as u32));
            }
            0x23 => {
                let value = self.load_memory(bus, address, Width::Word)?;
                self.new_load = Some((i.rt(), value));
            }
            0x24 => {
                let value = self.load_memory(bus, address, Width::Byte)?;
                self.new_load = Some((i.rt(), value));
            }
            0x25 => {
                let value = self.load_memory(bus, address, Width::Half)?;
                self.new_load = Some((i.rt(), value));
            }
            // LWL and LWR merge with a load to the same register that is still
            // in flight.
            0x22 | 0x26 => {
                let word = self.load_memory(bus, address & !3, Width::Word)?;
                let old = match pending {
                    Some((register, value)) if register == i.rt() => value,
                    _ => t,
                };
                let bits = 8 * (address & 3);
                let merged = if i.op() == 0x22 {
                    (old & (0x00FF_FFFF >> bits)) | (word << (24 - bits))
                } else {
                    (old & !(u32::MAX >> bits)) | (word >> bits)
                };
                self.new_load = Some((i.rt(), merged));
            }
            0x28 => self.store_memory(bus, address, Width::Byte, t)?,
            0x29 => self.store_memory(bus, address, Width::Half, t)?,
            0x2B => self.store_memory(bus, address, Width::Word, t)?,
            0x2A | 0x2E => {
                let aligned = address & !3;
                let old = self.load_memory(bus, aligned, Width::Word)?;
                let bits = 8 * (address & 3);
                let merged = if i.op() == 0x2A {
                    (old & (0xFFFF_FF00 << bits)) | (t >> (24 - bits))
                } else {
                    (old & !(u32::MAX << bits)) | (t << bits)
                };
                self.store_memory(bus, aligned, Width::Word, merged)?;
            }
            // LWCn and SWCn. Only the GTE (COP2) has data to transfer.
            0x30..=0x33 | 0x38..=0x3B => {
                let number = i.op() & 3;
                if number == 0 || !self.cop0.usable(number) {
                    return Err(Fault(Exception::CoprocessorUnusable, number));
                }
                if i.op() == 0x32 {
                    let value = self.load_memory(bus, address, Width::Word)?;
                    self.gte.write_data(i.rt(), value);
                } else if i.op() == 0x3A {
                    let value = self.gte.read_data(i.rt());
                    self.store_memory(bus, address, Width::Word, value)?;
                }
            }
            _ => return Err(Exception::Reserved.into()),
        }
        Ok(())
    }

    fn special(&mut self, i: Instruction, s: u32, t: u32) -> Result<(), Fault> {
        let value = match i.funct() {
            0x00 => t << i.shift(),
            0x02 => t >> i.shift(),
            0x03 => ((t as i32) >> i.shift()) as u32,
            0x04 => t << (s & 0x1F),
            0x06 => t >> (s & 0x1F),
            0x07 => ((t as i32) >> (s & 0x1F)) as u32,
            0x08 => {
                self.branch(true, s);
                return Ok(());
            }
            0x09 => {
                let link = self.pc.wrapping_add(4);
                self.branch(true, s);
                link
            }
            0x0C => return Err(Exception::Syscall.into()),
            0x0D => return Err(Exception::Breakpoint.into()),
            0x10 => self.hi,
            0x11 => {
                self.hi = s;
                return Ok(());
            }
            0x12 => self.lo,
            0x13 => {
                self.lo = s;
                return Ok(());
            }
            0x18 => {
                let product = i64::from(s as i32) * i64::from(t as i32);
                self.set_hi_lo((product >> 32) as u32, product as u32);
                return Ok(());
            }
            0x19 => {
                let product = u64::from(s) * u64::from(t);
                self.set_hi_lo((product >> 32) as u32, product as u32);
                return Ok(());
            }
            0x1A => {
                let (n, d) = (s as i32, t as i32);
                if d == 0 {
                    self.set_hi_lo(s, if n < 0 { 1 } else { u32::MAX });
                } else {
                    // Wrapping gives the hardware result for MIN / -1.
                    self.set_hi_lo(n.wrapping_rem(d) as u32, n.wrapping_div(d) as u32);
                }
                return Ok(());
            }
            0x1B => {
                let lo = s.checked_div(t).unwrap_or(u32::MAX);
                let hi = s.checked_rem(t).unwrap_or(s);
                self.set_hi_lo(hi, lo);
                return Ok(());
            }
            0x20 => (s as i32)
                .checked_add(t as i32)
                .ok_or(Exception::Overflow)? as u32,
            0x21 => s.wrapping_add(t),
            0x22 => (s as i32)
                .checked_sub(t as i32)
                .ok_or(Exception::Overflow)? as u32,
            0x23 => s.wrapping_sub(t),
            0x24 => s & t,
            0x25 => s | t,
            0x26 => s ^ t,
            0x27 => !(s | t),
            0x2A => u32::from((s as i32) < (t as i32)),
            0x2B => u32::from(s < t),
            _ => return Err(Exception::Reserved.into()),
        };
        self.write = Some((i.rd(), value));
        Ok(())
    }

    fn set_hi_lo(&mut self, hi: u32, lo: u32) {
        self.hi = hi;
        self.lo = lo;
    }

    fn coprocessor(&mut self, bus: &mut Bus, i: Instruction, t: u32) -> Result<(), Fault> {
        let number = i.op() & 3;
        if !self.cop0.usable(number) {
            return Err(Fault(Exception::CoprocessorUnusable, number));
        }
        match number {
            0 => match i.rs() {
                0x00 => {
                    let value = self
                        .cop0
                        .read(i.rd(), bus.irq_pending())
                        .ok_or(Exception::Reserved)?;
                    self.new_load = Some((i.rt(), value));
                }
                0x04 => self.cop0.write(i.rd(), t),
                0x10.. if i.funct() == 0x10 => self.cop0.return_from_exception(),
                _ => return Err(Exception::Reserved.into()),
            },
            2 => match i.rs() {
                0x00 => self.new_load = Some((i.rt(), self.gte.read_data(i.rd()))),
                0x02 => self.new_load = Some((i.rt(), self.gte.read_control(i.rd()))),
                0x04 => self.gte.write_data(i.rd(), t),
                0x06 => self.gte.write_control(i.rd(), t),
                0x10.. => self.gte.execute(i.0 & 0x01FF_FFFF),
                _ => return Err(Exception::Reserved.into()),
            },
            // UNVERIFIED: COP1 and COP3 do not exist; do nothing when enabled.
            _ => {}
        }
        Ok(())
    }
}
