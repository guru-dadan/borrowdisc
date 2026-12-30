//! Memory cards: the serial port, the frames of a card and the files on it.
//! Sources: <https://psx-spx.consoledev.net/controllersandmemorycards/> and
//! <https://psx-spx.consoledev.net/kernelbios/>
//!
//! Every call finishes its work before it returns, but the events of a call that
//! goes on by itself on a console arrive some VBlanks later, as programs expect:
//! they get ready to wait only after the call has returned. Which events a call
//! delivers, of the card functions, of the card itself or both, and when, was
//! seen on SCPH-1001 with `cardtest`.

use core::ptr::{read_volatile, write_volatile};

use crate::disc::SECTOR;
use crate::events::{deliver, undeliver};
use crate::files;

const DATA: *mut u8 = 0x1F80_1040 as *mut u8;
const STATUS: *const u16 = 0x1F80_1044 as *const u16;
const MODE: *mut u16 = 0x1F80_1048 as *mut u16;
const CONTROL: *mut u16 = 0x1F80_104A as *mut u16;
const BAUD: *mut u16 = 0x1F80_104E as *mut u16;
const I_STAT: *mut u32 = 0x1F80_1070 as *mut u32;
const I_MASK: *mut u32 = 0x1F80_1074 as *mut u32;
/// The bit of VBlank in the interrupt controller.
const VBLANK: u32 = 1;

/// The bit of the serial port in the interrupt controller.
const PORT_IRQ: u32 = 1 << 7;
const FRAME: usize = 128;
/// Directory entries, which is also the number of blocks for files.
const ENTRIES: usize = 15;
const BLOCK: u32 = 8192;
/// Frames in a block.
const FRAMES: u32 = 64;
const SECTORS: u32 = 1024;
const HANDLES: usize = 16;

/// Classes of events: of the card functions, and of the card itself.
const SOFTWARE: u32 = 0xF400_0001;
const HARDWARE: u32 = 0xF000_0011;
const DONE: u32 = 0x0004;
const ABSENT: u32 = 0x0100;
const NEW: u32 = 0x2000;
const FAILED: u32 = 0x8000;

/// Error numbers of the file functions.
const NOT_FOUND: u32 = 0x02;
const BAD_HANDLE: u32 = 0x09;
const IO: u32 = 0x10;
const EXISTS: u32 = 0x11;
const OTHER_DEVICE: u32 = 0x12;
const NO_DEVICE: u32 = 0x13;
const BAD_VALUE: u32 = 0x16;
const NO_HANDLE: u32 = 0x18;
const FULL: u32 = 0x1C;

const FIRST: u8 = 0x51;
const MIDDLE: u8 = 0x52;
const LAST: u8 = 0x53;
const FREE: u8 = 0xA0;

/// VBlanks until a call is over. SCPH-1001 was seen to take two or more.
const DELAY: u32 = 2;

/// What `_card_status` answers.
const READY: u32 = 0x01;
const READING: u32 = 0x02;
const WRITING: u32 = 0x04;
const ASKING: u32 = 0x08;

/// Which classes of events a call delivers.
const OF_CARD: u32 = 1;
const OF_FUNCTIONS: u32 = 2;
/// A sector that the program itself asked for.
const OF_SECTOR: u32 = 4;

/// Calls the functions and readies the events of a call. Of the card itself,
/// SCPH-1001 calls the functions but leaves no event ready, except after a
/// sector the program asked for: a game was seen to find that event a frame
/// later (`cardtest`, which looks much later, finds none).
fn tell(classes: u32, spec: u32) {
    if classes & OF_SECTOR != 0 {
        deliver(HARDWARE, spec);
    }
    if classes & OF_CARD != 0 {
        deliver(HARDWARE, spec);
        undeliver(HARDWARE, spec);
    }
    if classes & OF_FUNCTIONS != 0 {
        deliver(SOFTWARE, spec);
    }
}

/// The events of a call on files, which are over when it returns: the functions
/// are called, and no event is left ready.
fn told(classes: u32, spec: u32) {
    tell(classes, spec);
    if classes & OF_FUNCTIONS != 0 {
        undeliver(SOFTWARE, spec);
    }
}

/// What a call has still to tell.
#[derive(Clone, Copy)]
struct Pending {
    /// VBlanks left, or 0 if there is nothing to tell.
    frames: u32,
    busy: u32,
    classes: u32,
    spec: u32,
}

const NOTHING: Pending = Pending {
    frames: 0,
    busy: 0,
    classes: 0,
    spec: 0,
};

