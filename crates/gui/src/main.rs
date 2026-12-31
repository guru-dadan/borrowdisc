//! The BorrowDisc window: the emulator screen, the disc deck and the shelf.

// Release builds are started from a shortcut: no console window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod bindings;
mod card;
mod cheats;
mod controls;
mod covers;
mod debugger;
mod deck;
mod games;
mod gdb;
mod input;
mod journal;
mod memory;
mod netplay_app;
use borrowdisc_netplay as netplay;
mod prefs;
mod rewinder;
mod scanner;
mod settings;
mod setup;
mod theme;
mod update;
mod view;
mod viewer;

use std::borrow::Cow;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::{Duration, Instant};

use borrowdisc_core::cdrom::DriveState;
use borrowdisc_core::debug::Debugger;
use borrowdisc_core::disc::Disc as Image;
use borrowdisc_core::spu::SAMPLE_RATE;
use borrowdisc_core::system::System;
use borrowdisc_data::{BiosChoice, DataDir, open_disc};
use eframe::egui;

use crate::audio::Audio;
use crate::deck::{Deck, Disc, Effect, Phase};

/// UNVERIFIED for PAL: games are paced at the NTSC rate (psx-spx: 59.826 Hz).
/// How long to wait when a frame made no sound to measure it by.
const FRAME_TIME: Duration = Duration::from_nanos(16_715_000);
/// Frames run at most for one picture on screen, to make up for late ones.
const CATCH_UP: u32 = 3;
/// A game saves sector by sector: the card file is written once it pauses.
const CARD_PAUSE: Duration = Duration::from_secs(1);
const NOTICE_TIME: Duration = Duration::from_secs(3);

/// What the user asked for.
enum Action {
    Boot,
    StartOver,
    ToggleLid,
    Insert(Disc),
    CodesChosen,
    OpenFolder,
    Rescan,
    CheckUpdate,
    DownloadCovers,
    Update(String),
    CloseUpdateNotice,
    ToggleAnalog(usize),
    SaveState,
    LoadState,
    Show(Page),
    Screenshot,
    ToggleFullscreen,
    ToggleTheater,
    ToggleMemoryCards,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Play,
    Games,
    Settings,
}

/// What the data folder holds, read at start and on request.
#[derive(Default)]
struct Library {
    data: Option<DataDir>,
    /// The BIOS to boot, or why there is none.
    bios: Option<Result<Bios, String>>,
    games: Vec<String>,
}

impl Library {
    /// The shelf entry for a file in the games folder.
    fn disc(&self, file: &str) -> Disc {
        let list = file.to_ascii_lowercase().ends_with(".m3u");
        match &self.data {
            Some(data) if list => Disc::from_playlist(file, data.playlist(file)),
            _ => Disc::from_file_name(file),
        }
    }

    fn scan() -> Self {
        let Some(data) = DataDir::default_location() else {
            return Self {
                data: None,
                bios: Some(Err("Cannot find your Documents folder.".to_owned())),
                games: Vec::new(),
            };
        };
        let bios = Some(find_bios(&data));
        let games = data.games().unwrap_or_default();
        Self {
            data: Some(data),
            bios,
            games,
        }
    }
}

/// The BIOS a console is started with.
#[derive(Clone)]
enum Bios {
    /// Our own, written from scratch: see `crates/bios`.
    BuiltIn,
    /// A dump the user put in the bios folder.
    File(PathBuf),
}

const BUILT_IN: &[u8] = include_bytes!("../../../assets/borrowbios.bin");

impl Bios {
    fn image(&self) -> Result<Cow<'static, [u8]>, String> {
        match self {
            Self::BuiltIn => Ok(Cow::Borrowed(BUILT_IN)),
            Self::File(path) => std::fs::read(path)
                .map(Cow::Owned)
                .map_err(|e| format!("{}: {e}", path.display())),
        }
    }
}

fn find_bios(data: &DataDir) -> Result<Bios, String> {
    let fail = |error| format!("{}: {error}", data.root().display());
    data.create().map_err(fail)?;
    let folder = data.bios_dir();
    let folder = folder.display();
    match data.bios().map_err(fail)? {
        BiosChoice::Found(path) => Ok(Bios::File(path)),
        BiosChoice::BuiltIn => Ok(Bios::BuiltIn),
        BiosChoice::Ambiguous(names) => Err(format!(
            "Several BIOS files in {folder} ({}). Choose one under Settings, System.",
            names.join(", ")
        )),
    }
}

/// The time the console took to make this stereo sound. A PAL frame is longer
/// than an NTSC one, and pacing by the sound covers both.
fn duration_of(samples: &[i16]) -> Duration {
    let frames = samples.len() / 2;
    if frames == 0 {
        return FRAME_TIME;
    }
    Duration::from_secs_f64(frames as f64 / f64::from(SAMPLE_RATE))
}

fn boot(bios: &Bios) -> Result<System, String> {
    let image = bios.image()?;
    System::with_bios(&image).map_err(|e| format!("Cannot use this BIOS: {e:?}"))
}

/// Shows a folder in the system file manager.
fn open_folder(path: &Path) -> std::io::Result<()> {
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    Command::new(program).arg(path).spawn().map(drop)
}

struct App {
    library: Library,
    deck: Deck,
    /// Which cheat codes are ticked.
    codes: [bool; 4],
    /// `None` while the console is off.
    system: Option<System>,
    texture: Option<egui::TextureHandle>,
    /// The window's graphics device, to draw the console's picture with.
    graphics: Option<eframe::egui_wgpu::RenderState>,
    card: Option<card::Card>,
    /// The picture the card made, shown instead of `texture`.
    card_picture: Option<(egui::TextureId, egui::Vec2)>,
    /// Open while the console is on, so a new output device is picked up at
    /// the next start.
    audio: Option<Audio>,
    input: input::Input,
    /// The game waits while another page than Play is shown.
    shown: Page,
    games: games::Games,
    covers: covers::Covers,
    /// The last error written to the log.
    logged_error: Option<String>,
    settings: settings::Settings,
    prefs: prefs::Prefs,
    /// Speed and sound, for the log.
    meter: journal::Meter,
    scanner: scanner::Scanner,
    memory: memory::Manager,
    viewer: viewer::Viewer,
    debugger: Debugger,
    gdb: Option<gdb::Server>,
    rewinder: rewinder::Rewinder,
    netplay: netplay_app::Netplay,
    toggle_fullscreen: bool,
    /// The screen takes the whole window below the header.
    theater: bool,
    next_frame: Instant,
    /// When a memory card last changed without being written to disk.
    unsaved_cards: [Option<Instant>; 2],
    /// What the last save or load did, until it has been up for a while.
    notice: Option<(String, Instant)>,
    /// Emulation stopped on something it cannot do yet.
    error: Option<String>,
    /// The first-start question, until it is answered.
    setup: Option<setup::Setup>,
    updater: update::Updater,
}

