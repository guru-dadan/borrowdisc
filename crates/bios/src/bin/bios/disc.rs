//! Reading the disc and starting the program on it.
//! Sources: <https://psx-spx.consoledev.net/cdromdrive/>,
//! <https://psx-spx.consoledev.net/cdromformat/> and, for SYSTEM.CNF and the
//! program header, <https://psx-spx.consoledev.net/kernelbios/>

use core::ptr::{read_volatile, write_volatile};

use borrowbios::{print, print_hex};

use crate::cache::__flush_cache;
use crate::exec::{EMPTY, Header};
use crate::threads;

const BANK: *mut u8 = 0x1F80_1800 as *mut u8;
const PORT_1: *mut u8 = 0x1F80_1801 as *mut u8;
const PORT_2: *mut u8 = 0x1F80_1802 as *mut u8;
const PORT_3: *mut u8 = 0x1F80_1803 as *mut u8;

pub const DATA_READY: u8 = 1;
pub const COMPLETE: u8 = 2;
pub const ACKNOWLEDGED: u8 = 3;
pub const END: u8 = 4;
pub const FAILED: u8 = 5;

/// Bytes of data in a sector.
pub const SECTOR: usize = 2048;

fn read(port: *mut u8) -> u8 {
    // SAFETY: a register of the drive.
    unsafe { read_volatile(port) }
}

fn write(port: *mut u8, value: u8) {
    // SAFETY: a register of the drive.
    unsafe { write_volatile(port, value) }
}

/// Sends a command, having cleared what was left of the one before.
pub fn send(command: u8, parameters: &[u8]) {
    write(BANK, 1);
    // Acknowledge everything and empty the parameters.
    write(PORT_3, 0x5F);
    write(BANK, 0);
    while read(BANK) & 0x80 != 0 {}
    for &byte in parameters {
        write(PORT_2, byte);
    }
    write(PORT_1, command);
}

/// Waits for the next response, takes its bytes and acknowledges it. Returns
/// its kind, or 0 if none came.
fn response() -> u8 {
    write(BANK, 1);
    let mut kind = 0;
    for _ in 0..10_000_000 {
        kind = read(PORT_3) & 7;
        if kind != 0 {
            break;
        }
    }
    while read(BANK) & 0x20 != 0 {
        read(PORT_1);
    }
    write(PORT_3, 0x1F);
    kind
}

/// The answer that is there, with its first two bytes, acknowledged. 0 if
/// there is none.
pub fn answer(bytes: &mut [u8; 2]) -> u8 {
    write(BANK, 1);
    let kind = read(PORT_3) & 7;
    let mut n = 0;
    while read(BANK) & 0x20 != 0 {
        let byte = read(PORT_1);
        if let Some(to) = bytes.get_mut(n) {
            *to = byte;
        }
        n += 1;
    }
    if kind != 0 {
        write(PORT_3, 0x1F);
    }
    kind
}

/// Moves the sector that is waiting to memory.
pub fn take_data(to: *mut u8, length: usize) {
    write(BANK, 0);
    write(PORT_3, 0x80); // Ask for the data.
    while read(BANK) & 0x40 == 0 {}
    for n in 0..length {
        // SAFETY: the caller's program gave room for the sector.
        unsafe { write_volatile(to.add(n), read(PORT_2)) }
    }
    write(PORT_3, 0);
}

/// Gets the drive ready. A disc that is still spinning up refuses to be read,
/// so this is tried until a sector comes.
pub fn start() -> bool {
    write(BANK, 0);
    write(PORT_3, 0);
    // Let the drive raise interrupts, which programs expect to be so.
    write(BANK, 1);
    write(PORT_2, 0x1F);
    send(0x0A, &[]); // Init
    if response() != ACKNOWLEDGED || response() != COMPLETE {
        return false;
    }
    send(0x0C, &[]); // Demute
    response() == ACKNOWLEDGED
}

/// The status byte of the drive, by `Getstat`. Asking clears the bit that
/// tells the lid was open, once it is closed again.
pub fn status() -> Option<u8> {
    send(0x01, &[]);
    write(BANK, 1);
    let mut kind = 0;
    for _ in 0..10_000_000 {
        kind = read(PORT_3) & 7;
        if kind != 0 {
            break;
        }
    }
    write(BANK, 0);
    let status = (read(BANK) & 0x20 != 0).then(|| read(PORT_1));
    write(BANK, 1);
    while read(BANK) & 0x20 != 0 {
        read(PORT_1);
    }
    write(PORT_3, 0x1F);
    status.filter(|_| kind == ACKNOWLEDGED)
}

