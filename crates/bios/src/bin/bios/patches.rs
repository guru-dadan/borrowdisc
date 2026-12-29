//! A place for the patches that games make to the kernel.
//!
//! Some programs take the address of `B(5Bh)` from the table that `B(57h)`
//! gives, add an offset to it, and write or call what they find there, which
//! on a console is inside its handling of the controllers (psx-spx,
//! <https://psx-spx.consoledev.net/kernelbios/>, "BIOS Patches"). So that
//! entry of the table leads into a block of RAM of its own: writes there harm
//! nothing, and the offsets that are called lead back into this kernel.
//!
//! The offsets are those that the GameShark disc tried here uses and that
//! OpenBIOS names in `openbios/patches/`; no code is taken from either.

use core::ptr::{read_volatile, write_volatile};

use crate::pad;

/// Past the last offset that is used.
const WORDS: usize = 0x8A8 / 4;
/// The function that sends data to the controllers; this kernel has none.
const SEND: usize = 0x7A0;
/// The functions that turn the reading of the controllers on and off.
const ON: usize = 0x884;
const OFF: usize = 0x894;
/// Zeroed by programs that acknowledge VBlank themselves.
const ACKNOWLEDGE: usize = 0x62C;

static mut BLOCK: [u32; WORDS] = [0; WORDS];

fn word(offset: usize) -> *mut u32 {
    (&raw mut BLOCK).cast::<u32>().wrapping_add(offset / 4)
}

/// Puts a jump to `target` at an offset: `lui`, `ori`, `jr` with register 8.
fn jump(offset: usize, target: usize) {
    let target = target as u32;
    for (n, instruction) in [
        0x3C08_0000 | target >> 16,
        0x3508_0000 | target & 0xFFFF,
        0x0100_0008,
        0,
    ]
    .into_iter()
    .enumerate()
    {
        // SAFETY: the offsets used leave room for four words.
        unsafe { write_volatile(word(offset + 4 * n), instruction) }
    }
}

extern "C" fn send() -> u32 {
    0
}

/// A device of the table at 150h: 14h words, of which the first is the name,
/// the second the flags, the third the size of a block and the 14th the
/// function behind `firstfile`.
const DEVICE: usize = 0x50 / 4;
const DEVICES: usize = 10;

/// Programs look for a device here by its name, and some replace one of its
/// functions. This kernel does not call them, so they do nothing.
static mut TABLE: [u32; DEVICE * DEVICES] = [0; DEVICE * DEVICES];

extern "C" fn unused() -> u32 {
    0
}

/// `B(47h)`: copies a program's device into a free place of the table and
/// starts it.
pub extern "C" fn add_device(info: *const u32) -> u32 {
    let table = (&raw mut TABLE).cast::<u32>();
    for n in 0..DEVICES {
        let device = table.wrapping_add(n * DEVICE);
        // SAFETY: a device of the table, and the program's words.
        unsafe {
            if read_volatile(device) != 0 {
                continue;
            }
            for word in 0..DEVICE {
                write_volatile(device.add(word), read_volatile(info.add(word)));
            }
            // UNVERIFIED: psx-spx gives the layout but not when the function
            // at 10h is called.
            let start = read_volatile(device.add(4));
            if start != 0 {
                core::mem::transmute::<usize, extern "C" fn()>(start as usize)();
            }
        }
        return 1;
    }
    0
}

/// `B(48h)`: frees the place of the device with this name.
pub extern "C" fn remove_device(name: *const u8) -> u32 {
    let table = (&raw mut TABLE).cast::<u32>();
    for n in 0..DEVICES {
        let device = table.wrapping_add(n * DEVICE);
        // SAFETY: a device of the table; both names end in a zero.
        unsafe {
            let mut here = read_volatile(device) as *const u8;
            if here.is_null() {
                continue;
            }
            let mut wanted = name;
            while read_volatile(here) == read_volatile(wanted) {
                if read_volatile(here) == 0 {
                    write_volatile(device, 0);
                    return 1;
                }
                here = here.add(1);
                wanted = wanted.add(1);
            }
        }
    }
    0
}

fn devices() {
    let table = (&raw mut TABLE).cast::<u32>();
    for (n, (name, flags, block)) in [
        (c"cdrom", 0x14, 0x800),
        (c"bu", 0x14, 0x80),
        (c"tty", 0x3, 1),
    ]
    .into_iter()
    .enumerate()
    {
        let device = table.wrapping_add(n * DEVICE);
        // SAFETY: a device of the table.
        unsafe {
            write_volatile(device, name.as_ptr() as u32);
            write_volatile(device.add(1), flags);
            write_volatile(device.add(2), block);
            for function in 4..DEVICE {
                write_volatile(device.add(function), unused as *const () as u32);
            }
        }
    }
    // SAFETY: the words of low memory that tell of this table.
    unsafe {
        write_volatile(0x150 as *mut u32, table as u32);
        write_volatile(0x154 as *mut u32, (DEVICE * DEVICES * 4) as u32);
    }
}

/// Fills the block and returns what the table is to hold for `B(5Bh)`.
pub fn install() -> u32 {
    devices();
    jump(0, pad::change_clear as *const () as usize);
    jump(SEND, send as *const () as usize);
    jump(ON, pad::enable as *const () as usize);
    jump(OFF, pad::stop as *const () as usize);
    // SAFETY: a word of the block.
    unsafe { write_volatile(word(ACKNOWLEDGE), 1) }
    word(0) as u32
}

/// Whether the handling of the controllers still acknowledges VBlank.
pub fn acknowledges() -> bool {
    // SAFETY: a word of the block.
    unsafe { read_volatile(word(ACKNOWLEDGE)) != 0 }
}