static mut PENDING: [Pending; 2] = [NOTHING; 2];

/// The interrupt changes these behind the back of a program.
fn pending(port: usize) -> *mut Pending {
    (&raw mut PENDING).cast::<Pending>().wrapping_add(port & 1)
}

/// Keeps an event for later. Without VBlank interrupts there is no later.
fn later(port: usize, busy: u32, classes: u32, spec: u32) {
    // One thing per card at a time: what was still to tell is told now.
    settle(port);
    // SAFETY: a register of the interrupt controller.
    if unsafe { read_volatile(I_MASK) } & VBLANK == 0 {
        tell(classes, spec);
        return;
    }
    let next = Pending {
        frames: DELAY,
        busy,
        classes,
        spec,
    };
    // SAFETY: the entry of this port.
    alone(|| unsafe { write_volatile(pending(port), next) });
}

/// Tells now what a card still has to tell.
fn settle(port: usize) {
    let now = alone(|| {
        // SAFETY: the entry of this port.
        unsafe {
            let now = read_volatile(pending(port));
            write_volatile(pending(port), NOTHING);
            now
        }
    });
    if now.frames != 0 {
        tell(now.classes, now.spec);
    }
}

/// Called by the kernel at every VBlank.
pub fn tick() {
    for port in 0..2 {
        // SAFETY: the entry of this port; interrupts are off in the handler.
        let mut now = unsafe { read_volatile(pending(port)) };
        if now.frames == 0 {
            continue;
        }
        now.frames -= 1;
        if now.frames == 0 {
            // SAFETY: as above. Emptied first, as the event's function may call
            // the card again.
            unsafe { write_volatile(pending(port), NOTHING) };
            tell(now.classes, now.spec);
        } else {
            // SAFETY: as above.
            unsafe { write_volatile(pending(port), now) };
        }
    }
}

/// `StartCARD2`: the VBlank interrupt is what tells a program that a card is
/// done.
pub extern "C" fn start() -> u32 {
    // SAFETY: a register of the interrupt controller.
    unsafe { write_volatile(I_MASK, read_volatile(I_MASK) | VBLANK) }
    interrupts_on();
    1
}

#[derive(Clone, Copy, PartialEq)]
pub enum Fault {
    /// Nothing answers.
    Absent,
    /// The card answers but refuses.
    Bad,
}

/// An open file, on a card or on the disc.
#[derive(Clone, Copy)]
struct File {
    used: bool,
    disc: bool,
    /// Where a file of the disc starts.
    sector: u32,
    port: u8,
    first: u8,
    size: u32,
    position: u32,
    mode: u32,
    error: u32,
}

const CLOSED: File = File {
    used: false,
    disc: false,
    sector: 0,
    port: 0,
    first: 0,
    size: 0,
    position: 0,
    mode: 0,
    error: 0,
};

/// The directory of a card, as last read from it.
#[derive(Clone, Copy)]
struct Directory([[u8; FRAME]; ENTRIES]);

static mut FILES: [File; HANDLES] = [CLOSED; HANDLES];
static mut DIRECTORIES: [Directory; 2] = [Directory([[0; FRAME]; ENTRIES]); 2];
static mut ERROR: u32 = 0;
/// The broken sectors of each card: the one in place n has its data in frame
/// 36 + n. Zero, which is no data sector, stands for none.
static mut BROKEN: [[u16; BROKEN_SECTORS]; 2] = [[0; BROKEN_SECTORS]; 2];
const BROKEN_SECTORS: usize = 20;
const FIRST_LIST: u32 = 16;
const FIRST_REPLACEMENT: u32 = 36;
/// Whether the last `firstfile` was on the disc, and that search.
static mut ON_DISC: u32 = 0;
static mut DISC_SEARCH: files::Search = files::NO_SEARCH;
/// What `firstfile` was asked for, for `nextfile` to go on with.
static mut PATTERN: [u8; 21] = [0; 21];
static mut SEARCHED: (usize, usize) = (0, 0);

fn file(handle: u32) -> Option<&'static mut File> {
    // SAFETY: the kernel does one thing at a time with its files.
    let files = unsafe { &mut *(&raw mut FILES).cast::<[File; HANDLES]>() };
    files.get_mut(handle as usize).filter(|file| file.used)
}

fn directory(port: usize) -> &'static mut Directory {
    // SAFETY: the kernel does one thing at a time with its directories.
    let directories = unsafe { &mut *(&raw mut DIRECTORIES).cast::<[Directory; 2]>() };
    &mut directories[port & 1]
}

