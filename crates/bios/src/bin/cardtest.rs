//! Calls the memory card functions of the kernel and prints what they return
//! and which events they deliver. Run it with a card in the first slot, on this
//! BIOS and on a console's, and compare.
//!
//! Known difference: after reading or writing a single sector SCPH-1001 was
//! seen to deliver no event, while this BIOS delivers the ones psx-spx lists.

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

const CLASSES: [u32; 2] = [0xF400_0001, 0xF000_0011];
const SPECS: [u32; 4] = [0x0004, 0x0100, 0x2000, 0x8000];

/// The events delivered since the last look, as one bit each.
fn delivered(events: &[[u32; 4]; 2]) -> u32 {
    // What goes on by itself on a console needs a moment.
    for n in 0..8_000_000u32 {
        core::hint::black_box(n);
    }
    let mut bits = 0;
    for (class, row) in events.iter().enumerate() {
        for (spec, &event) in row.iter().enumerate() {
            // SAFETY: an event this program opened.
            bits |= unsafe { test_event(event) } << (class * 4 + spec);
        }
    }
    bits
}

#[unsafe(no_mangle)]
extern "C" fn main() -> ! {
    static mut DATA: [u32; 2048] = [0; 2048];
    static mut ENTRY: [u32; 16] = [0; 16];
    let data = (&raw mut DATA).cast::<u8>();
    let entry = (&raw mut ENTRY).cast::<u8>();
    // SAFETY: the buffers are large enough for what is asked of them.
    unsafe {
        let mut events = [[0; 4]; 2];
        for (class, row) in events.iter_mut().enumerate() {
            for (spec, event) in row.iter_mut().enumerate() {
                *event = open_event(CLASSES[class], SPECS[spec], 0x2000, 0);
            }
        }
        init_card(0);
        start_card();
        bu_init();
        // Leave the critical section.
        core::arch::asm!("li $4, 2", "syscall", out("$4") _);
        for row in &events {
            for &event in row {
                enable_event(event);
            }
        }
        delivered(&events);

        card_info(0);
        line(b"info new card", delivered(&events));
        line(b"format", format(c"bu00:".as_ptr().cast()));
        delivered(&events);
        card_info(0);
        line(b"info after format", delivered(&events));
        card_load(0);
        line(b"load", delivered(&events));
        card_info(0x10);
        line(b"info empty slot", delivered(&events));

        let name = c"bu00:BASCUS-00000TEST".as_ptr().cast();
        let other = c"bu00:BASCUS-00000OTHER".as_ptr().cast();
        line(b"open missing", open(name, 1));
        line(b"errno", get_errno());
        let new = open(name, 0x0002_0200);
        line(b"create", new);
        line(b"close", close(new));
        line(b"create again", open(name, 0x0001_0200));
        line(b"errno", get_errno());
        line(b"create too big", open(other, 0x000E_0200));
        line(b"errno", get_errno());

        let handle = open(name, 3);
        line(b"open", handle);
        for n in 0..8192 {
            data.add(n).write_volatile((n * 7) as u8);
        }
        line(b"write odd", write(handle, data, 100));
        line(b"errno", get_errno());
        line(b"seek", lseek(handle, 8064, 0));
        line(b"write across blocks", write(handle, data, 256));
        line(b"seek", lseek(handle, 8064, 0));
        data.write_bytes(0, 512);
        line(b"read", read(handle, data, 256));
        line(b"first word", data.cast::<u32>().read_volatile());
        line(b"seek on", lseek(handle, 128, 1));
        line(b"seek end", lseek(handle, 16384, 0));
        line(b"read past end", read(handle, data, 128));
        close(handle);

        let asynchronous = open(name, 0x8001);
        delivered(&events);
        line(b"async read", read(asynchronous, data, 128));
        line(b"async events", delivered(&events));
        close(asynchronous);

        let small = open(c"bu00:BASCUS-00000SMALL".as_ptr().cast(), 0x0001_0200);
        line(b"create small", small);
        close(small);
        let mut found = firstfile(c"bu00:*".as_ptr().cast(), entry);
        while !found.is_null() {
            puts(found);
            line(b"  attributes", found.add(20).cast::<u32>().read_volatile());
            line(b"  size", found.add(24).cast::<u32>().read_volatile());
            line(b"  sector", found.add(32).cast::<u32>().read_volatile());
            found = nextfile(entry);
        }
        let one = firstfile(c"bu00:BASCUS-00000S?ALL".as_ptr().cast(), entry);
        line(b"wildcard found", u32::from(!one.is_null()));

        line(b"rename", rename(name, other));
        line(b"erase old name", erase(name));
        line(b"erase", erase(other));
        line(b"open erased", open(other, 1));

        card_read(0, 0, data);
        line(b"read sector events", delivered(&events));
        line(b"header", data.cast::<u32>().read_volatile());
        card_write(0, 63, data);
        line(b"write sector events", delivered(&events));
    }
    print(b"end\n");
    loop {
        core::hint::spin_loop();
    }
}