impl App {
    fn new() -> Self {
        let setup = setup::Setup::if_needed();
        // Nothing is created on disk before the user has answered.
        let library = if setup.is_some() {
            Library::default()
        } else {
            Library::scan()
        };
        let mut app = Self {
            library,
            setup,
            updater: update::Updater::check(false),
            deck: Deck::default(),
            codes: [true, false, true, false],
            system: None,
            texture: None,
            graphics: None,
            card: None,
            card_picture: None,
            audio: None,
            input: input::Input::new(),
            shown: Page::Play,
            games: games::Games::default(),
            covers: covers::Covers::default(),
            logged_error: None,
            settings: settings::Settings::default(),
            prefs: prefs::Prefs::default(),
            meter: journal::Meter::default(),
            scanner: scanner::Scanner::default(),
            memory: memory::Manager::default(),
            viewer: viewer::Viewer::default(),
            debugger: Debugger::default(),
            gdb: None,
            rewinder: rewinder::Rewinder::default(),
            netplay: netplay_app::Netplay::default(),
            toggle_fullscreen: false,
            theater: false,
            next_frame: Instant::now(),
            unsaved_cards: [None; 2],
            notice: None,
            error: None,
        };
        app.load_choices();
        if let Some(data) = &app.library.data {
            // A log that cannot be cut back must not stop the console.
            let _ = journal::trim(data.root());
        }
        app.log(&format!("BorrowDisc {} started", update::CURRENT));
        app
    }

    /// Turns the console off and forgets its picture and errors.
    fn power_off(&mut self) {
        self.save_cards(Duration::ZERO);
        self.rewinder.clear();
        self.system = None;
        self.texture = None;
        self.card = None;
        self.card_picture = None;
        self.audio = None;
        for port in 0..bindings::PORTS {
            self.input.rumble(port, [0; 2]);
        }
        self.error = None;
    }

    fn set_multitaps(&self, system: &mut System) {
        for (port, &tap) in self.prefs.multitap.iter().enumerate() {
            system.bus.sio.set_multitap(port, tap);
        }
    }

    /// Plugs in the controller and the memory cards.
    fn plug_in(&mut self, system: &mut System) {
        self.set_multitaps(system);
        system.bus.sio.set_pad(0, Some(0));
        let Some(data) = &self.library.data else {
            return;
        };
        for (slot, port) in system.bus.sio.cards.iter_mut().enumerate() {
            if !self.prefs.cards[slot] {
                continue;
            }
            match data.load_card(slot) {
                Ok(card) => *port = Some(card),
                Err(error) => self.error = Some(format!("Memory card {}: {error}", slot + 1)),
            }
        }
    }

    /// Writes the cards that have not changed for `pause`.
    fn save_cards(&mut self, pause: Duration) {
        // A netplay guest has the host's cards in: its own stay as they are.
        if self.netplay.borrowed {
            return;
        }
        let (Some(system), Some(data)) = (&mut self.system, &self.library.data) else {
            return;
        };
        let mut saved = Vec::new();
        for (slot, unsaved) in self.unsaved_cards.iter_mut().enumerate() {
            let Some(card) = &mut system.bus.sio.cards[slot] else {
                continue;
            };
            if card.take_changes() {
                *unsaved = Some(Instant::now());
            }
            if unsaved.is_some_and(|changed| changed.elapsed() >= pause) {
                match data.save_card(slot, card) {
                    Ok(()) => {
                        *unsaved = None;
                        saved.push(slot);
                    }
                    Err(error) => {
                        // Try again after another pause.
                        *unsaved = Some(Instant::now());
                        self.error = Some(format!("Memory card {}: {error}", slot + 1));
                    }
                }
            }
        }
        for slot in saved {
            self.log(&format!("memory card {} saved", slot + 1));
        }
    }

    /// The file in the tray, for the log.
    fn disc_name(&self) -> &str {
        let file = self
            .deck
            .disc
            .as_ref()
            .and_then(|disc| disc.file.as_deref());
        file.unwrap_or("none")
    }

    /// The image of the disc in the tray. A sample disc has none, so to the
    /// console the tray is empty.
    fn image(&self) -> Result<Option<Image>, String> {
        let file = self.deck.disc.as_ref().and_then(|disc| disc.file.as_ref());
        match (file, &self.library.data) {
            (Some(file), Some(data)) => open_disc(&data.games_dir().join(file)).map(Some),
            _ => Ok(None),
        }
    }

    fn follow(&mut self, effect: Effect) {
        if !matches!(effect, Effect::None) {
            self.rewinder.clear();
        }
        // While both play, the lid moves on both at once, a little later.
        if self.netplay_hosting() {
            match effect {
                Effect::OpenLid => {
                    self.log("lid opened");
                    if let Some(session) = &mut self.netplay.session {
                        session.open_lid();
                    }
                }
                // Never a restart: that would leave the guest behind.
                Effect::CloseLid | Effect::Boot => {
                    self.log(&format!("lid closed, disc: {}", self.disc_name()));
                    self.netplay_close_lid();
                }
                Effect::None | Effect::PowerOff => {}
            }
            return;
        }
        match effect {
            Effect::None => {}
            Effect::PowerOff => self.power_off(),
            Effect::Boot => {
                self.power_off();
                self.log(&format!("boot, disc: {}", self.disc_name()));
                let result = match &self.library.bios {
                    Some(Ok(bios)) => boot(bios),
                    Some(Err(message)) => Err(message.clone()),
                    None => return,
                };
                match result {
                    Ok(mut system) => {
                        self.plug_in(&mut system);
                        match self.image() {
                            Ok(image) => system.bus.cdrom.load(image),
                            Err(message) => self.error = Some(message),
                        }
                        self.system = Some(system);
                        self.debugger.reset();
                        self.next_frame = Instant::now();
                        // The console also runs without sound.
                        match Audio::open() {
                            Ok(audio) => self.audio = Some(audio),
                            Err(message) => self.error = Some(format!("No sound: {message}")),
                        }
                    }
                    Err(message) => self.error = Some(message),
                }
            }
            Effect::OpenLid => {
                if self.system.is_some() {
                    self.log("lid opened");
                }
                if let Some(system) = &mut self.system {
                    system.bus.cdrom.open_lid();
                }
            }
            Effect::CloseLid => {
                self.log(&format!("lid closed, disc: {}", self.disc_name()));
                let image = self.image();
                if let Some(system) = &mut self.system {
                    match image {
                        Ok(image) => {
                            self.error = None;
                            system.bus.cdrom.set_disc(image);
                        }
                        Err(message) => {
                            self.error = Some(message);
                            system.bus.cdrom.set_disc(None);
                        }
                    }
                    system.bus.cdrom.close_lid();
                }
            }
        }
    }

