//! Starting another program from a running one.
//! Source: <https://psx-spx.consoledev.net/kernelbios/>

use core::ptr::{read_volatile, write_volatile};

use crate::cache::__flush_cache;
use crate::card::alone;
use crate::disc;
use crate::files::on_disc;

/// What the header of a program says from its byte 10h on, and after it the
/// room where `Exec` keeps the registers of its caller.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Header {
    pub entry: u32,
    pub gp: u32,
    pub text: u32,
    pub text_size: u32,
    pub data: u32,
    pub data_size: u32,
    pub zeros: u32,
    pub zeros_size: u32,
    pub stack: u32,
    pub stack_offset: u32,
    pub kept: [u32; 5],
}

pub const EMPTY: Header = Header {
    entry: 0,
    gp: 0,
    text: 0,
    text_size: 0,
    data: 0,
    data_size: 0,
    zeros: 0,
    zeros_size: 0,
    stack: 0,
    stack_offset: 0,
    kept: [0; 5],
};

// Exec(header, first, second): zeros what the program asks for, sets its stack
// and gp, calls it and, if it comes back, returns 1.
core::arch::global_asm!(
    ".section .text.exec,\"ax\",@progbits",
    ".set noreorder",
    ".globl __exec",
    "__exec:",
    "sw $29, 0x28($4)",
    "sw $30, 0x2C($4)",
    "sw $28, 0x30($4)",
    "sw $31, 0x34($4)",
    "sw $16, 0x38($4)",
    "move $16, $4",
    "lw $8, 0x18($4)",
    "lw $9, 0x1C($4)",
    "nop", // A load is not there for the next instruction.
    "1:",
    "beqz $9, 2f",
    "nop",
    "sb $0, 0($8)",
    "addiu $8, $8, 1",
    "b 1b",
    "addiu $9, $9, -1",
    "2:",
    "lw $10, 0x20($4)",
    "lw $11, 0x24($4)",
    "beqz $10, 3f",
    "nop",
    "addu $29, $10, $11",
    "move $30, $29",
    "3:",
    "lw $28, 0x04($4)",
    "lw $12, 0x00($4)",
    "move $4, $5",
    "jalr $12",
    "move $5, $6",
    "lw $29, 0x28($16)",
    "lw $30, 0x2C($16)",
    "lw $28, 0x30($16)",
    "lw $31, 0x34($16)",
    "lw $16, 0x38($16)",
    "jr $31",
    "li $2, 1",
    ".set reorder",
);

unsafe extern "C" {
    pub fn __exec(header: *mut Header, first: u32, second: u32) -> u32;
}

/// Reads a program of the disc, or only its header.
fn read(path: *const u8, header: *mut Header, body: bool) -> u32 {
    // SAFETY: the program gave a string.
    let Some(name) = (unsafe { on_disc(path) }) else {
        return 0;
    };
    let mut found = EMPTY;
    // Without interrupts, so that the handlers of the program leave the drive
    // to this.
    let read = alone(|| {
        let read = disc::start() && disc::program(name, &mut found, body);
        // Nothing of the drive is left pending for them.
        // SAFETY: the status register of the interrupt controller.
        unsafe { write_volatile(0x1F80_1070 as *mut u32, !(1 << 2)) }
        read
    });
    if !read {
        return 0;
    }
    // SAFETY: the program gave room for a header.
    unsafe { write_volatile(header, found) }
    if body {
        // SAFETY: invalidates the cache and nothing else.
        unsafe { __flush_cache() }
    }
    1
}

pub extern "C" fn load_test(path: *const u8, header: *mut Header) -> u32 {
    read(path, header, false)
}

pub extern "C" fn load(path: *const u8, header: *mut Header) -> u32 {
    read(path, header, true)
}

/// Loads a program over the one that runs and starts it with 1 and 0.
pub extern "C" fn load_exec(path: *const u8, stack: u32, offset: u32) {
    static mut PATH: [u8; 64] = [0; 64];
    static mut HEADER: Header = EMPTY;
    let kept = (&raw mut PATH).cast::<u8>();
    let header = &raw mut HEADER;
    // SAFETY: the new program may be loaded over the string, so it is kept in
    // the kernel first.
    unsafe {
        for n in 0..63 {
            let byte = read_volatile(path.add(n));
            write_volatile(kept.add(n), byte);
            if byte == 0 {
                break;
            }
        }
    }
    if load(kept, header) != 0 {
        // SAFETY: the header was just filled, and the program is in memory.
        unsafe {
            (*header).stack = stack;
            (*header).stack_offset = offset;
            // ExitCriticalSection: the program starts with interrupts on.
            core::arch::asm!("li $4, 2", "syscall", out("$4") _);
            __exec(header, 1, 0);
        }
    }
    // As on a console, the program of the disc is started again.
    disc::boot();
    crate::halt()
}
