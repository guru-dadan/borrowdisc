//! The characters in ROM and where each code is.
//! Source: <https://psx-spx.consoledev.net/kernelbios/> for the places of the
//! sets; which code leads where was seen on SCPH-1001 with `systest`. The
//! glyphs are this project's own (`make-font.js`): kana and kanji are not
//! drawn yet and show as boxes.

/// Bytes of a 16x15 character.
const SIZE: u32 = 30;
const CHARSET_2: u32 = 0xBFC6_6000;
const KANJI: u32 = 0xBFC6_9D68;
/// Kanji of the first level.
const KANJI_COUNT: u32 = (0xBFC7_F8DE - KANJI) / SIZE;

#[used]
#[unsafe(link_section = ".fixed.66000")]
static FIRST_SETS: [u8; (KANJI - CHARSET_2) as usize] =
    *include_bytes!("../../../font/charset2.bin");

/// A box for every kanji.
const fn boxes<const LENGTH: usize>() -> [u8; LENGTH] {
    let mut bytes = [0; LENGTH];
    let mut at = 0;
    while at < LENGTH {
        let line = (at % SIZE as usize) / 2;
        let row: u16 = match line {
            1 | 13 => 0x7FFE,
            2..=12 => 0x4002,
            _ => 0,
        };
        bytes[at] = (row >> 8) as u8;
        bytes[at + 1] = row as u8;
        at += 2;
    }
    bytes
}

#[used]
#[unsafe(link_section = ".fixed.69d68")]
static KANJI_SET: [u8; (KANJI_COUNT * SIZE) as usize] = boxes();

#[used]
#[unsafe(link_section = ".fixed.7f8de")]
static ASCII: [u8; 95 * 15] = *include_bytes!("../../../font/ascii.bin");

/// The codes of the first sets: the first of a run, its length and the number
/// of its character. Unassigned codes are in it too, as the console has them.
const RUNS: [(u16, u8, u16); 35] = include!("../../../font/runs.rs");

enum Place {
    First(u32),
    Kanji(u32),
    None,
}

fn place(code: u32) -> Place {
    for (first, length, index) in RUNS {
        let n = code.wrapping_sub(u32::from(first));
        if n < u32::from(length) {
            return Place::First(u32::from(index) + n);
        }
    }
    let (lead, trail) = (code >> 8, code & 0xFF);
    if !(0x889F..=0x9FFC).contains(&code) || !(0x40..=0xFC).contains(&trail) {
        return Place::None;
    }
    // 188 codes per first byte; 7Fh stands where 7Eh does.
    let within = trail - 0x40 - u32::from(trail >= 0x7F);
    match ((lead - 0x88) * 188 + within).checked_sub(94) {
        Some(index) => Place::Kanji(index),
        None => Place::None,
    }
}

/// `Krom2RawAdd`: the address of a character, or -1.
pub extern "C" fn address(code: u32) -> u32 {
    match place(code & 0xFFFF) {
        Place::First(index) => CHARSET_2 + index * SIZE,
        Place::Kanji(index) if index < KANJI_COUNT => KANJI + index * SIZE,
        _ => u32::MAX,
    }
}

/// `Krom2Offset`: the number of a character within its set, or the code itself.
pub extern "C" fn offset(code: u32) -> u32 {
    match place(code & 0xFFFF) {
        Place::First(index) | Place::Kanji(index) => index,
        Place::None => code,
    }
}
