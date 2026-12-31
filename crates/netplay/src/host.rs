//! The host's side: who is in the game, and the controllers of each frame.

use std::collections::{HashSet, VecDeque};
use std::io;
use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::TryRecvError;

use borrowdisc_core::sio::PLAYERS;
use borrowdisc_core::system::System;

use crate::wire::{self, Bytes, Open, Opening, Peer};
use crate::{
    CATCHING_UP, CHECK_EVERY, Event, GUESTS, HOST, Identity, Lid, MAX_LAG, Member, REPORT_EVERY,
    Start, State, Turn, hash,
};

/// Comparisons a console that is behind can still be checked against.
const KEPT_CHECKS: usize = 64;
/// Inputs that may wait to be used. More piled up while the network stalled,
/// and the older of them are skipped.
const KEPT_INPUTS: usize = 2;

struct Remote {
    id: u32,
    peer: Peer,
    address: IpAddr,
    /// The disc in its tray when it came, once it said who it is.
    disc: Option<u64>,
    /// Whether it has been sent the game.
    started: bool,
    /// Discs it has.
    discs: HashSet<u64>,
    seat: Option<usize>,
    /// Its inputs as they came, for the frames to come.
    inputs: VecDeque<State>,
    /// What its controller held last, which it holds on while nothing comes.
    held: State,
    /// The last frame it said it had got to.
    ran: u32,
    /// Whether it says so more often than with its checks.
    reports: bool,
    /// Whether it has said that the game it was last sent is there.
    arrived: bool,
    /// Whether it has been close behind the host since.
    close: bool,
    /// The frame it was sent up to, when it fell behind.
    stopped: Option<u32>,
    /// Set once the disc it waits for before the game has gone out.
    coming: Option<Arc<AtomicBool>>,
}

impl Remote {
    fn seat_changed(&mut self, seat: Option<usize>) {
        self.seat = seat;
        self.let_go();
    }

    /// Forgets what its controller was doing.
    fn let_go(&mut self) {
        self.inputs.clear();
        self.held = State::default();
    }

    /// What its controller holds in the next frame: an input a frame, so that
    /// a short press is not lost.
    fn next_input(&mut self) -> State {
        self.held.analog = false;
        if let Some(state) = self.inputs.pop_front() {
            self.held = state;
        }
        self.held
    }

    /// Whether a disc it needs before the game is still on its way.
    fn loading(&self) -> bool {
        (self.coming.as_ref()).is_some_and(|sent| !sent.load(Ordering::Relaxed))
    }

    /// Frames it may be behind. One that reports only with its checks, as
    /// older builds do, is known less exactly.
    fn max_lag(&self) -> u32 {
        if self.reports {
            MAX_LAG
        } else {
            CHECK_EVERY + MAX_LAG
        }
    }

    /// Whether it is too far behind the frame to run next.
    fn falls_behind(&self, frame: u32) -> bool {
        let allowed = if self.close {
            self.max_lag()
        } else {
            CATCHING_UP
        };
        self.started && self.arrived && frame.saturating_sub(self.ran) > allowed
    }

    /// Whether it has run what it was sent before it fell behind, so that the
    /// game sent now does not wait behind it.
    fn drained(&self) -> bool {
        let unsaid = if self.reports {
            REPORT_EVERY
        } else {
            CHECK_EVERY
        };
        self.stopped
            .is_none_or(|stopped| self.ran + unsaid > stopped)
    }

    /// Forgets how far it was, at the start of a game.
    fn starting(&mut self) {
        self.started = true;
        self.arrived = false;
        self.close = false;
        self.stopped = None;
        self.coming = None;
        self.ran = 0;
        self.let_go();
    }
}

pub(crate) struct Host {
    pub(crate) identity: Identity,
    listener: TcpListener,
    remotes: Vec<Remote>,
    next_id: u32,
    pub(crate) seat: Option<usize>,
    taps: [bool; 2],
    delay: u8,
    /// Counts the starts; zero before the first one.
    epoch: u32,
    /// The frame to run next.
    frame: u32,
    /// The host's own inputs from that frame on.
    mine: VecDeque<State>,
    /// The Analog button, until it is part of an input.
    analog: bool,
    checks: VecDeque<(u32, u64)>,
    /// The disc in the tray.
    disc: u64,
    lids: VecDeque<Lid>,
    news: VecDeque<Event>,
}

