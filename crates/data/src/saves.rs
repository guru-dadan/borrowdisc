//! The saves on a memory card image, and the files that carry cards and saves.
//!
//! Source: <https://psx-spx.consoledev.net/controllersandmemorycards/>

use borrowdisc_core::sio::MemCard;

const FRAME: usize = 128;
/// A card is 16 blocks: the directory, then 15 that hold saves.
const BLOCK: usize = 8192;
pub const BLOCKS: usize = 15;

const FIRST: u8 = 0x51;
const MIDDLE: u8 = 0x52;
const LAST: u8 = 0x53;
const FREE: u8 = 0xA0;
/// The next block field of the last block of a save.
const NO_NEXT: u16 = 0xFFFF;
/// Where the file name lies in a directory frame.
const NAME: std::ops::Range<usize> = 10..31;

/// Where the card lies in a DexDrive `.gme` file.
const GME_HEADER: usize = 0xF40;
// UNVERIFIED: psx-spx does not describe the PSP and PS3 files. These offsets
// are the ones save converters use.
const VMP_HEADER: usize = 0x80;
const PSV_NAME: usize = 0x64;
const PSV_DATA: usize = 0x84;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Save {
    /// The first block, 1 to 15.
    pub block: usize,
    pub blocks: usize,
    /// The name the game looks for, such as `BASLUS-01212XXXX`.
    pub name: String,
    pub title: String,
    /// One to three pictures of 16x16 RGBA pixels, shown in turn.
    pub icons: Vec<Vec<u8>>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ImportError {
    NotASave,
    /// The card already holds a save of this name.
    Duplicate,
    /// How many free blocks the save needs.
    NoSpace(usize),
}

impl std::fmt::Display for ImportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotASave => write!(f, "This is not a save file."),
            Self::Duplicate => write!(f, "The card already has this save."),
            Self::NoSpace(needed) => write!(f, "The save needs {needed} free blocks."),
        }
    }
}

fn entry(card: &[u8], block: usize) -> &[u8] {
    &card[block * FRAME..(block + 1) * FRAME]
}

fn set_checksum(frame: &mut [u8]) {
    frame[FRAME - 1] = frame[..FRAME - 1].iter().fold(0, |sum, byte| sum ^ byte);
}

fn name_of(entry: &[u8]) -> &[u8] {
    let name = &entry[NAME];
    let end = name.iter().position(|&byte| byte == 0);
    &name[..end.unwrap_or(name.len())]
}

/// The blocks of the save that starts at `first`, in order. A directory that
/// points in circles or at a free block ends the chain.
fn chain(card: &[u8], first: usize) -> Vec<usize> {
    let mut blocks = vec![first];
    loop {
        let at = entry(card, blocks[blocks.len() - 1]);
        let next = u16::from_le_bytes([at[8], at[9]]);
        let block = usize::from(next) + 1;
        if next == NO_NEXT
            || block > BLOCKS
            || blocks.contains(&block)
            || !matches!(entry(card, block)[0], MIDDLE | LAST)
        {
            return blocks;
        }
        blocks.push(block);
    }
}

fn first_blocks(card: &[u8]) -> impl Iterator<Item = usize> {
    (1..=BLOCKS).filter(|&block| entry(card, block)[0] == FIRST)
}

/// The saves on a card of [`MemCard::SIZE`] bytes.
pub fn saves(card: &[u8]) -> Vec<Save> {
    first_blocks(card)
        .map(|block| {
            let data = &card[block * BLOCK..(block + 1) * BLOCK];
            let name = String::from_utf8_lossy(name_of(entry(card, block))).into_owned();
            let (title, icons) = match data.starts_with(b"SC") {
                true => (title(&data[4..68]), icons(data)),
                false => (String::new(), Vec::new()),
            };
            Save {
                block,
                blocks: chain(card, block).len(),
                title: if title.is_empty() {
                    name.clone()
                } else {
                    title
                },
                name,
                icons,
            }
        })
        .collect()
}

pub fn free_blocks(card: &[u8]) -> usize {
    (1..=BLOCKS)
        .filter(|&block| entry(card, block)[0] & 0xF0 == FREE)
        .count()
}

