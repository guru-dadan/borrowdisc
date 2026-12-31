//! Netplay in the window: starting and ending a session, and running the
//! console in step with the others'.

use std::collections::HashMap;
use std::net::IpAddr;
use std::time::{Duration, Instant};

use borrowdisc_core::cdrom::DriveState;
use borrowdisc_core::disc::Disc as Image;
use borrowdisc_core::sio::MemCard;
use borrowdisc_core::system::System;
use borrowdisc_data::{DataDir, open_disc};
use eframe::egui;

use crate::audio::Audio;
use crate::deck::{Disc, Phase};
use crate::input::State;
use crate::netplay::{self, Event, Identity, Lid, Session, Start};
use crate::{Action, App, BUILT_IN, Bios, CATCH_UP, Page, bindings, boot};

/// How often to look for the others while waiting for them.
const WAIT: Duration = Duration::from_millis(2);
/// A console with more frames than this waiting to be run is behind. Those
/// left waiting come out of the time the others' input has to travel.
const BEHIND: usize = 1;

/// What a guest's deck shows for a disc that is not its own.
fn host_disc_label() -> Disc {
    Disc::from_file_name("Host's disc")
}

#[derive(Default)]
pub struct Netplay {
    pub session: Option<Session>,
    /// The console and its memory cards are the host's, and are not saved
    /// here.
    pub borrowed: bool,
    /// The Analog button on the screen was clicked.
    pub analog: bool,
    /// Why the last session ended.
    pub ended: Option<String>,
    pub address: Option<IpAddr>,
    /// What was in the guest's deck before the session.
    own_disc: Option<Option<Disc>>,
    /// The host: the files of the discs the lid has been closed on.
    files: HashMap<u64, String>,
}

/// What the user asks for on the Netplay page.
pub enum Request {
    Host,
    Join,
    Leave,
}

impl App {
    pub fn netplay_running(&self) -> bool {
        self.netplay.session.as_ref().is_some_and(Session::running)
    }

    /// Whether this computer's lid moves the one of both consoles.
    pub fn netplay_hosting(&self) -> bool {
        self.netplay
            .session
            .as_ref()
            .is_some_and(|session| session.is_host() && session.running())
    }

    /// Whether an action would take one console away from the other.
    pub fn netplay_forbids(&self, action: &Action) -> bool {
        let Some(session) = &self.netplay.session else {
            return false;
        };
        match action {
            Action::Boot | Action::StartOver | Action::LoadState => true,
            // The host's alone.
            Action::ToggleLid | Action::Insert(_) => !(session.is_host() && session.running()),
            // The guest's state slots are not for the host's game.
            Action::SaveState => !session.is_host(),
            _ => false,
        }
    }

    pub fn netplay_request(&mut self, request: Request) {
        if matches!(request, Request::Leave) {
            self.end_netplay("You left the netplay game.");
            return;
        }
        self.netplay.ended = None;
        match self.open_session(&request) {
            Ok(session) => {
                self.netplay.session = Some(session);
                self.netplay.address = netplay::local_address();
            }
            Err(message) => self.netplay.ended = Some(message),
        }
    }

    fn open_session(&self, request: &Request) -> Result<Session, String> {
        let identity = self.identity()?;
        match request {
            Request::Join => Ok(Session::join(&self.prefs.netplay_address, identity)),
            _ => {
                self.lid_must_be_closed()?;
                Session::host(netplay::PORT, identity)
                    .map_err(|error| format!("Cannot host: {error}"))
            }
        }
    }

    fn lid_must_be_closed(&self) -> Result<(), String> {
        match &self.system {
            Some(system) if system.bus.cdrom.state() == DriveState::Open => {
                Err("Close the lid first.".to_owned())
            }
            _ => Ok(()),
        }
    }

    fn identity(&self) -> Result<Identity, String> {
        let bios = match &self.library.bios {
            Some(Ok(bios)) => bios,
            Some(Err(message)) => return Err(message.clone()),
            None => return Err("There is no BIOS yet.".to_owned()),
        };
        // Ours may be sent to the others; a dump may not.
        let shared_bios = matches!(bios, Bios::BuiltIn).then_some(BUILT_IN);
        let bios = bios.image()?;
        let mut image = self.image()?;
        Ok(Identity {
            compat: netplay::COMPAT.to_owned(),
            bios: netplay::hash(&bios),
            disc: netplay::disc_identity(image.as_mut()),
            shared_bios,
        })
    }

