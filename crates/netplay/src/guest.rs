//! A guest's side: its controller goes to the host, and frames come back.

use std::collections::{HashMap, VecDeque};
use std::io;
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::Duration;

use borrowdisc_core::disc::{Disc, Track};
use borrowdisc_core::system::System;

use crate::wire::{self, Arriving, MemoryDisc, Peer};
use crate::{CHECK_EVERY, Event, Identity, Lid, REPORT_EVERY, State, Turn, disc_identity, hash};

/// Frames that may wait; more would be an hour behind.
const KEPT_FRAMES: usize = 60 * 60 * 60;

/// A disc that has come in.
struct Held {
    tracks: Vec<Track>,
    length: u32,
    sectors: Arc<Vec<u8>>,
}

impl Held {
    fn disc(&self) -> Option<Disc> {
        let source = Box::new(MemoryDisc(self.sectors.clone()));
        Disc::new(self.tracks.clone(), self.length, source)
    }
}

enum Phase {
    Connecting(Receiver<io::Result<TcpStream>>),
    /// Waiting for the host to say who it is.
    Greeting,
    /// Waiting for the game.
    Preparing,
    Running,
}

pub(crate) struct Guest {
    pub(crate) identity: Identity,
    phase: Phase,
    peer: Option<Peer>,
    pub(crate) seat: Option<usize>,
    delay: u8,
    epoch: u32,
    /// The frame to run next.
    frame: u32,
    /// Frames from that one on.
    frames: VecDeque<Turn>,
    /// The frame the next input is for.
    send_from: u32,
    analog: bool,
    /// The disc in the host's tray at the start.
    their_disc: u64,
    arriving: Option<Arriving>,
    received: HashMap<u64, Held>,
    /// The host's BIOS, by its hash, while it is still to come.
    wanted_bios: Option<u64>,
    pub(crate) host_bios: Option<Vec<u8>>,
}

impl Guest {
    pub(crate) fn new(address: &str, identity: Identity) -> Self {
        let (sender, receiver) = mpsc::channel();
        let address = address.to_owned();
        thread::spawn(move || {
            let stream = wire::resolve(&address)
                .and_then(|address| TcpStream::connect_timeout(&address, Duration::from_secs(5)));
            let _ = sender.send(stream);
        });
        Self {
            identity,
            phase: Phase::Connecting(receiver),
            peer: None,
            seat: None,
            delay: crate::DEFAULT_DELAY,
            epoch: 0,
            frame: 0,
            frames: VecDeque::new(),
            send_from: 0,
            analog: false,
            their_disc: 0,
            arriving: None,
            received: HashMap::new(),
            wanted_bios: None,
            host_bios: None,
        }
    }

    pub(crate) fn running(&self) -> bool {
        matches!(self.phase, Phase::Running)
    }

    pub(crate) fn backlog(&self) -> usize {
        self.frames.len()
    }

    pub(crate) fn host_disc(&self) -> Option<Option<Disc>> {
        (self.their_disc != self.identity.disc).then(|| self.disc(self.their_disc))
    }

    pub(crate) fn disc(&self, disc: u64) -> Option<Disc> {
        self.received.get(&disc).and_then(Held::disc)
    }

    fn has(&self, disc: u64) -> bool {
        disc == 0 || disc == self.identity.disc || self.received.contains_key(&disc)
    }

    pub(crate) fn status(&self) -> String {
        if let Some(disc) = &self.arriving {
            let percent = disc.sectors.len() * 100 / disc.size();
            return format!("Receiving the disc: {percent}%.");
        }
        match (&self.phase, self.seat) {
            (Phase::Connecting(_), _) => "Connecting.".to_owned(),
            (Phase::Greeting | Phase::Preparing, _) => "Starting the game.".to_owned(),
            (Phase::Running, Some(seat)) => format!("Playing: you are player {}.", seat + 1),
            (Phase::Running, None) => "Watching.".to_owned(),
        }
    }

    pub(crate) fn poll(&mut self) -> Option<Event> {
        if let Phase::Connecting(receiver) = &self.phase {
            let stream = match receiver.try_recv() {
                Ok(stream) => stream,
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => Err(io::Error::other("no answer")),
            };
            match stream.and_then(Peer::new) {
                Ok(peer) => {
                    peer.send(wire::HELLO, wire::hello(&self.identity));
                    self.peer = Some(peer);
                    self.phase = Phase::Greeting;
                }
                Err(error) => return Some(Event::Ended(format!("Cannot connect: {error}"))),
            }
        }
        loop {
            let (kind, payload) = match self.peer.as_ref()?.messages.try_recv() {
                Ok(message) => message,
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => (wire::FAILED, Vec::new()),
            };
            if let Some(event) = self.receive(kind, &payload) {
                return Some(event);
            }
        }
    }