fn set_error(error: u32) {
    // SAFETY: a variable of the kernel.
    unsafe { write_volatile(&raw mut ERROR, error) }
}

fn fail(error: u32) -> u32 {
    set_error(error);
    u32::MAX
}

/// Turns interrupts on, as `ExitCriticalSection` does. SCPH-1001 leaves them
/// on after it has started the controllers or the drive.
pub fn interrupts_on() {
    let status: u32;
    // SAFETY: reads and writes the status register.
    unsafe {
        core::arch::asm!("mfc0 $8, $12", "nop", out("$8") status);
        core::arch::asm!("mtc0 $8, $12", "nop", in("$8") status | 0x401);
    }
}

/// Runs without interrupts, so that the handlers of a program, which may read
/// controllers through the same port, do not break into a transfer.
pub fn alone<T>(work: impl FnOnce() -> T) -> T {
    let status: u32;
    // SAFETY: turns interrupts off and, after the work, back to what they were.
    unsafe {
        core::arch::asm!("mfc0 $8, $12", "nop", out("$8") status);
        core::arch::asm!("mtc0 $8, $12", "nop", "nop", in("$8") status & !1);
    }
    let result = work();
    // SAFETY: as above.
    unsafe { core::arch::asm!("mtc0 $8, $12", "nop", in("$8") status) }
    result
}

/// Sends a byte and takes the one that comes back. With `more`, the device has
/// to ask for the next one within so many looks.
pub fn exchange(byte: u8, more: bool, patience: u32) -> Result<u8, Fault> {
    // SAFETY: registers of the serial port and the interrupt controller.
    unsafe {
        write_volatile(CONTROL, read_volatile(CONTROL) | 1 << 4);
        write_volatile(I_STAT, !PORT_IRQ);
        write_volatile(DATA, byte);
        let mut tries = 0;
        while read_volatile(STATUS) & 2 == 0 {
            tries += 1;
            if tries > patience {
                return Err(Fault::Absent);
            }
        }
        let reply = read_volatile(DATA);
        tries = 0;
        while more && read_volatile(I_STAT) & PORT_IRQ == 0 {
            tries += 1;
            if tries > patience {
                return Err(Fault::Absent);
            }
        }
        Ok(reply)
    }
}

/// A card may take about 31000 cycles before it asks for more.
const CARD: u32 = 100_000;

/// Selects what is in a port, runs a conversation with it and lets it go.
pub fn talk<T>(port: usize, conversation: impl FnOnce() -> Result<T, Fault>) -> Result<T, Fault> {
    alone(|| {
        // SAFETY: registers of the serial port.
        unsafe {
            write_volatile(CONTROL, 1 << 6);
            write_volatile(MODE, 0x000D);
            write_volatile(BAUD, 0x0088);
            // Send, select the port and let /ACK raise the interrupt bit.
            write_volatile(CONTROL, 0x1003 | (port as u16 & 1) << 13);
            for n in 0..50u32 {
                core::hint::black_box(n);
            }
        }
        let result = conversation();
        // SAFETY: as above.
        unsafe {
            write_volatile(CONTROL, 0);
            write_volatile(I_STAT, !PORT_IRQ);
        }
        result
    })
}

/// The flag of the card in a port. Bit 3 is set while it has not been written
/// since it was put in.
fn flag(port: usize) -> Result<u8, Fault> {
    talk(port, || {
        exchange(0x81, true, CARD)?;
        exchange(0x52, true, CARD)
    })
}

fn read_frame(port: usize, sector: u32, to: &mut [u8; FRAME]) -> Result<(), Fault> {
    let [high, low] = (sector as u16).to_be_bytes();
    talk(port, || {
        for byte in [0x81, 0x52, 0, 0, high, low, 0, 0] {
            exchange(byte, true, CARD)?;
        }
        // The card repeats the number of the sector, or FFFFh if it has none.
        if exchange(0, true, CARD)? != high || exchange(0, true, CARD)? != low {
            return Err(Fault::Bad);
        }
        let mut sum = high ^ low;
        for byte in to.iter_mut() {
            *byte = exchange(0, true, CARD)?;
            sum ^= *byte;
        }
        let checksum = exchange(0, true, CARD)?;
        if exchange(0, false, CARD)? != 0x47 || checksum != sum {
            return Err(Fault::Bad);
        }
        Ok(())
    })
}

