//! Threads, and how many of them and of events there are.
//! Source: <https://psx-spx.consoledev.net/kernelbios/>

use core::ptr::{read_volatile, write_volatile};

use crate::events;
use crate::exceptions::{self, Thread};

const HANDLE: u32 = 0xFF00_0000;

/// The block of a handle, if there is such a thread.
fn block(handle: u32) -> Option<*mut Thread> {
    let index = (handle & 0xFFFF) as usize;
    (index < exceptions::threads()).then(|| exceptions::thread(index))
}

/// `OpenTh`: the status register of the new thread is left as it is.
pub extern "C" fn open(pc: u32, sp: u32, gp: u32) -> u32 {
    for index in 0..exceptions::threads() {
        let thread = exceptions::thread(index);
        // SAFETY: a block of the table.
        unsafe {
            if read_volatile(&raw const (*thread).status) != exceptions::UNUSED {
                continue;
            }
            write_volatile(&raw mut (*thread).status, exceptions::USED);
            write_volatile(&raw mut (*thread).unused, 0x1000);
            let saved = (&raw mut (*thread).saved).cast::<u32>();
            write_volatile(saved.add(28), gp);
            write_volatile(saved.add(29), sp);
            write_volatile(saved.add(30), sp);
            write_volatile(saved.add(32), pc);
        }
        return HANDLE | index as u32;
    }
    u32::MAX
}

pub extern "C" fn close(handle: u32) -> u32 {
    if let Some(thread) = block(handle) {
        // SAFETY: a block of the table.
        unsafe { write_volatile(&raw mut (*thread).status, exceptions::UNUSED) }
    }
    1
}

/// `ChangeTh`: by the system call, which saves the registers of this thread.
pub extern "C" fn change(handle: u32) -> u32 {
    let Some(thread) = block(handle) else {
        return 1;
    };
    let result: u32;
    // SAFETY: the system call keeps every register of this thread, and comes
    // back here when the program changes to it again.
    unsafe {
        core::arch::asm!(
            "syscall",
            inout("$4") 3 => _,
            inout("$5") thread => _,
            out("$2") result,
        );
    }
    result
}

/// `SetConf`: events and threads are lost.
pub extern "C" fn set_conf(events_wanted: u32, threads_wanted: u32, stack: u32) {
    events::configure(events_wanted);
    exceptions::configure(threads_wanted);
    // SAFETY: a variable of the kernel.
    unsafe { write_volatile(&raw mut STACK_TOP, stack) }
}

/// What SYSTEM.CNF or `SetConf` said; zero for the usual top of the stack.
static mut STACK_TOP: u32 = 0;

pub extern "C" fn get_conf(events_to: *mut u32, threads_to: *mut u32, stack_to: *mut u32) {
    // SAFETY: the program gives three words.
    unsafe {
        let stack = read_volatile(&raw const STACK_TOP);
        write_volatile(events_to, events::count() as u32);
        write_volatile(threads_to, exceptions::threads() as u32);
        write_volatile(stack_to, if stack == 0 { 0x801F_FF00 } else { stack });
    }
}
