//! Calls the functions for memory, threads, the drive and the characters, and
//! prints what comes back. Run it with a disc in the drive, on this BIOS and on
//! a console's, and compare.

#![no_std]
#![no_main]
#![feature(asm_experimental_arch)]

use core::hint::black_box;
use core::ptr::{read_volatile, write_volatile};

use borrowbios::*;

core::arch::global_asm!(
    ".section .start,\"ax\",@progbits",
    ".set noreorder",
    ".globl __start",
    "__start:",
    "li $29, 0x801FFF00",
    "j run",
    "nop",
    ".set reorder",
);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {
        core::hint::spin_loop();
    }
}

fn line(name: &[u8], values: &[u32]) {
    print(name);
    for &value in values {
        print(b" ");
        print_hex(value);
    }
    print(b"\n");
}

fn peek(address: u32) -> u32 {
    // SAFETY: only addresses in RAM are asked for.
    unsafe { read_volatile(address as *const u32) }
}

fn fill(address: u32, words: u32) {
    for n in 0..words {
        // SAFETY: memory that nothing else uses.
        unsafe { write_volatile((address + 4 * n) as *mut u32, 0xEEEE_EEEE) }
    }
}

/// The word before a block, if there is a block.
fn before(block: u32) -> u32 {
    if block == 0 { 0 } else { peek(block - 4) }
}

fn memory() {
    const HEAP: u32 = 0x8010_0000;
    fill(HEAP, 0x100);
    // SAFETY: the heap is memory that nothing else uses.
    unsafe {
        init_heap(HEAP, 0x100);
        line(b"heap untouched", &[peek(HEAP), peek(HEAP + 4)]);
        let a = malloc(10);
        line(b"malloc 10", &[a, before(a)]);
        let b = malloc(1);
        line(b"malloc 1", &[b, before(b)]);
        let c = malloc(64);
        line(b"malloc 64", &[c, before(c)]);
        line(
            b"first words",
            &[peek(HEAP), peek(HEAP + 4), peek(HEAP + 8)],
        );
        free(a);
        line(b"freed a", &[before(a)]);
        let d = malloc(4);
        line(b"malloc 4", &[d, before(d)]);
        let e = malloc(4);
        line(b"malloc 4", &[e, before(e)]);
        free(d);
        free(e);
        free(b);
        let f = malloc(24);
        line(b"malloc 24 after three frees", &[f, before(f)]);
        line(b"malloc too much", &[malloc(0x1000)]);
        let g = malloc(0x80);
        line(b"malloc 80h", &[g, before(g)]);
        let z = malloc(0);
        line(b"malloc 0", &[z, before(z)]);
        fill(HEAP, 0x40);
        init_heap(HEAP, 0x100);
        let h = calloc(3, 3);
        line(b"calloc 3 3", &[h, before(h), peek(h), peek(h + 8)]);
        write_volatile(h as *mut u32, 0x1234_5678);
        let i = realloc(h, 32);
        line(b"realloc 32", &[i, before(i), peek(i), before(h)]);
        // Not realloc(0, size): SCPH-1001 did not come back from it here.
        realloc(i, 0);
        line(b"realloc to nothing", &[before(i)]);
        let k = kernel_alloc(16);
        let l = kernel_alloc(5);
        line(b"kernel memory", &[k >> 16, before(k), l.wrapping_sub(k)]);
        kernel_free(k);
        line(
            b"kernel freed",
            &[before(k), kernel_alloc(8).wrapping_sub(k)],
        );
    }
}

#[repr(C, align(8))]
struct Stack([u8; 0x400]);
static mut STACKS: [Stack; 2] = [Stack([0; 0x400]), Stack([0; 0x400])];
static mut SEEN: u32 = 0;

extern "C" fn worker() -> ! {
    loop {
        // SAFETY: one thread runs at a time.
        unsafe {
            let turn = read_volatile(&raw const SEEN) + 1;
            write_volatile(&raw mut SEEN, turn);
            line(b"in the thread", &[turn]);
            let back = change_thread(0xFF00_0000);
            line(b"thread resumed", &[back]);
        }
    }
}

