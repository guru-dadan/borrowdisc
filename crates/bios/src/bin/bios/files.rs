//! The files of the disc as programs reach them through the kernel.
//! Source: <https://psx-spx.consoledev.net/kernelbios/>, and what SCPH-1001
//! was seen to do where it says nothing.

use core::ptr::{read_volatile, write_volatile};

use crate::card::{alone, interrupts_on};
use crate::disc::{self, Extent, SECTOR};

/// The folder that names without a leading `\` are in; zero for the root.
static mut FOLDER: Extent = Extent { first: 0, size: 0 };

/// Does something with the drive without the program's handlers seeing it.
fn drive<T>(work: impl FnOnce() -> T) -> T {
    alone(|| {
        let result = work();
        // SAFETY: the status register of the interrupt controller.
        unsafe { write_volatile(0x1F80_1070 as *mut u32, !(1 << 2)) }
        result
    })
}

/// The text of a path up to its zero.
///
/// # Safety
/// `path` is a string that ends in a zero.
unsafe fn text(path: *const u8) -> &'static [u8] {
    let mut length = 0;
    // SAFETY: reading stops at the zero.
    while length < 64 && unsafe { *path.add(length) } != 0 {
        length += 1;
    }
    // SAFETY: these bytes are those of the string.
    unsafe { core::slice::from_raw_parts(path, length) }
}

/// What follows `cdrom:`, if a path names the disc.
///
/// # Safety
/// `path` is a string that ends in a zero.
pub unsafe fn on_disc(path: *const u8) -> Option<&'static [u8]> {
    // SAFETY: as promised.
    let text = unsafe { text(path) };
    let colon = text.iter().position(|&byte| byte == b':')?;
    text[..colon]
        .get(..5)?
        .eq_ignore_ascii_case(b"cdrom")
        .then(|| &text[colon + 1..])
}

/// Where a name is looked for from.
fn start_of(name: &[u8]) -> Option<Extent> {
    // SAFETY: a variable of the kernel.
    let folder = unsafe { read_volatile(&raw const FOLDER) };
    if name.first() == Some(&b'\\') || folder.first == 0 {
        disc::root()
    } else {
        Some(folder)
    }
}

/// The file or folder of a name on the disc.
pub fn find(name: &[u8]) -> Option<Extent> {
    drive(|| disc::open(start_of(name)?, name))
}

/// Reads sectors of a file into memory.
///
/// # Safety
/// `to` has room for them.
pub unsafe fn read(first: u32, count: u32, to: *mut u8) -> bool {
    // SAFETY: as promised.
    drive(|| unsafe { disc::read_sectors(first, count, to) })
}

/// `CdGetStatus`: the status byte of the drive, or -1.
pub extern "C" fn status() -> u32 {
    drive(disc::status).map_or(u32::MAX, u32::from)
}

/// `_96_init`: gets the drive ready.
pub extern "C" fn init() {
    drive(disc::start);
    interrupts_on();
}

pub extern "C" fn change_folder(path: *const u8) -> u32 {
    // SAFETY: the program gave a string.
    let Some(name) = (unsafe { on_disc(path) }) else {
        return 0;
    };
    let folder = find(name).unwrap_or(Extent { first: 0, size: 0 });
    // SAFETY: a variable of the kernel.
    unsafe { write_volatile(&raw mut FOLDER, folder) }
    // SCPH-1001 returns 0 also when it has done it.
    0
}

/// `CdGetLbn`: the first sector of a file named without its device, else 0.
pub extern "C" fn first_sector(path: *const u8) -> u32 {
    // SAFETY: the program gave a string.
    let name = unsafe { text(path) };
    find(name).map_or(0, |file| file.first)
}

pub extern "C" fn read_sector(count: u32, sector: u32, to: *mut u8) -> u32 {
    // SAFETY: the program gave room for the sectors it asks for.
    if unsafe { read(sector, count, to) } {
        count
    } else {
        u32::MAX
    }
}

/// A search of `firstfile`.
#[derive(Clone, Copy)]
pub struct Search {
    folder: Extent,
    pattern: [u8; 20],
    next: u32,
}

pub const NO_SEARCH: Search = Search {
    folder: Extent { first: 0, size: 0 },
    pattern: [0; 20],
    next: 0,
};

/// Splits a path into its folder and the pattern, and finds the folder.
pub fn search(name: &[u8]) -> Option<Search> {
    let slash = name.iter().rposition(|&byte| byte == b'\\');
    let (path, wanted) = match slash {
        Some(slash) => (&name[..slash + 1], &name[slash + 1..]),
        None => (&name[..0], name),
    };
    let folder = drive(|| disc::open(start_of(path)?, path))?;
    let mut pattern = [0; 20];
    let length = wanted.len().min(20);
    pattern[..length].copy_from_slice(&wanted[..length]);
    Some(Search {
        folder,
        pattern,
        // The record of the folder itself is not listed, but that of the folder
        // above it is, with the byte 1 as its name, as SCPH-1001 does.
        next: 1,
    })
}

impl Search {
    pub fn pattern(&self) -> &[u8] {
        let length = self
            .pattern
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(self.pattern.len());
        &self.pattern[..length]
    }

    /// The next file of the folder that `matches`: its name, place and number.
    pub fn next(&mut self, matches: fn(&[u8], &[u8]) -> bool) -> Option<([u8; 20], Extent)> {
        loop {
            let number = self.next;
            let (name, file) = drive(|| disc::entry(self.folder, number))?;
            self.next += 1;
            let length = name.iter().position(|&byte| byte == 0).unwrap_or(20);
            if matches(&name[..length], self.pattern()) {
                return Some((name, file));
            }
        }
    }
}

/// Bytes of a file that a read of `length` moves, from `position`.
pub fn readable(size: u32, position: u32, length: u32) -> Option<u32> {
    (length != 0 && length.is_multiple_of(SECTOR as u32) && position < size)
        .then(|| length.min(size - position))
}