/// Reads the Shift-JIS title. Only the Western characters are decoded; a title
/// that is mostly Japanese comes back empty.
fn title(bytes: &[u8]) -> String {
    let mut text = String::new();
    let mut unknown = 0;
    let mut bytes = bytes.iter().copied();
    while let Some(first) = bytes.next() {
        if first == 0 {
            break;
        }
        if first < 0x80 {
            text.push(first as char);
            continue;
        }
        let code = u16::from_be_bytes([first, bytes.next().unwrap_or(0)]);
        let letter = |from: u16, to: u8| char::from(to + (code - from) as u8);
        text.push(match code {
            0x8140 => ' ',
            0x8143 => ',',
            0x8144 => '.',
            0x8146 => ':',
            0x8147 => ';',
            0x8148 => '?',
            0x8149 => '!',
            0x8151 => '_',
            0x815B..=0x815D | 0x817C => '-',
            0x815E => '/',
            0x8160 => '~',
            0x8165 | 0x8166 => '\'',
            0x8167 | 0x8168 => '"',
            0x8169 => '(',
            0x816A => ')',
            0x816D => '[',
            0x816E => ']',
            0x817B => '+',
            0x8181 => '=',
            0x8193 => '%',
            0x8194 => '#',
            0x8195 => '&',
            0x8196 => '*',
            0x824F..=0x8258 => letter(0x824F, b'0'),
            0x8260..=0x8279 => letter(0x8260, b'A'),
            0x8281..=0x829A => letter(0x8281, b'a'),
            _ => {
                unknown += 1;
                '?'
            }
        });
    }
    let text = text.trim();
    if unknown * 2 > text.chars().count() {
        String::new()
    } else {
        text.to_string()
    }
}

fn icons(data: &[u8]) -> Vec<Vec<u8>> {
    let frames = match data[2] {
        0x11 => 1,
        0x12 => 2,
        0x13 => 3,
        _ => 0,
    };
    let colour = |index: u8| {
        let at = 0x60 + usize::from(index) * 2;
        let value = u16::from_le_bytes([data[at], data[at + 1]]);
        let channel = |shift: u16| {
            let five = (value >> shift) as u8 & 0x1F;
            five << 3 | five >> 2
        };
        let alpha = if value == 0 { 0 } else { 0xFF };
        [channel(0), channel(5), channel(10), alpha]
    };
    (1..=frames)
        .map(|frame| {
            data[frame * FRAME..(frame + 1) * FRAME]
                .iter()
                // The left pixel is in the low half.
                .flat_map(|&byte| [byte & 0x0F, byte >> 4])
                .flat_map(colour)
                .collect()
        })
        .collect()
}

/// The save at `block` as an `.mcs` file: its directory frame, then its blocks.
pub fn export(card: &[u8], block: usize) -> Vec<u8> {
    let mut file = entry(card, block).to_vec();
    for block in chain(card, block) {
        file.extend_from_slice(&card[block * BLOCK..(block + 1) * BLOCK]);
    }
    file
}

/// Puts an `.mcs` save on the card. The card is unchanged on an error.
pub fn import(card: &mut [u8], save: &[u8]) -> Result<(), ImportError> {
    let size = save.len().saturating_sub(FRAME);
    let needed = size / BLOCK;
    if !size.is_multiple_of(BLOCK) || !(1..=BLOCKS).contains(&needed) {
        return Err(ImportError::NotASave);
    }
    let name = name_of(&save[..FRAME]);
    if name.is_empty() {
        return Err(ImportError::NotASave);
    }
    if first_blocks(card).any(|block| name_of(entry(card, block)) == name) {
        return Err(ImportError::Duplicate);
    }
    let free: Vec<usize> = (1..=BLOCKS)
        .filter(|&block| entry(card, block)[0] & 0xF0 == FREE)
        .take(needed)
        .collect();
    if free.len() < needed {
        return Err(ImportError::NoSpace(needed));
    }
    for (number, (&block, data)) in free.iter().zip(save[FRAME..].chunks(BLOCK)).enumerate() {
        card[block * BLOCK..(block + 1) * BLOCK].copy_from_slice(data);
        let frame = &mut card[block * FRAME..(block + 1) * FRAME];
        frame.fill(0);
        frame[0] = match number {
            0 => FIRST,
            _ if number + 1 == needed => LAST,
            _ => MIDDLE,
        };
        if number == 0 {
            frame[4..8].copy_from_slice(&(size as u32).to_le_bytes());
            frame[NAME][..name.len()].copy_from_slice(name);
        }
        let next = free
            .get(number + 1)
            .map_or(NO_NEXT, |&next| next as u16 - 1);
        frame[8..10].copy_from_slice(&next.to_le_bytes());
        set_checksum(frame);
    }
    Ok(())
}

/// Marks the save at `block` as deleted, as the console does: the data stays.
pub fn delete(card: &mut [u8], block: usize) {
    for block in chain(card, block) {
        let frame = &mut card[block * FRAME..(block + 1) * FRAME];
        // 0x51, 0x52 and 0x53 become 0xA1, 0xA2 and 0xA3.
        frame[0] = FREE | (frame[0] & 0x0F);
        set_checksum(frame);
    }
}

/// The card in a `.mcr`-like, DexDrive or PSP file. The flag says whether the
/// file is the plain image, which can be written back.
pub fn card_from_file(file: &[u8]) -> Option<(Vec<u8>, bool)> {
    let at = |start: usize| file.get(start..start + MemCard::SIZE).map(<[u8]>::to_vec);
    if file.len() == MemCard::SIZE {
        file.starts_with(b"MC").then(|| (file.to_vec(), true))
    } else if file.starts_with(b"123-456-STD") {
        Some((at(GME_HEADER)?, false))
    } else if file.starts_with(b"\0PMV") {
        Some((at(VMP_HEADER)?, false))
    } else {
        None
    }
}

