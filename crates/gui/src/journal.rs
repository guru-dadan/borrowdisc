//! What the program leaves behind in the data folder: pictures and a log.

use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The log keeps at most this many lines, and none older than this.
const LOG_LINES: usize = 4000;
const LOG_DAYS: u64 = 30;
/// A log that grows past this while running is cut back at once.
const LOG_BYTES: u64 = 512 * 1024;

/// Appends a line to `logs/borrowdisc.log`.
pub fn log(root: &Path, line: &str) -> io::Result<()> {
    let folder = root.join("logs");
    fs::create_dir_all(&folder)?;
    let path = folder.join("borrowdisc.log");
    if fs::metadata(&path).is_ok_and(|log| log.len() > LOG_BYTES) {
        trim(root)?;
    }
    let mut file = File::options().append(true).create(true).open(path)?;
    writeln!(file, "{} UTC  {line}", stamp(now()))
}

/// Drops the lines of the log that are too old or too many.
pub fn trim(root: &Path) -> io::Result<()> {
    let folder = root.join("logs");
    // Versions up to 0.2.2 set a full log aside under this name.
    match fs::remove_file(folder.join("borrowdisc.old.log")) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let path = folder.join("borrowdisc.log");
    let text = match fs::read(&path) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    // Every line starts with its time, which sorts as text.
    let oldest = stamp(now().saturating_sub(LOG_DAYS * 86_400));
    let recent: Vec<&str> = text
        .lines()
        .filter(|line| {
            line.get(..oldest.len())
                .is_some_and(|time| time >= &oldest[..])
        })
        .collect();
    let kept = &recent[recent.len().saturating_sub(LOG_LINES)..];
    if kept.len() == text.lines().count() {
        return Ok(());
    }
    let new = folder.join("borrowdisc.log.new");
    fs::write(
        &new,
        kept.iter()
            .map(|line| format!("{line}\n"))
            .collect::<String>(),
    )?;
    fs::rename(new, path)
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

/// Records panics in the log: a window program has no console that would show
/// them.
pub fn log_panics(root: PathBuf) {
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        // Nothing is created before the user has chosen where the data goes.
        if root.is_dir() {
            let _ = log(&root, &format!("crash: {panic}").replace('\n', " "));
        }
        before(panic);
    }));
}

/// Frames further apart than this are not one run of the console: it was
/// paused.
const PAUSED: Duration = Duration::from_millis(500);
const WINDOW: Duration = Duration::from_secs(2);
/// Speeds below the first count as slow until they are back above the second.
const SLOW: f64 = 0.95;
const FINE: f64 = 0.98;
/// Sound that runs dry is reported at most this often.
const SOUND_REPORT: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Default)]
struct Span {
    /// Time on the console.
    played: Duration,
    /// Time on the clock.
    passed: Duration,
    /// Time spent emulating.
    work: Duration,
    frames: u32,
}

struct Slow {
    time: Duration,
    worst: f64,
}

/// Watches whether the console keeps its speed and its sound.
#[derive(Default)]
pub struct Meter {
    last: Option<(Instant, Duration)>,
    span: Span,
    slow: Option<Slow>,
    dry: u32,
    since_dry_report: Duration,
}

impl Meter {
    /// Takes one frame, that started at `start`, lasts `length` on the console
    /// and took `work` to emulate, and the times the sound ran dry since the
    /// frame before. Returns what is worth a line in the log.
    pub fn frame(
        &mut self,
        start: Instant,
        length: Duration,
        work: Duration,
        dry: u32,
    ) -> Vec<String> {
        let mut lines = Vec::new();
        let Some((before, played)) = self.last.replace((start, length)) else {
            return lines;
        };
        let passed = start.saturating_duration_since(before);
        if passed >= PAUSED {
            // The sound ran out because nothing was running.
            self.span = Span::default();
            return lines;
        }
        self.span.played += played;
        self.span.passed += passed;
        self.span.work += work;
        self.span.frames += 1;
        self.dry += dry;
        self.since_dry_report += passed;
        if self.dry > 0 && self.since_dry_report >= SOUND_REPORT {
            lines.push(format!("sound ran dry {} times", self.dry));
            self.dry = 0;
            self.since_dry_report = Duration::ZERO;
        }
        if self.span.passed < WINDOW {
            return lines;
        }
        let span = std::mem::take(&mut self.span);
        let speed = span.played.as_secs_f64() / span.passed.as_secs_f64();
        let cost = span.work.as_secs_f64() * 1000.0 / f64::from(span.frames);
        match &mut self.slow {
            None if speed < SLOW => {
                lines.push(format!(
                    "slow: {:.0}% speed, {cost:.1} ms per frame",
                    speed * 100.0
                ));
                self.slow = Some(Slow {
                    time: span.passed,
                    worst: speed,
                });
            }
            Some(slow) if speed < FINE => {
                slow.time += span.passed;
                slow.worst = slow.worst.min(speed);
            }
            Some(slow) => {
                lines.push(format!(
                    "full speed again after {} s, the worst was {:.0}%",
                    slow.time.as_secs(),
                    slow.worst * 100.0
                ));
                self.slow = None;
            }
            None => {}
        }
        lines
    }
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
    fn slowness_is_reported_once_and_pauses_are_not() {
        let mut meter = Meter::default();
        let mut time = Instant::now();
        let length = Duration::from_millis(16);
        let mut run = |frames: u32, apart: u64, dry: u32| {
            let mut lines = Vec::new();
            for _ in 0..frames {
                time += Duration::from_millis(apart);
                lines.extend(meter.frame(time, length, length, dry));
            }
            lines
        };
        assert!(run(300, 16, 0).is_empty());
        // Half speed, for several windows.
        let slowed = run(300, 32, 0);
        assert_eq!(slowed.len(), 1, "{slowed:?}");
        assert!(slowed[0].starts_with("slow: "));
        let back = run(300, 16, 0);
        assert_eq!(back.len(), 1, "{back:?}");
        assert!(back[0].starts_with("full speed again"));
        // A pause, after which the sound had run out.
        assert!(run(1, 5000, 1).is_empty());
        assert!(run(700, 16, 0).is_empty());
        assert_eq!(run(1, 16, 3), ["sound ran dry 3 times"]);
    }

    #[test]
    fn old_and_surplus_lines_leave_the_log() {
        let root = std::env::temp_dir().join(format!("borrowdisc-log-{}", std::process::id()));
        let path = root.join("logs").join("borrowdisc.log");
        log(&root, "first").unwrap();
        let mut text = "2000-01-01 00:00:00 UTC  ancient\n".to_owned();
        for n in 0..LOG_LINES + 5 {
            text.push_str(&format!("{} UTC  line {n}\n", stamp(now())));
        }
        fs::write(&path, text).unwrap();
        trim(&root).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(text.lines().count(), LOG_LINES);
        assert!(!text.contains("ancient"));
        assert!(text.lines().next().unwrap().ends_with("line 5"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_time_is_written_as_a_date() {
        assert_eq!(stamp(0), "1970-01-01 00:00:00");
        assert_eq!(stamp(951_827_696), "2000-02-29 12:34:56");
        assert_eq!(stamp(1_798_761_599), "2026-12-31 23:59:59");
    }
}
