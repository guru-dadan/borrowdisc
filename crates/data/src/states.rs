//! Save states, one per disc, in the `savestates` folder.

use std::path::PathBuf;
use std::{fs, io};

use crate::DataDir;

impl DataDir {
    /// `name` tells the states apart: the file name of the disc.
    fn state_path(&self, name: &str) -> PathBuf {
        self.root().join("savestates").join(format!("{name}.state"))
    }

    pub fn save_state(&self, name: &str, state: &[u8]) -> io::Result<()> {
        let path = self.state_path(name);
        // The old state survives if writing the new one fails.
        let partial = path.with_extension("state.tmp");
        fs::write(&partial, state)?;
        fs::rename(partial, path)
    }

    pub fn load_state(&self, name: &str) -> io::Result<Vec<u8>> {
        fs::read(self.state_path(name))
    }
}