fn write_frame(port: usize, sector: u32, from: &[u8; FRAME]) -> Result<(), Fault> {
    let [high, low] = (sector as u16).to_be_bytes();
    talk(port, || {
        for byte in [0x81, 0x57, 0, 0, high, low] {
            exchange(byte, true, CARD)?;
        }
        let mut sum = high ^ low;
        for &byte in from {
            exchange(byte, true, CARD)?;
            sum ^= byte;
        }
        for byte in [sum, 0, 0] {
            exchange(byte, true, CARD)?;
        }
        if exchange(0, false, CARD)? != 0x47 {
            return Err(Fault::Bad);
        }
        Ok(())
    })
}

/// Whether the card in a port has been formatted.
fn formatted(port: usize) -> Result<bool, Fault> {
    let mut header = [0; FRAME];
    read_frame(port, 0, &mut header)?;
    Ok(&header[..2] == b"MC")
}

/// Reads the directory of a card. Fails for one that has not been formatted.
fn load(port: usize) -> Result<(), Fault> {
    if !formatted(port)? {
        return Err(Fault::Bad);
    }
    for (n, entry) in directory(port).0.iter_mut().enumerate() {
        read_frame(port, 1 + n as u32, entry)?;
    }
    let mut frame = [0; FRAME];
    for n in 0..BROKEN_SECTORS {
        read_frame(port, FIRST_LIST + n as u32, &mut frame)?;
        // FFFFFFFFh stands for none, and so does anything off the card.
        let sector = u32::from_le_bytes([frame[0], frame[1], frame[2], frame[3]]);
        let sector = if sector < SECTORS { sector as u16 } else { 0 };
        // SAFETY: the kernel does one thing at a time with its cards.
        unsafe { write_volatile(broken(port).wrapping_add(n), sector) }
    }
    Ok(())
}

fn broken(port: usize) -> *mut u16 {
    (&raw mut BROKEN)
        .cast::<u16>()
        .wrapping_add((port & 1) * BROKEN_SECTORS)
}

/// Where the data of a sector of a file really is.
fn replaced(port: usize, sector: u32) -> u32 {
    (0..BROKEN_SECTORS)
        // SAFETY: an index within the list.
        .find(|&n| u32::from(unsafe { read_volatile(broken(port).wrapping_add(n)) }) == sector)
        .map_or(sector, |n| FIRST_REPLACEMENT + n as u32)
}

/// Writes one entry of the directory to the card, with its checksum.
fn store(port: usize, n: usize) -> Result<(), Fault> {
    let entry = &mut directory(port).0[n];
    entry[127] = entry[..127].iter().fold(0, |sum, byte| sum ^ byte);
    write_frame(port, 1 + n as u32, entry)
}

/// The blocks of a file, following the entries from its first.
fn chain(port: usize, first: usize) -> impl Iterator<Item = usize> {
    let mut next = Some(first);
    core::iter::from_fn(move || {
        let now = next.filter(|&n| n < ENTRIES)?;
        let entry = &directory(port).0[now];
        next = Some(usize::from(u16::from_le_bytes([entry[8], entry[9]])));
        Some(now)
    })
    .take(ENTRIES)
}

fn name_of(entry: &[u8; FRAME]) -> &[u8] {
    let name = &entry[10..30];
    let length = name
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(name.len());
    &name[..length]
}

/// `?` stands for any one character and `*` for all that follow.
fn matches(name: &[u8], pattern: &[u8]) -> bool {
    let mut at = 0;
    for &wanted in pattern {
        match wanted {
            b'*' => return true,
            b'?' if at < name.len() => {}
            _ if name.get(at) == Some(&wanted) => {}
            _ => return false,
        }
        at += 1;
    }
    at == name.len()
}

fn find(port: usize, name: &[u8]) -> Option<usize> {
    directory(port)
        .0
        .iter()
        .position(|entry| entry[0] == FIRST && name_of(entry) == name)
}

/// Splits `bu00:NAME` into the port and the name.
///
/// # Safety
/// `path` is a string that ends in a zero.
unsafe fn parse(path: *const u8) -> Option<(usize, &'static [u8])> {
    // SAFETY: reading stops at the zero.
    let byte = |n: usize| unsafe { *path.add(n) };
    let mut length = 0;
    while length < 64 && byte(length) != 0 {
        length += 1;
    }
    // SAFETY: these bytes are those of the string.
    let text = unsafe { core::slice::from_raw_parts(path, length) };
    let port = match text.get(..5)? {
        b"bu00:" => 0,
        b"bu10:" => 1,
        _ => return None,
    };
    Some((port, &text[5..]))
}