    fn apply(&mut self, action: Action) {
        if self.netplay_forbids(&action) {
            self.notify("Not now: netplay is on. The lid is the host's while playing.");
            return;
        }
        match action {
            Action::Boot => {
                let effect = self.deck.power_on();
                self.follow(effect);
            }
            Action::ToggleLid => {
                let effect = self.deck.toggle_lid(self.system.is_some());
                self.follow(effect);
            }
            Action::Insert(disc) => {
                let effect = self.deck.insert(disc);
                self.follow(effect);
            }
            Action::CodesChosen => self.deck.codes_chosen(),
            Action::StartOver => {
                self.power_off();
                self.deck = Deck::default();
            }
            Action::ToggleAnalog(port) => {
                if self.netplay_running() {
                    // Goes to both consoles with the input.
                    self.netplay.analog = true;
                } else if let Some(system) = &mut self.system {
                    system.bus.sio.toggle_analog(port);
                }
            }
            Action::Screenshot => self.take_screenshot(),
            Action::SaveState => self.save_state(),
            Action::LoadState => self.load_state(),
            Action::Show(page) => {
                if page != Page::Play && self.shown == Page::Play {
                    self.save_cards(Duration::ZERO);
                    for port in 0..bindings::PORTS {
                        self.input.rumble(port, [0; 2]);
                    }
                }
                self.input.capture = None;
                self.shown = page;
            }
            // The window reports back what it is, so nothing is kept here.
            Action::ToggleFullscreen => self.toggle_fullscreen = true,
            Action::ToggleTheater => self.theater = !self.theater,
            Action::ToggleMemoryCards => {
                self.prefs.memory_manager = !self.prefs.memory_manager;
                self.save_prefs();
            }
            Action::CheckUpdate => self.updater = update::Updater::check(true),
            Action::Update(version) => self.updater.download(version),
            Action::CloseUpdateNotice => self.updater.state = update::State::Idle,
            Action::DownloadCovers => self.download_covers(),
            Action::Rescan => {
                self.covers.forget();
                self.save_cards(Duration::ZERO);
                self.error = None;
                self.library = Library::scan();
                self.load_choices();
            }
            Action::OpenFolder => {
                if let Some(data) = &self.library.data
                    && let Err(error) = open_folder(data.root())
                {
                    self.error = Some(format!("Cannot open the folder: {error}"));
                }
            }
        }
    }

    /// Reads what the player chose before: controls and settings.
    fn load_choices(&mut self) {
        self.prefs = self
            .library
            .data
            .as_ref()
            .map_or_else(Default::default, prefs::Prefs::load);
        let text = self.library.data.as_ref().and_then(DataDir::load_controls);
        self.input.ports =
            text.map_or_else(Default::default, |text| bindings::Ports::from_text(&text));
    }

    fn save_controls(&mut self) {
        let Some(data) = &self.library.data else {
            return;
        };
        if let Err(error) = data.save_controls(&self.input.ports.to_text()) {
            self.notify(&format!("Cannot save the controls: {error}"));
        }
    }

    /// States are kept per disc in the tray, and per slot.
    fn state_name(&self) -> String {
        let file = self
            .deck
            .disc
            .as_ref()
            .and_then(|disc| disc.file.as_deref());
        let name = file.unwrap_or("BIOS");
        match self.prefs.state_slot {
            1 => name.to_owned(),
            slot => format!("{name}.slot{slot}"),
        }
    }

    fn notify(&mut self, text: &str) {
        self.log(&format!("{text} (disc: {})", self.disc_name()));
        self.notice = Some((text.to_owned(), Instant::now()));
    }

    fn take_screenshot(&mut self) {
        let (Some(system), Some(data)) = (&self.system, &self.library.data) else {
            return;
        };
        let frame = system.bus.gpu.upscaled_frame();
        let size = [frame.width, frame.height];
        match journal::screenshot(data.root(), size, &frame.rgba) {
            Ok(file) => self.notify(&format!("Saved screenshots/{file}.")),
            Err(error) => self.notify(&format!("Cannot save the picture: {error}")),
        }
    }

    /// A line in the log of the data folder. Without one there is no log.
    fn log(&self, line: &str) {
        if let Some(data) = &self.library.data {
            // A log that cannot be written must not stop the console.
            let _ = journal::log(data.root(), line);
        }
    }

    fn download_covers(&mut self) {
        let Some(data) = &self.library.data else {
            return;
        };
        let games = self.library.games.iter();
        let names = games.map(|file| self.library.disc(file).name).collect();
        self.covers.download(data.covers_dir(), names);
    }

    fn games_page(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let discs: Vec<Disc> = self
            .library
            .games
            .iter()
            .map(|file| self.library.disc(file))
            .collect();
        let folder = self.library.data.as_ref().map(DataDir::games_dir);
        let in_deck = self.deck.disc.as_ref();
        let art = self.library.data.as_ref().map(DataDir::covers_dir);
        let ctx = ui.ctx().clone();
        let covers = &mut self.covers;
        let mut cover = |disc: &Disc| covers.get(&ctx, art.as_deref()?, &disc.name);
        let picked = self
            .games
            .show(ui, &discs, folder.as_deref(), in_deck, &mut cover);
        if let Some(disc) = picked {
            actions.push(Action::Insert(disc));
            actions.push(Action::Show(Page::Play));
        }
    }

    fn save_state(&mut self) {
        let (Some(system), Some(data)) = (&self.system, &self.library.data) else {
            return;
        };
        match data.save_state(&self.state_name(), &system.save_state()) {
            Ok(()) => self.notify("State saved."),
            Err(error) => self.notify(&format!("Cannot save the state: {error}")),
        }
    }

