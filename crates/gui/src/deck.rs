//! The disc deck: lid, disc in the tray, and where the user is in the swap.
//!
//! The drive itself is in the core. This follows what the user did with it.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Disc {
    pub name: String,
    pub cheat: bool,
    /// File name in the games folder. The sample discs have none.
    pub file: Option<String>,
    /// The files of every disc of a multi-disc game, else empty.
    pub set: Vec<String>,
}

impl Disc {
    /// Cheat discs are recognised by their file name. A name without an
    /// extension is a sample disc.
    pub fn from_file_name(file: &str) -> Self {
        let name = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
        let lower = name.to_lowercase();
        let cheat = ["cheat", "gameshark", "action replay", "xploder"]
            .iter()
            .any(|word| lower.contains(word));
        Self {
            name: name.to_owned(),
            cheat,
            file: (name != file).then(|| file.to_owned()),
            set: Vec::new(),
        }
    }

    /// A multi-disc game from its list, with the first disc out of the case.
    pub fn from_playlist(list: &str, discs: Vec<String>) -> Self {
        let mut disc = Self::from_file_name(list);
        disc.file = discs.first().cloned();
        disc.set = discs;
        disc
    }

    /// Another disc of the same game.
    pub fn other(&self, number: usize) -> Self {
        Self {
            file: self.set.get(number).cloned(),
            ..self.clone()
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
    /// Power up from the BIOS, with the disc in the tray.
    Boot,
    PowerOff,
    OpenLid,
    /// Close the lid of the running console on the disc in the tray.
    CloseLid,
}

#[derive(Debug)]
pub struct Deck {
    pub lid_open: bool,
    pub disc: Option<Disc>,
    pub phase: Phase,
    /// The disc that was last started.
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
    pub fn insert(&mut self, disc: Disc) -> Effect {
        self.lid_open = true;
        self.disc = Some(disc);
        Effect::OpenLid
    }

    /// `powered` says whether the console is on.
    pub fn toggle_lid(&mut self, powered: bool) -> Effect {
        self.lid_open = !self.lid_open;
        if self.lid_open {
            return Effect::OpenLid;
        }
        // Closing the lid of a running console never restarts it by itself.
        let resume = if powered {
            Effect::CloseLid
        } else {
            Effect::None
        };
        // A disc is swapped only under software from a disc. From the BIOS
        // screen the console restarts, because the BIOS intro for a disc needs
        // the GTE, which is not emulated yet.
        let swapping = powered && self.running.as_ref().is_some_and(|d| d.file.is_some());
        match &self.disc {
            Some(disc) if disc.file.is_some() => {
                self.phase = Phase::Game;
                self.running = Some(disc.clone());
                if swapping {
                    Effect::CloseLid
                } else {
                    Effect::Boot
                }
            }
            // The sample discs only act out the design.
            Some(disc) if disc.cheat => {
                if self.phase == Phase::Swap {
                    return resume;
                }
                self.phase = Phase::Codes;
                self.running = None;
                Effect::PowerOff
            }
            Some(disc) => {
                if self.phase == Phase::Game && self.running.as_ref() == Some(disc) {
                    return resume;
                }
                self.phase = Phase::Game;
                self.running = Some(disc.clone());
                Effect::Boot
            }
            None => resume,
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
        let game_in_tray = self.disc.as_ref().is_some_and(|d| !d.cheat);
        match self.phase {
            Phase::Idle => 0,
            Phase::Codes => 1,
            Phase::Swap if game_in_tray => 3,
            Phase::Swap => 2,
            // A real cheat disc shows its own menu on the screen.
            Phase::Game if self.running.as_ref().is_some_and(|d| d.cheat) => {
                if game_in_tray {
                    3
                } else if self.lid_open {
                    2
                } else {
                    1
                }
            }
            Phase::Game => 4,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disc(file: &str) -> Disc {
        Disc::from_file_name(file)
    }

    #[test]
    fn a_sample_cheat_disc_is_swapped_for_a_game() {
        let mut deck = Deck::default();
        deck.insert(disc("Cheat disc"));
        assert_eq!(deck.toggle_lid(false), Effect::PowerOff);
        assert_eq!((deck.phase, deck.step()), (Phase::Codes, 1));

        deck.codes_chosen();
        assert_eq!(deck.toggle_lid(false), Effect::OpenLid);
        deck.insert(disc("Night Ferry"));
        assert_eq!(deck.step(), 3);
        assert_eq!(deck.toggle_lid(false), Effect::Boot);
        assert_eq!((deck.phase, deck.step()), (Phase::Game, 4));

        // Opening and closing again resumes the same game.
        assert_eq!(deck.toggle_lid(true), Effect::OpenLid);
        assert_eq!(deck.toggle_lid(true), Effect::CloseLid);
    }

    #[test]
    fn real_discs_are_swapped_without_a_restart() {
        let mut deck = Deck::default();
        deck.insert(disc("GameShark.cue"));
        assert_eq!(deck.toggle_lid(false), Effect::Boot);
        assert_eq!(deck.step(), 1);
        assert_eq!(deck.insert(disc("Game.cue")), Effect::OpenLid);
        assert_eq!(deck.step(), 3);
        assert_eq!(deck.toggle_lid(true), Effect::CloseLid);
        assert_eq!(deck.step(), 4);
    }

    #[test]
    fn the_next_disc_of_a_game_is_swapped_in() {
        let files = vec!["a.cue".to_owned(), "b.cue".to_owned()];
        let first = Disc::from_playlist("Saga.m3u", files);
        assert_eq!(first.file.as_deref(), Some("a.cue"));
        let mut deck = Deck::default();
        deck.insert(first.clone());
        assert_eq!(deck.toggle_lid(false), Effect::Boot);
        deck.insert(first.other(1));
        assert_eq!(deck.toggle_lid(true), Effect::CloseLid);
        assert_eq!(deck.running.unwrap().file.as_deref(), Some("b.cue"));
    }

    #[test]
    fn closing_an_empty_tray_does_nothing() {
        let mut deck = Deck::default();
        assert_eq!(deck.toggle_lid(false), Effect::None);
        assert_eq!(deck.phase, Phase::Idle);
    }
}