    /// Looks after the session, whatever page is shown.
    pub fn netplay_poll(&mut self, ctx: &egui::Context) {
        if let Some(session) = &mut self.netplay.session {
            session.set_taps(self.prefs.multitap);
        }
        while let Some(event) = self.netplay.session.as_mut().and_then(Session::poll) {
            self.netplay_event(event);
        }
        if (self.netplay.session.as_ref()).is_some_and(Session::guest_waiting)
            && let Err(message) = self.send_game()
        {
            self.end_netplay(&message);
        }
        if self.netplay.session.is_some() {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }

    fn netplay_event(&mut self, event: Event) {
        match event {
            // The game is sent once the lid allows.
            Event::Joined => {}
            Event::Left(reason) => self.notify(&reason),
            Event::Begin(start) => {
                if let Err(message) = self.receive_game(&start) {
                    self.end_netplay(&message);
                }
            }
            Event::Receiving => self.notify("Receiving the disc."),
            Event::Ended(reason) => self.end_netplay(&reason),
        }
    }

    fn netplay_began(&mut self) {
        self.apply(Action::Show(Page::Play));
        self.next_frame = Instant::now();
        self.notify("Netplay started.");
    }

    /// Gives the image of a disc, on the thread that sends it.
    fn disc_sender(
        &self,
        file: Option<String>,
    ) -> impl Fn() -> Result<Image, String> + Send + Sync + 'static {
        let games = self.library.data.as_ref().map(DataDir::games_dir);
        let path = file.zip(games).map(|(file, games)| games.join(file));
        move || open_disc(path.as_ref().ok_or("There is no disc to send.")?)
    }

    /// The host: switches the console on if need be, and sends it to those
    /// who wait.
    fn send_game(&mut self) -> Result<(), String> {
        if self.system.is_none() {
            let effect = self.deck.power_on();
            self.follow(effect);
        }
        // Not while the lid is open here: the guest is sent it closed.
        if self.deck.lid_open || self.lid_must_be_closed().is_err() {
            return Ok(());
        }
        self.save_cards(Duration::ZERO);
        let system = self
            .system
            .as_ref()
            .ok_or("The console could not be switched on.")?;
        let start = Start {
            delay: self.prefs.netplay_delay,
            state: system.save_state(),
            cards: std::array::from_fn(|slot| {
                let card = system.bus.sio.cards[slot].as_ref();
                card.map(|card| card.image().to_vec())
            }),
        };
        let file = self.deck.disc.as_ref().and_then(|disc| disc.file.clone());
        let open = self.disc_sender(file);
        let mut first = false;
        if let Some(session) = &mut self.netplay.session {
            first = !session.running();
            session.start(&start, open);
        }
        // Loaded here too, so that all go on from exactly the same.
        self.load_game(&start)?;
        if first {
            self.netplay_began();
        } else {
            // Someone joined, or has the new disc now.
            self.notify("A player is in step with you.");
        }
        Ok(())
    }

    /// The guest: a console of its own, made into the host's. Sent again
    /// whenever another player joins.
    fn receive_game(&mut self, start: &Start) -> Result<(), String> {
        let first = !self.netplay.borrowed;
        if first {
            let bios = match &self.library.bios {
                Some(Ok(bios)) => bios.clone(),
                _ => return Err("There is no BIOS.".to_owned()),
            };
            // What the guest's own game saved goes to disk first.
            self.power_off();
            self.netplay.borrowed = true;
            let host_bios = self.netplay.session.as_ref().and_then(Session::host_bios);
            self.system = Some(match host_bios {
                Some(image) => System::with_bios(image)
                    .map_err(|error| format!("Cannot use the host's BIOS: {error:?}"))?,
                None => boot(&bios)?,
            });
            self.debugger.reset();
            // The console also runs without sound.
            match Audio::open() {
                Ok(audio) => self.audio = Some(audio),
                Err(message) => self.error = Some(format!("No sound: {message}")),
            }
        }
        self.load_game(start)?;
        if first {
            self.netplay_began();
        }
        Ok(())
    }

    fn load_game(&mut self, start: &Start) -> Result<(), String> {
        if (self.netplay.session.as_ref()).is_some_and(|session| !session.is_host()) {
            // Put back when the session ends.
            let own = self.netplay.own_disc.get_or_insert(self.deck.disc.clone());
            self.deck.disc = own.clone();
        }
        let image = match self.netplay.session.as_ref().and_then(Session::host_disc) {
            Some(image) => {
                self.deck.disc = image.as_ref().map(|_| host_disc_label());
                image
            }
            None => self.image()?,
        };
        let system = self.system.as_mut().ok_or("The console is off.")?;
        system
            .load_state(&start.state)
            .map_err(|error| error.to_string())?;
        for (port, card) in system.bus.sio.cards.iter_mut().zip(&start.cards) {
            *port = card.as_deref().and_then(MemCard::from_image);
        }
        system.bus.cdrom.attach(image);
        self.deck.lid_open = false;
        self.deck.phase = Phase::Game;
        self.deck.running = self.deck.disc.clone();
        self.rewinder.clear();
        Ok(())
    }

    /// The host closed its lid: the other consoles close with this one, on a
    /// later frame.
    pub fn netplay_close_lid(&mut self) {
        let mut image = match self.image() {
            Ok(image) => image,
            Err(message) => {
                self.error = Some(message);
                None
            }
        };
        let disc = netplay::disc_identity(image.as_mut());
        let file = self.deck.disc.as_ref().and_then(|disc| disc.file.clone());
        if let Some(file) = &file
            && disc != 0
        {
            self.netplay.files.insert(disc, file.clone());
        }
        let open = self.disc_sender(file);
        if let Some(session) = &mut self.netplay.session {
            session.close_lid(disc, open);
        }
    }

