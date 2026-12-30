//! The drive functions that go on by themselves and tell by events when they
//! are done.
//! Sources: <https://psx-spx.consoledev.net/kernelbios/> and
//! <https://psx-spx.consoledev.net/cdromdrive/>; which events each delivers was
//! seen on SCPH-1001 with `systest`.

use core::ptr::{read_volatile, write_volatile};

use crate::disc;
use crate::events::deliver;

const I_STAT: *mut u32 = 0x1F80_1070 as *mut u32;
const I_MASK: *mut u32 = 0x1F80_1074 as *mut u32;
/// The bit of the drive in the interrupt controller.
const DRIVE: u32 = 1 << 2;

const CLASS: u32 = 0xF000_0003;
const DATA_DONE: u32 = 0x10;
const DONE: u32 = 0x20;
const END_OF_DISC: u32 = 0x80;
const FAILED: u32 = 0x8000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Idle,
    /// Waiting for the status byte.
    Status,
    /// Waiting for the answer to `Setmode` alone.
    Mode,
    /// `Setloc` sent; `SeekL` comes next.
    Place,
    /// `SeekL` sent; its first answer, then its second.
    Seeking,
    /// `Setmode` sent; the read comes next.
    ModeThenRead,
    Reading,
    /// All sectors are in; the drive is stopping.
    Stopping,
}

#[derive(Clone, Copy)]
struct Work {
    step: Step,
    to: u32,
    sectors: u32,
    mode: u32,
}

const NOTHING: Work = Work {
    step: Step::Idle,
    to: 0,
    sectors: 0,
    mode: 0,
};

static mut WORK: Work = NOTHING;
/// The answer to the last command that failed.
static mut ERROR: [u8; 2] = [0; 2];

fn work() -> Work {
    // SAFETY: a variable of the kernel.
    unsafe { read_volatile(&raw const WORK) }
}

fn keep(next: Work) {
    // SAFETY: the same.
    unsafe { write_volatile(&raw mut WORK, next) }
}

/// Starts a command, unless one is under way.
fn begin(next: Work, command: u8, parameters: &[u8]) -> u32 {
    if work().step != Step::Idle {
        return 0;
    }
    keep(next);
    disc::send(command, parameters);
    // SAFETY: registers of the interrupt controller.
    unsafe {
        write_volatile(I_STAT, !DRIVE);
        write_volatile(I_MASK, read_volatile(I_MASK) | DRIVE);
    }
    1
}

pub extern "C" fn get_status(to: *mut u8) -> u32 {
    let next = Work {
        step: Step::Status,
        to: to as u32,
        ..NOTHING
    };
    begin(next, 0x01, &[])
}

pub extern "C" fn set_mode(mode: u32) -> u32 {
    let next = Work {
        step: Step::Mode,
        ..NOTHING
    };
    begin(next, 0x0E, &[mode as u8])
}

pub extern "C" fn seek(place: *const u8) -> u32 {
    let next = Work {
        step: Step::Place,
        ..NOTHING
    };
    // SAFETY: the program gives three bytes: minute, second and frame.
    let place = unsafe { [*place, *place.add(1), *place.add(2)] };
    begin(next, 0x02, &place)
}

pub extern "C" fn read(count: u32, to: *mut u8, mode: u32) -> u32 {
    let next = Work {
        step: Step::ModeThenRead,
        to: to as u32,
        sectors: count,
        mode,
    };
    begin(next, 0x0E, &[mode as u8])
}

/// `CdromGetInt5errCode`.
pub extern "C" fn error_code(first: *mut u8, second: *mut u8) {
    // SAFETY: the program gives two bytes; the kernel's own variable.
    unsafe {
        let error = read_volatile(&raw const ERROR);
        write_volatile(first, error[0]);
        write_volatile(second, error[1]);
    }
}

fn finish(spec: u32) {
    keep(NOTHING);
    deliver(CLASS, spec);
}

/// The next answer of the drive, if this kernel is waiting for one. Answers to
/// the program's own commands are left to it.
pub fn interrupt() {
    let mut now = work();
    // SAFETY: the status register of the interrupt controller.
    if now.step == Step::Idle || unsafe { read_volatile(I_STAT) } & DRIVE == 0 {
        return;
    }
    let mut bytes = [0; 2];
    let kind = disc::answer(&mut bytes);
    // SAFETY: the same; a one keeps a bit.
    unsafe { write_volatile(I_STAT, !DRIVE) }
    match (now.step, kind) {
        (_, 0) => {}
        (_, disc::FAILED) => {
            // SAFETY: a variable of the kernel.
            unsafe { write_volatile(&raw mut ERROR, bytes) }
            finish(FAILED);
        }
        (Step::Status, disc::ACKNOWLEDGED) => {
            // SAFETY: the program gave room for a byte.
            unsafe { write_volatile(now.to as *mut u8, bytes[0]) }
            finish(DONE);
        }
        (Step::Mode, disc::ACKNOWLEDGED) => finish(DONE),
        (Step::Place, disc::ACKNOWLEDGED) => {
            now.step = Step::Seeking;
            keep(now);
            disc::send(0x15, &[]);
        }
        (Step::Seeking, disc::COMPLETE) => finish(DONE),
        (Step::ModeThenRead, disc::ACKNOWLEDGED) => {
            now.step = Step::Reading;
            keep(now);
            // ReadN, or ReadS if bit 8 asks for it.
            disc::send(if now.mode & 0x100 == 0 { 0x06 } else { 0x1B }, &[]);
        }
        (Step::Reading, disc::DATA_READY) => {
            let length = match now.mode & 0x30 {
                0 => 0x800,
                0x20 => 0x924,
                _ => 0x918,
            };
            if now.sectors != 0 {
                disc::take_data(now.to as *mut u8, length);
                now.to += length as u32;
                now.sectors -= 1;
            }
            if now.sectors == 0 {
                now.step = Step::Stopping;
                disc::send(0x09, &[]);
            }
            keep(now);
        }
        (Step::Reading, disc::END) => finish(END_OF_DISC),
        (Step::Stopping, disc::COMPLETE) => {
            keep(NOTHING);
            deliver(CLASS, DATA_DONE);
            deliver(CLASS, DONE);
        }
        _ => {}
    }
}
