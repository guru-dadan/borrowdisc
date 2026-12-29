//! The BIOS: reset, kernel tables and the first kernel functions.
//!
//! Written from the descriptions in psx-spx, not from any other BIOS:
//! <https://psx-spx.consoledev.net/kernelbios/> and
//! <https://psx-spx.consoledev.net/memorycontrol/>
//!
//! Not there yet: most of the threads, controllers, the files of the disc as
//! the kernel offers them to programs, memory cards and fonts.

#![no_std]
#![no_main]
#![feature(asm_experimental_arch)]

use core::ptr::{read_volatile, write_volatile};

use borrowbios::{print, print_hex};

mod cache;
mod card;
mod disc;
mod events;
mod exceptions;
mod exec;
mod files;
mod fixed;
mod format;
mod kernel;
mod pad;
mod patches;
mod shell;

// The console starts here. The first write sets how the ROM itself is read.
core::arch::global_asm!(
    ".section .boot,\"ax\",@progbits",
    ".set noreorder",
    ".globl __reset",
    "__reset:",
    "lui $8, 0x0013",
    "ori $8, $8, 0x243F",
    ".set noat",
    "lui $1, 0x1F80",
    "sw $8, 0x1010($1)",
    ".set at",
    // Interrupts off, cache not isolated, vectors in RAM.
    "mtc0 $0, $12",
    "nop",
    "li $29, 0x801FFF00",
    "li $30, 0x801FFF00",
    "la $8, __start",
    "jr $8",
    "nop",
    // Kernel calls: look the function up in its table. r9 is left as it is
    // for the functions that are not there.
    ".globl __call_a",
    "__call_a:",
    "sltiu $8, $9, 0xC0",
    "beqz $8, __missing_a",
    "sll $8, $9, 2",
    "lui $10, 0x8000",
    "addu $8, $8, $10",
    "lw $8, 0x200($8)",
    "nop",
    "jr $8",
    "nop",
    ".globl __call_b",
    "__call_b:",
    "sltiu $8, $9, 0x60",
    "beqz $8, __missing_b",
    "sll $8, $9, 2",
    "lui $10, 0x8000",
    "addu $8, $8, $10",
    "lw $8, 0x800($8)",
    "nop",
    "jr $8",
    "nop",
    ".globl __call_c",
    "__call_c:",
    "sltiu $8, $9, 0x20",
    "beqz $8, __missing_c",
    "sll $8, $9, 2",
    "la $10, C_TABLE",
    "addu $8, $8, $10",
    "lw $8, 0($8)",
    "nop",
    "jr $8",
    "nop",
    ".globl __missing_a",
    "__missing_a:",
    "move $4, $9",
    "j missing",
    "li $5, 0xA",
    ".globl __missing_b",
    "__missing_b:",
    "move $4, $9",
    "j missing",
    "li $5, 0xB",
    ".globl __missing_c",
    "__missing_c:",
    "move $4, $9",
    "j missing",
    "li $5, 0xC",
    ".set reorder",
);

unsafe extern "C" {
    fn __call_a();
    fn __call_b();
    fn __call_c();
    fn __missing_a();
    fn __missing_b();
    fn __missing_c();
    static __bss_start: u32;
    static __bss_end: u32;
}

const A_TABLE: *mut usize = 0x8000_0200 as *mut usize;
const B_TABLE: *mut usize = 0x8000_0800 as *mut usize;
/// `B(17h)` and the way to the B functions, in RAM below 1000h: a program
/// follows the vector at B0h to the second instruction of the function there,
/// takes the table from it and `B(17h)` from the table, and writes over the
/// start of that function.
const RETURN: u32 = 0x8000_0500;
const DISPATCH_B: u32 = 0x8000_05E0;

#[unsafe(no_mangle)]
static mut C_TABLE: [usize; 0x20] = [0; 0x20];

/// # Safety
/// `address` must be a register or a free word of memory.
unsafe fn store(address: u32, value: u32) {
    // SAFETY: promised by the caller.
    unsafe { write_volatile(address as *mut u32, value) }
}

/// Puts a jump to `target` at `address`: `lui`, `ori`, `jr` and a `nop`,
/// through a register that may be lost.
///
/// # Safety
/// The four words at `address` must be free for it.
unsafe fn jump_at(address: u32, register: u32, target: usize) {
    let target = target as u32;
    let code = [
        0x3C00_0000 | register << 16 | target >> 16,
        0x3400_0000 | register << 21 | register << 16 | (target & 0xFFFF),
        register << 21 | 8,
        0,
    ];
    for (word, at) in code.into_iter().zip((address..).step_by(4)) {
        // SAFETY: promised by the caller.
        unsafe { store(at, word) }
    }
}

