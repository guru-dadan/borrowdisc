use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use borrowdisc_core::disc::{Disc, SECTOR_SIZE, Track};
use borrowdisc_core::sio::MemCard;
use borrowdisc_core::system::System;

use super::*;
use crate::wire::MemoryDisc;

const PATIENCE: Duration = Duration::from_secs(30);

fn identity() -> Identity {
    Identity {
        compat: "1.0.0".to_owned(),
        bios: 1,
        disc: 0,
        shared_bios: None,
    }
}

/// A disc whose sectors can be told apart.
fn disc() -> Disc {
    let sectors: Vec<u8> = (0..300 * SECTOR_SIZE).map(|at| (at % 251) as u8).collect();
    let tracks = vec![Track {
        number: 1,
        audio: false,
        start: 0,
    }];
    Disc::new(tracks, 300, Box::new(MemoryDisc(Arc::new(sectors)))).unwrap()
}

fn no_disc() -> Result<Disc, String> {
    Err("no disc".to_owned())
}

/// A computer in the game.
struct Computer {
    session: Session,
    system: System,
    /// What it ran since the last start, and what it was told.
    turns: Vec<Turn>,
    starts: u32,
    left: Vec<String>,
    ended: Option<String>,
}

impl Computer {
    fn new(session: Session) -> Self {
        Self {
            session,
            system: System::without_bios(),
            turns: Vec::new(),
            starts: 0,
            left: Vec::new(),
            ended: None,
        }
    }

    fn poll(&mut self) {
        while let Some(event) = self.session.poll() {
            match event {
                Event::Begin(start) => {
                    if let Some(bios) = self.session.host_bios() {
                        self.system = System::with_bios(bios).unwrap();
                    }
                    self.system.load_state(&start.state).unwrap();
                    self.turns.clear();
                    self.starts += 1;
                }
                Event::Left(reason) => self.left.push(reason),
                Event::Ended(reason) => {
                    self.ended = Some(reason);
                    break;
                }
                Event::Joined | Event::Receiving => {}
            }
        }
    }

    /// Runs a frame if there is one, holding the buttons.
    fn frame(&mut self, buttons: u16) {
        let local = State {
            buttons,
            ..State::default()
        };
        if let Some(turn) = self.session.turn(local) {
            apply(&mut self.system, &turn);
            self.system.run_frame();
            self.session.ran(&self.system);
            self.turns.push(turn);
        }
    }
}

struct Game {
    host: Computer,
    guests: Vec<Computer>,
}

impl Game {
    fn new(identity: Identity) -> Self {
        let session = Session::host(0, identity).unwrap();
        Self {
            host: Computer::new(session),
            guests: Vec::new(),
        }
    }

    fn address(&self) -> String {
        let Side::Host(host) = &self.host.session.0 else {
            unreachable!()
        };
        format!("127.0.0.1:{}", host.port())
    }

    /// Does as the program does: polls, and sends the game when asked to.
    fn poll(&mut self, open: fn() -> Result<Disc, String>) {
        self.host.poll();
        if self.host.session.guest_waiting() {
            let start = Start {
                delay: 3,
                state: self.host.system.save_state(),
                cards: [Some(MemCard::formatted().image().to_vec()), None],
            };
            self.host.system.load_state(&start.state).unwrap();
            self.host.session.start(&start, open);
            self.host.turns.clear();
        }
        for guest in &mut self.guests {
            guest.poll();
        }
    }