    /// The disc to close the lid on, on whichever side this is.
    fn netplay_image(&self, disc: u64) -> Result<Option<Image>, String> {
        let (Some(session), Some(data)) = (&self.netplay.session, &self.library.data) else {
            return Ok(None);
        };
        if disc == 0 {
            return Ok(None);
        }
        let file = if session.is_host() {
            self.netplay.files.get(&disc).cloned()
        } else if let Some(image) = session.disc(disc) {
            return Ok(Some(image));
        } else {
            // The guest has this one itself.
            let own = self.netplay.own_disc.as_ref().and_then(Option::as_ref);
            own.filter(|_| disc == session.own_disc())
                .and_then(|disc| disc.file.clone())
        };
        let file = file.ok_or("The disc for the lid is missing.")?;
        open_disc(&data.games_dir().join(file)).map(Some)
    }

    /// Does to this console what the host did to the lid.
    fn netplay_lid(&mut self, lid: Lid) {
        let image = match lid {
            Lid::Open => None,
            Lid::Close(disc) => match self.netplay_image(disc) {
                Ok(image) => image,
                Err(message) => return self.end_netplay(&message),
            },
        };
        let guest = self.netplay.session.as_ref().is_some_and(|s| !s.is_host());
        // The host's deck moved when it was clicked.
        if guest {
            self.deck.lid_open = lid == Lid::Open;
            if lid != Lid::Open {
                self.deck.disc = image.as_ref().map(|_| host_disc_label());
                self.deck.running = self.deck.disc.clone();
            }
        }
        let Some(system) = &mut self.system else {
            return;
        };
        match lid {
            Lid::Open => system.bus.cdrom.open_lid(),
            Lid::Close(_) => {
                system.bus.cdrom.set_disc(image);
                system.bus.cdrom.close_lid();
            }
        }
    }

    pub fn end_netplay(&mut self, reason: &str) {
        if self.netplay.session.is_none() {
            return;
        }
        // The guest's console is the host's, and goes with the session.
        if self.netplay.borrowed {
            self.power_off();
            self.deck.lid_open = true;
            self.deck.phase = Phase::Idle;
            self.deck.running = None;
            if let Some(own) = self.netplay.own_disc.take() {
                self.deck.disc = own;
            }
        } else {
            self.save_cards(Duration::ZERO);
        }
        self.netplay.files.clear();
        self.netplay.own_disc = None;
        self.netplay.session = None;
        self.netplay.borrowed = false;
        self.netplay.ended = Some(reason.to_owned());
        self.next_frame = Instant::now();
        self.notify(reason);
    }

    /// The frames that are due, as far as the others' input allows.
    pub fn netplay_frames(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        let behind = |netplay: &Netplay| {
            (netplay.session.as_ref()).is_some_and(|session| session.backlog() > BEHIND)
        };
        if now < self.next_frame && !self.sound_low() && !behind(&self.netplay) {
            ctx.request_repaint_after(self.next_frame.saturating_duration_since(now));
            return;
        }
        // Keys typed on another page are not for the game.
        let mut local = match self.shown {
            Page::Play => self.input.read(ctx)[0].unwrap_or_default(),
            _ => State::default(),
        };
        local.analog |= std::mem::take(&mut self.netplay.analog);
        let mut ran = false;
        let mut waiting = false;
        for _ in 0..CATCH_UP {
            let turn = self.netplay.session.as_mut().and_then(|s| s.turn(local));
            local.analog = false;
            let Some(turn) = turn else {
                waiting = true;
                break;
            };
            if let Some(lid) = turn.lid {
                self.netplay_lid(lid);
            }
            let Some(system) = &mut self.system else {
                break;
            };
            netplay::apply(system, &turn);
            let start = Instant::now();
            let length = self.emulate_frame();
            self.watch_speed(start, length);
            ran = true;
            if let (Some(session), Some(system)) = (&mut self.netplay.session, &self.system) {
                session.ran(system);
            }
            let done = Instant::now();
            let earliest = now.checked_sub(length).unwrap_or(now);
            self.next_frame = (self.next_frame + length).clamp(earliest, done + length);
            if done < self.next_frame && !self.sound_low() && !behind(&self.netplay) {
                break;
            }
        }
        if ran {
            if let (Some(system), Some(session)) = (&self.system, &self.netplay.session) {
                let motors = session
                    .seat()
                    .map_or([0; 2], |seat| system.bus.sio.motors(seat));
                self.input.rumble(0, motors);
                for port in 1..bindings::PORTS {
                    self.input.rumble(port, [0; 2]);
                }
            }
            self.update_texture(ctx);
        }
        ctx.request_repaint_after(if waiting {
            WAIT
        } else {
            self.next_frame.saturating_duration_since(Instant::now())
        });
    }
}
