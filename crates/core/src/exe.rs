//! PS-EXE files.
//!
//! Source: <https://psx-spx.consoledev.net/cdromfileformats/>
//!
//! UNVERIFIED: the header layout was checked against a summary of that page,
//! not its verbatim text.

const HEADER_SIZE: usize = 0x800;

#[derive(Debug, PartialEq, Eq)]
pub enum ExeError {
    /// Missing `PS-X EXE` header.
    NotAnExe,
    /// The file is shorter than its header says.
    Truncated,
}

#[derive(Debug)]
pub struct Exe<'a> {
    pub pc: u32,
    pub gp: u32,
    pub load_address: u32,
    pub data: &'a [u8],
    pub bss_address: u32,
    pub bss_size: u32,
    /// Initial stack pointer, or `None` to keep the current one.
    pub sp: Option<u32>,
}

impl<'a> Exe<'a> {
    pub fn parse(file: &'a [u8]) -> Result<Self, ExeError> {
        if file.len() < HEADER_SIZE || !file.starts_with(b"PS-X EXE") {
            return Err(ExeError::NotAnExe);
        }
        let word = |offset: usize| {
            u32::from_le_bytes([
                file[offset],
                file[offset + 1],
                file[offset + 2],
                file[offset + 3],
            ])
        };
        let size = word(0x1C) as usize;
        let data = file[HEADER_SIZE..].get(..size).ok_or(ExeError::Truncated)?;
        let sp_base = word(0x30);
        Ok(Self {
            pc: word(0x10),
            gp: word(0x14),
            load_address: word(0x18),
            data,
            bss_address: word(0x28),
            bss_size: word(0x2C),
            sp: (sp_base != 0).then(|| sp_base.wrapping_add(word(0x34))),
        })
    }
}
