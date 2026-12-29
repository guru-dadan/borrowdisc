//! Calls the functions that load and start programs and prints what comes of
//! them. Run it with exectest.iso in the drive, on this BIOS and on a
//! console's, and compare.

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
    "nop",
    ".set reorder",
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {
        core::hint::spin_loop();
    }
}

fn line(label: &[u8], value: u32) {
    print(label);
    print(b" ");
    print_hex(value);
    print(b"\n");
}

#[unsafe(no_mangle)]
extern "C" fn main() -> ! {
    static mut HEADER: [u32; 32] = [0; 32];
    let header = (&raw mut HEADER).cast::<u32>();
    let child = c"cdrom:\\CHILD.EXE;1".as_ptr().cast();
    let missing = c"cdrom:\\NOTHING.EXE;1".as_ptr().cast();
    // SAFETY: the header has room, and the child lies away from this program.
    unsafe {
        // Leave the critical section, then get the drive ready.
        core::arch::asm!("li $4, 2", "syscall", out("$4") _);
        cd_init();
        line(b"load test missing", load_test(missing, header));
        line(b"load test", load_test(child, header));
        for (n, label) in [
            &b"entry"[..],
            b"gp",
            b"text",
            b"text size",
            b"data",
            b"data size",
            b"zeros",
            b"zeros size",
            b"stack",
            b"stack offset",
        ]
        .into_iter()
        .enumerate()
        {
            line(label, header.add(n).read_volatile());
        }
        let text = header.add(2).read_volatile() as *mut u32;
        text.write_volatile(0);
        line(b"left alone by load test", text.read_volatile());
        line(b"load", load(child, header));
        flush_cache();
        header.add(8).write_volatile(0x801F_0000);
        header.add(9).write_volatile(0x100);
        line(b"exec returned", exec(header, 5, 6));
        load_exec(child, 0x801F_FF00, 0);
    }
    print(b"load exec came back\nend\n");
    loop {
        core::hint::spin_loop();
    }
}