/// The save in an `.mcs` or PS3 `.psv` file, as `.mcs`.
pub fn save_from_file(file: &[u8]) -> Option<Vec<u8>> {
    if file.starts_with(b"\0VSP") {
        let data = file.get(PSV_DATA..)?;
        let mut save = vec![0; FRAME];
        save[0] = FIRST;
        save[NAME][..20].copy_from_slice(&file[PSV_NAME..PSV_NAME + 20]);
        save.extend_from_slice(data);
        return data.starts_with(b"SC").then_some(save);
    }
    let size = file.len().checked_sub(FRAME)?;
    let whole = size > 0 && size.is_multiple_of(BLOCK) && size <= BLOCKS * BLOCK;
    (whole && file[FRAME..].starts_with(b"SC")).then(|| file.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card() -> Vec<u8> {
        MemCard::formatted().image().to_vec()
    }

    fn save(name: &str, blocks: usize) -> Vec<u8> {
        let mut save = vec![0; FRAME + blocks * BLOCK];
        save[0] = FIRST;
        save[NAME][..name.len()].copy_from_slice(name.as_bytes());
        let data = &mut save[FRAME..];
        data[..3].copy_from_slice(b"SC\x11");
        // "Ab 1" in full-width Shift-JIS.
        data[4..12].copy_from_slice(&[0x82, 0x60, 0x82, 0x82, 0x81, 0x40, 0x82, 0x50]);
        // Colour 1 is red; the first pixel uses it.
        data[0x62] = 0x1F;
        data[FRAME] = 0x01;
        data[blocks * BLOCK - 1] = 7;
        save
    }

    #[test]
    fn a_save_goes_on_a_card_and_comes_back_the_same() {
        let mut card = card();
        let two = save("BASLUS-00000TWO", 2);
        import(&mut card, &two).unwrap();

        let found = saves(&card);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].block, found[0].blocks), (1, 2));
        assert_eq!(found[0].name, "BASLUS-00000TWO");
        assert_eq!(found[0].title, "Ab 1");
        assert_eq!(found[0].icons[0][..8], [0xFF, 0, 0, 0xFF, 0, 0, 0, 0]);
        assert_eq!(free_blocks(&card), 13);
        assert_eq!(export(&card, 1)[FRAME..], two[FRAME..]);
        for frame in card[..16 * FRAME].chunks(FRAME) {
            assert_eq!(frame.iter().fold(0, |sum, byte| sum ^ byte), 0);
        }
        assert_eq!(import(&mut card, &two), Err(ImportError::Duplicate));
    }

    #[test]
    fn deleting_frees_the_blocks_and_a_full_card_refuses() {
        let mut card = card();
        import(&mut card, &save("BIG", 14)).unwrap();
        let before = card.clone();
        assert_eq!(
            import(&mut card, &save("TWO", 2)),
            Err(ImportError::NoSpace(2))
        );
        assert_eq!(card, before);

        delete(&mut card, 1);
        assert!(saves(&card).is_empty());
        assert_eq!(free_blocks(&card), BLOCKS);
        assert_eq!(card[FRAME], 0xA1);
        import(&mut card, &save("TWO", 2)).unwrap();
        assert_eq!(saves(&card)[0].blocks, 2);
    }

    #[test]
    fn cards_and_saves_are_found_in_other_files() {
        let image = card();
        assert_eq!(card_from_file(&image), Some((image.clone(), true)));
        for (magic, header) in [(&b"123-456-STD"[..], GME_HEADER), (b"\0PMV", VMP_HEADER)] {
            let mut file = vec![0; header];
            file[..magic.len()].copy_from_slice(magic);
            file.extend_from_slice(&image);
            assert_eq!(card_from_file(&file), Some((image.clone(), false)));
            assert_eq!(card_from_file(&file[..file.len() - 1]), None);
        }
        assert_eq!(card_from_file(&vec![0; MemCard::SIZE]), None);

        let one = save("ONE", 1);
        assert_eq!(save_from_file(&one), Some(one.clone()));
        let mut psv = vec![0; PSV_DATA];
        psv[..4].copy_from_slice(b"\0VSP");
        psv[PSV_NAME..PSV_NAME + 3].copy_from_slice(b"ONE");
        psv.extend_from_slice(&one[FRAME..]);
        let converted = save_from_file(&psv).unwrap();
        assert_eq!(name_of(&converted[..FRAME]), b"ONE");
        assert_eq!(converted[FRAME..], one[FRAME..]);
        assert_eq!(save_from_file(&image), None);
    }
}