fn to_bcd(value: u32) -> u8 {
    (value / 10 * 16 + value % 10) as u8
}

/// Reads whole sectors, from `first`, to `to`.
///
/// # Safety
/// `to` must have room for `count` sectors.
pub unsafe fn read_sectors(first: u32, count: u32, to: *mut u8) -> bool {
    // The address on a disc counts from two seconds before its data.
    let at = first + 150;
    let place = [to_bcd(at / 75 / 60), to_bcd(at / 75 % 60), to_bcd(at % 75)];
    for _ in 0..100 {
        send(0x0E, &[0x80]); // Setmode: double speed, 2048 bytes.
        if response() != ACKNOWLEDGED {
            continue;
        }
        send(0x02, &place); // Setloc
        if response() != ACKNOWLEDGED {
            continue;
        }
        send(0x06, &[]); // ReadN
        if response() != ACKNOWLEDGED {
            continue;
        }
        let mut done = 0;
        while done < count && response() == DATA_READY {
            write(BANK, 0);
            write(PORT_3, 0x80); // Ask for the data.
            while read(BANK) & 0x40 == 0 {}
            for n in 0..SECTOR {
                // SAFETY: within the sectors the caller has room for.
                unsafe { write_volatile(to.add(done as usize * SECTOR + n), read(PORT_2)) }
            }
            write(PORT_3, 0);
            done += 1;
        }
        send(0x09, &[]); // Pause
        response();
        response();
        if done == count {
            return true;
        }
    }
    false
}

static mut BUFFER: [u32; SECTOR / 4] = [0; SECTOR / 4];

/// A sector read into the buffer of the kernel.
fn sector(number: u32) -> Option<&'static [u8; SECTOR]> {
    let buffer = (&raw mut BUFFER).cast::<u8>();
    // SAFETY: the buffer holds a sector, and only one is looked at at a time.
    unsafe { read_sectors(number, 1, buffer).then(|| &*buffer.cast::<[u8; SECTOR]>()) }
}

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

/// Where a file or directory is: its first sector and its size.
#[derive(Clone, Copy)]
pub struct Extent {
    pub first: u32,
    pub size: u32,
}

fn extent(record: &[u8]) -> Extent {
    Extent {
        first: word(record, 2),
        size: word(record, 10),
    }
}

/// Looks for a name in a directory. The `;1` after a name need not be given.
fn find(directory: Extent, name: &[u8]) -> Option<Extent> {
    for number in 0..directory.size.div_ceil(SECTOR as u32) {
        let data = sector(directory.first + number)?;
        let mut at = 0;
        while at + 33 < SECTOR && data[at] != 0 {
            let record = data.get(at..at + usize::from(data[at]))?;
            let found = record.get(33..33 + usize::from(record[32]))?;
            let plain = found.split(|&byte| byte == b';').next()?;
            if found.eq_ignore_ascii_case(name) || plain.eq_ignore_ascii_case(name) {
                return Some(extent(record));
            }
            at += record.len();
        }
    }
    None
}

/// The nth record of a directory: its name, filled with zeros, and its place.
pub fn entry(directory: Extent, number: u32) -> Option<([u8; 20], Extent)> {
    let mut left = number;
    for part in 0..directory.size.div_ceil(SECTOR as u32) {
        let data = sector(directory.first + part)?;
        let mut at = 0;
        while at + 33 < SECTOR && data[at] != 0 {
            let record = data.get(at..at + usize::from(data[at]))?;
            if left == 0 {
                let found = record.get(33..33 + usize::from(record[32]))?;
                let mut name = [0; 20];
                let length = found.len().min(19);
                name[..length].copy_from_slice(&found[..length]);
                return Some((name, extent(record)));
            }
            left -= 1;
            at += record.len();
        }
    }
    None
}

/// Follows a path such as `DIR\NAME;1` from the root.
pub fn open(root: Extent, path: &[u8]) -> Option<Extent> {
    path.split(|&byte| byte == b'\\' || byte == b'/')
        .filter(|part| !part.is_empty())
        .try_fold(root, find)
}

/// What SYSTEM.CNF says to start, and where its stack begins.
pub struct Boot {
    path: [u8; 64],
    length: usize,
    /// The name with its device, ending in a zero.
    pub whole: [u8; 64],
    pub threads: u32,
    pub events: u32,
    pub stack: u32,
}

