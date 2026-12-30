//! Calls the memory card functions of the kernel and prints what they return
//! and which events they deliver. Run it with a card in the first slot, on this
//! BIOS and on a console's, and compare.
//!
//! The lines "at once" after calls that go on by themselves must show nothing.
//!
//! Known difference: the "events" lines after reading or writing a single
//! sector show nothing on SCPH-1001 and 10 on this BIOS.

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
    so_far(events)
}

/// The events that are there already.
fn so_far(events: &[[u32; 4]; 2]) -> u32 {
    let mut bits = 0;
    for (class, row) in events.iter().enumerate() {
        for (spec, &event) in row.iter().enumerate() {
            // SAFETY: an event this program opened.
            bits |= unsafe { test_event(event) } << (class * 4 + spec);
        }
    }
    bits
}

/// The specs whose function has been called, as one bit each.
static mut CALLED: u32 = 0;

extern "C" fn f0() {
    note(1);
}
extern "C" fn f1() {
    note(2);
}
extern "C" fn f2() {
    note(4);
}
extern "C" fn f3() {
    note(8);
}
extern "C" fn f4() {
    note(16);
}
extern "C" fn f5() {
    note(32);
}
extern "C" fn f6() {
    note(64);
}
extern "C" fn f7() {
    note(128);
}

fn note(bit: u32) {
    // SAFETY: a variable of this program.
    unsafe { (&raw mut CALLED).write_volatile((&raw const CALLED).read_volatile() | bit) }
}

/// Which functions were called since the last look, without waiting.
fn called() -> u32 {
    // SAFETY: a variable of this program.
    unsafe {
        let bits = (&raw const CALLED).read_volatile();
        (&raw mut CALLED).write_volatile(0);
        bits
    }
}