    fn load_state(&mut self) {
        let Some(data) = &self.library.data else {
            return;
        };
        let state = data.load_state(&self.state_name());
        let image = self.image();
        let Some(system) = &mut self.system else {
            return;
        };
        let loaded = match (state, image) {
            (Ok(state), Ok(image)) => system
                .load_state(&state)
                .map(|()| system.bus.cdrom.attach(image))
                .map_err(|error| error.to_string()),
            (Err(error), _) if error.kind() == std::io::ErrorKind::NotFound => {
                Err("there is none for this disc".to_owned())
            }
            (Err(error), _) => Err(error.to_string()),
            (_, Err(message)) => Err(message),
        };
        match loaded {
            Ok(()) => {
                // The lid is as it was when the state was saved.
                self.deck.lid_open = system.bus.cdrom.state() == DriveState::Open;
                self.error = None;
                // The calls seen belong to the console as it was.
                let paused = self.debugger.stopped().is_some();
                self.debugger.reset();
                self.rewinder.clear();
                if paused {
                    self.debugger.pause();
                }
                self.notify("State loaded.");
            }
            Err(message) => self.notify(&format!("Cannot load the state: {message}")),
        }
    }

    /// The console keeps running while the lid is open.
    fn emulating(&self) -> bool {
        // Netplay goes on behind other pages: the other player is waiting.
        self.system.is_some() && (self.shown == Page::Play || self.netplay_running())
    }

    /// Runs one frame of the console and returns how long it lasts there.
    fn emulate_frame(&mut self) -> Duration {
        let debugging = self.debugging();
        self.set_resolution();
        let Some(system) = &mut self.system else {
            return FRAME_TIME;
        };
        if debugging {
            self.debugger.run_frame(system);
        } else {
            system.run_frame();
        }
        let mut samples = system.bus.spu.take_samples();
        let length = duration_of(&samples);
        self.prefs.apply_volume(&mut samples);
        if let Some(audio) = &self.audio {
            audio.push(&samples);
        }
        self.save_cards(CARD_PAUSE);
        if self.prefs.rewind
            && self.netplay.session.is_none()
            && let Some(system) = &mut self.system
        {
            self.rewinder.frame(system);
        }
        let Some(system) = &mut self.system else {
            return length;
        };
        let text = system.take_tty();
        // Losing console output must not stop the emulator.
        let _ = std::io::stdout().write_all(&text);
        length
    }

    /// Whether the debugger drives the console, which is slower.
    fn debugging(&self) -> bool {
        // Stopping or changing one console would part it from the other.
        self.netplay.session.is_none()
            && (self.gdb.as_ref().is_some_and(gdb::Server::connected)
                || self.prefs.viewer
                    && (self.viewer.wants_debugger()
                        || !self.debugger.breakpoints().is_empty()
                        || self.debugger.stopped().is_some()))
    }

    /// Starts or stops the GDB server as the settings say, and serves it.
    fn serve_gdb(&mut self, ctx: &egui::Context) {
        if !self.prefs.gdb_server || self.netplay.session.is_some() {
            if self.gdb.take().is_some() {
                self.debugger.resume();
            }
            return;
        }
        if self.gdb.is_none() {
            match gdb::Server::start(gdb::PORT) {
                Ok(server) => self.gdb = Some(server),
                Err(error) => {
                    self.error = Some(format!("GDB server: {error}"));
                    self.prefs.gdb_server = false;
                    self.save_prefs();
                    return;
                }
            }
        }
        if let Some(server) = &mut self.gdb
            && let Some(news) = server.poll(self.system.as_mut(), &mut self.debugger)
        {
            self.log(news);
            self.notify(news);
        }
        ctx.request_repaint_after(Duration::from_millis(20));
    }

    /// Goes back through the moments while F7 or its button is held.
    fn rewinding(&mut self, ctx: &egui::Context) -> bool {
        let held = self.rewinder.button_held || ctx.input(|input| input.key_down(egui::Key::F7));
        let Some(system) = &mut self.system else {
            return false;
        };
        if !(held && self.prefs.rewind) || self.netplay.session.is_some() {
            return false;
        }
        if self.rewinder.back(system) {
            // The calls seen belong to the console as it was.
            let paused = self.debugger.stopped().is_some();
            self.debugger.reset();
            if paused {
                self.debugger.pause();
            }
            for port in 0..bindings::PORTS {
                self.input.rumble(port, [0; 2]);
            }
        }
        // Silence while going back is not the console falling behind.
        if let Some(audio) = &self.audio {
            audio.take_dry();
        }
        self.next_frame = Instant::now();
        self.update_texture(ctx);
        ctx.request_repaint_after(Duration::from_millis(20));
        true
    }

    fn sound_low(&self) -> bool {
        self.audio.as_ref().is_some_and(Audio::low)
    }

    /// Logs when the console falls behind or the sound breaks up.
    fn watch_speed(&mut self, start: Instant, length: Duration) {
        if self.system.is_none() {
            return;
        }
        let dry = self.audio.as_ref().map_or(0, Audio::take_dry);
        for line in self.meter.frame(start, length, start.elapsed(), dry) {
            self.log(&format!("{line} (disc: {})", self.disc_name()));
        }
    }

    /// A console that was just booted or loaded draws as the console does.
    fn set_resolution(&mut self) {
        if let Some(system) = &mut self.system {
            let twice = self.prefs.upscale && !self.prefs.graphics_card;
            let scale = if twice { 2 } else { 1 };
            system.bus.gpu.set_upscale(scale);
        }
    }

    /// Lets the graphics card draw the picture, if that is chosen.
    fn update_card(&mut self) {
        self.card_picture = None;
        let Some(system) = &mut self.system else {
            return;
        };
        let gpu = &mut system.bus.gpu;
        let graphics = self.graphics.as_ref();
        let Some(graphics) = graphics.filter(|_| self.prefs.graphics_card) else {
            gpu.set_recording(false);
            self.card = None;
            return;
        };
        let scale = u32::from(self.prefs.card_scale);
        if self.card.as_ref().is_none_or(|card| card.scale() != scale) {
            self.card = Some(card::Card::new(graphics, scale, gpu));
        }
        if let Some(card) = &mut self.card {
            self.card_picture = card.update(gpu, self.prefs.sharp);
        }
    }

    fn update_texture(&mut self, ctx: &egui::Context) {
        self.set_resolution();
        self.update_card();
        if self.card_picture.is_some() {
            return;
        }
        let Some(system) = &self.system else {
            return;
        };
        let frame = system.bus.gpu.upscaled_frame();
        let image =
            egui::ColorImage::from_rgba_unmultiplied([frame.width, frame.height], &frame.rgba);
        let options = if self.prefs.sharp {
            egui::TextureOptions::NEAREST
        } else {
            egui::TextureOptions::LINEAR
        };
        match &mut self.texture {
            Some(texture) => texture.set(image, options),
            None => self.texture = Some(ctx.load_texture("screen", image, options)),
        }
    }

