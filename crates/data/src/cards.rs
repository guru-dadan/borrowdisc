//! Memory card files in the `memcards` folder.

use std::path::PathBuf;
use std::{fs, io};

use borrowdisc_core::sio::MemCard;

use crate::DataDir;

impl DataDir {
    /// The image file of the card in a slot (0 or 1).
    pub fn card_path(&self, slot: usize) -> PathBuf {
        let name = format!("card{}.mcr", slot + 1);
        self.root().join("memcards").join(name)
    }

    /// Reads a card, first creating an empty one if there is none. A file
    /// that is not a card image is left alone.
    pub fn load_card(&self, slot: usize) -> io::Result<MemCard> {
        let path = self.card_path(slot);
        match fs::read(&path) {
            Ok(image) => MemCard::from_image(&image).ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("{} is not a 128 KB memory card", path.display()),
                )
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let card = MemCard::formatted();
                self.save_card(slot, &card)?;
                Ok(card)
            }
            Err(error) => Err(error),
        }
    }

    /// Replaces the card file in one step, so that a crash cannot leave half
    /// a card.
    pub fn save_card(&self, slot: usize, card: &MemCard) -> io::Result<()> {
        let path = self.card_path(slot);
        let new = path.with_extension("mcr.new");
        fs::write(&new, card.image())?;
        fs::rename(new, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_is_created_once_and_bad_files_are_kept() {
        let root = std::env::temp_dir().join(format!("borrowdisc-cards-{}", std::process::id()));
        let data = DataDir::at(&root);
        data.create().unwrap();

        let card = data.load_card(0).unwrap();
        assert_eq!(fs::read(data.card_path(0)).unwrap(), card.image());
        data.save_card(0, &card).unwrap();

        fs::write(data.card_path(1), b"something else").unwrap();
        assert!(data.load_card(1).is_err());
        assert_eq!(fs::read(data.card_path(1)).unwrap(), b"something else");
        fs::remove_dir_all(root).unwrap();
    }
}
