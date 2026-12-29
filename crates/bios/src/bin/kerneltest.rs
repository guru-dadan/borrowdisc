//! Calls kernel functions, the awkward cases included, and prints what comes
//! back. Run it with two BIOSes and compare the output.

#![no_std]
#![no_main]
#![feature(asm_experimental_arch)]

use core::hint::black_box;
use core::ptr::{null, null_mut};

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

/// Room that is written by the kernel.
struct Room([u8; 16]);

impl Room {
    fn of(start: &[u8]) -> Self {
        let mut room = Room([b'#'; 16]);
        room.0[..start.len()].copy_from_slice(start);
        room
    }
    fn at(&mut self) -> *mut u8 {
        black_box(self.0.as_mut_ptr())
    }
}

/// One line: the name of the case and its numbers.
fn line(name: &[u8], values: &[u32]) {
    print(name);
    for &value in values {
        print(b" ");
        print_hex(value);
    }
    print(b"\n");
}

/// A pointer as its place within `base`, so that it compares across builds.
fn place(found: *const u8, base: *const u8) -> u32 {
    if found.is_null() {
        0xFFFF_FFFF
    } else {
        (found as usize).wrapping_sub(base as usize) as u32
    }
}

fn bytes(room: &Room) -> [u32; 4] {
    let room = black_box(&room.0);
    core::array::from_fn(|n| {
        u32::from_be_bytes([
            room[4 * n],
            room[4 * n + 1],
            room[4 * n + 2],
            room[4 * n + 3],
        ])
    })
}

fn text(value: &'static [u8]) -> *const u8 {
    black_box(value.as_ptr())
}

#[unsafe(no_mangle)]
extern "C" fn run() -> ! {
    // SAFETY: every call gets strings that end in zero, rooms large enough for
    // them, or the null pointers the kernel is said to accept.
    unsafe {
        line(
            b"abs",
            &[abs(5) as u32, abs(-5) as u32, abs(i32::MIN) as u32],
        );
        for number in [
            &b"123\0"[..],
            b"-45\0",
            b"  \t7x\0",
            b"0x1F\0",
            b"0b101\0",
            b"010\0",
            b"o17\0",
            b"0o17\0",
            b"0X1f\0",
            b"+3\0",
            b"\0",
            b"99999999999\0",
        ] {
            line(b"atoi", &[atoi(black_box(number.as_ptr())) as u32]);
            line(b"atol", &[atol(black_box(number.as_ptr())) as u32]);
        }
        line(b"atoi null", &[atoi(null()) as u32]);
        line(
            b"strlen",
            &[
                strlen(text(b"disc\0")) as u32,
                strlen(text(b"\0")) as u32,
                strlen(null()) as u32,
            ],
        );

        line(
            b"strcmp",
            &[
                strcmp(text(b"abc\0"), text(b"abc\0")) as u32,
                strcmp(text(b"abc\0"), text(b"abd\0")) as u32,
                strcmp(text(b"abd\0"), text(b"abc\0")) as u32,
                strcmp(text(b"ab\0"), text(b"abc\0")) as u32,
                strcmp(text(b"\x80\0"), text(b"a\0")) as u32,
            ],
        );
        line(
            b"strcmp null",
            &[
                strcmp(null(), null()) as u32,
                strcmp(null(), text(b"a\0")) as u32,
                strcmp(text(b"a\0"), null()) as u32,
            ],
        );
        line(
            b"strncmp",
            &[
                strncmp(text(b"abc\0"), text(b"abd\0"), 2) as u32,
                strncmp(text(b"abc\0"), text(b"abd\0"), 3) as u32,
                strncmp(text(b"abc\0"), text(b"abc\0"), 9) as u32,
                strncmp(text(b"abc\0"), text(b"xyz\0"), 0) as u32,
            ],
        );

        let mut room = Room::of(b"");
        let base = room.at();
        line(b"strcpy", &[place(strcpy(base, text(b"disc\0")), base)]);
        line(b" ", &bytes(&room));
        line(
            b"strcpy null",
            &[
                place(strcpy(null_mut(), text(b"a\0")), base),
                place(strcpy(base, null()), base),
            ],
        );

        let mut room = Room::of(b"");
        let base = room.at();
        line(
            b"strncpy short",
            &[place(strncpy(base, text(b"ab\0"), 6), base)],
        );
        line(b" ", &bytes(&room));
        line(
            b"strncpy full",
            &[place(strncpy(base, text(b"abcdefgh\0"), 4), base)],
        );
        line(b" ", &bytes(&room));

        let mut room = Room::of(b"ab\0");
        let base = room.at();
        line(b"strcat", &[place(strcat(base, text(b"cd\0")), base)]);
        line(b" ", &bytes(&room));
        line(
            b"strncat",
            &[place(strncat(base, text(b"efgh\0"), 2), base)],
        );
        line(b" ", &bytes(&room));
        line(
            b"strcat null",
            &[
                place(strcat(null_mut(), text(b"a\0")), base),
                place(strcat(base, null()), base),
            ],
        );

        let word = text(b"banana\0");
        line(
            b"strchr",
            &[
                place(strchr(word, u32::from(b'a')), word),
                place(strchr(word, u32::from(b'z')), word),
                place(strchr(word, 0), word),
                place(strchr(null(), 0), word),
            ],
        );
        line(
            b"strrchr",
            &[
                place(strrchr(word, u32::from(b'a')), word),
                place(strrchr(word, u32::from(b'z')), word),
                place(strrchr(word, 0), word),
            ],
        );
        line(
            b"case",
            &[
                toupper(u32::from(b'a')),
                toupper(u32::from(b'1')),
                toupper(0x161),
                tolower(u32::from(b'Q')),
                tolower(u32::from(b'{')),
            ],
        );

        let mut room = Room::of(b"");
        let base = room.at();
        line(b"memset", &[place(memset(base, 0x12A, 5), base)]);
        line(b" ", &bytes(&room));
        line(
            b"memcpy",
            &[place(memcpy(base.add(6), text(b"wxyz\0"), 3), base)],
        );
        line(b" ", &bytes(&room));
        line(
            b"memset null",
            &[
                place(memset(null_mut(), 0, 4), base),
                place(memset(base, 0, 0), base),
            ],
        );
        line(
            b"memcpy null",
            &[
                place(memcpy(null_mut(), base, 4), base),
                place(memcpy(base, base, 0), base),
            ],
        );
        line(
            b"bcopy",
            &[
                place(bcopy(text(b"1234\0"), base.add(2), 4), word),
                place(bcopy(null(), base, 4), base),
                place(bcopy(base, null_mut(), 4), base),
                place(bcopy(base, base, 0), base),
            ],
        );
        line(b" ", &bytes(&room));
        let (left, right) = (text(b"abcde\0"), text(b"abXfe\0"));
        line(
            b"bcmp",
            &[
                bcmp(left, right, 5) as u32,
                bcmp(left, right, 3) as u32,
                bcmp(left, left, 5) as u32,
                bcmp(null(), right, 5) as u32,
                bcmp(left, right, 0) as u32,
            ],
        );
        line(
            b"memcmp",
            &[memcmp(left, right, 5) as u32, memcmp(right, left, 5) as u32],
        );
        line(
            b"memchr",
            &[
                place(memchr(word, u32::from(b'n'), 6), word),
                place(memchr(word, u32::from(b'n'), 2), word),
                place(memchr(null(), 0, 2), word),
            ],
        );

        srand(1);
        line(b"rand", &[rand(), rand(), rand()]);
        srand(0xDEAD_BEEF);
        line(b"rand", &[rand(), rand()]);

        puts(text(b"puts works\n\0"));
        puts(null());
    }
    events_and_interrupts();
    print(b"\ndone\n");
    loop {
        black_box(());
    }
}

