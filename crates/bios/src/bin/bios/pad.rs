//! The controllers, as the kernel reads them for a program at every VBlank.
//! Sources: <https://psx-spx.consoledev.net/kernelbios/> and
//! <https://psx-spx.consoledev.net/controllersandmemorycards/>
//!
//! Most games read their controllers themselves and use none of this.

use core::ptr::{read_volatile, write_volatile};

use crate::card::{exchange, interrupts_on, talk};
use crate::patches;

const I_STAT: *mut u32 = 0x1F80_1070 as *mut u32;
const I_MASK: *mut u32 = 0x1F80_1074 as *mut u32;
const VBLANK: u32 = 1;
/// What a buffer holds at most: status, identity and sixteen halfwords.
const BUFFER: usize = 0x22;
/// Tries for /ACK. A controller answers within 100 microseconds.
const PATIENCE: u32 = 500;

struct Pads {
    buffers: [u32; 2],
    reading: u32,
    /// Where the buttons of both are put, if `PAD_init` asked for that.
    buttons: u32,
    /// Whether to acknowledge VBlank, which `ChangeClearPAD` sets.
    keeping: u32,
}

static mut PADS: Pads = Pads {
    buffers: [0; 2],
    reading: 0,
    buttons: 0,
    keeping: 0,
};
/// The buffers of `PAD_init`.
static mut OWN: [[u8; BUFFER]; 2] = [[0; BUFFER]; 2];

fn pads() -> &'static mut Pads {
    // SAFETY: the kernel does one thing at a time with this.
    unsafe { &mut *(&raw mut PADS).cast::<Pads>() }
}

/// `InitPAD2`: where to put what each controller sends.
pub extern "C" fn init(first: *mut u8, first_size: u32, second: *mut u8, second_size: u32) -> u32 {
    for (buffer, size) in [(first, first_size), (second, second_size)] {
        for n in 0..size as usize {
            // SAFETY: the program gave a buffer of this size.
            unsafe { write_volatile(buffer.add(n), 0) }
        }
    }
    let pads = pads();
    pads.buffers = [first as u32, second as u32];
    pads.buttons = 0;
    1
}

pub extern "C" fn start() -> u32 {
    let pads = pads();
    pads.reading = 1;
    pads.keeping = 0;
    // SAFETY: registers of the interrupt controller.
    unsafe { write_volatile(I_MASK, read_volatile(I_MASK) | VBLANK) }
    interrupts_on();
    1
}

/// Reading on again, leaving the rest as it is.
pub extern "C" fn enable() {
    pads().reading = 1;
}

pub extern "C" fn stop() {
    pads().reading = 0;
}

/// `ChangeClearPAD`: with 0, VBlank is left for another to acknowledge.
pub extern "C" fn change_clear(on: u32) {
    pads().keeping = u32::from(on == 0);
}

/// `PAD_init`: controllers read into the kernel, their buttons given in a word.
pub extern "C" fn simple(kind: u32, buttons: *mut u32) -> u32 {
    if kind != 0x2000_0000 && kind != 0x2000_0001 {
        return 0;
    }
    let own = (&raw mut OWN).cast::<u8>();
    init(own, BUFFER as u32, own.wrapping_add(BUFFER), BUFFER as u32);
    pads().buttons = buttons as u32;
    start();
    2
}

/// `PAD_dr`: the buttons of both, the first in the lower half, each with its
/// bytes in the order they came. FFFFh for what is not a digital controller.
pub extern "C" fn buttons() -> u32 {
    let mut both = 0;
    for (port, &buffer) in pads().buffers.iter().enumerate() {
        let buffer = buffer as *const u8;
        // SAFETY: a buffer given to `InitPAD2`.
        let byte = |n: usize| u32::from(unsafe { read_volatile(buffer.add(n)) });
        let half = if !buffer.is_null() && byte(0) == 0 && byte(1) == 0x41 {
            byte(2) << 8 | byte(3)
        } else {
            0xFFFF
        };
        both |= half << (16 * port);
    }
    both
}

/// Asks one controller for its state and puts it in its buffer.
fn read(port: usize, buffer: *mut u8) {
    // SAFETY: a buffer given to `InitPAD2`, which holds 22h bytes.
    let put = |n: usize, value: u8| unsafe { write_volatile(buffer.add(n), value) };
    let answered = talk(port, || {
        exchange(0x01, true, PATIENCE)?;
        let identity = exchange(0x42, true, PATIENCE)?;
        exchange(0x00, true, PATIENCE)?;
        let length = match usize::from(identity & 0xF) {
            0 => 32,
            halves => halves * 2,
        };
        for n in 0..length {
            put(2 + n, exchange(0x00, n + 1 < length, PATIENCE)?);
        }
        Ok(identity)
    });
    match answered {
        Ok(identity) => {
            put(1, identity);
            put(0, 0);
        }
        Err(_) => put(0, 0xFF),
    }
}

fn vblank_waits() -> bool {
    // SAFETY: registers of the interrupt controller.
    unsafe { read_volatile(I_STAT) & read_volatile(I_MASK) & VBLANK != 0 }
}

/// Reads the controllers if VBlank has come. Called before the handlers, as
/// one of them may acknowledge it and leave.
pub fn poll() {
    let pads = pads();
    if pads.reading == 0 || !vblank_waits() {
        return;
    }
    for (port, &buffer) in pads.buffers.iter().enumerate() {
        if buffer != 0 {
            read(port, buffer as *mut u8);
        }
    }
    if pads.buttons != 0 {
        // SAFETY: the word the program gave.
        unsafe { write_volatile(pads.buttons as *mut u32, buttons()) }
    }
}

/// Acknowledges a VBlank that no handler took.
pub fn finish() {
    let pads = pads();
    if pads.reading != 0 && pads.keeping == 0 && patches::acknowledges() && vblank_waits() {
        // SAFETY: bits written as ones stay.
        unsafe { write_volatile(I_STAT, !VBLANK) }
    }
}
