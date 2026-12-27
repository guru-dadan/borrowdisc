//! The disc deck: lid, disc in the tray, and where the user is in the swap.
//!
//! This is interface state only. It moves into the core with the CD-ROM drive.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Disc {
    pub name: String,
    pub cheat: bool,
}

impl Disc {
    /// Cheat discs are recognised by their file name.
    pub fn from_file_name(file: &str) -> Self {
        let name = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
        let lower = name.to_lowercase();
        let cheat = ["cheat", "gameshark", "action replay", "xploder"]
            .iter()
            .any(|word| lower.contains(word));
        Self {
            name: name.to_owned(),
            cheat,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Codes,
    Swap,
    Game,
}

/// What the emulator must do after the lid moved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    None,
    /// Power up from the BIOS.
    Boot,
    PowerOff,
}

#[derive(Debug)]
pub struct Deck {
    pub lid_open: bool,
    pub disc: Option<Disc>,
    pub phase: Phase,
    /// The game that was started, if any.
    pub running: Option<Disc>,
}

impl Default for Deck {
    fn default() -> Self {
        Self {
            lid_open: true,
            disc: None,
            phase: Phase::Idle,
            running: None,
        }
    }
}

impl Deck {
    /// Puts a disc in the tray, which opens the lid.
    pub fn insert(&mut self, disc: Disc) {
        self.lid_open = true;
        self.disc = Some(disc);
    }

    pub fn toggle_lid(&mut self) -> Effect {
        self.lid_open = !self.lid_open;
        if self.lid_open {
            return Effect::None;
        }
        match &self.disc {
            Some(disc) if disc.cheat => {
                if self.phase == Phase::Swap {
                    return Effect::None;
                }
                self.phase = Phase::Codes;
                self.running = None;
                Effect::PowerOff
            }
            Some(disc) => {
                if self.phase == Phase::Game && self.running.as_ref() == Some(disc) {
                    return Effect::None;
                }
                self.phase = Phase::Game;
                self.running = Some(disc.clone());
                Effect::Boot
            }
            None => Effect::None,
        }
    }

    /// Starts the BIOS with the lid closed, whatever is in the tray.
    pub fn power_on(&mut self) -> Effect {
        self.lid_open = false;
        self.phase = Phase::Game;
        self.running = self.disc.clone();
        Effect::Boot
    }

    pub fn codes_chosen(&mut self) {
        self.phase = Phase::Swap;
    }

    /// Which of the four steps of using a cheat disc is next.
    pub fn step(&self) -> usize {
        match self.phase {
            Phase::Idle => 0,
            Phase::Codes => 1,
            Phase::Swap if self.disc.as_ref().is_some_and(|d| !d.cheat) => 3,
            Phase::Swap => 2,
            Phase::Game => 4,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cheat_disc_is_swapped_for_a_game() {
        let mut deck = Deck::default();
        deck.insert(Disc::from_file_name("Cheat disc.cue"));
        assert_eq!(deck.toggle_lid(), Effect::PowerOff);
        assert_eq!((deck.phase, deck.step()), (Phase::Codes, 1));

        deck.codes_chosen();
        assert_eq!(deck.toggle_lid(), Effect::None);
        deck.insert(Disc::from_file_name("Night Ferry.cue"));
        assert_eq!(deck.step(), 3);
        assert_eq!(deck.toggle_lid(), Effect::Boot);
        assert_eq!((deck.phase, deck.step()), (Phase::Game, 4));

        // Opening and closing again resumes the same game.
        assert_eq!(deck.toggle_lid(), Effect::None);
        assert_eq!(deck.toggle_lid(), Effect::None);
    }

    #[test]
    fn closing_an_empty_tray_does_nothing() {
        let mut deck = Deck::default();
        assert_eq!(deck.toggle_lid(), Effect::None);
        assert_eq!(deck.phase, Phase::Idle);
    }
}
