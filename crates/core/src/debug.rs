//! The CPU debugger: it runs the console one instruction at a time and stops it
//! at breakpoints. It stands beside the console and is no part of its state, so
//! save states are not affected.

use crate::system::System;

/// How deep the call stack is followed.
const CALLS: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// Stops before the instruction at the address runs.
    Execute,
    /// Stops after an instruction has read the address. DMA is not seen.
    Read,
    /// Stops after an instruction has written the address. DMA is not seen.
    Write,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Breakpoint {
    pub address: u32,
    pub access: Access,
}

/// Why the console is standing still.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Breakpoint(Breakpoint),
    /// A step, step over or step out has finished.
    Step,
    Pause,
}

/// A function that was called and has not returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Call {
    /// Address of the calling instruction.
    pub from: u32,
    pub to: u32,
}

#[derive(Default)]
pub struct Debugger {
    breakpoints: Vec<Breakpoint>,
    calls: Vec<Call>,
    stopped: Option<Stop>,
    /// The breakpoint the console stands on must not stop it again.
    resuming: bool,
    /// Where a step over or out ends, and how deep the calls may then be.
    until: Option<(u32, usize)>,
}

/// The same memory is seen at several addresses.
fn physical(address: u32) -> u32 {
    address & 0x1FFF_FFFF
}

/// The bytes an instruction is about to load or store: first address, length
/// and whether it writes.
fn touches(system: &System, opcode: u32) -> Option<(u32, u32, bool)> {
    let op = opcode >> 26;
    let base = system.cpu.reg((opcode >> 21) as usize & 0x1F);
    let address = base.wrapping_add(opcode as i16 as u32);
    let (length, writes) = match op {
        0x20 | 0x24 => (1, false),
        0x21 | 0x25 => (2, false),
        0x22 | 0x23 | 0x26 | 0x32 => (4, false),
        0x28 => (1, true),
        0x29 => (2, true),
        0x2A | 0x2B | 0x2E | 0x3A => (4, true),
        _ => return None,
    };
    // The unaligned ones work on the whole word.
    let address = if matches!(op, 0x22 | 0x26 | 0x2A | 0x2E) {
        address & !3
    } else {
        address
    };
    Some((address, length, writes))
}

impl Debugger {
    pub fn breakpoints(&self) -> &[Breakpoint] {
        &self.breakpoints
    }

    pub fn add(&mut self, breakpoint: Breakpoint) {
        if !self.breakpoints.contains(&breakpoint) {
            self.breakpoints.push(breakpoint);
        }
    }

    pub fn remove(&mut self, breakpoint: Breakpoint) {
        self.breakpoints.retain(|&other| other != breakpoint);
    }

    /// Adds the breakpoint, or removes it if it is there.
    pub fn toggle(&mut self, breakpoint: Breakpoint) {
        if self.breakpoints.contains(&breakpoint) {
            self.remove(breakpoint);
        } else {
            self.add(breakpoint);
        }
    }

    /// The calls seen since the debugger began to run the console, the newest
    /// last.
    pub fn calls(&self) -> &[Call] {
        &self.calls
    }

    pub fn stopped(&self) -> Option<Stop> {
        self.stopped
    }

    pub fn pause(&mut self) {
        self.stopped = Some(Stop::Pause);
        self.until = None;
    }

    pub fn resume(&mut self) {
        self.resuming = self.stopped.is_some();
        self.stopped = None;
    }

    /// Forgets everything about the console that was running, for when another
    /// one takes its place. The breakpoints stay.
    pub fn reset(&mut self) {
        self.calls.clear();
        self.stopped = None;
        self.resuming = false;
        self.until = None;
    }

    /// Runs one instruction and stops.
    pub fn step(&mut self, system: &mut System) {
        let hit = self.execute(system);
        self.until = None;
        self.stopped = Some(hit.map_or(Stop::Step, Stop::Breakpoint));
    }

    /// Like [`step`](Self::step), but a call runs until it has returned.
    pub fn step_over(&mut self, system: &mut System) {
        let pc = system.cpu.pc();
        let calls = system.peek_word(pc).is_some_and(|opcode| {
            let linking_branch = opcode >> 26 == 1 && (opcode >> 16) & 0x1E == 0x10;
            opcode >> 26 == 3 || linking_branch || opcode & 0xFC00_003F == 9
        });
        if calls {
            self.until = Some((physical(pc.wrapping_add(8)), self.calls.len()));
            self.resume();
        } else {
            self.step(system);
        }
    }

    /// Runs until the function the console is in returns. Does nothing if the
    /// call that led here was not seen.
    pub fn step_out(&mut self) {
        if let Some(call) = self.calls.last() {
            self.until = Some((physical(call.from.wrapping_add(8)), self.calls.len() - 1));
            self.resume();
        }
    }

    /// Runs until the next VBlank or until something stops it. Does nothing
    /// while stopped.
    pub fn run_frame(&mut self, system: &mut System) {
        let frame = system.bus.gpu.frames();
        while self.stopped.is_none() && system.bus.gpu.frames() == frame {
            let pc = physical(system.cpu.pc());
            if !std::mem::take(&mut self.resuming) {
                let here = self.breakpoints.iter().find(|breakpoint| {
                    breakpoint.access == Access::Execute && physical(breakpoint.address) == pc
                });
                if let Some(&breakpoint) = here {
                    self.stopped = Some(Stop::Breakpoint(breakpoint));
                    self.until = None;
                    return;
                }
                if let Some((target, depth)) = self.until
                    && pc == target
                    && self.calls.len() <= depth
                {
                    self.stopped = Some(Stop::Step);
                    self.until = None;
                    return;
                }
            }
            if let Some(breakpoint) = self.execute(system) {
                self.stopped = Some(Stop::Breakpoint(breakpoint));
                self.until = None;
            }
        }
    }

