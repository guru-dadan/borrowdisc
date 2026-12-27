//! Looks for a newer release on GitHub and, when asked, runs its installer.
//!
//! Requests go through `curl`, which Windows ships, so no HTTP library is
//! needed.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
const RELEASES: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/releases");

pub enum State {
    Idle,
    Checking {
        reply: Receiver<Result<Option<String>, String>>,
        /// The user asked, so also say when there is nothing new.
        asked: bool,
    },
    Message(String),
    Available(String),
    Downloading(Receiver<Result<PathBuf, String>>),
}

pub struct Updater {
    pub state: State,
}

impl Updater {
    /// Starts looking for a new version in the background.
    pub fn check(asked: bool) -> Self {
        let (send, reply) = mpsc::channel();
        // The window may be gone before the answer arrives.
        thread::spawn(move || drop(send.send(latest_version())));
        Self {
            state: State::Checking { reply, asked },
        }
    }

    pub fn busy(&self) -> bool {
        matches!(self.state, State::Checking { .. } | State::Downloading(_))
    }

    pub fn download(&mut self, version: String) {
        if !cfg!(windows) {
            let page = format!("Download version {version} from {RELEASES}");
            self.state = State::Message(page);
            return;
        }
        let (send, reply) = mpsc::channel();
        thread::spawn(move || drop(send.send(download_installer(&version))));
        self.state = State::Downloading(reply);
    }

    /// Takes in finished work. Returns true once the installer has started, so
    /// that the program can close.
    pub fn poll(&mut self) -> bool {
        match &self.state {
            State::Checking { reply, asked } => {
                let asked = *asked;
                let Some(answer) = received(reply) else {
                    return false;
                };
                self.state = match answer {
                    Ok(Some(latest)) if newer(&latest, CURRENT) => State::Available(latest),
                    Ok(_) if !asked => State::Idle,
                    Ok(Some(_)) => {
                        State::Message(format!("You have the latest version ({CURRENT})."))
                    }
                    Ok(None) => State::Message("No release has been published yet.".to_owned()),
                    // Being offline at start is not worth a message.
                    Err(_) if !asked => State::Idle,
                    Err(error) => State::Message(format!("Cannot check for updates: {error}")),
                };
                false
            }
            State::Downloading(reply) => {
                let Some(answer) = received(reply) else {
                    return false;
                };
                let started = answer.and_then(|installer| {
                    Command::new(installer)
                        .spawn()
                        .map_err(|error| error.to_string())
                });
                match started {
                    Ok(_) => true,
                    Err(error) => {
                        self.state = State::Message(format!("Cannot update: {error}"));
                        false
                    }
                }
            }
            _ => false,
        }
    }
}

fn received<T>(reply: &Receiver<Result<T, String>>) -> Option<Result<T, String>> {
    match reply.try_recv() {
        Ok(answer) => Some(answer),
        Err(TryRecvError::Empty) => None,
        Err(TryRecvError::Disconnected) => Some(Err("the request stopped".to_owned())),
    }
}

/// `curl`, limited to HTTPS and without a console window.
fn curl() -> Command {
    // The full path, so that no other `curl` is picked up.
    let program = std::env::var_os("SystemRoot").map_or_else(
        || PathBuf::from("curl"),
        |root| Path::new(&root).join("System32").join("curl.exe"),
    );
    let mut command = Command::new(program);
    command.args(["--silent", "--show-error", "--fail"]);
    command.args(["--proto", "=https", "--proto-redir", "=https"]);
    command.args(["--connect-timeout", "10"]);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::os::windows::process::CommandExt::creation_flags(&mut command, CREATE_NO_WINDOW);
    }
    command
}

fn run(command: &mut Command) -> Result<String, String> {
    let output = command.output().map_err(|error| error.to_string())?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
    }
}

/// GitHub redirects `releases/latest` to the page of the newest tag.
fn latest_version() -> Result<Option<String>, String> {
    let mut command = curl();
    command.args(["--max-time", "20", "--head", "--output"]);
    command.arg(if cfg!(windows) { "NUL" } else { "/dev/null" });
    command.args(["--write-out", "%{redirect_url}"]);
    command.arg(format!("{RELEASES}/latest"));
    run(&mut command).map(|url| version_in(&url))
}

/// The version in a `.../releases/tag/vX.Y.Z` address.
fn version_in(url: &str) -> Option<String> {
    let (_, version) = url.trim().rsplit_once("/releases/tag/v")?;
    // Only digits and dots ever reach a file name or a URL.
    parts(version).map(|_| version.to_owned())
}

fn parts(version: &str) -> Option<[u32; 3]> {
    let mut numbers = version.split('.').map(|part| part.parse().ok());
    let parts = [numbers.next()??, numbers.next()??, numbers.next()??];
    numbers.next().is_none().then_some(parts)
}

fn newer(candidate: &str, current: &str) -> bool {
    matches!((parts(candidate), parts(current)), (Some(a), Some(b)) if a > b)
}

fn download_installer(version: &str) -> Result<PathBuf, String> {
    let name = format!("BorrowDisc-Setup-{version}.exe");
    let target = std::env::temp_dir().join(&name);
    // Downloaded under another name, so a partial file is never run.
    let partial = target.with_extension("part");
    let mut command = curl();
    command.args(["--location", "--max-time", "600", "--output"]);
    command.arg(&partial);
    command.arg(format!("{RELEASES}/download/v{version}/{name}"));
    run(&mut command)?;
    std::fs::rename(&partial, &target).map_err(|error| error.to_string())?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_version_from_the_redirect() {
        let url = "https://github.com/o/r/releases/tag/v0.0.10\n";
        assert_eq!(version_in(url).as_deref(), Some("0.0.10"));
        // With no release, GitHub points at the empty list.
        assert_eq!(version_in("https://github.com/o/r/releases"), None);
        assert_eq!(version_in("https://x/releases/tag/v1.0.0/../evil"), None);
    }

    #[test]
    fn only_a_higher_version_is_an_update() {
        assert!(newer("0.0.10", "0.0.9"));
        assert!(newer("0.1.0", "0.0.9"));
        assert!(!newer("0.0.1", "0.0.1"));
        assert!(!newer("0.0.1", "0.0.2"));
    }
}