/// How the buses of the console are set up.
///
/// UNVERIFIED on a console: the values psx-spx lists as the usual ones.
fn set_up_memory() {
    for (address, value) in [
        (0x1F80_1000, 0x1F00_0000),
        (0x1F80_1004, 0x1F80_2000),
        (0x1F80_1008, 0x0013_243F),
        (0x1F80_100C, 0x0000_3022),
        (0x1F80_1014, 0x2009_31E1),
        (0x1F80_1018, 0x0002_0843),
        (0x1F80_101C, 0x0007_0777),
        (0x1F80_1020, 0x0003_1125),
        (0x1F80_1060, 0x0000_0B88),
        // Cache control, as the BIOS restores it after flushing.
        (0xFFFE_0130, 0x0001_E988),
    ] {
        // SAFETY: these are registers.
        unsafe { store(address, value) }
    }
}

/// Clears the variables of the kernel.
///
/// # Safety
/// Only before anything uses a static.
unsafe fn clear_variables() {
    // SAFETY: the linker script lays the range out, word by word.
    unsafe {
        let mut to = &raw const __bss_start as *mut u32;
        while to.cast_const() < &raw const __bss_end {
            write_volatile(to, 0);
            to = to.add(1);
        }
    }
}

/// Puts the start of `ReturnFromException` and of the B functions into RAM.
///
/// # Safety
/// Nothing may be using that memory.
unsafe fn set_up_low_memory() {
    // SAFETY: promised by the caller.
    unsafe {
        // The first five instructions leave the current thread in r26; a
        // program that replaces them comes back after them.
        for (n, word) in [
            0x241A_0100, // li    r26, 100h
            0x8F5A_0008, // lw    r26, 8(r26)
            0,
            0x8F5A_0000, // lw    r26, 0(r26)
            0,
        ]
        .into_iter()
        .enumerate()
        {
            store(RETURN + 4 * n as u32, word);
        }
        jump_at(
            RETURN + 0x14,
            27,
            exceptions::__return_from_exception as *const () as usize,
        );
        store(DISPATCH_B, 0x3C08_8000); // lui   r8, 8000h
        store(DISPATCH_B + 4, 0x2508_0000 | (B_TABLE as u32 & 0xFFF)); // addiu
        jump_at(DISPATCH_B + 8, 8, __call_b as *const () as usize);
    }
}

/// Gives the kernel its variables, tables and vectors.
///
/// # Safety
/// With interrupts off, and nothing of the kernel in use.
unsafe fn set_up_kernel() {
    // SAFETY: promised by the caller.
    unsafe {
        clear_variables();
        let b_table = B_TABLE;
        for n in 0..0xC0 {
            write_volatile(A_TABLE.add(n), __missing_a as *const () as usize);
        }
        for n in 0..0x60 {
            write_volatile(b_table.add(n), __missing_b as *const () as usize);
        }
        let c_table = &raw mut C_TABLE as *mut usize;
        for n in 0..0x20 {
            write_volatile(c_table.add(n), __missing_c as *const () as usize);
        }
        kernel::install(A_TABLE, b_table, c_table);
        // Programs look the exception handler up here.
        write_volatile(
            c_table.add(6),
            exceptions::__exception as *const () as usize,
        );
        exceptions::set_up();
        // At an exception only r26 and r27 are free.
        jump_at(
            0x8000_0080,
            26,
            exceptions::__exception as *const () as usize,
        );
        jump_at(0x8000_00A0, 8, __call_a as *const () as usize);
        jump_at(0x8000_00B0, 8, DISPATCH_B as usize);
        set_up_low_memory();
        write_volatile(b_table.add(0x17), RETURN as usize);
        cache::__flush_cache();
        jump_at(0x8000_00C0, 8, __call_c as *const () as usize);
    }
}

#[unsafe(no_mangle)]
extern "C" fn __start() -> ! {
    set_up_memory();
    // SAFETY: nothing has run that could use a static or kernel memory.
    unsafe { set_up_kernel() }
    print(concat!("BorrowBios ", env!("CARGO_PKG_VERSION"), "\n").as_bytes());
    start_shell()
}

/// Goes through 0x80030000, where a console has its menu and where emulators
/// wait before putting a program in memory.
fn start_shell() -> ! {
    // SAFETY: nothing is kept that high in memory yet.
    unsafe {
        jump_at(0x8003_0000, 8, shell::shell as *const () as usize);
        core::mem::transmute::<usize, extern "C" fn() -> !>(0x8003_0000)()
    }
}

fn halt() -> ! {
    loop {
        // SAFETY: reads the interrupt status, which does nothing; it keeps the
        // loop from being removed.
        unsafe { read_volatile(0x1F80_1070 as *const u32) };
    }
}

/// A kernel function this BIOS does not have.
#[unsafe(no_mangle)]
extern "C" fn missing(number: u32, table: u32) -> u32 {
    print(b"Missing kernel function ");
    print(&[b"0123456789ABCDEF"[table as usize & 0xF], b'(']);
    print_hex(number);
    print(b")\n");
    0
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    halt()
}
