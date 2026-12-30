//! `malloc` and its friends, and the memory of the control blocks.
//! Source: <https://psx-spx.consoledev.net/kernelbios/>; where blocks end up
//! and what failing gives was seen on SCPH-1001 with `systest`.
//!
//! A heap is blocks one after another, each behind a word with its size, whose
//! lowest bit says that it is free. What follows the last block is not one.

use core::ptr::{read_volatile, write_volatile};

#[derive(Clone, Copy)]
struct Heap {
    start: u32,
    /// Where the blocks end.
    top: u32,
    end: u32,
}

const NONE: Heap = Heap {
    start: 0,
    top: 0,
    end: 0,
};

static mut HEAPS: [Heap; 2] = [NONE; 2];
/// The heap of the program, and the memory of the kernel's control blocks.
const PROGRAM: usize = 0;
const KERNEL: usize = 1;
const FREE: u32 = 1;

fn heap(which: usize) -> *mut Heap {
    (&raw mut HEAPS).cast::<Heap>().wrapping_add(which)
}

fn get(address: u32) -> u32 {
    // SAFETY: a header within a heap that was set up.
    unsafe { read_volatile(address as *const u32) }
}

fn put(address: u32, value: u32) {
    // SAFETY: the same.
    unsafe { write_volatile(address as *mut u32, value) }
}

fn set_up(which: usize, address: u32, size: u32) {
    let start = address.next_multiple_of(4);
    let end = address.wrapping_add(size) & !3;
    // SAFETY: the kernel runs one thing at a time.
    unsafe {
        write_volatile(
            heap(which),
            Heap {
                start,
                top: start,
                end,
            },
        );
    }
    if start < end {
        put(start, 0);
    }
}

/// The address of a new block, or nothing if there is no room.
fn take(which: usize, size: u32) -> Option<u32> {
    // SAFETY: the kernel runs one thing at a time.
    let mut now = unsafe { read_volatile(heap(which)) };
    let size = size.checked_next_multiple_of(4)?;
    let mut at = now.start;
    let mut found = None;
    while at < now.top {
        let header = get(at);
        if header & FREE == 0 {
            at = at.wrapping_add(4 + header);
            continue;
        }
        // Free blocks that follow each other become one.
        let mut room = header & !FREE;
        let mut next = at.wrapping_add(4 + room);
        while next < now.top && get(next) & FREE != 0 {
            room += 4 + (get(next) & !FREE);
            next = at.wrapping_add(4 + room);
        }
        if next >= now.top {
            // Nothing follows, so it is not a block.
            now.top = at;
            break;
        }
        put(at, room | FREE);
        if room >= size {
            if room - size >= 4 {
                put(at, size);
                put(at + 4 + size, (room - size - 4) | FREE);
            } else {
                put(at, room);
            }
            found = Some(at + 4);
            break;
        }
        at = next;
    }
    if found.is_none() && now.top < now.end && size <= now.end - now.top - 4 {
        put(now.top, size);
        found = Some(now.top + 4);
        now.top += 4 + size;
    }
    // SAFETY: as above.
    unsafe { write_volatile(heap(which), now) }
    found
}

fn give_back(block: u32) {
    if block >= 4 {
        put(block - 4, get(block - 4) | FREE);
    }
}

pub extern "C" fn init_heap(address: u32, size: u32) {
    set_up(PROGRAM, address, size);
}

/// SCPH-1001 gives -1 when there is no room.
pub extern "C" fn malloc(size: u32) -> u32 {
    take(PROGRAM, size).unwrap_or(u32::MAX)
}

pub extern "C" fn free(block: u32) {
    give_back(block);
}

pub extern "C" fn calloc(count: u32, size: u32) -> u32 {
    let Some(length) = count.checked_mul(size) else {
        return 0;
    };
    let Some(block) = take(PROGRAM, length) else {
        return 0;
    };
    for n in 0..length {
        // SAFETY: within the new block.
        unsafe { write_volatile((block + n) as *mut u8, 0) }
    }
    block
}

/// The old block is freed first, so the new one may start where it did.
pub extern "C" fn realloc(block: u32, size: u32) -> u32 {
    if block == 0 {
        return malloc(size);
    }
    let old = get(block - 4) & !FREE;
    give_back(block);
    if size == 0 {
        return 0;
    }
    let Some(new) = take(PROGRAM, size) else {
        return 0;
    };
    // Forwards is right even where they overlap: a new block that overlaps
    // the old one does not start after it.
    for n in 0..size.min(old) {
        // SAFETY: within both blocks.
        unsafe {
            let byte = read_volatile((block + n) as *const u8);
            write_volatile((new + n) as *mut u8, byte);
        }
    }
    new
}

/// Where a console keeps its control blocks. They are elsewhere here, but
/// programs may take memory from it.
pub fn set_up_kernel_memory() {
    set_up(KERNEL, 0xA000_E000, 0x2000);
}

pub extern "C" fn kernel_alloc(size: u32) -> u32 {
    take(KERNEL, size).unwrap_or(0)
}

pub extern "C" fn kernel_free(block: u32) {
    give_back(block);
}
