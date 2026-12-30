//! Events: how the kernel tells a program that something happened.
//! Source: <https://psx-spx.consoledev.net/kernelbios/>

use core::ptr::{read_volatile, write_volatile};

/// Room for as many events as a program may ask for. A console has 16 unless
/// SYSTEM.CNF says otherwise.
const ROOM: usize = 32;
/// How many of them there are.
static mut EVENTS: u32 = 0;

const FREE: u32 = 0;
const DISABLED: u32 = 0x1000;
const BUSY: u32 = 0x2000;
const READY: u32 = 0x4000;
const CALL: u32 = 0x1000;
const MARK: u32 = 0x2000;

/// An event control block, laid out as programs may expect to find it.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Event {
    class: u32,
    status: u32,
    spec: u32,
    mode: u32,
    function: u32,
    unused: [u32; 2],
}

static mut TABLE: [Event; ROOM] = [Event {
    class: 0,
    status: FREE,
    spec: 0,
    mode: 0,
    function: 0,
    unused: [0; 2],
}; ROOM];

pub fn table() -> *mut Event {
    (&raw mut TABLE).cast()
}

pub fn count() -> usize {
    // SAFETY: a single word.
    unsafe { read_volatile(&raw const EVENTS) as usize }
}

/// Sets how many events there are, and frees them all.
pub fn configure(wanted: u32) {
    let count = (wanted as usize).clamp(1, ROOM);
    // SAFETY: blocks of the table and words of the kernel.
    unsafe {
        write_volatile(&raw mut EVENTS, count as u32);
        for n in 0..ROOM {
            set_status(table().wrapping_add(n), FREE);
        }
        write_volatile(0x120 as *mut u32, table() as u32);
        write_volatile(0x124 as *mut u32, (count * size_of::<Event>()) as u32);
    }
}

/// The blocks one by one. They are read and written whole and volatile, as
/// interrupts change them behind the back of a program that waits.
fn blocks() -> impl Iterator<Item = *mut Event> {
    (0..count()).map(|n| table().wrapping_add(n))
}

fn block(handle: u32) -> Option<*mut Event> {
    let index = (handle & 0xFFFF) as usize;
    (index < count()).then(|| table().wrapping_add(index))
}

/// # Safety
/// `event` is one of the blocks of the table.
unsafe fn status(event: *mut Event) -> u32 {
    // SAFETY: promised by the caller.
    unsafe { read_volatile(&raw const (*event).status) }
}

/// # Safety
/// `event` is one of the blocks of the table.
unsafe fn set_status(event: *mut Event, status: u32) {
    // SAFETY: promised by the caller.
    unsafe { write_volatile(&raw mut (*event).status, status) }
}

pub extern "C" fn open(class: u32, spec: u32, mode: u32, function: u32) -> u32 {
    for (index, event) in blocks().enumerate() {
        // SAFETY: a block of the table.
        unsafe {
            if status(event) == FREE {
                write_volatile(
                    event,
                    Event {
                        class,
                        status: DISABLED,
                        spec,
                        mode,
                        function,
                        unused: [0; 2],
                    },
                );
                return 0xF100_0000 | index as u32;
            }
        }
    }
    u32::MAX
}

/// Sets the status of an event that is open.
fn change(handle: u32, to: u32) -> u32 {
    if let Some(event) = block(handle) {
        // SAFETY: a block of the table.
        unsafe {
            if status(event) != FREE {
                set_status(event, to);
            }
        }
    }
    1
}

pub extern "C" fn close(handle: u32) -> u32 {
    if let Some(event) = block(handle) {
        // SAFETY: a block of the table.
        unsafe { set_status(event, FREE) }
    }
    1
}

pub extern "C" fn enable(handle: u32) -> u32 {
    change(handle, BUSY)
}

pub extern "C" fn disable(handle: u32) -> u32 {
    change(handle, DISABLED)
}

pub extern "C" fn test(handle: u32) -> u32 {
    let Some(event) = block(handle) else {
        return 0;
    };
    // SAFETY: a block of the table.
    unsafe {
        if status(event) != READY {
            return 0;
        }
        set_status(event, BUSY);
    }
    1
}

pub extern "C" fn wait(handle: u32) -> u32 {
    let Some(event) = block(handle) else {
        return 0;
    };
    // SAFETY: a block of the table.
    unsafe {
        if matches!(status(event), FREE | DISABLED) {
            return 0;
        }
        while status(event) != READY {}
        set_status(event, BUSY);
    }
    1
}

/// Every enabled event of this class and spec calls its function or becomes
/// ready, as its mode says.
pub extern "C" fn deliver(class: u32, spec: u32) {
    for event in blocks() {
        // SAFETY: a block of the table.
        let now = unsafe { read_volatile(event) };
        if now.status != BUSY || now.class != class || now.spec != spec {
            continue;
        }
        if now.mode == CALL && now.function != 0 {
            // SAFETY: the program gave this function when it opened the event.
            unsafe { core::mem::transmute::<usize, extern "C" fn()>(now.function as usize)() }
        } else if now.mode == MARK {
            // SAFETY: a block of the table.
            unsafe { set_status(event, READY) }
        }
    }
}

pub extern "C" fn undeliver(class: u32, spec: u32) {
    for event in blocks() {
        // SAFETY: a block of the table.
        let now = unsafe { read_volatile(event) };
        if now.status == READY && now.mode == MARK && now.class == class && now.spec == spec {
            // SAFETY: a block of the table.
            unsafe { set_status(event, BUSY) }
        }
    }
}
