//! Looks for a newer release on GitHub and, when asked, installs it in the way
//! this copy was installed: the Windows installer, a new AppImage, a .deb
//! package or a new macOS application.
//!
//! Requests go through `curl`, which Windows ships, so no HTTP library is
//! needed.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
const RELEASES: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/releases");
/// Where the .deb package puts the program.
const DEB_PROGRAM: &str = "/usr/bin/borrowdisc";
/// The application folder in the macOS archive, and the program inside it.
const MAC_APP: &str = "BorrowDisc.app";
const MAC_PROGRAM: &str = "Contents/MacOS/borrowdisc";

/// How this copy of the program was installed.
enum Install {
    Windows,
    /// The AppImage file that is running.
    AppImage(PathBuf),
    Deb,
    /// The .app folder that is running.
    MacApp(PathBuf),
}

impl Install {
    /// `None` for a copy that cannot update itself, such as a development
    /// build on Linux.
    fn detect() -> Option<Self> {
        if cfg!(windows) {
            return Some(Self::Windows);
        }
        let program = std::env::current_exe().ok()?;
        if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            // Set by the AppImage runtime.
            if let Some(image) = std::env::var_os("APPIMAGE") {
                return Some(Self::AppImage(image.into()));
            }
            return (program == Path::new(DEB_PROGRAM)).then_some(Self::Deb);
        }
        if cfg!(target_os = "macos") {
            return app_folder(&program).map(Self::MacApp);
        }
        None
    }
}

/// The .app folder a macOS program runs from.
fn app_folder(program: &Path) -> Option<PathBuf> {
    program
        .ancestors()
        .find(|path| path.extension().is_some_and(|ext| ext == "app"))
        .map(Path::to_path_buf)
}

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
        let Some(install) = Install::detect() else {
            let page = format!("Download version {version} from {RELEASES}");
            self.state = State::Message(page);
            return;
        };
        let (send, reply) = mpsc::channel();
        thread::spawn(move || {
            let program = match install {
                Install::Windows => download_installer(&version),
                Install::AppImage(image) => update_app_image(&version, image),
                Install::Deb => update_deb(&version),
                Install::MacApp(app) => update_mac_app(&version, &app),
            };
            drop(send.send(program));
        });
        self.state = State::Downloading(reply);
    }

    /// Takes in finished work. Returns true once the installer or the new
    /// program has started, so that this one can close.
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
                let started = answer.and_then(|program| {
                    Command::new(program)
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

/// Downloads a file of one release to `target`.
fn fetch(version: &str, name: &str, target: &Path) -> Result<(), String> {
    let mut command = curl();
    command.args(["--location", "--max-time", "600", "--output"]);
    command.arg(target);
    command.arg(format!("{RELEASES}/download/v{version}/{name}"));
    run(&mut command).map(drop)
}

fn download_installer(version: &str) -> Result<PathBuf, String> {
    let name = format!("BorrowDisc-Setup-{version}.exe");
    let target = std::env::temp_dir().join(&name);
    // Downloaded under another name, so a partial file is never run.
    let partial = target.with_extension("part");
    fetch(version, &name, &partial)?;
    std::fs::rename(&partial, &target).map_err(|error| error.to_string())?;
    Ok(target)
}

/// Replaces the running AppImage file with the new one.
fn update_app_image(version: &str, image: PathBuf) -> Result<PathBuf, String> {
    let name = format!("BorrowDisc-{version}-x86_64.AppImage");
    let partial = image.with_extension("part");
    fetch(version, &name, &partial)?;
    make_executable(&partial).map_err(|error| error.to_string())?;
    // A running program can be replaced by renaming over it.
    std::fs::rename(&partial, &image)
        .map_err(|error| format!("cannot replace {}: {error}", image.display()))?;
    Ok(image)
}

fn make_executable(file: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755))?;
    }
    #[cfg(not(unix))]
    let _ = file;
    Ok(())
}

/// A new folder of our own, closed to other users.
fn new_folder(folder: &Path) -> Result<(), String> {
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder
        .create(folder)
        .map_err(|error| format!("cannot write to {}: {error}", folder.display()))
}

/// Installs the new package. `pkexec` asks for the password.
fn update_deb(version: &str) -> Result<PathBuf, String> {
    let name = format!("borrowdisc_{version}_amd64.deb");
    let staging = std::env::temp_dir().join(format!("borrowdisc-update-{}", std::process::id()));
    new_folder(&staging)?;
    let package = staging.join(&name);
    let result = fetch(version, &name, &package).and_then(|()| {
        let mut command = Command::new("pkexec");
        command.args(["apt-get", "install", "--yes"]).arg(&package);
        run(&mut command)
    });
    // Leftovers are harmless, so a failure to remove them is not reported.
    let _ = std::fs::remove_dir_all(&staging);
    result.map(|_| PathBuf::from(DEB_PROGRAM))
}

/// Puts the new application folder where the running one is.
fn update_mac_app(version: &str, app: &Path) -> Result<PathBuf, String> {
    let name = format!("BorrowDisc-Update-{version}-macos.tar.gz");
    let parent = app.parent().ok_or("cannot find the program folder")?;
    let staging = parent.join(format!(".update-{}", std::process::id()));
    new_folder(&staging)?;
    let archive = staging.join(&name);
    let result = fetch(version, &name, &archive).and_then(|()| swap_app(&archive, &staging, app));
    let _ = std::fs::remove_dir_all(&staging);
    result.map(|()| app.join(MAC_PROGRAM))
}

fn swap_app(archive: &Path, staging: &Path, app: &Path) -> Result<(), String> {
    let mut command = Command::new("tar");
    command.arg("-xzf").arg(archive).arg("-C").arg(staging);
    run(&mut command)?;
    let new = staging.join(MAC_APP);
    // Checked first, so that a bad archive changes nothing.
    if !new.join(MAC_PROGRAM).is_file() {
        return Err("the archive has no program".to_owned());
    }
    let old = staging.join("old.app");
    std::fs::rename(app, &old).map_err(|error| format!("cannot replace the program: {error}"))?;
    std::fs::rename(&new, app).map_err(|error| {
        // Put the old one back.
        let _ = std::fs::rename(&old, app);
        format!("cannot replace the program: {error}")
    })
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
    fn an_archive_replaces_the_application() {
        let root = std::env::temp_dir().join(format!("borrowdisc-test-{}", std::process::id()));
        let [new, staging, app] = ["new", "staging", "Renamed.app"].map(|name| root.join(name));
        for (folder, content) in [(new.join(MAC_APP), "new"), (app.clone(), "old")] {
            let program = folder.join(MAC_PROGRAM);
            std::fs::create_dir_all(program.parent().unwrap()).unwrap();
            std::fs::write(program, content).unwrap();
        }
        std::fs::create_dir_all(&staging).unwrap();
        let archive = root.join("release.tar.gz");
        let mut pack = Command::new("tar");
        pack.arg("-czf")
            .arg(&archive)
            .arg("-C")
            .arg(&new)
            .arg(MAC_APP);
        run(&mut pack).unwrap();

        swap_app(&archive, &staging, &app).unwrap();
        let program = app.join(MAC_PROGRAM);
        assert_eq!(std::fs::read_to_string(&program).unwrap(), "new");
        assert_eq!(app_folder(&program), Some(app));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn only_a_higher_version_is_an_update() {
        assert!(newer("0.0.10", "0.0.9"));
        assert!(newer("0.1.0", "0.0.9"));
        assert!(!newer("0.0.1", "0.0.1"));
        assert!(!newer("0.0.1", "0.0.2"));
    }
}