    fn about(&self) -> settings::About {
        let data = self.library.data.as_ref();
        settings::About {
            folder: data.map(|data| data.root().display().to_string()),
            bios_files: data
                .and_then(|data| data.bios_names().ok())
                .unwrap_or_default(),
            bios: data.and_then(|data| data.setting("bios").ok().flatten()),
            updating: self.updater.busy(),
            netplay: self.netplay.session.as_ref().map(netplay::Session::status),
            netplay_members: self
                .netplay
                .session
                .as_ref()
                .map_or_else(Vec::new, netplay::Session::members),
            netplay_ended: self.netplay.ended.clone(),
            address: self.netplay.address,
            covers: self.covers.status.clone(),
            covers_busy: self.covers.busy(),
        }
    }

    fn settings_page(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let about = self.about();
        let cards = self.prefs.cards;
        let changes = self
            .settings
            .show(ui, &mut self.input, &mut self.prefs, &about);
        if changes.controls {
            self.save_controls();
        }
        if changes.prefs {
            self.save_prefs();
            if cards != self.prefs.cards {
                self.change_cards();
            }
        }
        if let (Some(bios), Some(data)) = (changes.bios, &self.library.data) {
            match data.set_setting("bios", bios.as_deref().unwrap_or("")) {
                Ok(()) => self.library = Library::scan(),
                Err(error) => self.notify(&format!("Cannot save the settings: {error}")),
            }
        }
        if let Some((id, seat)) = changes.netplay_seat
            && let Some(session) = &mut self.netplay.session
        {
            session.set_seat(id, seat);
        }
        if let Some(request) = changes.netplay {
            self.netplay_request(request);
        }
        for (asked, action) in [
            (changes.open_folder, Action::OpenFolder),
            (changes.rescan, Action::Rescan),
            (changes.check_update, Action::CheckUpdate),
            (changes.covers, Action::DownloadCovers),
        ] {
            if asked {
                actions.push(action);
            }
        }
    }

    fn save_prefs(&mut self) {
        let Some(data) = &self.library.data else {
            return;
        };
        if let Err(error) = self.prefs.save(data) {
            self.notify(&format!("Cannot save the settings: {error}"));
        }
    }

    /// Puts the memory cards in or takes them out of a running console.
    fn change_cards(&mut self) {
        if self.netplay.session.is_some() {
            return;
        }
        let (Some(system), Some(data)) = (&mut self.system, &self.library.data) else {
            return;
        };
        for (slot, port) in system.bus.sio.cards.iter_mut().enumerate() {
            match (self.prefs.cards[slot], port.is_some()) {
                (true, false) => match data.load_card(slot) {
                    Ok(card) => *port = Some(card),
                    Err(error) => self.error = Some(format!("Memory card {}: {error}", slot + 1)),
                },
                // Saved when the page was opened.
                (false, true) => *port = None,
                _ => {}
            }
        }
    }

    fn manage_cards(&mut self, ctx: &egui::Context) {
        let Some(data) = &self.library.data else {
            return;
        };
        let open = self.memory.show(ctx, data);
        if self.memory.pending() {
            // What the game has written goes to disk first, or the change
            // would be made on an old card.
            self.save_cards(Duration::ZERO);
            if self.unsaved_cards.iter().any(Option::is_some) {
                self.memory.refuse();
            } else if let Some(data) = &self.library.data {
                let written = self.memory.apply(data);
                self.read_cards_again(written);
            }
            ctx.request_repaint();
        }
        if !open {
            self.prefs.memory_manager = false;
            self.save_prefs();
            ctx.request_repaint();
        }
    }

    /// Puts changed cards back into a running console, which sees them as
    /// newly inserted.
    fn read_cards_again(&mut self, slots: [bool; 2]) {
        if self.netplay.session.is_some() {
            return;
        }
        let (Some(system), Some(data)) = (&mut self.system, &self.library.data) else {
            return;
        };
        for (slot, port) in system.bus.sio.cards.iter_mut().enumerate() {
            if slots[slot] && port.is_some() {
                match data.load_card(slot) {
                    Ok(card) => *port = Some(card),
                    Err(error) => self.error = Some(format!("Memory card {}: {error}", slot + 1)),
                }
            }
        }
    }

    fn header(&self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        ui.horizontal(|ui| {
            view::logo(ui, 40.0);
            ui.add_space(4.0);
            ui.label(egui::RichText::new("BorrowDisc").font(theme::heading(26.0)));
            ui.label(
                egui::RichText::new(update::CURRENT)
                    .size(13.0)
                    .color(theme::MUTED),
            );
            ui.add_space(20.0);
            for (name, page) in [
                ("Play", Page::Play),
                ("Games", Page::Games),
                ("Settings", Page::Settings),
            ] {
                let button = egui::Button::new(egui::RichText::new(name).size(17.0))
                    .selected(self.shown == page)
                    .min_size(egui::vec2(110.0, 38.0));
                if ui.add(button).clicked() {
                    actions.push(Action::Show(page));
                }
            }
            // Not a page: it opens a window of its own.
            ui.add_space(20.0);
            let button = egui::Button::new(egui::RichText::new("Memory cards").size(17.0))
                .selected(self.prefs.memory_manager)
                .min_size(egui::vec2(150.0, 38.0));
            if ui.add(button).clicked() {
                actions.push(Action::ToggleMemoryCards);
            }
        });
    }

