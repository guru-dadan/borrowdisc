//! The user data folder, `Documents/BorrowDisc` by default.
//!
//! Everything that belongs to the user (settings, BIOS images, saves) lives
//! there, never next to the program or in the repository.

mod cards;
mod chd_image;
mod controls;
mod image;
mod location;
pub mod saves;
mod states;

pub use image::open_disc;
pub use location::{choose_folder, data_folder_in, needs_choice, suggested_folder};

use borrowdisc_core::disc::parse_cue;
use std::path::{Path, PathBuf};
use std::{fs, io};

/// Overrides the location of the data folder.
pub const HOME_VARIABLE: &str = "BORROWDISC_HOME";

const SETTINGS_FILE: &str = "settings.ini";
const BIOS_SIZE: u64 = 512 * 1024;
/// The `bios` setting that asks for the BIOS the program brings itself.
pub const BUILT_IN_BIOS: &str = "built-in";

const DEFAULT_SETTINGS: &str = "\
# BorrowDisc settings

# BIOS file name inside the bios folder, or built-in for the one of BorrowDisc.
# Leave empty to use the only file there, or the built-in one if there is none.
bios =
";

const SUBFOLDERS: [&str; 7] = [
    "bios",
    "games",
    "covers",
    "memcards",
    "savestates",
    "screenshots",
    "logs",
];

#[derive(Debug)]
pub struct DataDir {
    root: PathBuf,
}

#[derive(Debug, PartialEq, Eq)]
pub enum BiosChoice {
    Found(PathBuf),
    /// The one the program brings: asked for, or there is no file to use.
    BuiltIn,
    /// Several candidates and no `bios` setting to pick one.
    Ambiguous(Vec<String>),
}

impl DataDir {
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn bios_dir(&self) -> PathBuf {
        self.root.join("bios")
    }

    pub fn covers_dir(&self) -> PathBuf {
        self.root.join("covers")
    }

    pub fn games_dir(&self) -> PathBuf {
        self.root.join("games")
    }

    /// The discs an `.m3u` list names, in the games folder.
    pub fn playlist(&self, name: &str) -> Vec<String> {
        let text = fs::read(self.games_dir().join(name)).unwrap_or_default();
        String::from_utf8_lossy(&text)
            .trim_start_matches('\u{FEFF}')
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(str::to_owned)
            .collect()
    }

    /// File names of the disc images in the games folder, sorted. A `.cue`
    /// stands for its tracks and an `.m3u` for its discs, so what they name is
    /// not listed on its own.
    pub fn games(&self) -> io::Result<Vec<String>> {
        let mut names = Vec::new();
        let mut named = Vec::new();
        for entry in fs::read_dir(self.games_dir())? {
            let path = entry?.path();
            let Some(name) = path.file_name().filter(|_| path.is_file()) else {
                continue;
            };
            let extension = path.extension().unwrap_or_default().to_ascii_lowercase();
            if extension == "cue" {
                let text = fs::read(&path).unwrap_or_default();
                let sheet = parse_cue(&String::from_utf8_lossy(&text)).unwrap_or_default();
                named.extend(sheet.into_iter().map(|file| file.name.to_lowercase()));
            }
            if extension == "m3u" {
                let list = self.playlist(&name.to_string_lossy());
                named.extend(list.into_iter().map(|disc| disc.to_lowercase()));
            }
            if ["cue", "iso", "chd", "bin", "m3u"]
                .iter()
                .any(|known| extension == *known)
            {
                names.push(name.to_string_lossy().into_owned());
            }
        }
        names.retain(|name| !named.contains(&name.to_lowercase()));
        names.sort();
        Ok(names)
    }