    fn until(&mut self, what: &str, done: impl Fn(&Game) -> bool) {
        let start = Instant::now();
        while !done(self) {
            assert!(start.elapsed() < PATIENCE, "stuck: {what}");
            self.poll(no_disc);
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn join(&mut self, identity: Identity) {
        let session = Session::join(&self.address(), identity);
        self.guests.push(Computer::new(session));
        let index = self.guests.len() - 1;
        self.until("join", |game| game.guests[index].session.running());
    }

    /// Runs until every computer has run so many frames since the start.
    /// Each holds its own button.
    fn run(&mut self, frames: usize) {
        let start = Instant::now();
        let behind = |game: &Game| {
            std::iter::once(&game.host)
                .chain(&game.guests)
                .any(|computer| computer.turns.len() < frames)
        };
        while behind(self) {
            assert!(start.elapsed() < PATIENCE, "stuck: run");
            self.poll(no_disc);
            if self.host.turns.len() < frames {
                self.host.frame(1 << 3);
            }
            for (number, guest) in self.guests.iter_mut().enumerate() {
                if guest.turns.len() < frames {
                    guest.frame(1 << (number + 4));
                }
            }
        }
    }

    fn assert_same(&self) {
        for guest in &self.guests {
            assert!(guest.ended.is_none(), "{:?}", guest.ended);
            assert_eq!(guest.turns, self.host.turns);
            assert!(guest.system.save_state() == self.host.system.save_state());
        }
    }
}

fn buttons(turn: &Turn) -> Vec<Option<u16>> {
    turn.inputs
        .iter()
        .map(|input| input.map(|state| state.buttons))
        .collect()
}

/// Lets the disc of [`held_disc`] go.
static LET_GO: AtomicBool = AtomicBool::new(false);

fn held_disc() -> Result<Disc, String> {
    while !LET_GO.load(Ordering::Relaxed) {
        thread::sleep(Duration::from_millis(5));
    }
    Ok(disc())
}

#[test]
fn the_host_plays_on_while_a_guest_is_sent_the_disc() {
    let host = Identity {
        disc: disc_identity(Some(&mut disc())),
        ..identity()
    };
    let mut game = Game::new(host);
    let session = Session::join(&game.address(), identity());
    game.guests.push(Computer::new(session));
    let start = Instant::now();
    while !game.guests[0].session.running() {
        assert!(start.elapsed() < PATIENCE, "stuck: join");
        game.poll(held_disc);
        game.host.frame(0);
        // The disc is held until the host has gone further than it would
        // if it waited for this guest.
        if game.host.turns.len() > CHECK_EVERY as usize {
            LET_GO.store(true, Ordering::Relaxed);
        }
        thread::sleep(Duration::from_millis(1));
    }
    assert!(LET_GO.load(Ordering::Relaxed));
}

#[test]
fn both_consoles_get_the_same_inputs_and_stay_the_same() {
    let mut game = Game::new(identity());
    game.join(identity());
    game.run(250);
    game.assert_same();
    let last = buttons(&game.host.turns[249]);
    assert_eq!(last[..3], [Some(1 << 3), Some(1 << 4), None]);
    assert_eq!(game.host.session.seat(), Some(0));
    assert_eq!(game.guests[0].session.seat(), Some(1));
}

#[test]
fn a_third_player_watches_until_the_host_plugs_a_multitap_in() {
    let mut game = Game::new(identity());
    game.join(identity());
    game.join(identity());
    assert_eq!(game.guests[1].session.seat(), None);
    game.host.session.set_taps([true, false]);
    let id = game.host.session.members()[2].id;
    game.host.session.set_seat(id, Some(2));
    game.until("seat", |game| game.guests[1].session.seat() == Some(2));
    game.run(100);
    game.assert_same();
    let last = buttons(&game.host.turns[99]);
    assert_eq!(last[..4], [Some(1 << 3), Some(1 << 4), Some(1 << 5), None]);
    assert_eq!(game.host.turns[99].taps, [true, false]);
}

#[test]
fn seven_guests_join_and_no_more() {
    let mut game = Game::new(identity());
    game.host.session.set_taps([true, true]);
    for _ in 0..GUESTS {
        game.join(identity());
    }
    let seats: Vec<_> = game.host.session.members().iter().map(|m| m.seat).collect();
    assert_eq!(seats, (0..8).map(Some).collect::<Vec<_>>());
    game.run(20);
    game.assert_same();
    let extra = Session::join(&game.address(), identity());
    game.guests.push(Computer::new(extra));
    game.until("refusal", |game| game.guests[GUESTS].ended.is_some());
    assert!(game.guests[GUESTS].ended.as_ref().unwrap().contains("full"));
}

#[test]
fn the_host_may_only_watch_and_those_who_watch_hold_up_nobody() {
    let mut game = Game::new(identity());
    game.join(identity());
    game.join(identity());
    game.host.session.set_seat(HOST, None);
    game.until("seat", |game| game.host.session.seat().is_none());
    game.run(50);
    game.assert_same();
    // The one watching does nothing from here on; the others go on.
    let before = game.host.turns.len();
    let start = Instant::now();
    while game.host.turns.len() < before + 100 {
        assert!(start.elapsed() < PATIENCE, "stuck");
        game.poll(no_disc);
        game.host.frame(0);
        game.guests[0].frame(1 << 4);
    }
    let last = buttons(game.host.turns.last().unwrap());
    // The first port keeps a controller that nobody holds.
    assert_eq!(last[..2], [Some(0), Some(1 << 4)]);
}

#[test]
fn the_host_never_waits_and_brings_a_guest_that_fell_behind_up_to_date() {
    let mut game = Game::new(identity());
    game.join(identity());
    game.run(20);
    // The guest stops, for more than a second of the game.
    for _ in 0..200 {
        game.poll(no_disc);
        game.host.frame(0);
    }
    assert_eq!(game.host.turns.len(), 220);
    assert_eq!(game.guests[0].starts, 1);
    // Back again, it runs what it has, and is then given the game anew.
    let start = Instant::now();
    while game.guests[0].starts < 2 {
        assert!(start.elapsed() < PATIENCE, "stuck: catching up");
        game.poll(no_disc);
        game.host.frame(0);
        game.guests[0].frame(1 << 4);
    }
    game.run(game.host.turns.len() + 30);
    game.assert_same();
    assert_eq!(buttons(game.host.turns.last().unwrap())[1], Some(1 << 4));
}

#[test]
fn controllers_change_hands_while_playing() {
    let mut game = Game::new(identity());
    game.join(identity());
    game.run(30);
    let id = game.host.session.members()[1].id;
    game.host.session.set_seat(id, Some(0));
    assert_eq!(game.host.session.seat(), Some(1));
    game.until("seat", |game| game.guests[0].session.seat() == Some(0));
    game.run(80);
    game.assert_same();
    let last = buttons(&game.host.turns[79]);
    assert_eq!(last[..2], [Some(1 << 4), Some(1 << 3)]);
}

#[test]
fn a_guest_who_leaves_is_noticed_and_the_game_goes_on() {
    let mut game = Game::new(identity());
    game.join(identity());
    game.run(20);
    game.guests.clear();
    game.until("leaving", |game| !game.host.left.is_empty());
    game.run(60);
}

#[test]
fn a_console_that_differs_is_dropped() {
    let mut game = Game::new(identity());
    game.join(identity());
    game.run(10);
    game.guests[0].system.cpu.set_reg(5, 1);
    let start = Instant::now();
    while game.guests[0].ended.is_none() {
        assert!(start.elapsed() < PATIENCE, "stuck");
        game.poll(no_disc);
        game.host.frame(0);
        game.guests[0].frame(0);
    }
    assert!(game.guests[0].ended.as_ref().unwrap().contains("desync"));
    game.until("drop", |game| !game.host.left.is_empty());
}

#[test]
fn a_guest_without_the_disc_is_sent_it() {
    let has = Identity {
        disc: disc_identity(Some(&mut disc())),
        ..identity()
    };
    let mut game = Game::new(has);
    let session = Session::join(&game.address(), identity());
    game.guests.push(Computer::new(session));
    let start = Instant::now();
    while !game.guests[0].session.running() {
        assert!(start.elapsed() < PATIENCE, "stuck");
        game.poll(|| Ok(disc()));
    }
    let received = game.guests[0].session.host_disc().flatten();
    let mut received = received.expect("a disc");
    assert_eq!(received.length(), 300);
    assert_eq!(received.tracks(), disc().tracks());
    let (mut sent, mut got) = ([0; SECTOR_SIZE], [0; SECTOR_SIZE]);
    assert!(disc().read(299, &mut sent) && received.read(299, &mut got));
    assert!(sent == got);
}

#[test]
fn the_lid_moves_on_every_side_before_the_same_frame() {
    let mut game = Game::new(identity());
    game.join(identity());
    let other = disc_identity(Some(&mut disc()));
    game.run(10);
    game.host.session.open_lid();
    game.run(30);
    // The guest has no such disc. The host does not wait while it is sent.
    game.host.session.close_lid(other, || Ok(disc()));
    for _ in 0..10 {
        game.host.frame(0);
    }
    let lids: Vec<_> = game.host.turns.iter().filter_map(|t| t.lid).collect();
    assert_eq!(lids, [Lid::Open, Lid::Close(other)]);
    assert_eq!(game.host.turns.len(), 40);
    // Then the guest is given the game again, and all are in step.
    game.until("the disc", |game| game.guests[0].starts == 2);
    game.run(60);
    game.assert_same();
    assert_eq!(game.guests[0].session.disc(other).unwrap().length(), 300);
    // Once there, it is not sent again.
    game.host.session.close_lid(other, || panic!("sent twice"));
    game.run(80);
    game.assert_same();
}

#[test]
fn another_bios_is_refused() {
    let mut game = Game::new(identity());
    let session = Session::join(
        &game.address(),
        Identity {
            bios: 3,
            ..identity()
        },
    );
    game.guests.push(Computer::new(session));
    game.until("refusal", |game| game.guests[0].ended.is_some());
    assert!(game.guests[0].ended.as_ref().unwrap().contains("BIOS"));
    assert_eq!(game.host.session.members().len(), 1);
    assert!(!game.host.session.running());
}

#[test]
fn a_guest_with_another_bios_is_sent_the_built_in_one() {
    let bios: &'static [u8] = include_bytes!("../../../assets/borrowbios.bin");
    let mut game = Game::new(Identity {
        bios: hash(bios),
        shared_bios: Some(bios),
        ..identity()
    });
    game.host.system = System::with_bios(bios).unwrap();
    game.join(identity());
    assert_eq!(game.guests[0].session.host_bios(), Some(bios));
    // Past the first comparison of the consoles.
    game.run(130);
    game.assert_same();
}

/// The built-in BIOS run for a while, as a fingerprint of how the emulator
/// behaves and of what a save state holds.
#[test]
fn a_change_of_behaviour_asks_for_a_new_compat_number() {
    let bios = include_bytes!("../../../assets/borrowbios.bin");
    let mut system = System::with_bios(bios).unwrap();
    for _ in 0..240 {
        system.run_frame();
    }
    let now = (crate::COMPAT, crate::hash(&system.save_state()));
    assert_eq!(
        now,
        ("1", 13289186744230381398),
        "the emulation or the save state changed: raise COMPAT, then put the \
         new pair here (only the pair if just the built-in BIOS changed, as \
         players compare that themselves)"
    );
}