    fn receive(&mut self, kind: u8, payload: &[u8]) -> Option<Event> {
        let nonsense = || Some(Event::Ended("The host sent nonsense.".to_owned()));
        let preparing = matches!(self.phase, Phase::Preparing);
        let running = self.running();
        match kind {
            wire::FAILED => Some(Event::Ended("The host is gone.".to_owned())),
            wire::REFUSE => Some(Event::Ended(String::from_utf8_lossy(payload).into_owned())),
            wire::HELLO if matches!(self.phase, Phase::Greeting) => {
                let theirs = match wire::greeting(&self.identity, payload) {
                    Ok(theirs) => theirs,
                    Err(reason) => return Some(Event::Ended(reason)),
                };
                if theirs.bios != self.identity.bios {
                    if !theirs.shares_bios {
                        return Some(Event::Ended(wire::OTHER_BIOS.to_owned()));
                    }
                    self.wanted_bios = Some(theirs.bios);
                }
                self.phase = Phase::Preparing;
                None
            }
            wire::BIOS if preparing => {
                if self.wanted_bios.take() != Some(hash(payload)) {
                    return nonsense();
                }
                self.host_bios = Some(payload.to_vec());
                None
            }
            wire::DISC if (preparing || running) && self.arriving.is_none() => {
                self.arriving = Arriving::new(payload);
                match self.arriving {
                    Some(_) => running.then_some(Event::Receiving),
                    None => Some(Event::Ended("There is no room for the disc.".to_owned())),
                }
            }
            wire::SECTORS => {
                let Some(disc) = &mut self.arriving else {
                    return nonsense();
                };
                if disc.sectors.len() + payload.len() > disc.size() {
                    return nonsense();
                }
                disc.sectors.extend_from_slice(payload);
                if disc.sectors.len() == disc.size()
                    && let Some(done) = self.arriving.take()
                {
                    let held = Held {
                        tracks: done.tracks,
                        length: done.length,
                        sectors: Arc::new(done.sectors),
                    };
                    let identity = disc_identity(held.disc().as_mut());
                    self.received.insert(identity, held);
                }
                None
            }
            wire::START if preparing || running => {
                let Some((opening, start)) = wire::read_start(payload) else {
                    return nonsense();
                };
                // Its BIOS and disc have to have come before it.
                if self.wanted_bios.is_some() || !self.has(opening.disc) {
                    return nonsense();
                }
                self.epoch = opening.epoch;
                self.seat = opening.seat;
                self.their_disc = opening.disc;
                self.delay = start.delay;
                self.frame = 0;
                self.send_from = 0;
                self.frames.clear();
                self.phase = Phase::Running;
                // Tells the host from the start that progress is reported.
                self.report(0);
                Some(Event::Begin(start))
            }
            wire::SEAT => {
                let &[seat] = payload else {
                    return nonsense();
                };
                self.seat = wire::read_seat(seat);
                None
            }
            wire::FRAME if running => {
                let Some((epoch, frame, turn)) = wire::read_frame(payload) else {
                    return nonsense();
                };
                // They come in order, one for every frame.
                let expected = self.frame + self.frames.len() as u32;
                let known = !matches!(turn.lid, Some(Lid::Close(disc)) if !self.has(disc));
                if epoch != self.epoch || frame != expected || !known {
                    return nonsense();
                }
                if self.frames.len() >= KEPT_FRAMES {
                    return Some(Event::Ended("This computer is too far behind.".to_owned()));
                }
                self.frames.push_back(turn);
                None
            }
            // A seat or frame said before the game came means nothing yet.
            _ => nonsense(),
        }
    }

    /// Sends what is held, if the host is due an input.
    fn send_input(&mut self, local: State) {
        self.analog |= local.analog;
        if self.seat.is_none() {
            return;
        }
        self.send_from = self.send_from.max(self.frame);
        if self.send_from > self.frame + u32::from(self.delay) {
            return;
        }
        let input = State {
            analog: std::mem::take(&mut self.analog),
            ..local
        };
        let mut payload = self.epoch.to_le_bytes().to_vec();
        payload.extend(self.send_from.to_le_bytes());
        wire::push_state(&mut payload, &input);
        if let Some(peer) = &self.peer {
            peer.send(wire::INPUT, payload);
        }
        self.send_from += 1;
    }

    pub(crate) fn turn(&mut self, local: State) -> Option<Turn> {
        if !self.running() {
            return None;
        }
        self.send_input(local);
        let turn = self.frames.pop_front()?;
        self.frame += 1;
        // The input this makes due goes now: held until the next call, it
        // would lose a frame of the time it has to travel.
        self.send_input(State {
            analog: false,
            ..local
        });
        Some(turn)
    }

    pub(crate) fn ran(&mut self, system: &System) {
        if !self.frame.is_multiple_of(REPORT_EVERY) {
            return;
        }
        // Between the checks only the frame counts, so nothing is hashed.
        let check = if self.frame.is_multiple_of(CHECK_EVERY) {
            hash(&system.save_state())
        } else {
            0
        };
        self.report(check);
    }

    /// How far this console is, with its check or zero.
    fn report(&self, check: u64) {
        let mut payload = self.epoch.to_le_bytes().to_vec();
        payload.extend(self.frame.to_le_bytes());
        payload.extend(check.to_le_bytes());
        if let Some(peer) = &self.peer {
            peer.send(wire::CHECK, payload);
        }
    }
}
