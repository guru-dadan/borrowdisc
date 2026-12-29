//! Box art for the shelf and the Games page.
//!
//! Pictures are `covers/<name of the game>.png` in the data folder. They can
//! be put there by hand, or downloaded on request from the collection of the
//! libretro project. None are part of BorrowDisc: they belong to their
//! publishers. Requests go through `curl`, as for updates.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

use eframe::egui;

use crate::update;

/// The list of pictures there are.
const LIST: &str = "https://thumbnails.libretro.com/Sony%20-%20PlayStation/Named_Boxarts/";
/// The same pictures. The server of the list does not give them out.
const FILES: &str = "https://raw.githubusercontent.com/libretro-thumbnails/\
                     Sony_-_PlayStation/master/Named_Boxarts/";
const PNG: &[u8] = b"\x89PNG";

#[derive(Default)]
pub struct Covers {
    /// What was found for a name, so that each file is looked at once.
    textures: HashMap<String, Option<egui::TextureHandle>>,
    download: Option<Receiver<News>>,
    /// What the last or present download is doing.
    pub status: Option<String>,
}

enum News {
    Status(String),
    Done(String),
}

impl Covers {
    /// The picture of a game, if there is one.
    pub fn get(
        &mut self,
        ctx: &egui::Context,
        folder: &Path,
        name: &str,
    ) -> Option<egui::TextureHandle> {
        if let Some(found) = self.textures.get(name) {
            return found.clone();
        }
        let found = std::fs::read(file_of(folder, name))
            .ok()
            .and_then(|bytes| eframe::icon_data::from_png_bytes(&bytes).ok())
            .map(|picture| {
                let size = [picture.width as usize, picture.height as usize];
                let image = egui::ColorImage::from_rgba_unmultiplied(size, &picture.rgba);
                ctx.load_texture(name, image, egui::TextureOptions::LINEAR)
            });
        self.textures.insert(name.to_owned(), found.clone());
        found
    }

    /// Looks for the files again.
    pub fn forget(&mut self) {
        self.textures.clear();
    }

    pub fn busy(&self) -> bool {
        self.download.is_some()
    }

    /// Fetches the pictures that are missing for these games.
    pub fn download(&mut self, folder: PathBuf, names: Vec<String>) {
        if self.busy() {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let summary = fetch_all(&folder, &names, &|status| {
                let _ = sender.send(News::Status(status));
            });
            let _ = sender.send(News::Done(summary.unwrap_or_else(|error| error)));
        });
        self.status = Some("Looking for covers…".to_owned());
        self.download = Some(receiver);
    }

    /// Follows the download. Returns true while there is one.
    pub fn poll(&mut self) -> bool {
        loop {
            let Some(receiver) = &self.download else {
                return false;
            };
            match receiver.try_recv() {
                Ok(News::Status(status)) => self.status = Some(status),
                Ok(News::Done(summary)) => {
                    self.status = Some(summary);
                    self.download = None;
                    self.forget();
                }
                Err(TryRecvError::Empty) => return true,
                Err(TryRecvError::Disconnected) => self.download = None,
            }
        }
    }
}

fn file_of(folder: &Path, name: &str) -> PathBuf {
    folder.join(format!("{name}.png"))
}

fn fetch_all(folder: &Path, names: &[String], tell: &dyn Fn(String)) -> Result<String, String> {
    std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    let missing: Vec<&String> = names
        .iter()
        .filter(|name| !file_of(folder, name).exists())
        .collect();
    if missing.is_empty() {
        return Ok("Every game has a cover.".to_owned());
    }
    let list = String::from_utf8_lossy(&fetch(LIST)?).into_owned();
    let list = read_list(&list);
    let mut not_found = Vec::new();
    for (done, name) in missing.iter().enumerate() {
        tell(format!(
            "Downloading cover {} of {}…",
            done + 1,
            missing.len()
        ));
        let Some(found) = best(name, &list) else {
            not_found.push(name.as_str());
            continue;
        };
        let picture = fetch_picture(found)?;
        // In one step, so that no half a picture is left.
        let part = folder.join(format!("{name}.part"));
        std::fs::write(&part, picture)
            .and_then(|()| std::fs::rename(&part, file_of(folder, name)))
            .map_err(|error| error.to_string())?;
    }
    let count = missing.len() - not_found.len();
    Ok(if not_found.is_empty() {
        format!("Covers downloaded: {count}.")
    } else {
        format!(
            "Covers downloaded: {count}. None found for: {}.",
            not_found.join(", ")
        )
    })
}