    /// The buttons of the running console, under the screen.
    fn toolbar(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        // A button moves to the next row instead of breaking its label.
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        let mut add = |ui: &mut egui::Ui, label: &str, enabled: bool, action: Action| {
            if view::tool_button(ui, label, enabled) {
                actions.push(action);
            }
        };
        let bios = matches!(self.library.bios, Some(Ok(_)));
        add(ui, "Boot BIOS", bios, Action::Boot);
        add(ui, "Start over", true, Action::StartOver);
        add(ui, "Rescan", true, Action::Rescan);
        let mut rewind_held = false;
        if let Some(system) = &self.system {
            if self.prefs.rewind {
                rewind_held = view::hold_button(ui, "Rewind (F7)");
            }
            add(ui, "Save (F5)", true, Action::SaveState);
            add(ui, "Load (F8)", true, Action::LoadState);
            add(ui, "Screenshot (F12)", true, Action::Screenshot);
            // The Analog button of the controller, and its light.
            let sio = &system.bus.sio;
            let label = if sio.analog(0) {
                "Analog: on"
            } else {
                "Analog: off"
            };
            add(ui, label, true, Action::ToggleAnalog(0));
            if self.input.gamepad_name(1).is_some() {
                let label = if sio.analog(1) {
                    "Analog 2: on"
                } else {
                    "Analog 2: off"
                };
                add(ui, label, true, Action::ToggleAnalog(1));
            }
        }
        // In theater mode the way out is the Back button.
        if !self.theater {
            add(ui, "Theater (T)", true, Action::ToggleTheater);
        }
        add(ui, "Full screen", true, Action::ToggleFullscreen);
        self.rewinder.button_held = rewind_held;
    }

    /// The line under the header about new versions.
    fn update_notice(&self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let text = match &self.updater.state {
            update::State::Idle => return,
            update::State::Checking { asked: false, .. } => return,
            update::State::Checking { .. } => "Checking for updates…".to_owned(),
            update::State::Message(message) => message.clone(),
            update::State::Available(version) => format!("Version {version} is available."),
            update::State::Downloading(_) => "Downloading the new version…".to_owned(),
        };
        ui.add_space(8.0);
        egui::Frame::NONE
            .fill(theme::CARD)
            .corner_radius(14)
            .inner_margin(egui::Margin::symmetric(14, 6))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(text).size(15.0));
                    if let update::State::Available(version) = &self.updater.state {
                        let button = view::button("Update", theme::ORANGE, theme::INK);
                        let hint =
                            "Downloads the new version, installs it and restarts BorrowDisc.";
                        if ui.add(button).on_hover_text(hint).clicked() {
                            actions.push(Action::Update(version.clone()));
                        }
                    }
                    // Work under way would be lost with the notice.
                    if !self.updater.busy() {
                        let close = view::button("Close", theme::HOVER, theme::INK);
                        if ui.add(close).clicked() {
                            actions.push(Action::CloseUpdateNotice);
                        }
                    }
                });
            });
    }

    fn screen(&mut self, ui: &mut egui::Ui, rect: egui::Rect, actions: &mut Vec<Action>) {
        view::screen_back(ui, rect);
        let missing_bios = self
            .library
            .bios
            .as_ref()
            .and_then(|bios| bios.as_ref().err());
        let notice = self
            .notice
            .as_ref()
            .filter(|(_, since)| since.elapsed() < NOTICE_TIME)
            .map(|(text, _)| text);
        let message = notice.or(self.error.as_ref()).or(missing_bios).cloned();
        // The panels stay above the message.
        let mut panel = rect;
        if message.is_some() {
            panel.max.y -= 34.0;
        }
        match self.deck.phase {
            Phase::Idle => view::on_screen(ui, rect, view::empty_screen),
            Phase::Codes => view::on_screen(ui, panel, |ui| {
                // Scrolls in a short window.
                egui::ScrollArea::vertical().show(ui, |ui| {
                    if view::codes_panel(ui, &mut self.codes) {
                        actions.push(Action::CodesChosen);
                    }
                });
            }),
            Phase::Swap => view::on_screen(ui, panel, |ui| {
                view::swap_panel(ui, &self.deck, &self.codes);
            }),
            Phase::Game => self.game(ui, rect),
        }
        if let Some(message) = message {
            let builder = egui::UiBuilder::new()
                .max_rect(rect.shrink(28.0))
                .layout(egui::Layout::bottom_up(egui::Align::Min));
            ui.new_child(builder).colored_label(theme::ORANGE, message);
        }
    }

    /// The picture of the running console inside the screen panel.
    fn game(&self, ui: &mut egui::Ui, rect: egui::Rect) {
        let drawn = self.texture.as_ref().map(egui::TextureHandle::id);
        let card = self.card_picture.map(|(id, _)| id);
        if let Some(id) = card.or(drawn) {
            // The picture fills a 4:3 screen whatever its resolution, unless
            // it is to be stretched.
            let room = rect.shrink(16.0);
            let width = room.width().min(room.height() * 4.0 / 3.0);
            let size = if self.prefs.stretch {
                room.size()
            } else {
                egui::vec2(width, width * 3.0 / 4.0)
            };
            let picture = egui::Rect::from_center_size(room.center(), size);
            egui::Image::new((id, picture.size())).paint_at(ui, picture);
        }
        let sample = self
            .deck
            .running
            .as_ref()
            .is_some_and(|disc| disc.file.is_none());
        let notes = [
            self.deck.lid_open.then_some("Lid open."),
            sample.then_some("Sample disc: the console sees an empty tray."),
        ];
        let mut top = rect.left_top() + egui::vec2(24.0, 22.0);
        for note in notes.into_iter().flatten() {
            let font = theme::text(15.0);
            let galley = ui
                .painter()
                .layout_no_wrap(note.to_owned(), font, theme::ON_SCREEN);
            let back = egui::Rect::from_min_size(top, galley.size() + egui::vec2(32.0, 20.0));
            ui.painter()
                .rect_filled(back, egui::CornerRadius::same(10), theme::SCREEN);
            ui.painter()
                .galley(top + egui::vec2(16.0, 10.0), galley, theme::ON_SCREEN);
            top.y += back.height() + 8.0;
        }
    }

    fn deck_column(&self, ui: &mut egui::Ui, rect: egui::Rect, actions: &mut Vec<Action>) {
        view::card(ui, rect);
        let builder = egui::UiBuilder::new()
            .max_rect(rect.shrink(20.0))
            .layout(egui::Layout::top_down(egui::Align::Center));
        let ui = &mut ui.new_child(builder);
        ui.spacing_mut().item_spacing.y = 8.0;

        // Room under the console for the caption and the button.
        let discs = self.deck.disc.as_ref().map_or(0, |disc| disc.set.len());
        let below: f32 = if discs > 1 { 156.0 } else { 112.0 };
        let room = ui.available_size() - egui::vec2(4.0, below);
        let fit = room / view::CONSOLE;
        let scale = fit.x.min(fit.y).clamp(0.3, 1.2);
        let spare = (ui.available_height() - view::CONSOLE.y * scale - below).max(0.0);
        ui.add_space(spare / 2.0);
        if view::console(ui, &self.deck, scale) {
            actions.push(Action::ToggleLid);
        }
        ui.add_space(spare / 2.0 + 8.0);
        let text = match &self.deck.disc {
            Some(disc) => format!("{} in the deck", disc.name),
            None => "The deck is empty".to_owned(),
        };
        ui.label(egui::RichText::new(text).size(15.0).color(theme::MUTED));
        // The other discs of a multi-disc game, taken from the same case.
        if let Some(disc) = self.deck.disc.as_ref().filter(|_| discs > 1) {
            ui.horizontal(|ui| {
                let width = 76.0 * discs as f32;
                ui.add_space((ui.available_width() - width).max(0.0) / 2.0);
                for number in 0..discs {
                    let inside = disc.file.as_ref() == disc.set.get(number);
                    let label = format!("Disc {}", number + 1);
                    if ui.selectable_label(inside, label).clicked() && !inside {
                        actions.push(Action::Insert(disc.other(number)));
                    }
                }
            });
        }
        ui.add_space(6.0);
        let label = if self.deck.lid_open {
            "Close lid"
        } else {
            "Open lid"
        };
        let button = view::button(label, theme::INK, egui::Color32::WHITE)
            .min_size(egui::vec2(ui.available_width(), 52.0));
        if ui.add(button).on_hover_text("Hotkey: L").clicked() {
            actions.push(Action::ToggleLid);
        }
    }

    /// Only the television, with the way back under its left corner.
    fn theater_page(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        const BELOW: f32 = 48.0;
        let height = (ui.available_height() - BELOW).max(300.0);
        let size = egui::vec2(ui.available_width(), height);
        let (screen, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        self.screen(ui, screen, actions);
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let button = view::button("← Back", theme::INK, egui::Color32::WHITE)
                .min_size(egui::vec2(120.0, 40.0));
            if ui.add(button).on_hover_text("Hotkey: T or Esc").clicked() {
                actions.push(Action::ToggleTheater);
            }
            ui.add_space(12.0);
            self.toolbar(ui, actions);
        });
    }

    /// Everything fits the window; only a very small one scrolls.
    fn page(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        const GAP: f32 = 16.0;
        let shelf = view::shelf_height(ui.available_height());
        ui.spacing_mut().item_spacing.y = 0.0;
        self.header(ui, actions);
        self.update_notice(ui, actions);
        ui.add_space(GAP);
        match self.shown {
            Page::Play => {}
            Page::Games => return self.games_page(ui, actions),
            Page::Settings => return self.settings_page(ui, actions),
        }
        if self.theater {
            self.theater_page(ui, actions);
            return;
        }
        view::step_bar(ui, self.deck.step());
        ui.add_space(GAP);

        let height = (ui.available_height() - shelf - GAP).max(300.0);
        let size = egui::vec2(ui.available_width(), height);
        let (row, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        let deck_width = (row.width() * 0.31).clamp(340.0, 480.0);
        let mut screen = row;
        screen.set_right(row.right() - deck_width - GAP);
        // A narrow window needs a second row of buttons.
        let bar_height = if screen.width() < 1160.0 { 80.0 } else { 44.0 };
        let bar = egui::Rect::from_min_max(
            egui::pos2(screen.left(), screen.bottom() - bar_height + 6.0),
            screen.right_bottom(),
        );
        screen.set_bottom(screen.bottom() - bar_height);
        let mut deck = row;
        deck.set_left(row.right() - deck_width);
        self.screen(ui, screen, actions);
        // In the corner of the television, as on a video player.
        let corner = screen.right_bottom() - egui::vec2(22.0, 22.0);
        let place = egui::Rect::from_min_max(corner - egui::vec2(44.0, 34.0), corner);
        if view::theater_button(ui, place) {
            actions.push(Action::ToggleTheater);
        }
        let builder = egui::UiBuilder::new()
            .max_rect(bar)
            .layout(egui::Layout::left_to_right(egui::Align::Min).with_main_wrap(true));
        self.toolbar(&mut ui.new_child(builder), actions);
        self.deck_column(ui, deck, actions);

        ui.add_space(GAP);
        let samples = self.library.games.is_empty();
        let hint = if samples {
            "Sample discs. Put your own .cue, .chd, .bin or .iso files in the games folder."
        } else {
            ""
        };
        let discs: Vec<Disc> = if samples {
            view::SAMPLES.map(Disc::from_file_name).to_vec()
        } else {
            self.library
                .games
                .iter()
                .map(|file| self.library.disc(file))
                .collect()
        };
        // The sample discs have drawings of their own.
        let art = self.library.data.as_ref().map(DataDir::covers_dir);
        let art = art.filter(|_| !samples);
        let ctx = ui.ctx().clone();
        let covers = &mut self.covers;
        let mut cover = |disc: &Disc| covers.get(&ctx, art.as_deref()?, &disc.name);
        let in_deck = self.deck.disc.as_ref();
        if let Some(disc) = view::shelf(ui, &discs, in_deck, hint, shelf, &mut cover) {
            actions.push(Action::Insert(disc));
        }
    }
}