fn threads() {
    // SAFETY: each thread gets a stack of its own.
    unsafe {
        let top = (&raw mut STACKS).cast::<u8>() as u32 + 0x3F0;
        let pc = worker as *const () as usize;
        let first = open_thread(pc, top, 0x1234);
        let second = open_thread(pc, top + 0x400, 0x5678);
        let third = open_thread(pc, top, 0);
        let fourth = open_thread(pc, top, 0);
        line(b"open", &[first, second, third, fourth]);
        let block = peek(0x110) + 0xC0;
        line(
            b"block",
            &[
                peek(block),
                peek(block + 4),
                peek(block + 8 + 4 * 28),
                peek(block + 8 + 4 * 29).wrapping_sub(top),
                peek(block + 8 + 4 * 30).wrapping_sub(top),
            ],
        );
        line(b"table size", &[peek(0x114)]);
        let closed = close_thread(second);
        let again = close_thread(second);
        line(b"close", &[closed, again, peek(block + 0xC0)]);
        line(b"reopen", &[open_thread(pc, top + 0x400, 0)]);
        line(b"change", &[change_thread(first)]);
        line(b"back once", &[read_volatile(&raw const SEEN)]);
        line(b"change", &[change_thread(first)]);
        line(b"back twice", &[read_volatile(&raw const SEEN)]);
        line(
            b"close all",
            &[
                close_thread(first),
                close_thread(third),
                close_thread(second),
            ],
        );
        let (mut events, mut count, mut stack) = (0, 0, 0);
        get_conf(&mut events, &mut count, &mut stack);
        line(b"conf", &[events, count, stack]);
    }
}

/// The events of the drive, one per spec.
const SPECS: [u32; 5] = [0x10, 0x20, 0x40, 0x80, 0x8000];
static mut EVENTS: [u32; 5] = [0; 5];

/// Waits by the count of lines that timer 1 keeps.
fn wait_frames(frames: u32) {
    let timer = 0x1F80_1110 as *const u16;
    for _ in 0..frames {
        // SAFETY: the counter of a timer.
        unsafe {
            let start = read_volatile(timer);
            while read_volatile(timer).wrapping_sub(start) < 263 {}
        }
    }
}

/// Which of the events became ready, as bits in the order of `SPECS`.
fn ready() -> u32 {
    let mut seen = 0;
    for n in 0..SPECS.len() {
        // SAFETY: the events opened in `drive`.
        unsafe {
            if test_event(read_volatile((&raw const EVENTS).cast::<u32>().add(n))) != 0 {
                seen |= 1 << n;
            }
        }
    }
    seen
}

fn drive() {
    // SAFETY: rooms large enough for what the drive sends.
    unsafe {
        cd_init();
        write_volatile(0x1F80_1114 as *mut u16, 0x100);
        for (n, spec) in SPECS.into_iter().enumerate() {
            let event = open_event(0xF000_0003, spec, 0x2000, 0);
            enable_event(event);
            write_volatile((&raw mut EVENTS).cast::<u32>().add(n), event);
        }
        static mut STATUS: u8 = 0xAA;
        let status = &raw mut STATUS;
        let started = cd_async_status(status);
        line(b"status", &[started, u32::from(read_volatile(status))]);
        wait_frames(30);
        line(b"status done", &[ready(), u32::from(read_volatile(status))]);
        // Sector 16 of the data: 2 seconds and 16 sectors, in BCD.
        let place = [0x00u8, 0x02, 0x16];
        let started = cd_async_seek(black_box(place.as_ptr()));
        line(b"seek", &[started]);
        wait_frames(120);
        line(b"seek done", &[ready()]);
        let room = 0x8011_0000;
        fill(room, 0x400);
        let started = cd_async_read(1, room as *mut u8, 0x80);
        line(b"read", &[started]);
        wait_frames(120);
        line(b"read done", &[ready(), peek(room), peek(room + 0x800)]);
        let started = cd_async_mode(0x80);
        line(b"mode", &[started]);
        wait_frames(30);
        line(b"mode done", &[ready()]);
        let (mut first, mut second) = (0xAAu8, 0xAAu8);
        cd_int5(&mut first, &mut second);
        line(b"int5", &[u32::from(first), u32::from(second)]);
    }
}

/// Where the console says the characters are: each run of codes whose places
/// follow one another.
fn characters() {
    let (mut first, mut at, mut length) = (0, 0u32, 0);
    let tell = |first: u32, length: u32, at: u32| {
        if length != 0 && at != u32::MAX {
            line(b"run", &[first, length, at]);
        }
    };
    for code in 0x8140u32..0x9880 {
        if code & 0xFF < 0x40 || code & 0xFF > 0xFC {
            continue;
        }
        // SAFETY: a function of one number.
        let place = unsafe { krom_address(code) };
        if length != 0 && place == at.wrapping_add(length * 30) && code == first + length {
            length += 1;
        } else {
            tell(first, length, at);
            (first, at, length) = (code, place, 1);
        }
    }
    tell(first, length, at);
    for code in [
        0u32, 0x41, 0x813F, 0x8140, 0x8440, 0x889F, 0x9872, 0x9873, 0xEAA4, 0xFFFF,
    ] {
        // SAFETY: functions of one number.
        unsafe { line(b"char", &[code, krom_address(code), krom_offset(code)]) }
    }
}

#[unsafe(no_mangle)]
extern "C" fn run() -> ! {
    memory();
    threads();
    drive();
    characters();
    print(b"end\n");
    loop {
        core::hint::spin_loop();
    }
}
