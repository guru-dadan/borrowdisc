//! The kernel functions, as psx-spx describes them. Their behaviour is checked
//! by running kerneltest.exe and comparing with what a console's BIOS prints.

use core::ptr::{null, null_mut, read_volatile, write_volatile};

use crate::format::__printf as printf;
use crate::{
    cache, card, cdasync, events, exceptions, exec, files, font, memory, pad, patches, threads,
};
use patches::{add_device, remove_device};

/// # Safety
/// The tables have room for 0xC0, 0x60 and 0x20 functions.
pub unsafe fn install(a: *mut usize, b: *mut usize, c: *mut usize) {
    macro_rules! set {
        ($table:ident, $($number:literal => $function:ident),* $(,)?) => {
            // SAFETY: every number is within its table.
            unsafe { $(write_volatile($table.add($number), $function as *const () as usize);)* }
        };
    }
    set!(a,
        0x13 => setjmp, 0x14 => longjmp,
        0x28 => bzero, 0x3F => printf,
        0x33 => malloc, 0x34 => free, 0x37 => calloc, 0x38 => realloc,
        0x39 => init_heap, 0x9C => set_conf, 0x9D => get_conf,
        0x78 => cd_seek, 0x7C => cd_get_status, 0x7E => cd_read, 0x81 => cd_set_mode,
        0x94 => cd_error,
        0x49 => gpu_command, 0x70 => nothing, 0x72 => nothing,
        0x41 => load_test, 0x42 => load, 0x43 => exec, 0x51 => load_exec,
        0x54 => cd_init, 0x55 => nothing, 0x56 => nothing, 0x71 => cd_init,
        0x00 => file_open, 0x01 => lseek, 0x02 => read, 0x03 => write, 0x04 => file_close,
        0xA4 => first_sector, 0xA6 => cd_status, 0xA5 => read_sector, 0xAB => info, 0xAC => load_card,
        0x0E => abs, 0x0F => abs, 0x10 => atoi, 0x11 => atoi,
        0x15 => strcat, 0x16 => strncat, 0x17 => strcmp, 0x18 => strncmp,
        0x19 => strcpy, 0x1A => strncpy, 0x1B => strlen,
        0x1C => strchr, 0x1D => strrchr, 0x1E => strchr, 0x1F => strrchr,
        0x25 => toupper, 0x26 => tolower,
        0x27 => bcopy, 0x29 => bcmp, 0x2D => bcmp,
        0x2A => memcpy, 0x2B => memset, 0x2E => memchr,
        0x2F => rand, 0x30 => srand,
        0x3C => putchar, 0x3E => puts, 0x44 => flush_cache,
    );
    set!(b,
        0x00 => kernel_alloc, 0x01 => kernel_free,
        0x0E => open_thread, 0x0F => close_thread, 0x10 => change_thread,
        0x02 => init_timer, 0x03 => get_timer, 0x04 => enable_timer_irq,
        0x05 => disable_timer_irq, 0x06 => restart_timer,
        0x07 => deliver, 0x08 => open, 0x09 => close, 0x0A => wait, 0x0B => test,
        0x0C => enable, 0x0D => disable,
        0x17 => return_from_exception, 0x18 => reset_hook, 0x19 => hook,
        0x20 => undeliver,
        0x3D => putchar, 0x3F => puts,
        0x51 => font_address, 0x53 => font_offset,
        0x32 => file_open, 0x33 => lseek, 0x34 => read, 0x35 => write,
        0x36 => file_close, 0x41 => format, 0x42 => firstfile, 0x43 => nextfile,
        0x44 => rename, 0x45 => erase, 0x46 => undelete,
        0x47 => add_device, 0x48 => remove_device,
        0x4A => nothing, 0x4B => start_card, 0x4C => nothing, 0x4E => card_write,
        0x4F => card_read, 0x50 => nothing, 0x54 => last_error, 0x55 => file_error,
        0x58 => nothing, 0x5C => status, 0x5D => card_wait, 0x56 => c_table, 0x57 => b_table,
        0x12 => init_pad, 0x13 => start_pad, 0x14 => stop_pad,
        0x15 => pad_init, 0x16 => buttons, 0x40 => change_folder,
    );
    // A block of RAM, for the games that patch around this function.
    // SAFETY: a number within the table.
    unsafe { write_volatile(b.add(0x5B), patches::install() as usize) }
    // What a program may call to set the kernel up again is done at once.
    set!(c, 0x00 => nothing, 0x01 => nothing, 0x07 => nothing, 0x08 => nothing);
    set!(c, 0x0C => nothing, 0x12 => nothing, 0x1C => nothing);
    set!(c, 0x02 => enqueue, 0x03 => dequeue, 0x0A => change_acknowledge);
}

