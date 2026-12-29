//! Save states: the whole machine as bytes.
//!
//! The BIOS, the disc and the memory cards are not part of a state. The BIOS
//! and the disc must not be copied, and putting back an old card would undo
//! saves made since. Loading keeps those of the running machine.

use std::mem;

use crate::system::System;

const MAGIC: &[u8; 4] = b"BDSV";
/// Changes whenever the layout of the machine does; the test below notices.
const FORMAT: u32 = 3;
const HEADER: usize = MAGIC.len() + 4 + 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateError {
    /// Not a save state.
    Unknown,
    /// Made by a version whose states have another layout.
    Format,
    Damaged,
}

impl std::fmt::Display for StateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Unknown => "not a BorrowDisc save state",
            Self::Format => "made by another version of BorrowDisc",
            Self::Damaged => "the file is damaged",
        })
    }
}

/// FNV-1a over 8 bytes at a time: enough to notice a damaged file.
fn checksum(data: &[u8]) -> u64 {
    data.chunks(8).fold(0xCBF2_9CE4_8422_2325, |hash, chunk| {
        let mut word = [0; 8];
        word[..chunk.len()].copy_from_slice(chunk);
        (hash ^ u64::from_le_bytes(word)).wrapping_mul(0x0100_0000_01B3)
    })
}

impl System {
    pub fn save_state(&self) -> Vec<u8> {
        let payload = postcard::to_stdvec(self).expect("the machine always serializes");
        let mut state = Vec::with_capacity(HEADER + payload.len());
        state.extend_from_slice(MAGIC);
        state.extend_from_slice(&FORMAT.to_le_bytes());
        state.extend_from_slice(&checksum(&payload).to_le_bytes());
        state.extend_from_slice(&payload);
        state
    }

    /// Replaces the machine with a saved one. On error nothing changes.
    pub fn load_state(&mut self, state: &[u8]) -> Result<(), StateError> {
        if state.len() < HEADER || !state.starts_with(MAGIC) {
            return Err(StateError::Unknown);
        }
        let (header, payload) = state.split_at(HEADER);
        if header[4..8] != FORMAT.to_le_bytes() {
            return Err(StateError::Format);
        }
        if header[8..] != checksum(payload).to_le_bytes() {
            return Err(StateError::Damaged);
        }
        let mut loaded: System = postcard::from_bytes(payload).map_err(|_| StateError::Damaged)?;
        if !loaded.bus.memory_has_its_size() {
            return Err(StateError::Damaged);
        }
        loaded.bus.keep_media(&mut self.bus);
        *self = mem::replace(&mut loaded, System::without_bios());
        Ok(())
    }
}

/// The memories of the machine apart from the rest of it, for rewinding.
impl System {
    /// The machine without its memories, and the memories as words.
    pub(crate) fn split_state(&mut self) -> (Vec<u8>, Vec<u64>) {
        let memories = self.bus.take_memories();
        let rest = postcard::to_stdvec(self).expect("the machine always serializes");
        let (ram, vram, sound) = &memories;
        let mut words = Vec::with_capacity((ram.len() + vram.len() * 2 + sound.len()) / 8);
        words.extend(
            ram.as_chunks()
                .0
                .iter()
                .map(|&chunk| u64::from_le_bytes(chunk)),
        );
        words.extend(vram.as_chunks::<4>().0.iter().map(|pixels| {
            let pixels = pixels.iter().rev();
            pixels.fold(0, |word, &pixel| word << 16 | u64::from(pixel))
        }));
        words.extend(
            sound
                .as_chunks()
                .0
                .iter()
                .map(|&chunk| u64::from_le_bytes(chunk)),
        );
        self.bus.put_memories(memories);
        (rest, words)
    }