impl Host {
    pub(crate) fn new(port: u16, identity: Identity) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port))?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            disc: identity.disc,
            identity,
            listener,
            remotes: Vec::new(),
            next_id: HOST + 1,
            seat: Some(0),
            taps: [false; 2],
            delay: crate::DEFAULT_DELAY,
            epoch: 0,
            frame: 0,
            mine: VecDeque::new(),
            analog: false,
            checks: VecDeque::new(),
            lids: VecDeque::new(),
            news: VecDeque::new(),
        })
    }

    #[cfg(test)]
    pub(crate) fn port(&self) -> u16 {
        self.listener.local_addr().map_or(0, |a| a.port())
    }

    pub(crate) fn running(&self) -> bool {
        self.epoch > 0
    }

    fn players(&self) -> usize {
        self.taps.iter().map(|&tap| if tap { 4 } else { 1 }).sum()
    }

    /// The first controller nobody holds.
    fn free_seat(&self) -> Option<usize> {
        (0..self.players()).find(|&seat| {
            self.seat != Some(seat) && self.remotes.iter().all(|r| r.seat != Some(seat))
        })
    }

    pub(crate) fn set_taps(&mut self, taps: [bool; 2]) {
        if taps == self.taps {
            return;
        }
        self.taps = taps;
        // Those whose controller is gone watch.
        let players = self.players();
        let gone = |seat: Option<usize>| seat.is_some_and(|seat| seat >= players);
        let mut moved: Vec<u32> = self
            .remotes
            .iter()
            .filter(|remote| gone(remote.seat))
            .map(|remote| remote.id)
            .collect();
        if gone(self.seat) {
            moved.push(HOST);
        }
        for id in moved {
            self.give(id, None);
        }
    }

    pub(crate) fn members(&self) -> Vec<Member> {
        let host = Member {
            id: HOST,
            name: "You (host)".to_owned(),
            seat: self.seat,
        };
        let guests = self.remotes.iter().filter(|r| r.disc.is_some());
        std::iter::once(host)
            .chain(guests.map(|remote| Member {
                id: remote.id,
                name: format!("Guest {} ({})", remote.id, remote.address),
                seat: remote.seat,
            }))
            .collect()
    }

    fn give(&mut self, id: u32, seat: Option<usize>) {
        if id == HOST {
            self.seat = seat;
            self.mine.clear();
        } else if let Some(remote) = self.remotes.iter_mut().find(|r| r.id == id) {
            remote.seat_changed(seat);
            remote.peer.send(wire::SEAT, vec![wire::seat_byte(seat)]);
        }
    }

    pub(crate) fn set_seat(&mut self, id: u32, seat: Option<usize>) {
        if seat.is_some_and(|seat| seat >= self.players()) {
            return;
        }
        let Some(had) = self.members().iter().find(|m| m.id == id).map(|m| m.seat) else {
            return;
        };
        if had == seat {
            return;
        }
        let holder = seat.and_then(|seat| {
            let members = self.members();
            members.iter().find(|m| m.seat == Some(seat)).map(|m| m.id)
        });
        if let Some(holder) = holder {
            self.give(holder, had);
        }
        self.give(id, seat);
    }

    fn accept(&mut self) {
        while let Ok((stream, address)) = self.listener.accept() {
            if let Err(error) = self.connected(stream, address.ip()) {
                self.news
                    .push_back(Event::Left(format!("A guest could not join: {error}")));
            }
        }
    }

    fn connected(&mut self, stream: TcpStream, address: IpAddr) -> io::Result<()> {
        let peer = Peer::new(stream)?;
        // One that fell silent and comes back is not left holding its
        // controller: a lost connection may take long to be noticed.
        while let Some(index) =
            (self.remotes.iter()).position(|r| r.address == address && r.stopped.is_some())
        {
            self.drop_remote(index, "it connected again.");
        }
        if self.remotes.len() >= GUESTS {
            peer.send(wire::REFUSE, b"The game is full.".to_vec());
            return Ok(());
        }
        peer.send(wire::HELLO, wire::hello(&self.identity));
        self.remotes.push(Remote {
            id: self.next_id,
            peer,
            address,
            disc: None,
            started: false,
            discs: HashSet::from([0]),
            seat: None,
            inputs: VecDeque::new(),
            held: State::default(),
            ran: 0,
            reports: false,
            arrived: false,
            close: false,
            stopped: None,
            coming: None,
        });
        self.next_id += 1;
        Ok(())
    }

    /// Drops a guest. Only one that was in the game is worth a word.
    fn drop_remote(&mut self, index: usize, reason: &str) {
        let remote = self.remotes.remove(index);
        let name = format!("Guest {} ({})", remote.id, remote.address);
        self.news
            .push_back(Event::Left(format!("{name} left: {reason}")));
    }

    pub(crate) fn poll(&mut self) -> Option<Event> {
        if let Some(event) = self.news.pop_front() {
            return Some(event);
        }
        self.accept();
        let mut index = 0;
        'remotes: while index < self.remotes.len() {
            loop {
                let (kind, payload) = match self.remotes[index].peer.messages.try_recv() {
                    Ok(message) => message,
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => (wire::FAILED, Vec::new()),
                };
                if let Err(reason) = self.receive(index, kind, &payload) {
                    self.drop_remote(index, &reason);
                    continue 'remotes;
                }
            }
            index += 1;
        }
        self.news.pop_front()
    }

    /// What a guest said; an error drops it.
    fn receive(&mut self, index: usize, kind: u8, payload: &[u8]) -> Result<(), String> {
        let nonsense = || "it sent nonsense.".to_owned();
        let (epoch, frame) = (self.epoch, self.frame);
        match kind {
            wire::FAILED if payload.is_empty() => Err("the connection is over.".to_owned()),
            wire::FAILED => Err(String::from_utf8_lossy(payload).into_owned()),
            wire::HELLO if self.remotes[index].disc.is_none() => {
                let greeting = wire::greeting(&self.identity, payload).and_then(|theirs| {
                    let same = theirs.bios == self.identity.bios;
                    match self.identity.shared_bios {
                        _ if same => Ok((theirs.disc, None)),
                        Some(bios) => Ok((theirs.disc, Some(bios))),
                        None => Err(wire::OTHER_BIOS.to_owned()),
                    }
                });
                let (disc, bios) = match greeting {
                    Ok(greeting) => greeting,
                    Err(reason) => {
                        let message = reason.clone().into_bytes();
                        self.remotes[index].peer.send(wire::REFUSE, message);
                        return Err(reason);
                    }
                };
                if let Some(bios) = bios {
                    self.remotes[index].peer.send(wire::BIOS, bios.to_vec());
                }
                let seat = self.free_seat();
                let remote = &mut self.remotes[index];
                remote.disc = Some(disc);
                remote.discs.insert(disc);
                remote.seat = seat;
                self.news.push_back(Event::Joined);
                Ok(())
            }
            wire::INPUT => {
                let mut bytes = Bytes(payload);
                // The frame it was meant for no longer matters.
                let (Some(said), Some(_), Some(mut state)) =
                    (bytes.u32(), bytes.u32(), bytes.state())
                else {
                    return Err(nonsense());
                };
                let remote = &mut self.remotes[index];
                // What was sent before the last start counts no more.
                if said == epoch && remote.started && remote.seat.is_some() {
                    if remote.inputs.len() == KEPT_INPUTS {
                        // The Analog button is pressed once, and must count.
                        let skipped = remote.inputs.pop_front();
                        state.analog |= skipped.is_some_and(|input| input.analog);
                    }
                    remote.inputs.push_back(state);
                }
                Ok(())
            }
            wire::CHECK => {
                let mut bytes = Bytes(payload);
                let (Some(said), Some(at), Some(theirs)) = (bytes.u32(), bytes.u32(), bytes.u64())
                else {
                    return Err(nonsense());
                };
                // No check is zero: that is a word on progress alone.
                self.remotes[index].reports |= theirs == 0;
                if said == epoch {
                    let remote = &mut self.remotes[index];
                    remote.ran = at;
                    remote.arrived = true;
                    remote.close |= frame.saturating_sub(at) <= remote.max_lag();
                }
                // Only some frames are compared; the rest just say how far it
                // is.
                let mine = self.checks.iter().find(|(frame, _)| *frame == at);
                if said == epoch && mine.is_some_and(|&(_, mine)| mine != theirs) {
                    let reason = "Its console is no longer the same (desync).";
                    let message = reason.as_bytes().to_vec();
                    self.remotes[index].peer.send(wire::REFUSE, message);
                    return Err(reason.to_owned());
                }
                Ok(())
            }
            _ => Err(nonsense()),
        }
    }

    pub(crate) fn guest_waiting(&self) -> bool {
        self.remotes
            .iter()
            .any(|r| r.disc.is_some() && !r.started && !r.loading() && r.drained())
    }

    pub(crate) fn start(&mut self, start: &Start, open: Open) {
        self.epoch += 1;
        self.delay = start.delay;
        self.frame = 0;
        // The first frames use no input: none has had time to arrive.
        self.mine = (0..start.delay).map(|_| State::default()).collect();
        self.checks.clear();
        let (epoch, disc) = (self.epoch, self.disc);
        for remote in self.remotes.iter_mut().filter(|r| r.disc.is_some()) {
            // One that needs the disc gets it first, while the others play,
            // and the game as it is by then once the disc has gone out.
            if remote.discs.insert(disc) {
                let sent = remote.peer.send_disc(open.clone());
                if !remote.started {
                    remote.coming = Some(sent);
                }
            }
            if remote.loading() {
                continue;
            }
            let opening = Opening {
                epoch,
                seat: remote.seat,
                disc,
            };
            remote
                .peer
                .send(wire::START, wire::start_message(&opening, start));
            remote.starting();
        }
    }

    pub(crate) fn open_lid(&mut self) {
        self.lids.push_back(Lid::Open);
    }

    pub(crate) fn close_lid(&mut self, disc: u64, open: Open) {
        self.disc = disc;
        // One without the disc drops out while it is sent, so that nobody
        // waits, and is then given the game as it is by then, as one who
        // joins is.
        for remote in self.remotes.iter_mut().filter(|r| r.started) {
            if remote.discs.insert(disc) {
                remote.coming = Some(remote.peer.send_disc(open.clone()));
                remote.started = false;
                remote.let_go();
            }
        }
        self.lids.push_back(Lid::Close(disc));
    }

    pub(crate) fn turn(&mut self, local: State) -> Option<Turn> {
        if !self.running() {
            return None;
        }
        self.analog |= local.analog;
        if self.seat.is_some() && self.mine.len() <= usize::from(self.delay) {
            self.mine.push_back(State {
                analog: std::mem::take(&mut self.analog),
                ..local
            });
        }
        let frame = self.frame;
        // Nobody is waited for: the host says what every frame holds. One
        // that falls behind is sent no more, and given the game anew later.
        for remote in &mut self.remotes {
            if remote.falls_behind(frame) {
                remote.started = false;
                remote.stopped = Some(frame);
                remote.let_go();
            }
        }
        let mut inputs = [None; PLAYERS];
        // Games expect a controller in the first port.
        inputs[0] = Some(State::default());
        if let Some(seat) = self.seat {
            inputs[seat] = Some(self.mine.pop_front().unwrap_or_default());
        }
        for remote in &mut self.remotes {
            let Some(seat) = remote.seat else {
                continue;
            };
            inputs[seat] = Some(remote.next_input());
        }
        let turn = Turn {
            inputs,
            taps: self.taps,
            lid: self.lids.pop_front(),
        };
        let message = wire::frame_message(self.epoch, frame, &turn);
        for remote in self.remotes.iter().filter(|r| r.started) {
            remote.peer.send(wire::FRAME, message.clone());
        }
        self.frame += 1;
        Some(turn)
    }

    pub(crate) fn ran(&mut self, system: &System) {
        if !self.frame.is_multiple_of(CHECK_EVERY) {
            return;
        }
        if self.checks.len() == KEPT_CHECKS {
            self.checks.pop_front();
        }
        self.checks
            .push_back((self.frame, hash(&system.save_state())));
    }

    pub(crate) fn status(&self) -> String {
        let guests = self.remotes.iter().filter(|r| r.disc.is_some()).count();
        match guests {
            0 => "Waiting for players to join.".to_owned(),
            1 => "Hosting: 1 guest.".to_owned(),
            _ => format!("Hosting: {guests} guests."),
        }
    }
}
