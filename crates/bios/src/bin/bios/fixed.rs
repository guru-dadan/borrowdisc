//! Functions at fixed places in the ROM.
//!
//! GameShark CDX sets the kernel up again before it loads a game. It takes a
//! sum of part of the ROM to tell which console it is on, and calls addresses
//! it keeps for that version, without going through the tables. For a ROM it
//! does not know it uses one of its lists, and that is where this BIOS puts
//! functions of its own that do what the program needs at each call. The
//! addresses and the order of the calls were read from the program on the
//! disc; nothing comes from a console's BIOS.

use crate::disc::{self, SECTOR};
use crate::{files, set_up_kernel};

/// Sets the kernel up as at boot: what the program does next are calls that a
/// console needs after this, which this kernel has nothing to do for.
extern "C" fn again() {
    // SAFETY: the program calls this with interrupts off, to start afresh.
    unsafe { set_up_kernel() }
}

extern "C" fn nothing() -> u32 {
    0
}

/// Takes TCB, EVENT, STACK and BOOT out of a SYSTEM.CNF read into memory.
///
/// The three numbers go to `numbers`, the program's name with its device to
/// `path`.
extern "C" fn read_settings(text: *const u8, numbers: *mut u32, path: *mut u8) {
    // SAFETY: the program read a sector of text there.
    let text = unsafe { core::slice::from_raw_parts(text, SECTOR) };
    let found = disc::settings(text);
    // SAFETY: the program gave room for three numbers and a name.
    unsafe {
        numbers.write_volatile(found.threads);
        numbers.add(1).write_volatile(found.events);
        numbers.add(2).write_volatile(found.stack);
        for (n, &byte) in found.whole.iter().enumerate() {
            path.add(n).write_volatile(byte);
        }
    }
}

macro_rules! place {
    ($section:literal, $function:path) => {
        core::arch::global_asm!(
            concat!(".section .fixed.", $section, ",\"ax\",@progbits"),
            ".set noreorder",
            "j {function}",
            "nop",
            ".set reorder",
            function = sym $function,
        );
    };
}

// The names of the sections are the last five digits of the addresses, which
// the linker script has.
place!("070ac", nothing);
place!("07330", nothing);
place!("42210", read_settings);
place!("4fc30", nothing);
place!("4fc60", nothing);
place!("4ff90", nothing);
place!("4fff8", nothing);
place!("500bc", nothing);
place!("528f4", nothing);
place!("529c4", again);
place!("52da0", files::init);

// Not a function: what the program takes when there is no SYSTEM.CNF.
core::arch::global_asm!(
    ".section .fixed.592e8,\"a\",@progbits",
    ".word 4, 0x10, 0x801FFF00",
);