/// The directory of the card a path is on, read anew, and the name in it.
fn on_card(path: *const u8) -> Result<(usize, &'static [u8]), u32> {
    // SAFETY: the program gave a string.
    let (port, name) = unsafe { parse(path) }.ok_or(NO_DEVICE)?;
    load(port).map_err(|_| IO)?;
    Ok((port, name))
}

fn create(port: usize, name: &[u8], blocks: u32) -> Result<usize, u32> {
    if name.is_empty() || name.len() > 20 {
        return Err(BAD_VALUE);
    }
    let blocks = blocks.max(1) as usize;
    let mut free = [0; ENTRIES];
    let mut count = 0;
    for (n, entry) in directory(port).0.iter().enumerate() {
        if entry[0] & 0xF0 == FREE && count < blocks {
            free[count] = n;
            count += 1;
        }
    }
    if count < blocks {
        return Err(FULL);
    }
    for (place, &n) in free[..count].iter().enumerate() {
        let entry = &mut directory(port).0[n];
        entry.fill(0);
        entry[0] = match place {
            0 => FIRST,
            _ if place + 1 == count => LAST,
            _ => MIDDLE,
        };
        let next = free[..count]
            .get(place + 1)
            .map_or(0xFFFF, |&next| next as u16);
        entry[8..10].copy_from_slice(&next.to_le_bytes());
        if place == 0 {
            entry[4..8].copy_from_slice(&(count as u32 * BLOCK).to_le_bytes());
            entry[10..10 + name.len()].copy_from_slice(name);
        }
        store(port, n).map_err(|_| IO)?;
    }
    Ok(free[0])
}

/// The first handle that is free. The first two belong to the terminal.
fn free_handle() -> Option<usize> {
    // SAFETY: the kernel does one thing at a time with its files.
    let files = unsafe { &*(&raw const FILES).cast::<[File; HANDLES]>() };
    (2..HANDLES).find(|&n| !files[n].used)
}

fn keep(handle: usize, file: File) -> u32 {
    // SAFETY: as above.
    let files = unsafe { &mut *(&raw mut FILES).cast::<[File; HANDLES]>() };
    files[handle] = file;
    handle as u32
}

fn open_on_disc(name: &[u8]) -> u32 {
    let Some(handle) = free_handle() else {
        return fail(NO_HANDLE);
    };
    let Some(found) = files::find(name) else {
        return fail(NOT_FOUND);
    };
    let file = File {
        used: true,
        disc: true,
        sector: found.first,
        size: found.size,
        ..CLOSED
    };
    keep(handle, file)
}

pub extern "C" fn open(path: *const u8, mode: u32) -> u32 {
    // SAFETY: the program gave a string.
    if let Some(name) = unsafe { files::on_disc(path) } {
        return open_on_disc(name);
    }
    let (port, name) = match on_card(path) {
        Ok(found) => found,
        Err(error) => return fail(error),
    };
    let Some(handle) = free_handle() else {
        return fail(NO_HANDLE);
    };
    let mut classes = OF_CARD;
    let first = match (find(port, name), mode & 0x200 != 0) {
        (Some(_), true) => return fail(EXISTS),
        (Some(first), false) => first,
        (None, false) => return fail(NOT_FOUND),
        (None, true) => match create(port, name, mode >> 16) {
            Ok(first) => {
                // Writing the directory is told of as well.
                classes |= OF_FUNCTIONS;
                first
            }
            Err(error) => return fail(error),
        },
    };
    let entry = &directory(port).0[first];
    let file = File {
        used: true,
        port: port as u8,
        first: first as u8,
        size: u32::from_le_bytes([entry[4], entry[5], entry[6], entry[7]]),
        mode,
        ..CLOSED
    };
    told(classes, DONE);
    keep(handle, file)
}

pub extern "C" fn lseek(handle: u32, offset: u32, from: u32) -> u32 {
    let Some(file) = file(handle) else {
        return fail(BAD_HANDLE);
    };
    match from {
        0 => file.position = offset,
        1 => file.position = file.position.wrapping_add(offset),
        _ => {
            file.error = BAD_VALUE;
            return fail(BAD_VALUE);
        }
    }
    file.position
}

