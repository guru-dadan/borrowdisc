//! printf, which games use for their messages.

use core::ptr::read_volatile;

use borrowbios::print;

// The first four arguments go where the caller has left room for them, so that
// all of them lie one after another.
core::arch::global_asm!(
    ".section .text.printf,\"ax\",@progbits",
    ".set noreorder",
    ".globl __printf",
    "__printf:",
    "sw $4, 0($29)",
    "sw $5, 4($29)",
    "sw $6, 8($29)",
    "sw $7, 12($29)",
    "j format",
    "move $4, $29",
    ".set reorder",
);

unsafe extern "C" {
    pub fn __printf();
}

/// The digits of a number in a base, padded to `width`.
fn number(mut value: u32, base: u32, minus: bool, width: usize, pad: u8, capital: bool) {
    let mut digits = [0u8; 12];
    let mut at = digits.len();
    loop {
        at -= 1;
        let digit = char::from_digit(value % base, base).unwrap_or('?') as u8;
        digits[at] = if capital {
            digit.to_ascii_uppercase()
        } else {
            digit
        };
        value /= base;
        if value == 0 {
            break;
        }
    }
    let length = digits.len() - at + usize::from(minus);
    // A minus goes before zeros but after blanks.
    if minus && pad == b'0' {
        print(b"-");
    }
    for _ in length..width {
        print(&[pad]);
    }
    if minus && pad != b'0' {
        print(b"-");
    }
    print(&digits[at..]);
}

/// Handles `%c %s %d %i %u %x %X %o %p` with a width and a leading zero.
#[unsafe(no_mangle)]
extern "C" fn format(arguments: *const u32) {
    let mut next = arguments;
    let mut argument = || {
        // SAFETY: the arguments lie one after another; a wrong format reads
        // further up the stack, as on a console.
        let value = unsafe { read_volatile(next) };
        next = next.wrapping_add(1);
        value
    };
    // SAFETY: the format is a string that ends in a zero.
    let byte = |at: *const u8| unsafe { *at };
    let mut at = argument() as *const u8;
    if at.is_null() {
        return;
    }
    while byte(at) != 0 {
        let mut letter = byte(at);
        at = at.wrapping_add(1);
        if letter != b'%' {
            print(&[letter]);
            continue;
        }
        let pad = if byte(at) == b'0' { b'0' } else { b' ' };
        let mut width = 0;
        loop {
            letter = byte(at);
            if letter == 0 {
                return;
            }
            at = at.wrapping_add(1);
            match letter {
                b'0'..=b'9' => width = width * 10 + usize::from(letter - b'0'),
                b'l' | b'h' | b'-' | b'+' | b' ' | b'.' => {}
                _ => break,
            }
        }
        match letter {
            b'c' => print(&[argument() as u8]),
            b's' => {
                let mut text = argument() as *const u8;
                while !text.is_null() && byte(text) != 0 {
                    print(&[byte(text)]);
                    text = text.wrapping_add(1);
                }
            }
            b'd' | b'i' => {
                let value = argument() as i32;
                number(value.unsigned_abs(), 10, value < 0, width, pad, false);
            }
            b'u' => number(argument(), 10, false, width, pad, false),
            b'x' | b'p' => number(argument(), 16, false, width, pad, false),
            b'X' => number(argument(), 16, false, width, pad, true),
            b'o' => number(argument(), 8, false, width, pad, false),
            _ => print(&[letter]),
        }
    }
}