use cache::__flush_cache as flush_cache;
use card::{
    card_read, card_write, close as file_close, erase, file_error, firstfile, format, info,
    last_error, load_card, lseek, nextfile, open as file_open, read, rename, start as start_card,
    status, undelete, wait as card_wait, write,
};
use cdasync::{
    error_code as cd_error, get_status as cd_get_status, read as cd_read, seek as cd_seek,
    set_mode as cd_set_mode,
};
use events::{close, deliver, disable, enable, open, test, undeliver, wait};
use exceptions::{
    __longjmp as longjmp, __return_from_exception as return_from_exception, __setjmp as setjmp,
    change_acknowledge, dequeue, enqueue, hook, reset_hook,
};
use exec::{__exec as exec, load, load_exec, load_test};
use files::{change_folder, first_sector, init as cd_init, read_sector, status as cd_status};
use font::{address as font_address, offset as font_offset};
use memory::{calloc, free, init_heap, kernel_alloc, kernel_free, malloc, realloc};
use pad::{buttons, init as init_pad, simple as pad_init, start as start_pad, stop as stop_pad};
use threads::{
    change as change_thread, close as close_thread, get_conf, open as open_thread, set_conf,
};

/// The three timers, ten halfword registers apart.
fn timer(number: u32, register: u32) -> *mut u16 {
    (0x1F80_1100 + 16 * number + register) as *mut u16
}

const I_MASK: *mut u32 = 0x1F80_1074 as *mut u32;

extern "C" fn init_timer(number: u32, reload: u32, flags: u32) -> u32 {
    if number > 2 {
        return 0;
    }
    let mut mode = if flags & 0x10 == 0 { 0x48 } else { 0x49 };
    if flags & 1 == 0 {
        mode |= 0x100;
    }
    if flags & 0x1000 != 0 {
        mode |= 0x10;
    }
    // SAFETY: the registers of a timer that exists.
    unsafe {
        write_volatile(timer(number, 4), 0);
        write_volatile(timer(number, 8), reload as u16);
        write_volatile(timer(number, 4), mode);
    }
    1
}

extern "C" fn get_timer(number: u32) -> u32 {
    if number > 2 {
        return 0;
    }
    // SAFETY: the counter of a timer that exists.
    u32::from(unsafe { read_volatile(timer(number, 0)) })
}

/// Which interrupt line a timer has; 3 stands for VBlank.
fn line(number: u32) -> u32 {
    if number < 3 { 1 << (4 + number) } else { 1 }
}

extern "C" fn enable_timer_irq(number: u32) -> u32 {
    // SAFETY: the interrupt mask.
    unsafe { write_volatile(I_MASK, read_volatile(I_MASK) | line(number & 3)) }
    u32::from(number < 3)
}

extern "C" fn disable_timer_irq(number: u32) -> u32 {
    // SAFETY: the interrupt mask.
    unsafe { write_volatile(I_MASK, read_volatile(I_MASK) & !line(number & 3)) }
    1
}

extern "C" fn restart_timer(number: u32) -> u32 {
    if number > 2 {
        return 0;
    }
    // SAFETY: the counter of a timer that exists.
    unsafe { write_volatile(timer(number, 0), 0) }
    1
}

/// For what has nothing to do: there are no disc handlers to remove, and the
/// card functions need no setting up.
extern "C" fn nothing() {}

extern "C" fn bzero(to: *mut u8, length: usize) -> *mut u8 {
    memset(to, 0, length)
}

