//! Exceptions: system calls, interrupts and the handlers programs add.
//! Sources: <https://psx-spx.consoledev.net/kernelbios/> and
//! <https://psx-spx.consoledev.net/cpuspecifications/>

use crate::card;
use crate::cdasync;
use crate::pad;
use core::ptr::{read_volatile, write_volatile};

use borrowbios::{print, print_hex};

use crate::events;

const I_STAT: *mut u32 = 0x1F80_1070 as *mut u32;
const I_MASK: *mut u32 = 0x1F80_1074 as *mut u32;

/// The bits of the status register for "interrupts on" and the one line the
/// interrupt controller uses, as they are saved during an exception.
const INTERRUPTS: u32 = 0x404;

// Where things are in the saved registers, in words.
const R2: usize = 2;
const R4: usize = 4;
const R5: usize = 5;
const EPC: usize = 32;
const SR: usize = 35;
const CAUSE: usize = 36;

/// A thread control block: status, a free word, then the saved registers.
#[repr(C)]
pub struct Thread {
    pub status: u32,
    pub unused: u32,
    pub saved: [u32; 46],
}

/// The status of a thread block.
pub const UNUSED: u32 = 0x1000;
pub const USED: u32 = 0x4000;

/// Room for as many threads as a program may ask for; a console has 4 unless
/// SYSTEM.CNF says otherwise.
const ROOM: usize = 8;
static mut THREAD_TABLE: [Thread; ROOM] = [const {
    Thread {
        status: 0,
        unused: 0,
        saved: [0; 46],
    }
}; ROOM];
/// How many of them there are.
static mut THREADS: u32 = 0;
/// The process control block: only the current thread.
static mut PROCESS: u32 = 0;
/// The first element of each of the four chains, and a free word each.
static mut CHAINS: [[u32; 2]; 4] = [[0; 2]; 4];
/// Where to go after an interrupt, if a program asked to be told.
static mut HOOK: u32 = 0;
/// ChangeClearRCnt, the other way round so that it starts at zero: non-zero
/// leaves the interrupt of a timer or of VBlank to the program.
static mut LEAVE: [u32; 4] = [0; 4];

#[repr(C, align(8))]
struct Stack([u8; 0x1000]);
#[unsafe(no_mangle)]
static mut EXCEPTION_STACK: Stack = Stack([0; 0x1000]);

// Saves every register in the current thread, and puts them back.
core::arch::global_asm!(
    ".section .text.exceptions,\"ax\",@progbits",
    ".set noreorder",
    ".set noat",
    ".globl __exception",
    "__exception:",
    "li $26, 0x108",
    "lw $26, 0($26)",
    "nop",
    "lw $26, 0($26)",
    "nop",
    "addiu $26, $26, 8",
    "sw $1, 4($26)",
    "sw $2, 8($26)",
    "sw $3, 12($26)",
    "sw $4, 16($26)",
    "sw $5, 20($26)",
    "sw $6, 24($26)",
    "sw $7, 28($26)",
    "sw $8, 32($26)",
    "sw $9, 36($26)",
    "sw $10, 40($26)",
    "sw $11, 44($26)",
    "sw $12, 48($26)",
    "sw $13, 52($26)",
    "sw $14, 56($26)",
    "sw $15, 60($26)",
    "sw $16, 64($26)",
    "sw $17, 68($26)",
    "sw $18, 72($26)",
    "sw $19, 76($26)",
    "sw $20, 80($26)",
    "sw $21, 84($26)",
    "sw $22, 88($26)",
    "sw $23, 92($26)",
    "sw $24, 96($26)",
    "sw $25, 100($26)",
    "sw $27, 108($26)",
    "sw $28, 112($26)",
    "sw $29, 116($26)",
    "sw $30, 120($26)",
    "sw $31, 124($26)",
    "mfc0 $27, $14",
    "nop",
    "sw $27, 128($26)",
    "mfhi $27",
    "sw $27, 132($26)",
    "mflo $27",
    "sw $27, 136($26)",
    "mfc0 $27, $12",
    "nop",
    "sw $27, 140($26)",
    "mfc0 $27, $13",
    "nop",
    "sw $27, 144($26)",
    "la $29, EXCEPTION_STACK + 0xFF0",
    "move $30, $29",
    "jal handle_exception",
    "move $4, $26",
    // Out through the start of it in RAM, which a program may have replaced.
    "li $26, 0x80000500",
    "jr $26",
    "nop",
    // ReturnFromException: from the current thread, all but r26.
    ".globl __return_from_exception",
    "__return_from_exception:",
    "li $26, 0x108",
    "lw $26, 0($26)",
    "nop",
    "lw $26, 0($26)",
    "nop",
    "addiu $26, $26, 8",
    "lw $27, 140($26)",
    "nop",
    "mtc0 $27, $12",
    "lw $27, 132($26)",
    "nop",
    "mthi $27",
    "lw $27, 136($26)",
    "nop",
    "mtlo $27",
    "lw $1, 4($26)",
    "lw $2, 8($26)",
    "lw $3, 12($26)",
    "lw $4, 16($26)",
    "lw $5, 20($26)",
    "lw $6, 24($26)",
    "lw $7, 28($26)",
    "lw $8, 32($26)",
    "lw $9, 36($26)",
    "lw $10, 40($26)",
    "lw $11, 44($26)",
    "lw $12, 48($26)",
    "lw $13, 52($26)",
    "lw $14, 56($26)",
    "lw $15, 60($26)",
    "lw $16, 64($26)",
    "lw $17, 68($26)",
    "lw $18, 72($26)",
    "lw $19, 76($26)",
    "lw $20, 80($26)",
    "lw $21, 84($26)",
    "lw $22, 88($26)",
    "lw $23, 92($26)",
    "lw $24, 96($26)",
    "lw $25, 100($26)",
    "lw $27, 108($26)",
    "lw $28, 112($26)",
    "lw $29, 116($26)",
    "lw $30, 120($26)",
    "lw $31, 124($26)",
    "lw $26, 128($26)",
    "nop",
    "jr $26",
    // rfe, which the assembler does not know.
    ".word 0x42000010",
    // setjmp and longjmp, with the layout of HookEntryInt.
    ".globl __setjmp",
    "__setjmp:",
    "sw $31, 0($4)",
    "sw $29, 4($4)",
    "sw $30, 8($4)",
    "sw $16, 12($4)",
    "sw $17, 16($4)",
    "sw $18, 20($4)",
    "sw $19, 24($4)",
    "sw $20, 28($4)",
    "sw $21, 32($4)",
    "sw $22, 36($4)",
    "sw $23, 40($4)",
    "sw $28, 44($4)",
    "jr $31",
    "move $2, $0",
    ".globl __longjmp",
    "__longjmp:",
    "lw $31, 0($4)",
    "lw $29, 4($4)",
    "lw $30, 8($4)",
    "lw $16, 12($4)",
    "lw $17, 16($4)",
    "lw $18, 20($4)",
    "lw $19, 24($4)",
    "lw $20, 28($4)",
    "lw $21, 32($4)",
    "lw $22, 36($4)",
    "lw $23, 40($4)",
    "lw $28, 44($4)",
    "nop",
    "jr $31",
    "move $2, $5",
    ".set at",
    ".set reorder",
);