impl eframe::App for App {
    fn on_exit(&mut self) {
        self.save_cards(Duration::ZERO);
    }

    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        for line in self.input.take_news() {
            self.log(&line);
        }
        if self.updater.poll() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if self.updater.busy() {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
        self.serve_gdb(ctx);
        self.netplay_poll(ctx);
        if self.covers.poll() {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
        // With its window closed, nobody could let a stopped console go on.
        if !self.debugging() {
            self.debugger.resume();
        }
        if !self.prefs.rewind {
            self.rewinder.clear();
        }
        if !self.emulating() {
            return;
        }
        if self.netplay_running() {
            self.netplay_frames(ctx);
            return;
        }
        if self.rewinding(ctx) {
            return;
        }
        if self.debugger.stopped().is_some() {
            self.next_frame = Instant::now();
            self.update_texture(ctx);
            ctx.request_repaint_after(Duration::from_millis(50));
            return;
        }
        let now = Instant::now();
        if now >= self.next_frame || self.sound_low() {
            let states = self.input.read(ctx);
            if let Some(system) = &mut self.system {
                let sio = &mut system.bus.sio;
                // May have been changed in the settings while running.
                for (port, &tap) in self.prefs.multitap.iter().enumerate() {
                    sio.set_multitap(port, tap);
                }
                for (port, state) in states.iter().enumerate() {
                    sio.set_pad(port, state.as_ref().map(|state| state.buttons));
                    if let Some(state) = state {
                        sio.set_sticks(port, state.sticks);
                        if state.analog {
                            sio.toggle_analog(port);
                        }
                    }
                }
            }
            // The screen does not keep the console's time, so a late console
            // runs several frames before the next picture.
            for _ in 0..CATCH_UP {
                let start = Instant::now();
                let length = self.emulate_frame();
                self.watch_speed(start, length);
                let done = Instant::now();
                // Time that cannot be made up is dropped, and frames run for
                // the sound's sake do not put off the ones after them.
                let earliest = now.checked_sub(length).unwrap_or(now);
                self.next_frame = (self.next_frame + length).clamp(earliest, done + length);
                if self.debugger.stopped().is_some() {
                    self.notify("Paused by the debugger.");
                    break;
                }
                if done < self.next_frame && !self.sound_low() {
                    break;
                }
            }
            if let Some(system) = &self.system {
                for port in 0..bindings::PORTS {
                    self.input.rumble(port, system.bus.sio.motors(port));
                }
            }
            self.update_texture(ctx);
        }
        ctx.request_repaint_after(self.next_frame.saturating_duration_since(Instant::now()));
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        if let Some(setup) = &mut self.setup {
            if setup.show(ui) {
                self.setup = None;
                self.library = Library::scan();
                self.load_choices();
                ui.ctx().request_repaint();
            }
            return;
        }
        // The keyboard is the controller: no button may keep the focus, or
        // Enter and the arrows would press it.
        let typing =
            self.shown == Page::Settings && self.settings.category == settings::Category::Netplay;
        if !typing && (self.emulating() || self.shown == Page::Settings) {
            ui.memory_mut(|memory| {
                if let Some(focused) = memory.focused() {
                    memory.surrender_focus(focused);
                }
            });
        }
        let mut actions = Vec::new();
        // L opens and closes the lid.
        let hotkeys = self.shown == Page::Play;
        // Esc leaves another page, unless a key is being waited for.
        if !hotkeys
            && self.input.capture.is_none()
            && ui.input(|input| input.key_pressed(egui::Key::Escape))
        {
            actions.push(Action::Show(Page::Play));
        }
        if hotkeys && ui.input(|input| input.key_pressed(egui::Key::L)) {
            actions.push(Action::ToggleLid);
        }
        let fullscreen = ui.input(|input| input.viewport().fullscreen.unwrap_or(false));
        if fullscreen && hotkeys && ui.input(|input| input.key_pressed(egui::Key::Escape)) {
            actions.push(Action::ToggleFullscreen);
        }
        if !fullscreen
            && self.theater
            && hotkeys
            && ui.input(|input| input.key_pressed(egui::Key::Escape))
        {
            actions.push(Action::ToggleTheater);
        }
        for (key, action) in [
            (egui::Key::T, Action::ToggleTheater),
            (egui::Key::F11, Action::ToggleFullscreen),
            (egui::Key::F5, Action::SaveState),
            (egui::Key::F8, Action::LoadState),
            (egui::Key::F12, Action::Screenshot),
        ] {
            if hotkeys && ui.input(|input| input.key_pressed(key)) {
                actions.push(action);
            }
        }
        // Full screen shows nothing but the television.
        if fullscreen && self.shown == Page::Play {
            let frame = egui::Frame::NONE.fill(theme::SCREEN);
            egui::CentralPanel::default().frame(frame).show(ui, |ui| {
                // The frame of the panel falls outside the window.
                let rect = ui.max_rect().expand(10.0);
                self.screen(ui, rect, &mut actions);
            });
        } else {
            let frame = egui::Frame::NONE.fill(theme::PAGE).inner_margin(24);
            egui::CentralPanel::default().frame(frame).show(ui, |ui| {
                ui.visuals_mut().override_text_color = Some(theme::INK);
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(ui, |ui| self.page(ui, &mut actions));
            });
        }

        if !actions.is_empty() {
            for action in actions {
                self.apply(action);
            }
            ui.ctx().request_repaint();
        }
        if self.prefs.cheat_scanner {
            let data = self.library.data.as_ref();
            if !self.scanner.show(ui.ctx(), self.system.as_ref(), data) {
                self.prefs.cheat_scanner = false;
                if let Some(data) = data
                    && let Err(error) = self.prefs.save(data)
                {
                    self.error = Some(format!("Settings: {error}"));
                }
                ui.ctx().request_repaint();
            }
        }
        if self.prefs.memory_manager {
            self.manage_cards(ui.ctx());
        }
        if let Some(system) = &mut self.system {
            system.set_tracing(self.prefs.viewer && self.viewer.wants_commands());
        }
        if self.prefs.viewer
            && !self.viewer.show(
                ui.ctx(),
                // Nothing may be changed in a console that has a twin.
                self.system
                    .as_mut()
                    .filter(|_| self.netplay.session.is_none()),
                &mut self.debugger,
            )
        {
            self.prefs.viewer = false;
            self.save_prefs();
            ui.ctx().request_repaint();
        }
        if self.error != self.logged_error {
            if let Some(error) = &self.error {
                self.log(&format!("error: {error}"));
            }
            self.logged_error = self.error.clone();
        }
        if std::mem::take(&mut self.toggle_fullscreen) {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fullscreen));
        }
    }
}