    /// Runs one instruction, following calls. Returns the data breakpoint it
    /// hit.
    fn execute(&mut self, system: &mut System) -> Option<Breakpoint> {
        let pc = system.cpu.pc();
        let opcode = system.peek_word(pc).unwrap_or(0);
        let hit = touches(system, opcode).and_then(|(address, length, writes)| {
            let access = if writes { Access::Write } else { Access::Read };
            self.breakpoints.iter().copied().find(|breakpoint| {
                breakpoint.access == access
                    && physical(breakpoint.address).wrapping_sub(physical(address)) < length
            })
        });
        let jump_register = system.cpu.reg((opcode >> 21) as usize & 0x1F);
        system.step();
        // An interrupt or a fault took the place of the instruction.
        if matches!(system.cpu.pc(), 0x8000_0080 | 0xBFC0_0180) {
            return None;
        }
        let linking_branch = opcode >> 26 == 1 && (opcode >> 16) & 0x1E == 0x10;
        let target = if opcode >> 26 == 3 {
            Some((pc.wrapping_add(4) & 0xF000_0000) | ((opcode & 0x03FF_FFFF) << 2))
        } else if opcode & 0xFC00_003F == 9 {
            Some(jump_register)
        } else if linking_branch {
            // Counted only when the branch is taken.
            let taken = ((jump_register as i32) < 0) != (opcode & 0x0001_0000 != 0);
            taken.then(|| pc.wrapping_add(4).wrapping_add((opcode as i16 as u32) << 2))
        } else {
            None
        };
        if let Some(to) = target {
            if self.calls.len() == CALLS {
                self.calls.remove(0);
            }
            self.calls.push(Call { from: pc, to });
        }
        // `jr ra` returns: drop the call it goes back to, and those inside it.
        if opcode == 0x03E0_0008 {
            let back = physical(jump_register);
            if let Some(at) = self
                .calls
                .iter()
                .rposition(|call| physical(call.from.wrapping_add(8)) == back)
            {
                self.calls.truncate(at);
            }
        }
        hit
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::Width;

    const START: u32 = 0x8001_0000;
    const WORD: u32 = 0x8002_0000;

    /// Calls a function that stores to `WORD`, then loops.
    fn program() -> System {
        let mut system = System::without_bios();
        let code = [
            0x3C08_8002, // lui t0, 0x8002
            0x0C00_4006, // jal 0x80010018
            0x0000_0000, // nop
            0x8D09_0000, // lw t1, 0(t0)
            0x0800_4004, // j 0x80010010
            0x0000_0000, // nop
            0xAD08_0000, // 80010018: sw t0, 0(t0)
            0x03E0_0008, // jr ra
            0x0000_0000, // nop
        ];
        for (n, opcode) in code.into_iter().enumerate() {
            let address = START + 4 * n as u32;
            system.bus.write(address, Width::Word, opcode).unwrap();
        }
        system.cpu.jump_to(START);
        system
    }

    fn at(address: u32, access: Access) -> Breakpoint {
        Breakpoint { address, access }
    }

    #[test]
    fn breakpoints_stop_the_console_where_asked() {
        let mut system = program();
        let mut debugger = Debugger::default();
        debugger.add(at(0x8001_0018, Access::Execute));
        debugger.run_frame(&mut system);
        assert_eq!(system.cpu.pc(), 0x8001_0018);
        assert_eq!(
            debugger.calls(),
            [Call {
                from: START + 4,
                to: 0x8001_0018
            }]
        );
        // The same memory through another segment.
        debugger.add(at(0x0002_0000, Access::Write));
        debugger.add(at(WORD + 3, Access::Read));
        debugger.resume();
        debugger.run_frame(&mut system);
        assert_eq!(
            debugger.stopped(),
            Some(Stop::Breakpoint(at(0x0002_0000, Access::Write)))
        );
        assert_eq!(system.cpu.pc(), 0x8001_001C);
        debugger.resume();
        debugger.run_frame(&mut system);
        assert_eq!(
            debugger.stopped(),
            Some(Stop::Breakpoint(at(WORD + 3, Access::Read)))
        );
        assert_eq!(system.cpu.pc(), START + 0x10);
        assert!(debugger.calls().is_empty());
    }

    #[test]
    fn stepping_over_and_out_of_a_call() {
        let mut system = program();
        let mut debugger = Debugger::default();
        debugger.step(&mut system);
        assert_eq!(system.cpu.pc(), START + 4);
        debugger.step_over(&mut system);
        debugger.run_frame(&mut system);
        assert_eq!(debugger.stopped(), Some(Stop::Step));
        assert_eq!(system.cpu.pc(), START + 0xC);

        let mut system = program();
        debugger.reset();
        for _ in 0..3 {
            debugger.step(&mut system);
        }
        assert_eq!(system.cpu.pc(), 0x8001_0018);
        debugger.step_out();
        debugger.run_frame(&mut system);
        assert_eq!(system.cpu.pc(), START + 0xC);
        assert_eq!(debugger.stopped(), Some(Stop::Step));
    }

    #[test]
    fn a_stopped_console_stays_put() {
        let mut system = program();
        let mut debugger = Debugger::default();
        debugger.pause();
        debugger.run_frame(&mut system);
        assert_eq!(system.cpu.pc(), START);
        debugger.resume();
        let frames = system.bus.gpu.frames();
        debugger.run_frame(&mut system);
        assert_eq!(system.bus.gpu.frames(), frames + 1);
    }
}