unsafe extern "C" {
    pub fn __exception();
    pub fn __return_from_exception();
    pub fn __setjmp();
    pub fn __longjmp(buffer: u32, value: u32) -> !;
}

/// Sets up the control blocks and the table that tells programs where they are.
///
/// # Safety
/// Only during boot.
pub unsafe fn set_up() {
    // SAFETY: nothing else runs yet, and the low words are free for the table.
    unsafe {
        let thread = thread(0);
        write_volatile(&raw mut PROCESS, thread as u32);
        write_volatile(&raw mut (*thread).status, USED);
        configure(4);
        events::configure(16);
        let tables = [
            (0x100, (&raw const CHAINS) as u32, 4 * 8),
            (0x108, (&raw const PROCESS) as u32, 4),
            (
                0x120,
                events::table() as u32,
                (events::count() * size_of::<events::Event>()) as u32,
            ),
        ];
        for (address, base, size) in tables {
            write_volatile(address as *mut u32, base);
            write_volatile((address + 4) as *mut u32, size);
        }
        write_volatile(I_MASK, 0);
        write_volatile(I_STAT, 0);
    }
}

pub fn thread(index: usize) -> *mut Thread {
    (&raw mut THREAD_TABLE).cast::<Thread>().wrapping_add(index)
}

pub fn threads() -> usize {
    // SAFETY: a single word.
    unsafe { read_volatile(&raw const THREADS) as usize }
}

/// Sets how many threads there are. The one that runs stays; the others are
/// free afterwards.
pub fn configure(wanted: u32) {
    let count = (wanted as usize).clamp(1, ROOM);
    // SAFETY: blocks of the table and words of the kernel.
    unsafe {
        let current = read_volatile(&raw const PROCESS) as *mut Thread;
        for n in 0..ROOM {
            if thread(n) != current {
                write_volatile(&raw mut (*thread(n)).status, UNUSED);
            }
        }
        write_volatile(&raw mut THREADS, count as u32);
        write_volatile(0x110 as *mut u32, thread(0) as u32);
        write_volatile(0x114 as *mut u32, (count * size_of::<Thread>()) as u32);
    }
}

/// Puts an element first in a chain.
pub extern "C" fn enqueue(priority: u32, element: *mut u32) -> u32 {
    // SAFETY: the program gives four words that stay.
    unsafe {
        let head = (&raw mut CHAINS as *mut u32).add(2 * (priority & 3) as usize);
        write_volatile(element, read_volatile(head));
        write_volatile(head, element as u32);
    }
    0
}