fn main() -> ExitCode {
    if let Some(data) = DataDir::default_location() {
        journal::log_panics(data.root().to_owned());
    }
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1280.0, 860.0])
        .with_min_inner_size([960.0, 640.0])
        .with_maximized(true)
        // Matches the .desktop file, so Linux shows the right icon.
        .with_app_id("borrowdisc");
    let icon = include_bytes!("../../../assets/icon-256.png");
    if let Ok(icon) = eframe::icon_data::from_png_bytes(icon) {
        viewport = viewport.with_icon(icon);
    }
    update::clean_up();
    let mut app = App::new();
    viewport = viewport.with_fullscreen(app.prefs.start_full_screen);
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    match eframe::run_native(
        "BorrowDisc",
        options,
        Box::new(|context| {
            theme::apply(&context.egui_ctx);
            app.graphics = context.wgpu_render_state.clone();
            Ok(Box::new(app))
        }),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("cannot open the window: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_bios_starts_and_waits_for_a_disc() {
        let mut system = boot(&Bios::BuiltIn).unwrap();
        let mut said = Vec::new();
        for _ in 0..120 {
            system.run_frame();
            said.extend(system.take_tty());
            system.bus.spu.take_samples();
        }
        let said = String::from_utf8_lossy(&said);
        assert!(said.contains("BorrowBios "), "{said}");
        assert!(said.contains("No disc that can be started."), "{said}");
    }
}