static mut COUNTS: [u32; 4] = [0; 4];

fn count(n: usize) -> u32 {
    // SAFETY: within the four; an interrupt may change it at any time.
    unsafe { core::ptr::read_volatile((&raw const COUNTS as *const u32).add(n)) }
}

fn add(n: usize) {
    // SAFETY: as above.
    unsafe { core::ptr::write_volatile((&raw mut COUNTS as *mut u32).add(n), count(n) + 1) }
}

extern "C" fn called() {
    add(0);
}

const I_STAT: *mut u32 = 0x1F80_1070 as *mut u32;
const I_MASK: *mut u32 = 0x1F80_1074 as *mut u32;

fn status_register() -> u32 {
    let value;
    // SAFETY: reads a register of the processor.
    unsafe { core::arch::asm!("mfc0 $8, $12", "nop", out("$8") value) };
    value
}

fn system_call(number: u32) -> u32 {
    let result;
    // SAFETY: a system call of the kernel, which may change these registers.
    unsafe {
        core::arch::asm!("syscall", in("$4") number, lateout("$2") result,
            lateout("$8") _, lateout("$9") _, lateout("$10") _);
    }
    result
}

/// Waits for a count, but not for ever.
fn wait_for(n: usize, times: u32) -> u32 {
    for _ in 0..3_000_000 {
        if count(n) >= times {
            break;
        }
    }
    u32::from(count(n) >= times)
}

/// The first function of a chain element: claims a VBlank.
extern "C" fn claim() -> u32 {
    // SAFETY: the interrupt registers.
    unsafe {
        if core::ptr::read_volatile(I_STAT) & core::ptr::read_volatile(I_MASK) & 1 == 0 {
            return 0;
        }
        core::ptr::write_volatile(I_STAT, !1);
    }
    add(1);
    7
}

extern "C" fn claimed(result: u32) {
    // SAFETY: as `add`.
    unsafe { core::ptr::write_volatile((&raw mut COUNTS as *mut u32).add(2), result) }
}

extern "C" fn hooked() {
    add(3);
    // SAFETY: the interrupt registers, then back to the program.
    unsafe {
        core::ptr::write_volatile(I_STAT, !1);
        return_from_exception();
    }
}