pub extern "C" fn dequeue(priority: u32, element: *mut u32) -> u32 {
    // SAFETY: the chain holds elements given to `enqueue`.
    unsafe {
        let mut link = (&raw mut CHAINS as *mut u32).add(2 * (priority & 3) as usize);
        loop {
            let next = read_volatile(link) as *mut u32;
            if next.is_null() {
                return 0;
            }
            if next == element {
                write_volatile(link, read_volatile(element));
                return element as u32;
            }
            link = next;
        }
    }
}

pub extern "C" fn hook(buffer: u32) {
    // SAFETY: a single word.
    unsafe { write_volatile(&raw mut HOOK, buffer) }
}

pub extern "C" fn reset_hook() -> u32 {
    hook(0);
    0
}

/// ChangeClearRCnt: returns the previous setting.
pub extern "C" fn change_acknowledge(timer: u32, on: u32) -> u32 {
    // SAFETY: an index within the four.
    unsafe {
        let setting = (&raw mut LEAVE as *mut u32).add((timer & 3) as usize);
        let old = u32::from(read_volatile(setting) == 0);
        write_volatile(setting, u32::from(on == 0));
        old
    }
}

fn pending() -> u32 {
    // SAFETY: registers of the interrupt controller.
    unsafe { read_volatile(I_STAT) & read_volatile(I_MASK) }
}

/// The kernel's own handling of VBlank and the timers: events, then perhaps
/// the acknowledgement and straight back to the program.
fn counters() {
    for (line, counter) in [(0, 3), (4, 0), (5, 1), (6, 2)] {
        if pending() & (1 << line) == 0 {
            continue;
        }
        events::deliver(0xF200_0000 | counter, 2);
        // SAFETY: an index within the four, and the acknowledge register,
        // which keeps the bits that are written as ones.
        unsafe {
            if read_volatile((&raw const LEAVE as *const u32).add(counter as usize)) == 0 {
                write_volatile(I_STAT, !(1 << line));
                __return_from_exception();
            }
        }
    }
}

fn interrupt() {
    if pending() & 1 != 0 {
        card::tick();
    }
    cdasync::interrupt();
    pad::poll();
    for priority in 0..4 {
        // SAFETY: the chains hold elements given to `enqueue`: the next one,
        // the second function and the first function.
        unsafe {
            let head = (&raw const CHAINS as *const u32).add(2 * priority);
            let mut element = read_volatile(head) as *const u32;
            while !element.is_null() {
                let next = read_volatile(element) as *const u32;
                let second = read_volatile(element.add(1)) as usize;
                let first = read_volatile(element.add(2)) as usize;
                if first != 0 {
                    let result = core::mem::transmute::<usize, extern "C" fn() -> u32>(first)();
                    if result != 0 && second != 0 {
                        core::mem::transmute::<usize, extern "C" fn(u32)>(second)(result);
                    }
                }
                element = next;
            }
        }
        if priority == 1 {
            counters();
        }
    }
    pad::finish();
    // SAFETY: a single word; the program gave a buffer as `setjmp` fills it.
    unsafe {
        let hook = read_volatile(&raw const HOOK);
        if hook != 0 {
            __longjmp(hook, 1);
        }
    }
}

#[unsafe(no_mangle)]
extern "C" fn handle_exception(saved: *mut u32) {
    // SAFETY: the registers of the current thread, saved just now.
    let get = |n: usize| unsafe { read_volatile(saved.add(n)) };
    // SAFETY: the same.
    let set = |n: usize, value: u32| unsafe { write_volatile(saved.add(n), value) };
    let cause = get(CAUSE);
    match (cause >> 2) & 0x1F {
        0 => {
            // The console runs a GTE command the interrupt arrived on, so it
            // must not run again.
            // SAFETY: the instruction that was about to run.
            let next = unsafe { read_volatile(get(EPC) as *const u32) };
            if cause & 0x8000_0000 == 0 && next & 0xFE00_0000 == 0x4A00_0000 {
                set(EPC, get(EPC) + 4);
            }
            interrupt();
        }
        8 => {
            set(EPC, get(EPC) + 4);
            match get(R4) {
                0 => {}
                1 => {
                    set(R2, u32::from(get(SR) & INTERRUPTS == INTERRUPTS));
                    set(SR, get(SR) & !INTERRUPTS);
                }
                2 => set(SR, get(SR) | INTERRUPTS),
                // Another thread becomes the current one.
                // SAFETY: a single word; the program gives a thread block.
                3 => unsafe {
                    // What the thread that is left gets when it goes on.
                    set(R2, 1);
                    write_volatile(&raw mut PROCESS, get(R5));
                },
                _ => events::deliver(0xF000_0010, 0x4000),
            }
        }
        _ => {
            events::deliver(0xF000_0010, 0x1000);
            print(b"Unhandled exception, cause ");
            print_hex(cause);
            print(b" at ");
            print_hex(get(EPC));
            print(b"\n");
            loop {
                pending();
            }
        }
    }
}