/// Reads whole sectors of a file of the disc.
fn read_disc(file: &mut File, memory: *mut u8, length: u32) -> u32 {
    let Some(moved) = files::readable(file.size, file.position, length) else {
        file.error = BAD_VALUE;
        return fail(BAD_VALUE);
    };
    let sector = SECTOR as u32;
    let first = file.sector + file.position / sector;
    // SAFETY: the program gave room for `length` bytes.
    if !unsafe { files::read(first, moved.div_ceil(sector), memory) } {
        file.error = IO;
        return fail(IO);
    }
    file.position += moved;
    moved
}

/// Moves whole frames between a file and memory.
fn transfer(handle: u32, memory: *mut u8, length: u32, write: bool) -> u32 {
    let Some(file) = file(handle) else {
        return fail(BAD_HANDLE);
    };
    if file.disc {
        return if write {
            fail(BAD_HANDLE)
        } else {
            read_disc(file, memory, length)
        };
    }
    let frame = FRAME as u32;
    // Less than a frame moves nothing and is no error, as on SCPH-1001.
    if length < frame {
        return 0;
    }
    let end = file.position.checked_add(length);
    if !length.is_multiple_of(frame)
        || !file.position.is_multiple_of(frame)
        || end.is_none_or(|end| end > file.size)
    {
        file.error = BAD_VALUE;
        return fail(BAD_VALUE);
    }
    let port = usize::from(file.port);
    for n in 0..length / frame {
        let at = file.position + n * frame;
        let Some(block) = chain(port, usize::from(file.first)).nth((at / BLOCK) as usize) else {
            file.error = IO;
            return fail(IO);
        };
        // Block 0 holds the directory, so that of entry n is block n + 1.
        let sector = replaced(port, (block as u32 + 1) * FRAMES + at % BLOCK / frame);
        // SAFETY: the program gave room for `length` bytes.
        let part = unsafe { &mut *memory.add((n * frame) as usize).cast::<[u8; FRAME]>() };
        let moved = if write {
            write_frame(port, sector, part)
        } else {
            read_frame(port, sector, part)
        };
        if moved.is_err() {
            file.error = IO;
            deliver(SOFTWARE, FAILED);
            return fail(IO);
        }
    }
    file.position += length;
    // A file opened with bit 15 is told of the end by an event.
    if file.mode & 0x8000 != 0 {
        let busy = if write { WRITING } else { READING };
        later(port, busy, OF_FUNCTIONS, DONE);
        return 0;
    }
    let classes = if write {
        OF_CARD | OF_FUNCTIONS
    } else {
        OF_CARD
    };
    told(classes, DONE);
    length
}

pub extern "C" fn read(handle: u32, to: *mut u8, length: u32) -> u32 {
    transfer(handle, to, length, false)
}

pub extern "C" fn write(handle: u32, from: *mut u8, length: u32) -> u32 {
    transfer(handle, from, length, true)
}

pub extern "C" fn close(handle: u32) -> u32 {
    let Some(file) = file(handle) else {
        return fail(BAD_HANDLE);
    };
    file.used = false;
    handle
}

/// Frees every entry and writes what an empty card holds.
pub extern "C" fn format(device: *const u8) -> u32 {
    // SAFETY: the program gave a string.
    let Some((port, _)) = (unsafe { parse(device) }) else {
        return 0;
    };
    let mut frame = [0u8; FRAME];
    for sector in 1..36 {
        frame.fill(0);
        if sector <= ENTRIES as u32 {
            // A free entry with no next block.
            frame[0] = FREE;
        } else {
            // No broken sector.
            frame[..4].fill(0xFF);
        }
        frame[8..10].fill(0xFF);
        frame[127] = frame[..127].iter().fold(0, |sum, byte| sum ^ byte);
        if write_frame(port, sector, &frame).is_err() {
            return 0;
        }
    }
    frame.fill(0);
    frame[..2].copy_from_slice(b"MC");
    frame[127] = b'M' ^ b'C';
    u32::from(write_frame(port, 0, &frame).is_ok())
}

/// What `firstfile` and `nextfile` fill in.
#[repr(C)]
pub struct Entry {
    name: [u8; 20],
    attributes: u32,
    size: u32,
    next: u32,
    sector: u32,
    reserved: u32,
}

