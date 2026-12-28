//! The player's choice of keys and buttons, as text the window reads.

use std::{fs, io};

use crate::DataDir;

const CONTROLS_FILE: &str = "controls.ini";

impl DataDir {
    /// `None` until the player has changed something.
    pub fn load_controls(&self) -> Option<String> {
        fs::read_to_string(self.root().join(CONTROLS_FILE)).ok()
    }

    pub fn save_controls(&self, text: &str) -> io::Result<()> {
        fs::write(self.root().join(CONTROLS_FILE), text)
    }
}
