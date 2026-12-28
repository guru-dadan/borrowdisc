//! What the program leaves behind in the data folder: pictures and a log.

use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// A log that has grown past this is set aside and a new one begun.
const LOG_LIMIT: u64 = 1 << 20;

/// Appends a line to `logs/borrowdisc.log`.
pub fn log(root: &Path, line: &str) -> io::Result<()> {
    let folder = root.join("logs");
    fs::create_dir_all(&folder)?;
    let path = folder.join("borrowdisc.log");
    if fs::metadata(&path).is_ok_and(|log| log.len() > LOG_LIMIT) {
        fs::rename(&path, folder.join("borrowdisc.old.log"))?;
    }
    let mut file = File::options().append(true).create(true).open(path)?;
    writeln!(file, "{} UTC  {line}", stamp(now()))
}

/// Saves a picture under `screenshots`, named after the time, and returns that
/// name. A picture that is already there is kept.
pub fn screenshot(root: &Path, size: [usize; 2], rgba: &[u8]) -> io::Result<String> {
    let folder = root.join("screenshots");
    fs::create_dir_all(&folder)?;
    let time = stamp(now()).replace(':', "-").replace(' ', "_");
    let mut number = 1;
    let (name, file) = loop {
        let name = match number {
            1 => format!("{time}.png"),
            _ => format!("{time}_{number}.png"),
        };
        match File::create_new(folder.join(&name)) {
            Ok(file) => break (name, file),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => number += 1,
            Err(error) => return Err(error),
        }
    };
    let side = |length: usize| u32::try_from(length).map_err(io::Error::other);
    let mut encoder = png::Encoder::new(BufWriter::new(file), side(size[0])?, side(size[1])?);
    // The console shows no transparency, so none is stored.
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let rgb: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|&[r, g, b, _]| [r, g, b])
        .collect();
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&rgb)?;
    writer.finish()?;
    Ok(name)
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// Seconds since 1970 as `YYYY-MM-DD HH:MM:SS`.
fn stamp(seconds: u64) -> String {
    let (mut days, time) = (seconds / 86_400, seconds % 86_400);
    let leap = |year: u64| {
        year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
    };
    let mut year = 1970;
    while days >= 365 + u64::from(leap(year)) {
        days -= 365 + u64::from(leap(year));
        year += 1;
    }
    let february = 28 + u64::from(leap(year));
    let mut month = 1;
    for length in [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30] {
        if days < length {
            break;
        }
        days -= length;
        month += 1;
    }
    format!(
        "{year:04}-{month:02}-{:02} {:02}:{:02}:{:02}",
        days + 1,
        time / 3600,
        time / 60 % 60,
        time % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_picture_does_not_replace_the_first() {
        let root = std::env::temp_dir().join(format!("borrowdisc-shot-{}", std::process::id()));
        let first = screenshot(&root, [2, 1], &[0; 8]).unwrap();
        let second = screenshot(&root, [2, 1], &[0; 8]).unwrap();
        assert_ne!(first, second);
        let saved = fs::read(root.join("screenshots").join(first)).unwrap();
        assert_eq!(&saved[1..4], b"PNG");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_time_is_written_as_a_date() {
        assert_eq!(stamp(0), "1970-01-01 00:00:00");
        assert_eq!(stamp(951_827_696), "2000-02-29 12:34:56");
        assert_eq!(stamp(1_798_761_599), "2026-12-31 23:59:59");
    }
}