/// The next file that matches the search, from where the last one left off.
pub extern "C" fn nextfile(to: *mut Entry) -> *mut Entry {
    // SAFETY: a variable of the kernel.
    if unsafe { read_volatile(&raw const ON_DISC) } != 0 {
        return next_on_disc(to);
    }
    // SAFETY: variables of the kernel.
    let (pattern, (port, from)) = unsafe {
        (
            read_volatile(&raw const PATTERN),
            read_volatile(&raw const SEARCHED),
        )
    };
    let length = pattern
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(pattern.len());
    for n in from..ENTRIES {
        let entry = &directory(port).0[n];
        if entry[0] != FIRST || !matches(name_of(entry), &pattern[..length]) {
            continue;
        }
        let mut name = [0; 20];
        name[..name_of(entry).len()].copy_from_slice(name_of(entry));
        let found = Entry {
            name,
            // As on SCPH-1001, the zero that ends a name of 20 characters
            // lands in the attributes and clears them, so that a program reads
            // the name to its end and no further.
            attributes: if name_of(entry).len() < name.len() {
                u32::from(entry[0] & 0xF0)
            } else {
                0
            },
            size: u32::from_le_bytes([entry[4], entry[5], entry[6], entry[7]]),
            next: 0,
            sector: (n as u32 + 1) * FRAMES,
            reserved: 0,
        };
        // SAFETY: the program gave room for an entry, and the search goes on
        // after it.
        unsafe {
            write_volatile(to, found);
            write_volatile(&raw mut SEARCHED, (port, n + 1));
        }
        return to;
    }
    // SAFETY: a variable of the kernel.
    unsafe { write_volatile(&raw mut SEARCHED, (port, ENTRIES)) }
    set_error(NOT_FOUND);
    core::ptr::null_mut()
}

fn next_on_disc(to: *mut Entry) -> *mut Entry {
    // SAFETY: the kernel does one thing at a time with its search.
    let search = unsafe { &mut *(&raw mut DISC_SEARCH).cast::<files::Search>() };
    let Some((name, file)) = search.next(matches) else {
        set_error(NOT_FOUND);
        return core::ptr::null_mut();
    };
    let found = Entry {
        name,
        attributes: 0,
        size: file.size,
        next: 0,
        sector: file.first,
        reserved: 0,
    };
    // SAFETY: the program gave room for an entry.
    unsafe { write_volatile(to, found) }
    to
}

pub extern "C" fn firstfile(path: *const u8, to: *mut Entry) -> *mut Entry {
    // SAFETY: the program gave a string.
    let disc = unsafe { files::on_disc(path) };
    // SAFETY: a variable of the kernel.
    unsafe { write_volatile(&raw mut ON_DISC, u32::from(disc.is_some())) }
    if let Some(name) = disc {
        let Some(search) = files::search(name) else {
            set_error(NOT_FOUND);
            return core::ptr::null_mut();
        };
        // SAFETY: as above.
        unsafe { write_volatile(&raw mut DISC_SEARCH, search) }
        return next_on_disc(to);
    }
    let (port, wanted) = match on_card(path) {
        Ok(found) => found,
        Err(error) => {
            set_error(error);
            // SAFETY: the program gave a string.
            if let Some((port, _)) = unsafe { parse(path) }
                && flag(port).is_err()
            {
                told(OF_CARD, ABSENT);
            }
            return core::ptr::null_mut();
        }
    };
    let mut pattern = [0; 21];
    let length = wanted.len().min(20);
    pattern[..length].copy_from_slice(&wanted[..length]);
    // SAFETY: variables of the kernel.
    unsafe {
        write_volatile(&raw mut PATTERN, pattern);
        write_volatile(&raw mut SEARCHED, (port, 0));
    }
    let found = nextfile(to);
    // A search of a card is told of, whether it found anything or not.
    let spec = if flag(port).is_ok() { DONE } else { ABSENT };
    told(OF_CARD, spec);
    found
}

pub extern "C" fn erase(path: *const u8) -> u32 {
    let result = on_card(path).and_then(|(port, name)| {
        let first = find(port, name).ok_or(NOT_FOUND)?;
        for n in chain(port, first) {
            // 5xh in use becomes Axh deleted.
            directory(port).0[n][0] ^= FIRST ^ (FREE | 1);
            store(port, n).map_err(|_| IO)?;
        }
        Ok(())
    });
    if result.is_ok() {
        told(OF_CARD | OF_FUNCTIONS, DONE);
    }
    result.map_err(set_error).is_ok().into()
}