    /// Creates any missing folder and the settings file. Existing files are
    /// left alone.
    pub fn create(&self) -> io::Result<()> {
        for name in SUBFOLDERS {
            fs::create_dir_all(self.root.join(name))?;
        }
        let settings = self.root.join(SETTINGS_FILE);
        match fs::File::create_new(settings) {
            Ok(mut file) => io::Write::write_all(&mut file, DEFAULT_SETTINGS.as_bytes()),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// The value of `key` in the settings file, if it is set and not empty.
    pub fn setting(&self, key: &str) -> io::Result<Option<String>> {
        let text = fs::read_to_string(self.root.join(SETTINGS_FILE))?;
        Ok(text
            // Notepad may add a byte order mark.
            .trim_start_matches('\u{FEFF}')
            .lines()
            .filter(|line| !line.trim_start().starts_with('#'))
            .filter_map(|line| line.split_once('='))
            .find(|(name, _)| name.trim() == key)
            .map(|(_, value)| value.trim().to_owned())
            .filter(|value| !value.is_empty()))
    }

    /// Changes one setting. Comments and other settings stay as they are.
    pub fn set_setting(&self, key: &str, value: &str) -> io::Result<()> {
        let path = self.root.join(SETTINGS_FILE);
        let text = fs::read_to_string(&path)?;
        let mut lines: Vec<String> = text
            .trim_start_matches('\u{FEFF}')
            .lines()
            .map(str::to_owned)
            .collect();
        let new = format!("{key} = {value}");
        let old = lines.iter_mut().find(|line| {
            !line.trim_start().starts_with('#')
                && line
                    .split_once('=')
                    .is_some_and(|(name, _)| name.trim() == key)
        });
        match old {
            Some(line) => *line = new,
            None => lines.push(new),
        }
        fs::write(path, lines.join("\n") + "\n")
    }

    /// The files in the BIOS folder that have the size of a BIOS, sorted.
    pub fn bios_names(&self) -> io::Result<Vec<String>> {
        let mut names = Vec::new();
        for entry in fs::read_dir(self.bios_dir())? {
            let entry = entry?;
            let metadata = entry.metadata()?;
            if metadata.is_file() && metadata.len() == BIOS_SIZE {
                names.push(entry.file_name().to_string_lossy().into_owned());
            }
        }
        names.sort();
        Ok(names)
    }

    /// Picks the BIOS image named in the settings, or the only one present.
    pub fn bios(&self) -> io::Result<BiosChoice> {
        if let Some(name) = self.setting("bios")? {
            if name == BUILT_IN_BIOS {
                return Ok(BiosChoice::BuiltIn);
            }
            return Ok(BiosChoice::Found(self.bios_dir().join(name)));
        }
        let names = self.bios_names()?;
        Ok(match names.as_slice() {
            [] => BiosChoice::BuiltIn,
            [name] => BiosChoice::Found(self.bios_dir().join(name)),
            _ => BiosChoice::Ambiguous(names),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh data folder in the system temp directory, removed on drop.
    struct Temp(DataDir);

    impl Temp {
        fn new(name: &str) -> Self {
            let root =
                std::env::temp_dir().join(format!("borrowdisc-{name}-{}", std::process::id()));
            let data = DataDir::at(root);
            data.create().unwrap();
            Self(data)
        }

        fn add_bios(&self, name: &str, size: u64) {
            let file = fs::File::create(self.0.bios_dir().join(name)).unwrap();
            file.set_len(size).unwrap();
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(self.0.root());
        }
    }

    #[test]
    fn create_makes_the_folders_and_keeps_edited_settings() {
        let temp = Temp::new("create");
        for name in SUBFOLDERS {
            assert!(temp.0.root().join(name).is_dir(), "{name}");
        }
        let settings = temp.0.root().join(SETTINGS_FILE);
        fs::write(&settings, "bios = mine.bin\n").unwrap();
        temp.0.create().unwrap();
        assert_eq!(fs::read_to_string(settings).unwrap(), "bios = mine.bin\n");
    }

    #[test]
    fn a_playlist_stands_for_its_discs() {
        let temp = Temp::new("playlist");
        for name in ["one.iso", "two.iso", "other.iso"] {
            fs::write(temp.0.games_dir().join(name), "").unwrap();
        }
        let list = "\u{FEFF}# my game\r\none.iso\r\n\r\nTwo.iso\r\n";
        fs::write(temp.0.games_dir().join("game.m3u"), list).unwrap();
        assert_eq!(temp.0.playlist("game.m3u"), ["one.iso", "Two.iso"]);
        assert_eq!(temp.0.games().unwrap(), ["game.m3u", "other.iso"]);
    }

    #[test]
    fn a_setting_is_changed_in_place() {
        let temp = Temp::new("settings");
        temp.0.set_setting("volume", "40").unwrap();
        temp.0.set_setting("bios", "a.bin").unwrap();
        temp.0.set_setting("volume", "70").unwrap();
        assert_eq!(temp.0.setting("volume").unwrap().as_deref(), Some("70"));
        assert_eq!(temp.0.setting("bios").unwrap().as_deref(), Some("a.bin"));
        let text = fs::read_to_string(temp.0.root().join(SETTINGS_FILE)).unwrap();
        assert!(text.starts_with("# BorrowDisc settings"));
        assert_eq!(text.matches("volume").count(), 1);
    }

    #[test]
    fn games_lists_disc_images_only() {
        let temp = Temp::new("games");
        for name in ["b.bin", "c.bin", "a.iso", "notes.txt"] {
            fs::write(temp.0.games_dir().join(name), "").unwrap();
        }
        let sheet = "FILE \"B.bin\" BINARY\n TRACK 01 MODE2/2352\n  INDEX 01 00:00:00\n";
        fs::write(temp.0.games_dir().join("b.CUE"), sheet).unwrap();
        assert_eq!(temp.0.games().unwrap(), ["a.iso", "b.CUE", "c.bin"]);
    }

    #[test]
    fn a_state_is_replaced_and_read_back() {
        let temp = Temp::new("states");
        assert!(temp.0.load_state("a.cue").is_err());
        temp.0.save_state("a.cue", &[1]).unwrap();
        temp.0.save_state("a.cue", &[2]).unwrap();
        assert_eq!(temp.0.load_state("a.cue").unwrap(), [2]);
    }

    #[test]
    fn bios_selection() {
        let temp = Temp::new("bios");
        temp.add_bios("notes.txt", 10);
        assert_eq!(temp.0.bios().unwrap(), BiosChoice::BuiltIn);

        temp.add_bios("a.bin", BIOS_SIZE);
        let only = temp.0.bios_dir().join("a.bin");
        assert_eq!(temp.0.bios().unwrap(), BiosChoice::Found(only));

        temp.add_bios("b.bin", BIOS_SIZE);
        let both = vec!["a.bin".to_owned(), "b.bin".to_owned()];
        assert_eq!(temp.0.bios().unwrap(), BiosChoice::Ambiguous(both));

        // Asked for even when there are files.
        temp.0.set_setting("bios", BUILT_IN_BIOS).unwrap();
        assert_eq!(temp.0.bios().unwrap(), BiosChoice::BuiltIn);

        fs::write(temp.0.root().join(SETTINGS_FILE), "\u{FEFF}bios = b.bin\n").unwrap();
        let chosen = temp.0.bios_dir().join("b.bin");
        assert_eq!(temp.0.bios().unwrap(), BiosChoice::Found(chosen));
    }
}
