//! The program that exectest.exe loads: it prints what it was started with.
//! Started with 1, as `LoadExec` does, it stays; else it returns.

#![no_std]
#![no_main]
#![feature(asm_experimental_arch)]

use borrowbios::*;

core::arch::global_asm!(
    ".section .start,\"ax\",@progbits",
    ".set noreorder",
    ".globl __start",
    "__start:",
    "j main",
    "move $6, $29",
    ".set reorder",
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {
        core::hint::spin_loop();
    }
}

#[unsafe(no_mangle)]
extern "C" fn main(first: u32, second: u32, stack: u32) {
    for (label, value) in [
        (&b"child first "[..], first),
        (b"child second ", second),
        (b"child stack ", stack),
    ] {
        print(label);
        print_hex(value);
        print(b"\n");
    }
    if first == 1 {
        print(b"end\n");
        loop {
            core::hint::spin_loop();
        }
    }
}