/// Brings back a file that was deleted and whose blocks are still free.
pub extern "C" fn undelete(path: *const u8) -> u32 {
    let result = on_card(path).and_then(|(port, name)| {
        if find(port, name).is_some() {
            return Err(EXISTS);
        }
        let first = directory(port)
            .0
            .iter()
            .position(|entry| entry[0] == FREE | 1 && name_of(entry) == name)
            .ok_or(NOT_FOUND)?;
        for n in chain(port, first) {
            // Axh deleted becomes 5xh in use again, unless it was taken since.
            let state = &mut directory(port).0[n][0];
            if *state & 0xF0 == FREE {
                *state ^= FIRST ^ (FREE | 1);
                store(port, n).map_err(|_| IO)?;
            }
        }
        Ok(())
    });
    if result.is_ok() {
        told(OF_CARD | OF_FUNCTIONS, DONE);
    }
    result.map_err(set_error).is_ok().into()
}

pub extern "C" fn rename(old: *const u8, new: *const u8) -> u32 {
    let result = on_card(old).and_then(|(port, old)| {
        // SAFETY: the program gave a string.
        let (other, new) = unsafe { parse(new) }.ok_or(NO_DEVICE)?;
        if other != port {
            return Err(OTHER_DEVICE);
        }
        if new.is_empty() || new.len() > 20 {
            return Err(BAD_VALUE);
        }
        if find(port, new).is_some() {
            return Err(EXISTS);
        }
        let n = find(port, old).ok_or(NOT_FOUND)?;
        let name = &mut directory(port).0[n][10..31];
        name.fill(0);
        name[..new.len()].copy_from_slice(new);
        store(port, n).map_err(|_| IO)
    });
    if result.is_ok() {
        told(OF_CARD | OF_FUNCTIONS, DONE);
    }
    result.map_err(set_error).is_ok().into()
}

pub extern "C" fn last_error() -> u32 {
    // SAFETY: a variable of the kernel.
    unsafe { read_volatile(&raw const ERROR) }
}

pub extern "C" fn file_error(handle: u32) -> u32 {
    file(handle).map_or(u32::MAX, |file| file.error)
}

/// The port of a slot number: 00h to 0Fh is the first, 10h to 1Fh the second.
fn port_of(slot: u32) -> usize {
    (slot >> 4) as usize & 1
}

/// `_card_info`: whether there is a card, and whether it is new.
pub extern "C" fn info(slot: u32) -> u32 {
    let port = port_of(slot);
    let spec = match flag(port) {
        Ok(flag) if flag & 8 != 0 => NEW,
        Ok(_) => DONE,
        Err(_) => ABSENT,
    };
    later(port, ASKING, OF_CARD | OF_FUNCTIONS, spec);
    1
}

/// `_card_load`: reads the directory of a card.
pub extern "C" fn load_card(slot: u32) -> u32 {
    let port = port_of(slot);
    let spec = match load(port) {
        Ok(()) => DONE,
        Err(Fault::Bad) => NEW,
        Err(Fault::Absent) => ABSENT,
    };
    later(port, READING, OF_CARD | OF_FUNCTIONS, spec);
    1
}

/// Tells a program how reading or writing one sector went.
fn report(port: usize, busy: u32, result: Result<(), Fault>) -> u32 {
    let spec = match result {
        Ok(()) => DONE,
        Err(Fault::Absent) => ABSENT,
        Err(Fault::Bad) => FAILED,
    };
    later(port, busy, OF_SECTOR, spec);
    1
}

pub extern "C" fn card_read(slot: u32, sector: u32, to: *mut u8) -> u32 {
    if sector > SECTORS {
        return 0;
    }
    // SAFETY: the program gave room for a sector.
    let to = unsafe { &mut *to.cast::<[u8; FRAME]>() };
    let port = port_of(slot);
    report(port, READING, read_frame(port, sector, to))
}

pub extern "C" fn card_write(slot: u32, sector: u32, from: *const u8) -> u32 {
    if sector > SECTORS {
        return 0;
    }
    // A null pointer is given when only the card's flag is to be cleared.
    let mut frame = [0; FRAME];
    if !from.is_null() {
        // SAFETY: the program gave a sector.
        frame = unsafe { read_volatile(from.cast::<[u8; FRAME]>()) };
    }
    let port = port_of(slot);
    report(port, WRITING, write_frame(port, sector, &frame))
}

/// `_card_status`: what the card of a slot is doing.
pub extern "C" fn status(slot: u32) -> u32 {
    // SAFETY: the entry of this port.
    let now = unsafe { read_volatile(pending(port_of(slot))) };
    if now.frames == 0 { READY } else { now.busy }
}

/// `_card_wait`: returns when the card is done. The work is, so only its
/// event is left to tell.
pub extern "C" fn wait(slot: u32) -> u32 {
    settle(port_of(slot));
    READY
}