/// `memcpy` with the addresses the other way round. It returns the source.
extern "C" fn bcopy(from: *const u8, to: *mut u8, length: usize) -> *const u8 {
    if !from.is_null() {
        memcpy(to, from, length);
    }
    from
}

/// `bcmp` and `memcmp`, with the bug of the console: after the first bytes
/// that differ, it is the difference of the two that follow them.
extern "C" fn bcmp(a: *const u8, b: *const u8, length: usize) -> i32 {
    if a.is_null() || b.is_null() || length > i32::MAX as usize {
        return 0;
    }
    for n in 0..length {
        // SAFETY: the caller gives two ranges of that length; the byte after
        // is read as the console does.
        unsafe {
            if read_volatile(a.wrapping_add(n)) != read_volatile(b.wrapping_add(n)) {
                return i32::from(read_volatile(a.wrapping_add(n + 1)))
                    - i32::from(read_volatile(b.wrapping_add(n + 1)));
            }
        }
    }
    0
}

/// Sends one command word to the GPU when it can take one.
extern "C" fn gpu_command(word: u32) {
    // SAFETY: the status and command ports of the GPU.
    unsafe {
        while read_volatile(0x1F80_1814 as *const u32) & 1 << 26 == 0 {}
        write_volatile(0x1F80_1810 as *mut u32, word);
    }
}

extern "C" fn c_table() -> u32 {
    (&raw const crate::C_TABLE) as u32
}

extern "C" fn b_table() -> u32 {
    crate::B_TABLE as u32
}

/// Printing goes to a debugging port that a console does not have; emulators
/// see the call itself.
extern "C" fn putchar(_letter: u32) {}

extern "C" fn puts(_text: *const u8) {}

extern "C" fn abs(value: i32) -> i32 {
    value.wrapping_abs()
}

/// Skips blanks, takes a minus sign and the prefixes of other bases.
extern "C" fn atoi(mut text: *const u8) -> i32 {
    if text.is_null() {
        return 0;
    }
    // SAFETY: the caller gives a string that ends in a zero, and reading stops
    // at the first byte that is no part of a number.
    let at = |text: *const u8| unsafe { *text };
    let next = |text: *const u8| text.wrapping_add(1);
    while matches!(at(text), 9..=13 | b' ') {
        text = next(text);
    }
    let negative = at(text) == b'-';
    if negative {
        text = next(text);
    }
    let mut base = 10;
    if at(text) == b'0' {
        (base, text) = match at(next(text)) {
            b'x' | b'X' => (16, next(next(text))),
            b'b' | b'B' => (2, next(next(text))),
            _ => (8, next(text)),
        };
    }
    let mut value = 0i32;
    while let Some(digit) = char::from(at(text)).to_digit(base) {
        value = value.wrapping_mul(base as i32).wrapping_add(digit as i32);
        text = next(text);
    }
    if negative {
        value.wrapping_neg()
    } else {
        value
    }
}

extern "C" fn strlen(text: *const u8) -> usize {
    if text.is_null() {
        return 0;
    }
    let mut length = 0;
    // SAFETY: the caller gives a string that ends in a zero.
    while unsafe { *text.wrapping_add(length) } != 0 {
        length += 1;
    }
    length
}

/// Copies `length` bytes forwards.
///
/// # Safety
/// Both ranges must be memory.
unsafe fn copy(to: *mut u8, from: *const u8, length: usize) {
    for n in 0..length {
        // SAFETY: promised by the caller.
        unsafe { write_volatile(to.wrapping_add(n), *from.wrapping_add(n)) }
    }
}

extern "C" fn strcpy(to: *mut u8, from: *const u8) -> *mut u8 {
    if to.is_null() || from.is_null() {
        return null_mut();
    }
    // SAFETY: the caller gives a string and room for it.
    unsafe { copy(to, from, strlen(from) + 1) }
    to
}

/// Fills the rest with zeros, or leaves the copy unterminated if it is full.
extern "C" fn strncpy(to: *mut u8, from: *const u8, most: usize) -> *mut u8 {
    if to.is_null() || from.is_null() {
        return null_mut();
    }
    let length = strlen(from).min(most);
    // SAFETY: the caller gives room for `most` bytes.
    unsafe {
        copy(to, from, length);
        for n in length..most {
            write_volatile(to.wrapping_add(n), 0);
        }
    }
    to
}

