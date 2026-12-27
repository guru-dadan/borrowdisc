//! Where the data folder is. The user's choice is kept outside that folder, in
//! the system's configuration folder.

use std::path::{Path, PathBuf};
use std::{fs, io};

use crate::{DataDir, HOME_VARIABLE};

const FOLDER_NAME: &str = "BorrowDisc";

fn choice_file() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join(FOLDER_NAME).join("location.txt"))
}

fn from_environment() -> Option<PathBuf> {
    let value = std::env::var_os(HOME_VARIABLE).filter(|value| !value.is_empty())?;
    Some(value.into())
}

fn read_choice(file: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(file).ok()?;
    let path = text.trim_start_matches('\u{FEFF}').trim();
    (!path.is_empty()).then(|| path.into())
}

fn write_choice(file: &Path, folder: &Path) -> io::Result<()> {
    let text = folder
        .to_str()
        .ok_or_else(|| io::Error::other("the folder name is not valid Unicode"))?;
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(file, text)
}

/// `BorrowDisc` in the user's documents (or home) folder.
pub fn suggested_folder() -> Option<PathBuf> {
    let parent = dirs::document_dir().or_else(dirs::home_dir)?;
    Some(parent.join(FOLDER_NAME))
}

/// The folder to use when the user picks `picked`: the folder itself if it is
/// empty or already ours, else a `BorrowDisc` folder inside it.
pub fn data_folder_in(picked: &Path) -> PathBuf {
    let ours = picked.file_name().is_some_and(|name| name == FOLDER_NAME)
        || picked.join(crate::SETTINGS_FILE).is_file()
        || fs::read_dir(picked).is_ok_and(|mut entries| entries.next().is_none());
    if ours {
        picked.to_owned()
    } else {
        picked.join(FOLDER_NAME)
    }
}

/// Whether the user has not been asked yet.
pub fn needs_choice() -> bool {
    from_environment().is_none() && choice_file().is_some_and(|file| read_choice(&file).is_none())
}

/// Creates the folder and remembers it for the next start.
pub fn choose_folder(folder: &Path) -> io::Result<()> {
    if !folder.is_absolute() {
        return Err(io::Error::other("the folder needs a full path"));
    }
    DataDir::at(folder).create()?;
    let file = choice_file().ok_or_else(|| io::Error::other("no configuration folder"))?;
    write_choice(&file, folder)
}

impl DataDir {
    /// `$BORROWDISC_HOME`, else the folder the user chose, else the suggested
    /// one. `None` if the system reports no place for it.
    pub fn default_location() -> Option<Self> {
        from_environment()
            .or_else(|| choice_file().and_then(|file| read_choice(&file)))
            .or_else(suggested_folder)
            .map(Self::at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temporary(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("borrowdisc-{name}-{}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn the_choice_is_read_back() {
        let folder = temporary("choice");
        let file = folder.join("config").join("location.txt");
        assert_eq!(read_choice(&file), None);
        write_choice(&file, &folder).unwrap();
        assert_eq!(read_choice(&file), Some(folder.clone()));
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_folder_with_other_files_gets_a_subfolder() {
        let folder = temporary("pick");
        assert_eq!(data_folder_in(&folder), folder);
        fs::write(folder.join("holiday.jpg"), "").unwrap();
        assert_eq!(data_folder_in(&folder), folder.join(FOLDER_NAME));
        fs::write(folder.join(crate::SETTINGS_FILE), "").unwrap();
        assert_eq!(data_folder_in(&folder), folder);
        fs::remove_dir_all(folder).unwrap();
    }
}
