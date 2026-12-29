//! Looks for a newer release on GitHub and, when asked, installs it in the way
//! this copy was installed: new program files from the Windows ZIP, a new
//! AppImage, a .deb package or a new macOS application. The Windows installer
//! is only for a first install.
//!
//! Requests go through `curl` and ZIP files through `tar`, both of which
//! Windows ships, so no extra library is needed.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
const RELEASES: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/releases");
/// What the Windows update ZIP holds.
const WINDOWS_FILES: [&str; 3] = ["borrowdisc.exe", "LICENSE", "README.md"];
/// How long to wait for an antivirus or another program to let go of a file.
const LOCK_WAIT: Duration = Duration::from_secs(60);
/// Where the installer records itself. The GUID is the script's `AppId`.
const UNINSTALL_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\{9282969D-0BF3-445D-8663-2838852F4B54}_is1";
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
                Install::Windows => update_windows(&version),
                Install::AppImage(image) => update_app_image(&version, image),
                Install::Deb => update_deb(&version),
                Install::MacApp(app) => update_mac_app(&version, &app),
            };
            drop(send.send(program));
        });
        self.state = State::Downloading(reply);
    }

    /// Takes in finished work. Returns true once the new program has started,
    /// so that this one can close.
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
                let message = match answer {
                    Ok(program) => match Command::new(program).spawn() {
                        Ok(_) => return true,
                        Err(error) => format!(
                            "The update is installed but did not start, open BorrowDisc again: {error}"
                        ),
                    },
                    Err(error) => format!("Cannot update: {error}"),
                };
                self.state = State::Message(message);
                false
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

/// A program that comes with the system, without a console window.
fn system_tool(name: &str) -> Command {
    // On Windows the full path, so that no other program of that name is used.
    let program = std::env::var_os("SystemRoot").map_or_else(
        || PathBuf::from(name),
        |root| Path::new(&root).join("System32").join(name),
    );
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::os::windows::process::CommandExt::creation_flags(&mut command, CREATE_NO_WINDOW);
    }
    command
}

/// `curl`, limited to HTTPS.
pub fn curl() -> Command {
    let mut command = system_tool(if cfg!(windows) { "curl.exe" } else { "curl" });
    command.args(["--silent", "--show-error", "--fail"]);
    command.args(["--proto", "=https", "--proto-redir", "=https"]);
    command.args(["--connect-timeout", "10"]);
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

/// Unpacks the new program files over the installed ones.
fn update_windows(version: &str) -> Result<PathBuf, String> {
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    let folder = program.parent().ok_or("cannot find the program folder")?;
    if other_window_open() {
        return Err("close the other BorrowDisc window, then check for updates again".to_owned());
    }
    let name = format!("BorrowDisc-Update-{version}.zip");
    let staging = folder.join(format!(".update-{}", std::process::id()));
    new_folder(&staging)?;
    let archive = staging.join(&name);
    let result = fetch(version, &name, &archive).and_then(|()| {
        unzip(&archive, &staging)?;
        replace_files(&staging, folder, &WINDOWS_FILES, LOCK_WAIT)
    });
    let _ = std::fs::remove_dir_all(&staging);
    result.map(|()| folder.join(WINDOWS_FILES[0]))
}

/// Whether another BorrowDisc is running.
fn other_window_open() -> bool {
    let mut command = system_tool("tasklist.exe");
    command.args(["/FI", "IMAGENAME eq borrowdisc.exe", "/FO", "CSV", "/NH"]);
    run(&mut command).is_ok_and(|list| lists_another(&list, std::process::id()))
}

/// Reads `tasklist` lines such as `"borrowdisc.exe","1234",...`.
fn lists_another(list: &str, own: u32) -> bool {
    list.lines()
        .filter_map(|line| line.split("\",\"").nth(1)?.parse::<u32>().ok())
        .any(|id| id != own)
}

/// Renames a file, trying again while something else holds it.
fn rename_when_free(from: &Path, to: &Path, deadline: Instant) -> std::io::Result<()> {
    loop {
        match std::fs::rename(from, to) {
            Err(error)
                if error.kind() != std::io::ErrorKind::NotFound && Instant::now() < deadline =>
            {
                thread::sleep(Duration::from_millis(250));
            }
            result => return result,
        }
    }
}

/// Windows' `tar` reads ZIP files.
fn unzip(archive: &Path, into: &Path) -> Result<(), String> {
    let mut command = system_tool("tar.exe");
    command.arg("-xf").arg(archive).arg("-C").arg(into);
    run(&mut command).map(drop)
}

/// The name a replaced file keeps until the next start.
fn old_name(file: &Path) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(".old");
    name.into()
}