extern "C" fn strcat(to: *mut u8, from: *const u8) -> *mut u8 {
    if to.is_null() || from.is_null() {
        return null_mut();
    }
    strcpy(to.wrapping_add(strlen(to)), from);
    to
}

extern "C" fn strncat(to: *mut u8, from: *const u8, most: usize) -> *mut u8 {
    if to.is_null() || from.is_null() {
        return null_mut();
    }
    let end = to.wrapping_add(strlen(to));
    let length = strlen(from).min(most);
    // SAFETY: the caller gives room for what is appended and its zero.
    unsafe {
        copy(end, from, length);
        write_volatile(end.wrapping_add(length), 0);
    }
    to
}

extern "C" fn strncmp(a: *const u8, b: *const u8, most: usize) -> i32 {
    if a.is_null() || b.is_null() {
        return i32::from(!a.is_null()) - i32::from(!b.is_null());
    }
    for n in 0..most {
        // SAFETY: both are strings, and reading stops at the end of either.
        let (x, y) = unsafe { (*a.wrapping_add(n), *b.wrapping_add(n)) };
        if x != y || x == 0 {
            return i32::from(x as i8) - i32::from(y as i8);
        }
    }
    0
}

extern "C" fn strcmp(a: *const u8, b: *const u8) -> i32 {
    strncmp(a, b, usize::MAX)
}

extern "C" fn strchr(text: *const u8, wanted: u32) -> *const u8 {
    if text.is_null() {
        return null();
    }
    let mut at = text;
    loop {
        // SAFETY: the caller gives a string that ends in a zero.
        let byte = unsafe { *at };
        if byte == wanted as u8 {
            return at;
        }
        if byte == 0 {
            return null();
        }
        at = at.wrapping_add(1);
    }
}

extern "C" fn strrchr(text: *const u8, wanted: u32) -> *const u8 {
    if text.is_null() {
        return null();
    }
    let mut found = null();
    for n in 0..=strlen(text) {
        let at = text.wrapping_add(n);
        // SAFETY: within the string and its zero.
        if unsafe { *at } == wanted as u8 {
            found = at;
        }
    }
    found
}

extern "C" fn toupper(letter: u32) -> u32 {
    u32::from((letter as u8).to_ascii_uppercase())
}

extern "C" fn tolower(letter: u32) -> u32 {
    u32::from((letter as u8).to_ascii_lowercase())
}

extern "C" fn memcpy(to: *mut u8, from: *const u8, length: usize) -> *mut u8 {
    if to.is_null() || length > i32::MAX as usize {
        return null_mut();
    }
    // SAFETY: the caller gives two ranges of that length.
    unsafe { copy(to, from, length) }
    to
}

extern "C" fn memset(to: *mut u8, value: u32, length: usize) -> *mut u8 {
    // As the console does, against psx-spx: nothing to set also gives null.
    if to.is_null() || length == 0 || length > i32::MAX as usize {
        return null_mut();
    }
    for n in 0..length {
        // SAFETY: the caller gives a range of that length.
        unsafe { write_volatile(to.wrapping_add(n), value as u8) }
    }
    to
}

extern "C" fn memchr(from: *const u8, wanted: u32, length: usize) -> *const u8 {
    if from.is_null() || length > i32::MAX as usize {
        return null();
    }
    (0..length)
        .map(|n| from.wrapping_add(n))
        // SAFETY: the caller gives a range of that length.
        .find(|&at| unsafe { *at } == wanted as u8)
        .unwrap_or(null())
}

static mut SEED: u32 = 0;

extern "C" fn rand() -> u32 {
    // SAFETY: the kernel runs one thing at a time.
    unsafe {
        SEED = SEED.wrapping_mul(0x41C6_4E6D).wrapping_add(0x3039);
        (SEED >> 16) & 0x7FFF
    }
}

extern "C" fn srand(seed: u32) {
    // SAFETY: the kernel runs one thing at a time.
    unsafe { SEED = seed }
}
