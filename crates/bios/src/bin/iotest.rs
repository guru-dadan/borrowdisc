//! Calls the controller functions and the file functions for the disc and
//! prints what comes of them. Run it with exectest.iso in the drive and
//! controllers in both ports, on this BIOS and on a console's, and compare.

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

fn wait() {
    for n in 0..1_000_000u32 {
        core::hint::black_box(n);
    }
}

static mut PAD: [[u32; 16]; 2] = [[0; 16]; 2];
static mut BUTTONS: u32 = 0;
static mut DATA: [u32; 2048] = [0; 2048];
static mut ENTRY: [u32; 16] = [0; 16];

unsafe fn pads(label: &[u8]) {
    print(label);
    print(b"\n");
    for port in 0..2 {
        // SAFETY: the buffers the kernel was given.
        unsafe {
            let buffer = (&raw const PAD).cast::<u32>().add(port * 16);
            line(b"  buffer", buffer.read_volatile());
            line(b"  more", buffer.add(1).read_volatile());
        }
    }
}

fn open_file(path: &core::ffi::CStr, mode: u32) -> u32 {
    // SAFETY: the path ends in a zero.
    unsafe { open(path.as_ptr().cast(), mode) }
}

/// Turns interrupts off, calls, and prints whether they are on afterwards.
fn interrupts(label: &[u8], call: impl FnOnce()) {
    let status: u32;
    // SAFETY: `EnterCriticalSection`.
    unsafe { core::arch::asm!("li $4, 1", "syscall", out("$4") _) };
    call();
    // SAFETY: reads the status register; then `ExitCriticalSection`.
    unsafe {
        core::arch::asm!("mfc0 $8, $12", "nop", out("$8") status);
        core::arch::asm!("li $4, 2", "syscall", out("$4") _);
    }
    line(label, status & 0x401);
}

#[unsafe(no_mangle)]
extern "C" fn main() -> ! {
    let first = (&raw mut PAD).cast::<u8>();
    let buttons = &raw mut BUTTONS;
    let data = (&raw mut DATA).cast::<u8>();
    let entry = (&raw mut ENTRY).cast::<u8>();
    // SAFETY: the buffers are large enough for what is asked of them.
    unsafe {
        let second = first.add(64);
        core::arch::asm!("li $4, 2", "syscall", out("$4") _);
        first.write_bytes(0xAA, 128);
        init_pad(first, 0x22, second, 0x22);
        pads(b"after init");
        start_pad();
        start_pad();
        wait();
        pads(b"after start");
        stop_pad();
        first.write_bytes(0xAA, 128);
        wait();
        pads(b"after stop");
        line(b"pad init bad", pad_init(0, buttons, 0, 0));
        buttons.write_volatile(0x1234_5678);
        line(b"pad init", pad_init(0x2000_0001, buttons, 0, 0));
        wait();
        line(b"buttons", buttons.read_volatile());
        stop_pad();

        cd_init();
        let file = open_file(c"cdrom:\\DATA.BIN;1", 1);
        line(b"open", file);
        line(b"open missing", open_file(c"cdrom:\\NOTHING;1", 1));
        line(b"errno", get_errno());
        data.write_bytes(0, 8192);
        line(b"read one", read(file, data, 2048));
        line(b"word", data.cast::<u32>().read_volatile());
        line(b"read on", read(file, data, 2048));
        line(b"word", data.cast::<u32>().read_volatile());
        line(b"seek", lseek(file, 0, 0));
        line(b"read two", read(file, data, 4096));
        line(b"word", data.add(2048).cast::<u32>().read_volatile());
        line(b"seek", lseek(file, 0, 0));
        line(b"read odd", read(file, data, 100));
        line(b"errno", get_errno());
        line(b"position", lseek(file, 0, 1));
        line(b"seek end", lseek(file, 6144, 0));
        line(b"read past end", read(file, data, 2048));
        line(b"errno", get_errno());
        line(b"close", close(file));
        let relative = open_file(c"cdrom:DATA.BIN", 1);
        line(b"open without slash or version", relative);
        close(relative);
        line(b"cd", cd(c"cdrom:\\SUB".as_ptr().cast()));
        let inner = open_file(c"cdrom:INNER.TXT;1", 1);
        line(b"open in folder", inner);
        close(inner);
        cd(c"cdrom:\\".as_ptr().cast());
        let mut found = firstfile(c"cdrom:\\*".as_ptr().cast(), entry);
        while !found.is_null() {
            puts(found);
            line(b"  attributes", found.add(20).cast::<u32>().read_volatile());
            line(b"  size", found.add(24).cast::<u32>().read_volatile());
            line(b"  sector", found.add(32).cast::<u32>().read_volatile());
            found = nextfile(entry);
        }
        line(b"lbn", cd_get_lbn(c"cdrom:\\DATA.BIN;1".as_ptr().cast()));
        line(
            b"lbn without device",
            cd_get_lbn(c"\\DATA.BIN;1".as_ptr().cast()),
        );
        let short = open_file(c"cdrom:\\SYSTEM.CNF;1", 1);
        line(b"read short file", read(short, data, 2048));
        line(b"position", lseek(short, 0, 1));
        line(b"read again", read(short, data, 2048));
        line(b"errno", get_errno());
        close(short);
        data.write_bytes(0, 4096);
        line(b"read sector", cd_read_sector(1, 16, data));
        line(b"word", data.cast::<u32>().read_volatile());
    }
    // SAFETY: the same buffers as above.
    unsafe {
        interrupts(b"init pad leaves", || {
            init_pad(first, 0x22, first.add(64), 0x22);
        });
        interrupts(b"start pad leaves", || {
            start_pad();
        });
        stop_pad();
        interrupts(b"pad init leaves", || {
            pad_init(0x2000_0001, buttons, 0, 0);
        });
        stop_pad();
        interrupts(b"cd init leaves", || cd_init());
    }
    print(b"end\n");
    loop {
        core::hint::spin_loop();
    }
}
