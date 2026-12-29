//! Netplay in the window: starting and ending a session, and running the
//! console in step with the other player's.

use std::net::IpAddr;
use std::time::{Duration, Instant};

use borrowdisc_core::cdrom::DriveState;
use borrowdisc_core::sio::MemCard;
use borrowdisc_data::open_disc;
use eframe::egui;

use crate::audio::Audio;
use crate::deck::{Disc, Phase};
use crate::input::State;
use crate::netplay::{self, Event, Identity, Session, Start};
use crate::{Action, App, CATCH_UP, Page, bindings, boot, update};

/// How often to look for the other player's input while waiting for it.
const WAIT: Duration = Duration::from_millis(2);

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
    /// What was in the guest's deck before the host's disc took its place.
    own_disc: Option<Option<Disc>>,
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

    /// Whether an action would take one console away from the other.
    pub fn netplay_forbids(&self, action: &Action) -> bool {
        let Some(session) = &self.netplay.session else {
            return false;
        };
        match action {
            Action::Boot
            | Action::StartOver
            | Action::ToggleLid
            | Action::Insert(_)
            | Action::LoadState => true,
            // The guest's state slots are not for the host's game.
            Action::SaveState => !session.host,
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
            Some(Ok(path)) => std::fs::read(path).map_err(|error| error.to_string())?,
            Some(Err(message)) => return Err(message.clone()),
            None => return Err("There is no BIOS yet.".to_owned()),
        };
        let mut image = self.image()?;
        Ok(Identity {
            version: update::CURRENT.to_owned(),
            bios: netplay::hash(&bios),
            disc: netplay::disc_identity(image.as_mut()),
        })
    }

    /// Looks after the session, whatever page is shown.
    pub fn netplay_poll(&mut self, ctx: &egui::Context) {
        while let Some(event) = self.netplay.session.as_mut().and_then(Session::poll) {
            self.netplay_event(event);
        }
        if self.netplay.session.is_some() {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }

    fn netplay_event(&mut self, event: Event) {
        match event {
            Event::Wanted => self.send_disc(),
            Event::Joined => {
                if let Err(message) = self.send_game() {
                    self.end_netplay(&message);
                }
            }
            Event::Begin(start) => match self.receive_game(&start) {
                Ok(()) => {
                    if let Some(session) = &mut self.netplay.session {
                        session.ready();
                    }
                    self.netplay_began();
                }
                Err(message) => self.end_netplay(&message),
            },
            Event::Running => self.netplay_began(),
            Event::Ended(reason) => self.end_netplay(&reason),
        }
    }

    fn netplay_began(&mut self) {
        self.apply(Action::Show(Page::Play));
        self.next_frame = Instant::now();
        self.notify("Netplay started.");
    }

    /// The host: sends the image of the disc in the tray.
    fn send_disc(&mut self) {
        let file = self.deck.disc.as_ref().and_then(|disc| disc.file.as_ref());
        let (Some(file), Some(data)) = (file, &self.library.data) else {
            return self.end_netplay("There is no disc to send.");
        };
        // Opened again on the sending thread, and read there.
        let path = data.games_dir().join(file);
        if let Some(session) = &mut self.netplay.session {
            session.send_disc(move || open_disc(&path));
        }
    }

    /// The host: switches the console on if need be, and sends it.
    fn send_game(&mut self) -> Result<(), String> {
        if self.system.is_none() {
            let effect = self.deck.power_on();
            self.follow(effect);
        }
        self.lid_must_be_closed()?;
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
        if let Some(session) = &mut self.netplay.session {
            session.start(&start);
        }
        // Loaded here too, so that both begin from exactly the same.
        self.load_game(&start)
    }

    /// The guest: a console of its own, made into the host's.
    fn receive_game(&mut self, start: &Start) -> Result<(), String> {
        let bios = match &self.library.bios {
            Some(Ok(path)) => path.clone(),
            _ => return Err("There is no BIOS.".to_owned()),
        };
        // What the guest's own game saved goes to disk first.
        self.power_off();
        self.netplay.borrowed = true;
        self.system = Some(boot(&bios)?);
        self.debugger.reset();
        // The console also runs without sound.
        match Audio::open() {
            Ok(audio) => self.audio = Some(audio),
            Err(message) => self.error = Some(format!("No sound: {message}")),
        }
        self.load_game(start)
    }

    fn load_game(&mut self, start: &Start) -> Result<(), String> {
        let borrowed = self.netplay.session.as_mut().and_then(Session::host_disc);
        let image = match borrowed {
            Some(image) => {
                // Shown in the deck, and put back when the session ends.
                let shown = image.as_ref().map(|_| Disc::from_file_name("Host's disc"));
                self.netplay.own_disc = Some(std::mem::replace(&mut self.deck.disc, shown));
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
        self.netplay.session = None;
        self.netplay.borrowed = false;
        self.netplay.ended = Some(reason.to_owned());
        self.next_frame = Instant::now();
        self.notify(reason);
    }

    /// The frames that are due, as far as the other player's input allows.
    pub fn netplay_frames(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        if now < self.next_frame && !self.sound_low() {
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
            let inputs = self.netplay.session.as_mut().and_then(|s| s.inputs(local));
            local.analog = false;
            let (Some(inputs), Some(system)) = (inputs, &mut self.system) else {
                waiting = true;
                break;
            };
            netplay::apply(system, &inputs);
            let start = Instant::now();
            let length = self.emulate_frame();
            self.watch_speed(start, length);
            ran = true;
            let event = match (&mut self.netplay.session, &self.system) {
                (Some(session), Some(system)) => session.ran(system),
                _ => None,
            };
            if let Some(event) = event {
                self.netplay_event(event);
                break;
            }
            let done = Instant::now();
            let earliest = now.checked_sub(length).unwrap_or(now);
            self.next_frame = (self.next_frame + length).clamp(earliest, done + length);
            if done < self.next_frame && !self.sound_low() {
                break;
            }
        }
        if ran {
            if let (Some(system), Some(session)) = (&self.system, &self.netplay.session) {
                let motors = system.bus.sio.motors(session.port());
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