fn hex(text: &[u8]) -> u32 {
    text.iter()
        .map_while(|&byte| char::from(byte).to_digit(16))
        .fold(0, |value, digit| value << 4 | digit)
}

pub fn settings(text: &[u8]) -> Boot {
    let mut boot = Boot {
        path: [0; 64],
        length: 0,
        whole: [0; 64],
        threads: 4,
        events: 0x10,
        stack: 0x801F_FF00,
    };
    for line in text.split(|&byte| byte == b'\n' || byte == b'\r' || byte == 0) {
        let Some(equals) = line.iter().position(|&byte| byte == b'=') else {
            continue;
        };
        let (name, value) = (line[..equals].trim_ascii(), line[equals + 1..].trim_ascii());
        if name.eq_ignore_ascii_case(b"STACK") {
            boot.stack = hex(value);
        } else if name.eq_ignore_ascii_case(b"TCB") {
            boot.threads = hex(value);
        } else if name.eq_ignore_ascii_case(b"EVENT") {
            boot.events = hex(value);
        } else if name.eq_ignore_ascii_case(b"BOOT") {
            let named = value
                .split(|byte| byte.is_ascii_whitespace())
                .next()
                .unwrap_or(value);
            let kept = named.len().min(boot.whole.len() - 1);
            boot.whole[..kept].copy_from_slice(&named[..kept]);
            // Without the device, and without what may follow as arguments.
            let value = match value.iter().position(|&byte| byte == b':') {
                Some(colon) => &value[colon + 1..],
                None => value,
            };
            let value = value
                .split(|byte| byte.is_ascii_whitespace())
                .next()
                .unwrap_or(value);
            boot.length = value.len().min(boot.path.len());
            boot.path[..boot.length].copy_from_slice(&value[..boot.length]);
        }
    }
    boot
}

/// Where the files of the disc start.
pub fn root() -> Option<Extent> {
    let volume = sector(16)?;
    (&volume[1..6] == b"CD001").then(|| extent(&volume[156..190]))
}

/// Finds a program and reads its header and, with `body`, the program itself.
pub fn program(path: &[u8], header: &mut Header, body: bool) -> bool {
    let mut read = || {
        let file = open(root()?, path)?;
        let data = sector(file.first)?;
        if &data[..8] != b"PS-X EXE" {
            return None;
        }
        // SAFETY: the sector holds more than a header's worth of words.
        *header = unsafe { read_volatile(data[0x10..].as_ptr().cast::<Header>()) };
        let count = header.text_size.div_ceil(SECTOR as u32);
        // SAFETY: the header says where the program belongs.
        (!body || unsafe { read_sectors(file.first + 1, count, header.text as *mut u8) })
            .then_some(())
    };
    read().is_some()
}

/// Loads the program of the disc and runs it. Returns only if it cannot.
pub fn boot() -> Option<()> {
    if !start() {
        return None;
    }
    let root = root()?;
    let boot = match find(root, b"SYSTEM.CNF") {
        Some(file) => settings(&sector(file.first)?[..(file.size as usize).min(SECTOR)]),
        None => settings(b""),
    };
    let path = match boot.length {
        0 => &b"PSX.EXE"[..],
        length => &boot.path[..length],
    };
    threads::set_conf(boot.events, boot.threads, boot.stack);
    let mut header = EMPTY;
    if !program(path, &mut header, true) {
        return None;
    }
    let (entry, gp) = (header.entry, header.gp);
    let stack = match header.stack {
        0 => boot.stack,
        base => base.wrapping_add(header.stack_offset),
    };
    for n in 0..header.zeros_size {
        // SAFETY: memory the program asks to start at zero.
        unsafe { write_volatile(header.zeros.wrapping_add(n) as *mut u8, 0) }
    }
    // SAFETY: invalidates the cache and nothing else.
    unsafe { __flush_cache() }
    print(b"Starting ");
    print(path);
    print(b" at ");
    print_hex(entry);
    print(b"\n");
    // Nothing of this is left pending for the program.
    // SAFETY: the status register of the interrupt controller.
    unsafe { write_volatile(0x1F80_1070 as *mut u32, 0) }
    // SAFETY: the program is in memory; it takes over and does not come back.
    unsafe {
        core::arch::asm!(
            ".set noreorder",
            "move $28, $5",
            "move $29, $6",
            "move $30, $6",
            "jr $8",
            "li $4, 1",
            ".set reorder",
            in("$8") entry,
            in("$5") gp,
            in("$6") stack,
            options(noreturn),
        )
    }
}