/// # Safety
/// `name` is a string.
unsafe fn create_and_close(name: *const u8) {
    // SAFETY: promised by the caller.
    unsafe { close(open(name, 0x0001_0200)) };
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

        // What games do: they look at what a call has done only after it has
        // returned, and expect to be told later.
        card_info(0);
        line(b"info at once", so_far(&events));
        line(b"info later", delivered(&events));
        new_card();
        line(b"write no data", card_write(0, 63, core::ptr::null()));
        line(b"  at once", so_far(&events));
        line(b"  status", card_status(0));
        line(b"  later", delivered(&events));
        line(b"  status", card_status(0));
        card_load(0);
        line(b"load at once", so_far(&events));
        line(b"load later", delivered(&events));
        new_card();
        card_read(0, 1, data);
        line(b"read at once", so_far(&events));
        line(b"read later", delivered(&events));
        create_and_close(name);
        let asynchronous = open(name, 0x8001);
        delivered(&events);
        line(b"async read", read(asynchronous, data, 1024));
        line(b"  at once", so_far(&events));
        line(b"  later", delivered(&events));
        close(asynchronous);
        erase(name);

        // Games also have functions called, and look at them right after a call
        // on a file has returned. Bits 0 to 3 are of the card functions, bits 4
        // to 7 of the card itself.
        for row in &events {
            for &event in row {
                close_event(event);
            }
        }
        let functions: [extern "C" fn(); 8] = [f0, f1, f2, f3, f4, f5, f6, f7];
        for (n, &function) in functions.iter().enumerate() {
            let (class, spec) = (CLASSES[n / 4], SPECS[n % 4]);
            enable_event(open_event(class, spec, 0x1000, function as usize));
        }
        card_load(0);
        delivered(&events);
        called();
        line(
            b"nothing found",
            u32::from(firstfile(c"bu00:NONE*".as_ptr().cast(), entry).is_null()),
        );
        line(b"  called", called());
        line(b"open nothing", open(name, 0x8001));
        line(b"  called", called());
        create_and_close(name);
        line(b"  called creating", called());
        line(
            b"something found",
            u32::from(!firstfile(c"bu00:*".as_ptr().cast(), entry).is_null()),
        );
        line(b"  called", called());
        line(b"next", u32::from(nextfile(entry).is_null()));
        line(b"  called", called());
        erase(name);
        line(b"  called erasing", called());
        delivered(&events);
        called();
        firstfile(c"bu10:*".as_ptr().cast(), entry);
        line(b"no card", delivered(&events));
        line(b"  called", called());

        // The same after a card has been looked at afresh, as games do.
        new_card();
        card_write(0, 63, core::ptr::null());
        delivered(&events);
        card_load(0);
        delivered(&events);
        card_info(0);
        delivered(&events);
        called();
        card_read(0, 0, data);
        line(b"read sector called", called());
        delivered(&events);
        line(b"  later", called());
        card_write(0, 63, data);
        line(b"write sector called", called());
        delivered(&events);
        line(b"  later", called());
        line(b"open afresh", open(name, 0x8001));
        line(b"  called", called());
        firstfile(c"bu00:NONE*".as_ptr().cast(), entry);
        line(b"  called", called());
        card_info(0);
        line(b"  called at once", called());
        delivered(&events);
        line(b"  called later", called());

        card_load(0);
        line(b"load called at once", called());
        delivered(&events);
        line(b"  later", called());
        card_info(0x10);
        line(b"info empty slot at once", called());
        delivered(&events);
        line(b"  later", called());
        card_load(0x10);
        line(b"load empty slot at once", called());
        delivered(&events);
        line(b"  later", called());
        create_and_close(name);
        called();
        line(b"open existing", open(name, 3));
        line(b"  called", called());
        line(b"rename", rename(name, other));
        line(b"  called", called());
        erase(other);
        called();
        create_and_close(name);
        called();
        let file = open(name, 2);
        called();
        line(b"write one", write(file, data, 128));
        line(b"  called", called());
        line(b"write three", write(file, data, 384));
        line(b"  called", called());
        line(b"close written", close(file));
        line(b"  called", called());
        let file = open(name, 1);
        called();
        line(b"read one", read(file, data, 128));
        line(b"  called", called());
        line(b"close read", close(file));
        delivered(&events);
        line(b"  called later", called());
        erase(name);

        // A name that fills all 20 bytes of an entry.
        let long = c"bu00:BASCUS-0000000000000".as_ptr().cast();
        create_and_close(long);
        let found = firstfile(c"bu00:BASCUS-0000000000*".as_ptr().cast(), entry);
        if !found.is_null() {
            puts(found);
            for n in 0..10 {
                line(b"  word", found.cast::<u32>().add(n).read_volatile());
            }
        }
        erase(long);

        // A deleted file brought back.
        create_and_close(name);
        called();
        erase(name);
        called();
        line(b"undelete", undelete(name));
        line(b"  errno", get_errno());
        line(b"  called", called());
        line(b"  found", u32::from(!firstfile(name, entry).is_null()));
        line(b"undelete again", undelete(name));
        line(b"  errno", get_errno());
        line(b"undelete nothing", undelete(c"bu00:NEVER".as_ptr().cast()));
        line(b"  errno", get_errno());

        // A card with one broken sector, the second of the first block: what
        // is written there goes to the first of the replacements.
        format(c"bu00:".as_ptr().cast());
        let room = data.cast::<[u8; 128]>();
        let mut list = [0u8; 128];
        list[0] = 65;
        list[8] = 0xFF;
        list[9] = 0xFF;
        list[127] = 65;
        room.write_volatile(list);
        card_write(0, 16, data);
        delivered(&events);
        new_card();
        card_load(0);
        delivered(&events);
        called();
        create_and_close(name);
        let file = open(name, 2);
        for n in 0..128 {
            data.add(n).write_volatile(0x11);
            data.add(128 + n).write_volatile(0x22);
        }
        line(b"write over broken", write(file, data, 256));
        close(file);
        for sector in [64, 65, 36] {
            room.write_volatile([0xEE; 128]);
            card_read(0, sector, data);
            delivered(&events);
            line(b"  sector", sector);
            line(b"  holds", data.cast::<u32>().read_volatile());
        }
        data.add(128).write_bytes(0, 128);
        let file = open(name, 1);
        line(b"read over broken", read(file, data, 256));
        line(
            b"  second frame",
            data.add(128).cast::<u32>().read_volatile(),
        );
        close(file);
        delivered(&events);
        called();
    }
    print(b"end\n");
    loop {
        core::hint::spin_loop();
    }
}
