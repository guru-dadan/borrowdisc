//! Reads the code list a GameShark disc holds in memory.
//!
//! The layout was worked out from the "CDX 3" program on one such disc: a game
//! is its name ending in a zero, the number of its cheats and the cheats; a
//! cheat is its name ending in a zero, the number of its codes and the codes,
//! each a big-endian address word and value. Other discs may differ.

use std::fmt::Write;

/// The words the program writes as one byte, `0xff` first.
const WORDS: [&str; 10] = [
    "Infinite ",
    "Always ",
    "Player ",
    "Unlimited ",
    "Activate ",
    "Health",
    "Energy",
    "Lives",
    "Have ",
    "Key",
];

const LONGEST_NAME: usize = 64;
/// Fewer games in a row than this are taken for chance.
const FEWEST_GAMES: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Code {
    pub address: u32,
    pub value: u16,
}

impl Code {
    /// The same code for a release whose data lies `offset` bytes further.
    pub fn shifted(self, offset: i32) -> Self {
        // These two carry a count and a delay, not an address.
        if matches!(self.address >> 24, 0x50 | 0xc1) {
            return self;
        }
        let place = (self.address & 0x1f_ffff).wrapping_add_signed(offset) & 0x1f_ffff;
        Self {
            address: self.address & !0x1f_ffff | place,
            ..self
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cheat {
    pub name: String,
    pub codes: Vec<Code>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Game {
    pub name: String,
    pub cheats: Vec<Cheat>,
}

impl Game {
    /// The list as text, with every address moved by `offset`.
    pub fn text(&self, offset: i32) -> String {
        let mut text = format!("{}\n", self.name);
        if offset != 0 {
            let sign = if offset < 0 { "-" } else { "+" };
            let _ = writeln!(
                text,
                "Addresses shifted by {sign}{:#x}",
                offset.unsigned_abs()
            );
        }
        for cheat in &self.cheats {
            let _ = writeln!(text, "\n{}", cheat.name);
            for code in &cheat.codes {
                let code = code.shifted(offset);
                let _ = writeln!(text, "  {:08X} {:04X}", code.address, code.value);
            }
        }
        text
    }
}

/// Every game found in `memory`, sorted by name.
pub fn scan(memory: &[u8]) -> Vec<Game> {
    let mut games = Vec::new();
    let mut at = 0;
    while at < memory.len() {
        let mut run = Vec::new();
        let mut end = at;
        while let Some((game, next)) = game(memory, end) {
            run.push(game);
            end = next;
        }
        if run.len() >= FEWEST_GAMES {
            games.append(&mut run);
            at = end;
        } else {
            at += 1;
        }
    }
    games.sort_by(|a, b| a.name.cmp(&b.name));
    // The program keeps a second copy of its list.
    games.dedup();
    games
}

/// A name and the number after it, and where the next field starts.
fn name(memory: &[u8], at: usize) -> Option<(&[u8], usize, usize)> {
    let rest = memory.get(at..)?;
    let length = rest
        .iter()
        .take(LONGEST_NAME + 1)
        .position(|&byte| byte < 0x20 || byte == 0x7f)?;
    if length == 0 || rest[length] != 0 {
        return None;
    }
    let count = usize::from(*rest.get(length + 1)?);
    Some((&rest[..length], count, at + length + 2))
}

fn readable(name: &[u8]) -> String {
    let mut text = String::new();
    for &byte in name {
        match byte {
            0x20..0x7f => text.push(char::from(byte)),
            _ => {
                if let Some(word) = WORDS.get(usize::from(0xff - byte)) {
                    text.push_str(word);
                }
            }
        }
    }
    text
}

fn cheat(memory: &[u8], at: usize) -> Option<(Cheat, usize)> {
    let (title, count, start) = name(memory, at)?;
    let end = start + count * 6;
    let codes = memory
        .get(start..end)?
        .as_chunks::<6>()
        .0
        .iter()
        .map(|bytes| {
            let code = Code {
                address: u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
                value: u16::from_be_bytes([bytes[4], bytes[5]]),
            };
            let known = matches!(
                bytes[0],
                0x10 | 0x11 | 0x1f | 0x20 | 0x21 | 0x30 | 0x50 | 0x80 | 0xc0..=0xc2 | 0xd0..=0xd6 | 0xe0..=0xe3
            );
            known.then_some(code)
        })
        .collect::<Option<Vec<_>>>()?;
    Some((
        Cheat {
            name: readable(title),
            codes,
        },
        end,
    ))
}

fn game(memory: &[u8], at: usize) -> Option<(Game, usize)> {
    let (title, count, mut next) = name(memory, at)?;
    if count == 0 {
        return None;
    }
    let mut cheats = Vec::new();
    for _ in 0..count {
        let (cheat, end) = cheat(memory, next)?;
        cheats.push(cheat);
        next = end;
    }
    Some((
        Game {
            name: readable(title),
            cheats,
        },
        next,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up list: no disc data is in the repository.
    fn list() -> Vec<u8> {
        let mut memory = vec![0; 16];
        for title in [&b"GAME C"[..], b"GAME A", b"GAME B"] {
            memory.extend_from_slice(title);
            memory.extend_from_slice(&[0, 2]);
            memory.extend_from_slice(&[0xff, 0xf8, 0, 1, 0x80, 0x00, 0x12, 0x34, 0x00, 0x63]);
            memory.extend_from_slice(b"Heading\0\0");
        }
        memory.extend_from_slice(&[0; 16]);
        memory
    }

    #[test]
    fn a_list_is_read_with_its_short_words() {
        let games = scan(&list());
        let names: Vec<&str> = games.iter().map(|game| game.name.as_str()).collect();
        assert_eq!(names, ["GAME A", "GAME B", "GAME C"]);
        assert_eq!(games[0].cheats[0].name, "Infinite Lives");
        assert_eq!(
            games[0].cheats[0].codes,
            [Code {
                address: 0x8000_1234,
                value: 0x63
            }]
        );
        assert!(games[0].cheats[1].codes.is_empty());
    }

    #[test]
    fn a_second_copy_is_not_listed_twice() {
        let mut memory = list();
        memory.extend(list());
        assert_eq!(scan(&memory).len(), 3);
    }

    #[test]
    fn a_lone_match_is_taken_for_chance() {
        assert!(scan(b"\0GAME\0\x01Cheat\0\0\0").is_empty());
    }

    #[test]
    fn a_shift_moves_addresses_but_not_counts() {
        let code = |address| Code { address, value: 1 };
        assert_eq!(code(0x300c_98fb).shifted(0x520), code(0x300c_9e1b));
        assert_eq!(code(0xd00d_4428).shifted(-0x28), code(0xd00d_4400));
        assert_eq!(code(0x5000_0402).shifted(0x520), code(0x5000_0402));
    }
}