    /// Puts back what `split_state` of this machine gave.
    pub(crate) fn join_state(&mut self, rest: &[u8], words: &[u64]) {
        let mut memories = self.bus.take_memories();
        let mut loaded: System = postcard::from_bytes(rest).expect("made by split_state");
        loaded.bus.keep_media(&mut self.bus);
        let (ram, vram, sound) = &mut memories;
        let (ram_words, words) = words.split_at(ram.len() / 8);
        let (vram_words, sound_words) = words.split_at(vram.len() / 4);
        for (chunk, word) in ram.as_chunks_mut().0.iter_mut().zip(ram_words) {
            *chunk = word.to_le_bytes();
        }
        for (pixels, word) in vram.as_chunks_mut::<4>().0.iter_mut().zip(vram_words) {
            for (n, pixel) in pixels.iter_mut().enumerate() {
                *pixel = (word >> (16 * n)) as u16;
            }
        }
        for (chunk, word) in sound.as_chunks_mut().0.iter_mut().zip(sound_words) {
            *chunk = word.to_le_bytes();
        }
        loaded.bus.put_memories(memories);
        *self = loaded;
    }
}

/// Serde for a sector on the heap.
pub(crate) mod sector {
    use serde::de::Error;
    use serde::{Deserialize, Deserializer, Serializer};

    use crate::disc::SECTOR_SIZE;

    pub fn serialize<S: Serializer>(
        sector: &[u8; SECTOR_SIZE],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_bytes(sector)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Box<[u8; SECTOR_SIZE]>, D::Error> {
        let bytes = <&[u8]>::deserialize(deserializer)?;
        let sector: [u8; SECTOR_SIZE] = bytes.try_into().map_err(D::Error::custom)?;
        Ok(Box::new(sector))
    }
}

/// The same for a sector that may be absent.
pub(crate) mod optional_sector {
    use serde::de::Error;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use crate::disc::SECTOR_SIZE;

    pub fn serialize<S: Serializer>(
        sector: &Option<Box<[u8; SECTOR_SIZE]>>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        sector
            .as_ref()
            .map(|sector| &sector[..])
            .serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Box<[u8; SECTOR_SIZE]>>, D::Error> {
        let Some(bytes) = Option::<Vec<u8>>::deserialize(deserializer)? else {
            return Ok(None);
        };
        let sector: Box<[u8]> = bytes.into_boxed_slice();
        sector
            .try_into()
            .map(Some)
            .map_err(|_| D::Error::custom("a sector of the wrong size"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::Width;

    #[test]
    fn a_state_brings_the_machine_back() {
        let mut system = System::without_bios();
        system.bus.write(0x100, Width::Word, 0x1234).unwrap();
        system.cpu.set_reg(5, 7);
        let state = system.save_state();
        system.bus.write(0x100, Width::Word, 0).unwrap();
        system.cpu.set_reg(5, 0);
        system.load_state(&state).unwrap();
        assert_eq!(system.bus.read(0x100, Width::Word), Ok(0x1234));
        assert_eq!(system.cpu.reg(5), 7);
        // Both run on in the same way.
        system.step();
        let after = system.save_state();
        system.load_state(&state).unwrap();
        system.step();
        assert_eq!(system.save_state(), after);
    }

    #[test]
    fn a_bad_state_changes_nothing() {
        let mut system = System::without_bios();
        system.cpu.set_reg(5, 7);
        let good = system.save_state();
        system.cpu.set_reg(5, 1);
        let mut damaged = good.clone();
        *damaged.last_mut().unwrap() ^= 1;
        let mut newer = good.clone();
        newer[4] += 1;
        for (state, error) in [
            (&b"nonsense"[..], StateError::Unknown),
            (&damaged, StateError::Damaged),
            (&newer, StateError::Format),
            (&good[..good.len() - 1], StateError::Damaged),
        ] {
            assert_eq!(system.load_state(state), Err(error));
        }
        assert_eq!(system.cpu.reg(5), 1);
    }

    /// If this fails, the layout changed: raise `FORMAT`, then update the
    /// length.
    #[test]
    fn the_layout_matches_the_format_number() {
        let length = System::without_bios().save_state().len();
        assert_eq!((FORMAT, length), (3, 3_155_410));
    }
}
