//! Rewind: moments of the machine kept in memory, to go back through.
//!
//! A whole save state is over 3 MB, too much to keep several times a second.
//! Nearly all of it is main, video and sound memory, which changes little from
//! one moment to the next. So only the newest memory is kept whole, and every
//! older moment as the words that differ from the one after it. The rest of
//! the machine is small and kept as it is.

use std::collections::VecDeque;

use crate::system::System;

/// Everything but the three memories, and how to get the memories of this
/// moment from those of the next one.
struct Older {
    rest: Vec<u8>,
    delta: Vec<u64>,
}

impl Older {
    fn size(&self) -> usize {
        self.rest.len() + self.delta.len() * 8
    }
}

struct Newest {
    rest: Vec<u8>,
    memory: Vec<u64>,
}

/// The moments kept, the oldest dropped when they are too many or too large.
/// A moment holds no BIOS, disc or memory card, so whoever changes the disc
/// has to clear them.
pub struct Rewind {
    newest: Option<Newest>,
    older: VecDeque<Older>,
    /// The bytes of `older`.
    size: usize,
    most_moments: usize,
    most_bytes: usize,
}

impl Rewind {
    pub fn new(most_moments: usize, most_bytes: usize) -> Self {
        Self {
            newest: None,
            older: VecDeque::new(),
            size: 0,
            most_moments,
            most_bytes,
        }
    }

    /// How many moments can be gone back to.
    pub fn len(&self) -> usize {
        usize::from(self.newest.is_some()) + self.older.len()
    }

    pub fn is_empty(&self) -> bool {
        self.newest.is_none()
    }

    pub fn clear(&mut self) {
        self.newest = None;
        self.older.clear();
        self.size = 0;
    }

    /// Remembers the machine as it is now.
    pub fn record(&mut self, system: &mut System) {
        let (rest, memory) = system.split_state();
        if let Some(before) = self.newest.replace(Newest { rest, memory }) {
            let memory = &self.newest.as_ref().expect("just put there").memory;
            let older = Older {
                delta: difference(&before.memory, memory),
                rest: before.rest,
            };
            self.size += older.size();
            self.older.push_back(older);
        }
        while self.len() > self.most_moments.max(1) || self.size > self.most_bytes {
            let Some(dropped) = self.older.pop_front() else {
                break;
            };
            self.size -= dropped.size();
        }
    }

    /// Puts the machine back to the last moment remembered and forgets it.
    /// The first one is kept, so rewinding stops there. False if there is
    /// nothing to go back to.
    pub fn back(&mut self, system: &mut System) -> bool {
        let Some(newest) = &mut self.newest else {
            return false;
        };
        system.join_state(&newest.rest, &newest.memory);
        if let Some(older) = self.older.pop_back() {
            self.size -= older.size();
            apply(&mut newest.memory, &older.delta);
            newest.rest = older.rest;
        }
        true
    }
}

/// The words of `old` that `new` does not have, as runs: a word holding how
/// many words are the same and how many follow, then those words XORed.
fn difference(old: &[u64], new: &[u64]) -> Vec<u64> {
    debug_assert_eq!(old.len(), new.len());
    let mut delta = Vec::new();
    let mut at = 0;
    while at < old.len() {
        let same = old[at..]
            .iter()
            .zip(&new[at..])
            .take_while(|(a, b)| a == b)
            .count();
        at += same;
        let other = old[at..]
            .iter()
            .zip(&new[at..])
            .take_while(|(a, b)| a != b)
            .count();
        if other == 0 {
            break;
        }
        delta.push((same as u64) << 32 | other as u64);
        delta.extend((at..at + other).map(|n| old[n] ^ new[n]));
        at += other;
    }
    delta
}

/// Turns the newer memory back into the older one.
fn apply(memory: &mut [u64], delta: &[u64]) {
    let mut at = 0;
    let mut words = delta.iter();
    while let Some(run) = words.next() {
        at += (run >> 32) as usize;
        for _ in 0..*run as u32 {
            memory[at] ^= words.next().expect("made by `difference`");
            at += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::Width;

    fn write(system: &mut System, value: u32) {
        system.bus.write(0x100, Width::Word, value).unwrap();
        system.bus.write(0x1F_FFFC, Width::Word, !value).unwrap();
        system.cpu.set_reg(5, value);
    }

    #[test]
    fn moments_come_back_newest_first() {
        let mut system = System::without_bios();
        let mut rewind = Rewind::new(10, 1 << 20);
        assert!(!rewind.back(&mut system));
        let mut states = Vec::new();
        for value in 1..=3 {
            write(&mut system, value);
            rewind.record(&mut system);
            states.push(system.save_state());
        }
        write(&mut system, 4);
        for state in states.iter().rev() {
            assert!(rewind.back(&mut system));
            assert!(system.save_state() == *state);
        }
        // The first one stays.
        write(&mut system, 5);
        assert!(rewind.back(&mut system));
        assert!(system.save_state() == states[0]);
        assert_eq!(rewind.len(), 1);
    }

    #[test]
    fn the_oldest_moments_are_dropped() {
        let mut system = System::without_bios();
        let mut few = Rewind::new(2, 1 << 20);
        let mut small = Rewind::new(10, 0);
        for value in 1..=5 {
            write(&mut system, value);
            few.record(&mut system);
            small.record(&mut system);
        }
        assert_eq!((few.len(), small.len()), (2, 1));
        few.back(&mut system);
        few.back(&mut system);
        assert_eq!(system.cpu.reg(5), 4);
    }

    #[test]
    fn an_older_moment_takes_little_room() {
        let mut system = System::without_bios();
        let mut rewind = Rewind::new(10, 1 << 20);
        write(&mut system, 1);
        rewind.record(&mut system);
        write(&mut system, 2);
        rewind.record(&mut system);
        let older = &rewind.older[0];
        // Two changed words, each after its run.
        assert_eq!(older.delta.len(), 4);
        assert!(older.size() < 64 * 1024, "{} bytes", older.size());
    }
}
