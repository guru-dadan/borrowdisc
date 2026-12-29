//! What is on screen until a disc starts: there is no menu, only the name and,
//! while there is no disc to start, a request for one.
//! GPU commands are those of <https://psx-spx.consoledev.net/graphicsprocessingunitgpu/>

use core::ptr::write_volatile;

use borrowbios::print;

use crate::disc;

const GP0: *mut u32 = 0x1F80_1810 as *mut u32;
const GP1: *mut u32 = 0x1F80_1814 as *mut u32;

const BACKGROUND: u32 = 0x40_2810;
const TITLE: u32 = 0xFF_FFFF;
const REQUEST: u32 = 0x40_C0FF;

fn send(port: *mut u32, value: u32) {
    // SAFETY: a port of the GPU.
    unsafe { write_volatile(port, value) }
}

fn rectangle(colour: u32, x: u32, y: u32, width: u32, height: u32) {
    send(GP0, 0x6000_0000 | colour);
    send(GP0, y << 16 | x);
    send(GP0, height << 16 | width);
}

/// The rows of a letter, five dots wide, for the letters that are used.
fn rows(letter: u8) -> [u8; 7] {
    match letter {
        b'0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        b'1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        b'2' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
        b'3' => [0x1E, 0x01, 0x01, 0x0E, 0x01, 0x01, 0x1E],
        b'4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        b'5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        b'6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        b'7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        b'8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        b'9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        b'.' => [0, 0, 0, 0, 0, 0x0C, 0x0C],
        b'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        b'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        b'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        b'D' => [0x1E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1E],
        b'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        b'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        b'N' => [0x11, 0x19, 0x19, 0x15, 0x13, 0x13, 0x11],
        b'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        b'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        b'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        b'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        b'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x15, 0x0A],
        _ => [0; 7],
    }
}

/// A line of capitals, digits and dots in the middle of the screen, each dot `size` wide.
fn line(text: &[u8], y: u32, size: u32, colour: u32) {
    // A letter and the gap after it are six dots.
    let mut x = (320 - (text.len() as u32 * 6 - 1) * size) / 2;
    for &letter in text {
        for (row, dots) in rows(letter).into_iter().enumerate() {
            for column in 0..5 {
                if dots & 0x10 >> column != 0 {
                    rectangle(colour, x + column * size, y + row as u32 * size, size, size);
                }
            }
        }
        x += 6 * size;
    }
}

fn show() {
    send(GP1, 0x0000_0000); // Reset.
    send(GP1, 0x0800_0001); // 320 by 240.
    send(GP1, 0x0300_0000); // Display on.
    send(GP0, 0xE100_0400); // Draw to what is shown.
    send(GP0, 0xE300_0000); // The drawing area is the screen.
    send(GP0, 0xE400_0000 | 239 << 10 | 319);
    send(GP0, 0xE500_0000); // No offset.
    rectangle(BACKGROUND, 0, 0, 320, 240);
    line(b"BORROWBIOS", 90, 4, TITLE);
    line(env!("CARGO_PKG_VERSION").as_bytes(), 215, 2, TITLE);
}

/// Starts the disc, waiting for one if need be: the lid can be opened and a
/// disc put in at any time.
pub extern "C" fn shell() -> ! {
    show();
    let mut asked = false;
    loop {
        disc::boot();
        if !asked {
            line(b"INSERT A DISC", 150, 2, REQUEST);
            print(b"No disc that can be started.\n");
            asked = true;
        }
        // About a second, so that the drive is left alone to spin up.
        for n in 0..3_000_000u32 {
            core::hint::black_box(n);
        }
    }
}