fn mask(value: u32) {
    // SAFETY: the interrupt mask.
    unsafe { core::ptr::write_volatile(I_MASK, value) }
}

fn events_and_interrupts() {
    static mut ELEMENT: [u32; 4] = [0; 4];
    static mut BUFFER: [u32; 12] = [0; 12];
    static mut HOOK_STACK: [u64; 128] = [0; 128];
    let function = called as *const () as usize;
    line(b"status", &[status_register() & 0x4000_0401]);
    line(b"critical", &[system_call(1), system_call(1)]);
    line(b"status in", &[status_register() & 0x401]);
    system_call(2);
    line(b"status out", &[status_register() & 0x401]);

    // SAFETY: kernel calls with events this program opens, and buffers that
    // stay for as long as the kernel may use them.
    unsafe {
        system_call(1);
        let marked = open_event(0xF400_0001, 4, 0x2000, 0);
        let calling = open_event(0xF400_0001, 0x100, 0x1000, function);
        line(b"open", &[marked, calling]);
        deliver_event(0xF400_0001, 4);
        line(b"disabled", &[test_event(marked), wait_event(marked)]);
        line(b"enable", &[enable_event(marked), enable_event(calling)]);
        line(b"busy", &[test_event(marked)]);
        deliver_event(0xF400_0001, 4);
        line(b"ready", &[test_event(marked), test_event(marked)]);
        deliver_event(0xF400_0001, 4);
        undeliver_event(0xF400_0001, 4);
        line(b"undelivered", &[test_event(marked)]);
        deliver_event(0xF400_0001, 4);
        line(b"wait", &[wait_event(marked), test_event(marked)]);
        deliver_event(0xF400_0001, 0x100);
        deliver_event(0xF400_0001, 0x100);
        line(b"callback", &[count(0), test_event(calling)]);
        line(
            b"disable",
            &[
                disable_event(calling),
                close_event(calling),
                close_event(marked),
            ],
        );
        system_call(2);

        let flags = [0, 1, 2, 3].map(|n| {
            let old = change_clear_rcnt(n, 0);
            change_clear_rcnt(n, old);
            old
        });
        line(b"rcnt flags", &flags);

        // A handler of the program's own in the first chain.
        let element = &raw mut ELEMENT as *mut u32;
        element.add(1).write_volatile(claimed as *const () as u32);
        element.add(2).write_volatile(claim as *const () as u32);
        system_call(1);
        sys_enq_int_rp(0, element);
        mask(1);
        system_call(2);
        line(b"chain", &[wait_for(1, 3), count(2)]);
        system_call(1);
        mask(0);
        sys_deq_int_rp(0, element);

        // The kernel's VBlank event.
        let vblank = open_event(0xF200_0003, 2, 0x1000, function);
        enable_event(vblank);
        let old = change_clear_rcnt(3, 1);
        mask(1);
        system_call(2);
        line(b"vblank event", &[wait_for(0, count(0) + 3)]);
        system_call(1);
        mask(0);
        close_event(vblank);
        change_clear_rcnt(3, 0);

        // Being told after an interrupt.
        let buffer = &raw mut BUFFER as *mut u32;
        buffer.write_volatile(hooked as *const () as u32);
        let top = (&raw mut HOOK_STACK as *mut u64).add(120);
        buffer.add(1).write_volatile(top as u32);
        hook_entry_int(buffer);
        mask(1);
        system_call(2);
        line(b"hook", &[wait_for(3, 3)]);
        system_call(1);
        mask(0);
        reset_entry_int();
        change_clear_rcnt(3, old);

        // Timer 2, counting the system clock divided by eight.
        let timer = open_event(0xF200_0002, 2, 0x2000, 0);
        enable_event(timer);
        line(
            b"timer",
            &[init_timer(2, 0x2000, 0x1000), init_timer(3, 0, 0)],
        );
        line(
            b"timer mode",
            &[u32::from((0x1F80_1124 as *const u16).read_volatile()) & 0x3FF],
        );
        line(b"timer irq", &[enable_timer_irq(2), enable_timer_irq(3)]);
        mask(1 << 6);
        system_call(2);
        let mut fired = 0;
        for _ in 0..1_000_000 {
            fired = test_event(timer);
            if fired != 0 {
                break;
            }
        }
        line(b"timer event", &[fired]);
        line(b"timer off", &[disable_timer_irq(2), disable_timer_irq(3)]);
        line(
            b"timer count",
            &[u32::from(get_timer(2) <= 0x2000), get_timer(3)],
        );
        system_call(1);
        close_event(timer);
        system_call(2);
    }

    let mut buffer = [0u32; 12];
    // SAFETY: the jump goes back into this function, to where it came from,
    // with nothing changed in between but a counter in memory.
    unsafe {
        let came = setjmp(black_box(buffer.as_mut_ptr()));
        line(b"setjmp", &[came]);
        if came == 0 {
            longjmp(buffer.as_ptr(), 5);
        }
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {
        black_box(());
    }
}