fn fetch(address: &str) -> Result<Vec<u8>, String> {
    let output = update::curl()
        .args([
            "--location",
            "--max-time",
            "60",
            "--max-filesize",
            "8388608",
        ])
        .arg(address)
        .output()
        .map_err(|error| format!("Cannot run curl: {error}"))?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        let error = String::from_utf8_lossy(&output.stderr);
        Err(format!("Cannot download: {}", error.trim()))
    }
}

fn fetch_picture(name: &str) -> Result<Vec<u8>, String> {
    let mut bytes = fetch(&format!("{FILES}{}.png", encode(name)))?;
    // A link in the collection comes as the name of the file it points to.
    if !bytes.starts_with(PNG)
        && let Ok(target) = std::str::from_utf8(&bytes)
        && let Some(target) = target.trim().strip_suffix(".png")
        && !target.contains(['/', '\\'])
    {
        bytes = fetch(&format!("{FILES}{}.png", encode(target)))?;
    }
    if bytes.starts_with(PNG) {
        Ok(bytes)
    } else {
        Err(format!("The cover of {name} is not a picture."))
    }
}

/// The names of the pictures in the page that lists them.
fn read_list(page: &str) -> Vec<String> {
    page.split("href=\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next()?.strip_suffix(".png"))
        .filter_map(decode)
        .collect()
}

fn encode(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' => {
                char::from(byte).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

fn decode(text: &str) -> Option<String> {
    let mut bytes = Vec::new();
    let mut rest = text.bytes();
    while let Some(byte) = rest.next() {
        bytes.push(if byte == b'%' {
            let pair = [rest.next()?, rest.next()?];
            u8::from_str_radix(std::str::from_utf8(&pair).ok()?, 16).ok()?
        } else {
            byte
        });
    }
    String::from_utf8(bytes).ok()
}

/// A name without what is in brackets, in letters and digits only.
fn title(name: &str) -> String {
    let mut depth = 0;
    let mut title = String::new();
    for letter in name.chars() {
        match letter {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            _ if depth == 0 && letter.is_alphanumeric() => title.extend(letter.to_lowercase()),
            _ => {}
        }
    }
    title
}

/// The picture for a game: the one of the same name, else one of the same
/// title, of the same region if the name tells it.
fn best<'a>(name: &str, list: &'a [String]) -> Option<&'a str> {
    if let Some(same) = list.iter().find(|found| found.eq_ignore_ascii_case(name)) {
        return Some(same);
    }
    let wanted = title(name);
    if wanted.is_empty() {
        return None;
    }
    let score = |found: &str| {
        let mut score = 0;
        for (region, weight) in [("Japan", 1), ("Europe", 2), ("USA", 3)] {
            if found.contains(region) {
                // The region of the game counts for more than a favourite.
                score = score.max(if name.contains(region) { 10 } else { weight });
            }
        }
        if found.contains("(Demo)") || found.contains("(Beta)") {
            score -= 20;
        }
        score
    };
    list.iter()
        .filter(|found| title(found) == wanted)
        // The plainest name of those that score the same.
        .max_by_key(|found| (score(found), usize::MAX - found.len()))
        .map(String::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> Vec<String> {
        [
            "Metal Slug X (Europe)",
            "Metal Slug X (USA)",
            "Metal Slug X - Super Vehicle-001 (Japan, Asia)",
            "Crash Bandicoot - Warped (USA) (Demo)",
            "Crash Bandicoot - Warped (USA)",
        ]
        .map(str::to_owned)
        .to_vec()
    }

    #[test]
    fn a_game_finds_the_cover_of_its_title_and_region() {
        let list = list();
        let find = |name| best(name, &list);
        assert_eq!(find("Metal Slug X"), Some("Metal Slug X (USA)"));
        assert_eq!(find("Metal Slug X (Europe)"), Some("Metal Slug X (Europe)"));
        assert_eq!(
            find("Metal Slug X - Super Vehicle-001 (Japan)"),
            Some("Metal Slug X - Super Vehicle-001 (Japan, Asia)")
        );
        assert_eq!(
            find("crash bandicoot warped"),
            Some("Crash Bandicoot - Warped (USA)")
        );
        assert_eq!(find("Some other game"), None);
    }

    #[test]
    fn names_go_into_an_address_and_come_out_of_the_list() {
        let page = r#"<a href="%2799%20Game%20%28USA%29.png">x</a><a href="../">up</a>"#;
        assert_eq!(read_list(page), ["'99 Game (USA)"]);
        assert_eq!(encode("A & B (USA)"), "A%20%26%20B%20%28USA%29");
    }
}