/// Moves new files over old ones. Windows cannot overwrite a running program
/// but can rename it, so every old file is renamed out of the way first. A file
/// held by another program is waited for, up to `patience` for all of them.
fn replace_files(from: &Path, to: &Path, files: &[&str], patience: Duration) -> Result<(), String> {
    let deadline = Instant::now() + patience;
    // Checked first, so that a bad archive changes nothing.
    if let Some(missing) = files.iter().find(|file| !from.join(file).is_file()) {
        return Err(format!("the archive has no {missing}"));
    }
    for (done, file) in files.iter().enumerate() {
        let target = to.join(file);
        let old = old_name(&target);
        let _ = std::fs::remove_file(&old);
        let moved = if target.exists() {
            rename_when_free(&target, &old, deadline)
        } else {
            Ok(())
        }
        .and_then(|()| rename_when_free(&from.join(file), &target, deadline));
        if let Err(error) = moved {
            // Put the old files back.
            for earlier in &files[..=done] {
                let target = to.join(earlier);
                let _ = std::fs::rename(old_name(&target), target);
            }
            return Err(format!(
                "cannot replace {file}, close the program using it: {error}"
            ));
        }
    }
    Ok(())
}

/// Removes what an earlier update left in the program folder.
fn remove_leftovers(folder: &Path) {
    for file in WINDOWS_FILES {
        let _ = std::fs::remove_file(old_name(&folder.join(file)));
    }
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with(".update-") {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Makes the list of installed apps show the running version, which an update
/// changes without the installer.
fn record_version(folder: &Path) {
    let mut query = system_tool("reg.exe");
    query.args(["query", UNINSTALL_KEY, "/v", "InstallLocation"]);
    let installed_here = run(&mut query).is_ok_and(|output| {
        let folder = folder.display().to_string().to_lowercase();
        output.lines().any(|line| {
            line.trim_end()
                .trim_end_matches('\\')
                .to_lowercase()
                .ends_with(&folder)
        })
    });
    if installed_here {
        let mut add = system_tool("reg.exe");
        add.args([
            "add",
            UNINSTALL_KEY,
            "/v",
            "DisplayVersion",
            "/d",
            CURRENT,
            "/f",
        ]);
        // Only cosmetic, so a failure is not reported.
        let _ = run(&mut add);
    }
}

/// Finishes an earlier update. Called at every start; does nothing elsewhere.
pub fn clean_up() {
    if !cfg!(windows) {
        return;
    }
    thread::spawn(|| {
        let program = std::env::current_exe().ok();
        if let Some(folder) = program.as_deref().and_then(Path::parent) {
            // The old program may still be closing after an update.
            record_version(folder);
            // The old program may still be closing, or being scanned.
            for _ in 0..3 {
                thread::sleep(Duration::from_secs(5));
                remove_leftovers(folder);
            }
        }
    });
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

    /// A running program in the folder is replaced, as during an update.
    #[cfg(windows)]
    #[test]
    fn a_zip_replaces_a_running_program() {
        let root = std::env::temp_dir().join(format!("borrowdisc-zip-{}", std::process::id()));
        let [new, staging, folder] = ["new", "staging", "folder"].map(|name| root.join(name));
        for path in [&new, &staging, &folder] {
            std::fs::create_dir_all(path).unwrap();
        }
        for file in WINDOWS_FILES {
            std::fs::write(new.join(file), "new").unwrap();
        }
        let ping = std::env::var("SystemRoot").unwrap() + r"\System32\ping.exe";
        std::fs::copy(ping, folder.join("borrowdisc.exe")).unwrap();
        let mut running = Command::new(folder.join("borrowdisc.exe"))
            .args(["-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let archive = root.join("update.zip");
        let mut pack = system_tool("tar.exe");
        pack.arg("-a").arg("-cf").arg(&archive).arg("-C").arg(&new);
        run(pack.args(WINDOWS_FILES)).unwrap();

        unzip(&archive, &staging).unwrap();
        replace_files(&staging, &folder, &WINDOWS_FILES, LOCK_WAIT).unwrap();
        for file in WINDOWS_FILES {
            assert_eq!(std::fs::read_to_string(folder.join(file)).unwrap(), "new");
        }
        assert!(running.try_wait().unwrap().is_none(), "the program stopped");

        running.kill().unwrap();
        running.wait().unwrap();
        remove_leftovers(&folder);
        assert!(!old_name(&folder.join("borrowdisc.exe")).exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_bad_archive_changes_nothing() {
        let root = std::env::temp_dir().join(format!("borrowdisc-bad-{}", std::process::id()));
        let [new, folder] = ["new", "folder"].map(|name| root.join(name));
        for path in [&new, &folder] {
            std::fs::create_dir_all(path).unwrap();
        }
        std::fs::write(new.join("borrowdisc.exe"), "new").unwrap();
        std::fs::write(folder.join("borrowdisc.exe"), "old").unwrap();

        assert!(replace_files(&new, &folder, &WINDOWS_FILES, Duration::ZERO).is_err());
        let program = std::fs::read_to_string(folder.join("borrowdisc.exe")).unwrap();
        assert_eq!(program, "old");
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A file that another program holds, as an antivirus does while scanning.
    #[cfg(windows)]
    #[test]
    fn a_held_file_is_waited_for() {
        use std::os::windows::fs::OpenOptionsExt;

        let root = std::env::temp_dir().join(format!("borrowdisc-held-{}", std::process::id()));
        let [new, folder] = ["new", "folder"].map(|name| root.join(name));
        for (path, content) in [(&new, "new"), (&folder, "old")] {
            std::fs::create_dir_all(path).unwrap();
            for file in WINDOWS_FILES {
                std::fs::write(path.join(file), content).unwrap();
            }
        }
        let read = |file| std::fs::read_to_string(folder.join(file)).unwrap();
        // The last file, so that the others are already moved when it fails.
        let hold = || {
            std::fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(folder.join("README.md"))
                .unwrap()
        };

        let held = hold();
        let wait = Duration::from_millis(500);
        assert!(replace_files(&new, &folder, &WINDOWS_FILES, wait).is_err());
        drop(held);
        assert!(WINDOWS_FILES.iter().all(|file| read(file) == "old"));

        // The failed attempt used up some of the new files.
        for file in WINDOWS_FILES {
            std::fs::write(new.join(file), "new").unwrap();
        }
        let held = hold();
        let release = thread::spawn(move || {
            thread::sleep(Duration::from_millis(600));
            drop(held);
        });
        replace_files(&new, &folder, &WINDOWS_FILES, Duration::from_secs(10)).unwrap();
        release.join().unwrap();
        assert!(WINDOWS_FILES.iter().all(|file| read(file) == "new"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn finds_another_window_in_the_task_list() {
        let list = "\"borrowdisc.exe\",\"12\",\"Console\",\"1\",\"9 K\"\r\n";
        assert!(!lists_another(list, 12));
        assert!(lists_another(list, 13));
        assert!(!lists_another("INFO: No tasks are running.\r\n", 13));
    }

    #[test]
    fn only_a_higher_version_is_an_update() {
        assert!(newer("0.0.10", "0.0.9"));
        assert!(newer("0.1.0", "0.0.9"));
        assert!(!newer("0.0.1", "0.0.1"));
        assert!(!newer("0.0.1", "0.0.2"));
    }
}
