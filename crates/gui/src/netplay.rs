//! Netplay over a local network, in lockstep.
//!
//! Each computer runs its own console. The host sends its console and memory
//! cards once; after that only the controllers cross the network. Both sides
//! run a frame only when they have the input of both players for it, so the
//! consoles stay the same. A local input is used a few frames after it is
//! read, which is the time it has to reach the other side.
//!
//! A guest with another disc in the tray, or none, is sent the host's. It is
//! kept in memory only and is gone with the session.
//!
//! The lid is the host's. Opening and closing it go with an input, so that both
//! consoles do it before the same frame. A disc the guest lacks is sent first,
//! while both games wait.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::Duration;

use borrowdisc_core::disc::{Disc, SECTOR_SIZE, SectorSource, Track};
use borrowdisc_core::sio::MemCard;
use borrowdisc_core::system::System;

use crate::input::State;

pub const PORT: u16 = 3334;
pub const DELAYS: std::ops::RangeInclusive<u8> = 1..=10;
pub const DEFAULT_DELAY: u8 = 2;

const MAGIC: &[u8] = b"BDNP";
const PROTOCOL: u8 = 3;
/// A console and two cards are under 4 MB.
const LARGEST: usize = 16 << 20;
/// Sectors in one message of a disc.
const CHUNK: u32 = 256;
/// A hundred minutes, more than any CD holds.
const LONGEST_DISC: u32 = 100 * 60 * 75;
/// Frames between two comparisons of the consoles.
const CHECK_EVERY: u32 = 120;

const HELLO: u8 = 1;
const REFUSE: u8 = 2;
const START: u8 = 3;
const READY: u8 = 4;
const INPUT: u8 = 5;
const CHECK: u8 = 6;
const DISC: u8 = 7;
const SECTORS: u8 = 8;
const LID: u8 = 9;

/// What the host does to the lid, and so to both consoles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lid {
    Open,
    /// Close it on the disc with this identity; zero is an empty tray.
    Close(u64),
}

/// The next frame: the controllers in port order, and what to do to the lid
/// before running it.
pub struct Turn {
    pub inputs: [State; 2],
    pub lid: Option<Lid>,
}

/// What both sides must have the same.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    pub version: String,
    pub bios: u64,
    pub disc: u64,
}

/// What the host's game begins with.
pub struct Start {
    pub delay: u8,
    /// A save state of the host's console.
    pub state: Vec<u8>,
    pub cards: [Option<Vec<u8>>; 2],
}

pub enum Event {
    /// The guest needs the disc: the host is to call [`Session::send_disc`].
    Wanted,
    /// The host has a player, and is to call [`Session::start`].
    Joined,
    /// The guest is to load this, then call [`Session::ready`].
    Begin(Start),
    /// Both consoles are loaded.
    Running,
    /// The guest is being sent another disc, and the games wait for it.
    Receiving,
    /// The session is over, for this reason.
    Ended(String),
}

pub fn hash(data: &[u8]) -> u64 {
    data.chunks(8).fold(0xCBF2_9CE4_8422_2325, |hash, chunk| {
        let mut word = [0; 8];
        word[..chunk.len()].copy_from_slice(chunk);
        (hash ^ u64::from_le_bytes(word)).wrapping_mul(0x0100_0000_01B3)
    })
}

/// Tells discs apart by their tracks and first sectors. An empty tray is zero.
pub fn disc_identity(disc: Option<&mut Disc>) -> u64 {
    let Some(disc) = disc else {
        return 0;
    };
    let mut data = disc.length().to_le_bytes().to_vec();
    for track in disc.tracks() {
        data.extend([track.number, u8::from(track.audio)]);
        data.extend(track.start.to_le_bytes());
    }
    let mut sector = [0; SECTOR_SIZE];
    for lba in 0..disc.length().min(64) {
        if disc.read(lba, &mut sector) {
            data.extend(hash(&sector).to_le_bytes());
        }
    }
    hash(&data)
}

/// The address of this computer on its network. Nothing is sent to find it.
pub fn local_address() -> Option<IpAddr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(10, 255, 255, 255), 1)).ok()?;
    Some(socket.local_addr().ok()?.ip())
}

/// A host name or address, with or without a port.
fn resolve(address: &str) -> io::Result<SocketAddr> {
    let address = address.trim();
    let found = address
        .to_socket_addrs()
        .or_else(|_| (address, PORT).to_socket_addrs())?
        .find(SocketAddr::is_ipv4);
    found.ok_or_else(|| io::Error::other("no such address"))
}

/// A disc held in memory.
struct MemoryDisc(Arc<Vec<u8>>);

impl SectorSource for MemoryDisc {
    fn read(&mut self, lba: u32, sector: &mut [u8; SECTOR_SIZE]) -> bool {
        let at = lba as usize * SECTOR_SIZE;
        let Some(found) = self.0.get(at..at + SECTOR_SIZE) else {
            return false;
        };
        sector.copy_from_slice(found);
        true
    }
}

/// A disc on its way in.
struct Arriving {
    tracks: Vec<Track>,
    length: u32,
    sectors: Vec<u8>,
}

impl Arriving {
    /// From the message that describes a disc.
    fn new(payload: &[u8]) -> Option<Self> {
        let mut bytes = Bytes(payload);
        let length = bytes.u32().filter(|&n| n > 0 && n <= LONGEST_DISC)?;
        let count = bytes.u8().filter(|&n| n > 0)?;
        let mut tracks = Vec::new();
        for _ in 0..count {
            tracks.push(Track {
                number: bytes.u8()?,
                audio: bytes.u8()? != 0,
                start: bytes.u32()?,
            });
        }
        let mut sectors = Vec::new();
        sectors
            .try_reserve_exact(length as usize * SECTOR_SIZE)
            .ok()?;
        Some(Self {
            tracks,
            length,
            sectors,
        })
    }

    fn size(&self) -> usize {
        self.length as usize * SECTOR_SIZE
    }
}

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

/// Reads and writes a disc on a thread of its own.
fn spawn_sending(
    stream: io::Result<TcpStream>,
    open: impl FnOnce() -> Result<Disc, String> + Send + 'static,
) -> Receiver<Result<(), String>> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let result = stream
            .map_err(|error| error.to_string())
            .and_then(|mut stream| {
                let mut disc = open()?;
                write_disc(&mut stream, &mut disc).map_err(|error| error.to_string())
            });
        let _ = sender.send(result);
    });
    receiver
}

fn disc_message(disc: &Disc) -> Vec<u8> {
    let mut payload = disc.length().to_le_bytes().to_vec();
    payload.push(disc.tracks().len() as u8);
    for track in disc.tracks() {
        payload.extend([track.number, u8::from(track.audio)]);
        payload.extend(track.start.to_le_bytes());
    }
    payload
}

fn write_disc(stream: &mut TcpStream, disc: &mut Disc) -> io::Result<()> {
    write_message(stream, DISC, &disc_message(disc))?;
    let mut sector = [0; SECTOR_SIZE];
    let mut chunk = Vec::with_capacity(CHUNK as usize * SECTOR_SIZE);
    for lba in 0..disc.length() {
        if !disc.read(lba, &mut sector) {
            return Err(io::Error::other("cannot read the disc"));
        }
        chunk.extend_from_slice(&sector);
        if chunk.len() == chunk.capacity() || lba + 1 == disc.length() {
            write_message(stream, SECTORS, &chunk)?;
            chunk.clear();
        }
    }
    Ok(())
}

fn write_message(stream: &mut TcpStream, kind: u8, payload: &[u8]) -> io::Result<()> {
    let mut message = Vec::with_capacity(payload.len() + 5);
    message.extend((payload.len() as u32).to_le_bytes());
    message.push(kind);
    message.extend(payload);
    stream.write_all(&message)
}

/// The other side of a connection. Messages are read on a thread of their own,
/// so that neither side ever waits to write.
struct Peer {
    stream: TcpStream,
    messages: Receiver<(u8, Vec<u8>)>,
}

impl Peer {
    fn new(stream: TcpStream) -> io::Result<Self> {
        stream.set_nonblocking(false)?;
        stream.set_nodelay(true)?;
        let mut reading = stream.try_clone()?;
        let (sender, messages) = mpsc::channel();
        thread::spawn(move || {
            while let Ok(message) = read_message(&mut reading) {
                if sender.send(message).is_err() {
                    break;
                }
            }
        });
        Ok(Self { stream, messages })
    }

    fn send(&mut self, kind: u8, payload: &[u8]) -> io::Result<()> {
        write_message(&mut self.stream, kind, payload)
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        // Also ends the reading thread.
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
    }
}

fn read_message(stream: &mut TcpStream) -> io::Result<(u8, Vec<u8>)> {
    let mut header = [0; 5];
    stream.read_exact(&mut header)?;
    let length = u32::from_le_bytes([header[0], header[1], header[2], header[3]]) as usize;
    if length > LARGEST {
        return Err(io::Error::other("too long a message"));
    }
    let mut payload = vec![0; length];
    stream.read_exact(&mut payload)?;
    Ok((header[4], payload))
}

/// Takes values off the front of a message.
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    fn u8(&mut self) -> Option<u8> {
        self.array::<1>().map(|bytes| bytes[0])
    }

    fn u32(&mut self) -> Option<u32> {
        self.array().map(u32::from_le_bytes)
    }

    fn u64(&mut self) -> Option<u64> {
        self.array().map(u64::from_le_bytes)
    }
}

fn hello(identity: &Identity) -> Vec<u8> {
    let mut payload = MAGIC.to_vec();
    payload.push(PROTOCOL);
    payload.extend(identity.bios.to_le_bytes());
    payload.extend(identity.disc.to_le_bytes());
    payload.extend(identity.version.as_bytes());
    payload
}

/// Why the two cannot play together, if they cannot.
fn refusal(mine: &Identity, theirs: &[u8]) -> Option<String> {
    let mut bytes = Bytes(theirs);
    let ours = bytes.take(MAGIC.len()) == Some(MAGIC) && bytes.u8() == Some(PROTOCOL);
    let (Some(bios), Some(_disc)) = (bytes.u64(), bytes.u64()) else {
        return Some("The other side is not a BorrowDisc that can play with this one.".to_owned());
    };
    if !ours || bytes.0 != mine.version.as_bytes() {
        Some("Both need the same version of BorrowDisc.".to_owned())
    } else if bios != mine.bios {
        Some("Both need the same BIOS.".to_owned())
    } else {
        None
    }
}

fn start_message(start: &Start) -> Vec<u8> {
    let mut payload = vec![start.delay];
    payload.extend((start.state.len() as u32).to_le_bytes());
    payload.extend(&start.state);
    for card in &start.cards {
        payload.push(u8::from(card.is_some()));
        if let Some(image) = card {
            payload.extend(image);
        }
    }
    payload
}

fn read_start(payload: &[u8]) -> Option<Start> {
    let mut bytes = Bytes(payload);
    let delay = bytes.u8().filter(|delay| DELAYS.contains(delay))?;
    let length = bytes.u32()? as usize;
    let state = bytes.take(length)?.to_vec();
    let mut cards = [None, None];
    for card in &mut cards {
        if bytes.u8()? != 0 {
            *card = Some(bytes.take(MemCard::SIZE)?.to_vec());
        }
    }
    Some(Start {
        delay,
        state,
        cards,
    })
}

enum Phase {
    Listening(TcpListener),
    Connecting(Receiver<io::Result<TcpStream>>),
    /// Waiting for the other side to say who it is.
    Greeting,
    /// The host has not sent the game, or the guest has not received it.
    Preparing,
    /// The host sends the disc, on a thread of its own.
    Sending(Receiver<Result<(), String>>),
    /// The host waits for the guest to load.
    Loading,
    Running,
}

pub struct Session {
    pub host: bool,
    identity: Identity,
    phase: Phase,
    peer: Option<Peer>,
    delay: u8,
    /// The frame to run next.
    frame: u32,
    /// Inputs from that frame on.
    mine: VecDeque<State>,
    theirs: VecDeque<State>,
    /// The Analog button, until it is part of an input.
    analog: bool,
    my_check: Option<(u32, u64)>,
    their_checks: VecDeque<(u32, u64)>,
    failed: Option<String>,
    /// The disc in the other side's tray.
    their_disc: u64,
    /// The guest: a disc on its way in, and those that have come.
    arriving: Option<Arriving>,
    received: HashMap<u64, Held>,
    /// The host: the discs the guest has.
    shared: HashSet<u64>,
    /// The host: a disc being sent while the game waits.
    sending: Option<Receiver<Result<(), String>>>,
    /// The host: what to do to the lid, one with each input from now on.
    wanted_lid: VecDeque<Lid>,
    /// What to do to the lid, and before which frame.
    lids: VecDeque<(u32, Lid)>,
}

impl Session {
    fn new(host: bool, identity: Identity, phase: Phase) -> Self {
        Self {
            host,
            identity,
            phase,
            peer: None,
            delay: DEFAULT_DELAY,
            frame: 0,
            mine: VecDeque::new(),
            theirs: VecDeque::new(),
            analog: false,
            my_check: None,
            their_checks: VecDeque::new(),
            failed: None,
            their_disc: 0,
            arriving: None,
            received: HashMap::new(),
            shared: HashSet::from([0]),
            sending: None,
            wanted_lid: VecDeque::new(),
            lids: VecDeque::new(),
        }
    }

    /// Waits for one player.
    pub fn host(port: u16, identity: Identity) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port))?;
        listener.set_nonblocking(true)?;
        Ok(Self::new(true, identity, Phase::Listening(listener)))
    }

    pub fn join(address: &str, identity: Identity) -> Self {
        let (sender, receiver) = mpsc::channel();
        let address = address.to_owned();
        thread::spawn(move || {
            let stream = resolve(&address)
                .and_then(|address| TcpStream::connect_timeout(&address, Duration::from_secs(5)));
            let _ = sender.send(stream);
        });
        Self::new(false, identity, Phase::Connecting(receiver))
    }

    pub fn running(&self) -> bool {
        matches!(self.phase, Phase::Running)
    }

    /// The host has sent its console and the guest has not loaded it yet: the
    /// console must stay as it was sent.
    pub fn holding(&self) -> bool {
        matches!(self.phase, Phase::Loading)
    }

    /// The controller port of this computer's player.
    pub fn port(&self) -> usize {
        usize::from(!self.host)
    }

    /// The guest, with another disc than the host: what to play instead of its
    /// own. `Some(None)` is an empty tray.
    pub fn host_disc(&self) -> Option<Option<Disc>> {
        (!self.host && self.their_disc != self.identity.disc).then(|| self.disc(self.their_disc))
    }

    /// The guest: a disc the host has sent.
    pub fn disc(&self, disc: u64) -> Option<Disc> {
        self.received.get(&disc).and_then(Held::disc)
    }

    /// The identity of the disc this computer had in the tray at the start.
    pub fn own_disc(&self) -> u64 {
        self.identity.disc
    }

    /// Whether the host is busy sending a disc.
    pub fn sending(&self) -> bool {
        self.sending.is_some()
    }

    /// The host: opens the lid of both consoles.
    pub fn open_lid(&mut self) {
        self.wanted_lid.push_back(Lid::Open);
    }

    /// The host: closes the lid of both consoles on the disc with this
    /// identity, sending it first if the guest does not have it.
    pub fn close_lid(
        &mut self,
        disc: u64,
        open: impl FnOnce() -> Result<Disc, String> + Send + 'static,
    ) {
        if self.shared.insert(disc)
            && let Some(stream) = self.peer.as_ref().map(|peer| peer.stream.try_clone())
        {
            self.sending = Some(spawn_sending(stream, open));
        }
        self.wanted_lid.push_back(Lid::Close(disc));
    }

    /// The host: sends the disc that `open` gives, without holding up the game.
    pub fn send_disc(&mut self, open: impl FnOnce() -> Result<Disc, String> + Send + 'static) {
        let Some(stream) = self.peer.as_ref().map(|peer| peer.stream.try_clone()) else {
            return;
        };
        self.phase = Phase::Sending(spawn_sending(stream, open));
    }

    pub fn status(&self) -> String {
        if let Some(disc) = &self.arriving {
            let percent = disc.sectors.len() * 100 / disc.size();
            return format!("Receiving the disc: {percent}%.");
        }
        if self.sending.is_some() {
            return "Sending the disc: the game waits.".to_owned();
        }
        let status = match self.phase {
            Phase::Sending(_) => "Sending the disc to the other player.",
            Phase::Listening(_) => "Waiting for the other player to join.",
            Phase::Connecting(_) => "Connecting.",
            Phase::Greeting | Phase::Preparing | Phase::Loading => "Starting the game.",
            Phase::Running if self.host => "Playing: you are player 1.",
            Phase::Running => "Playing: you are player 2.",
        };
        status.to_owned()
    }

    fn send(&mut self, kind: u8, payload: &[u8]) {
        if let Some(peer) = &mut self.peer
            && peer.send(kind, payload).is_err()
        {
            self.failed = Some("The connection was lost.".to_owned());
        }
    }

    fn connected(&mut self, stream: TcpStream) -> io::Result<()> {
        self.peer = Some(Peer::new(stream)?);
        self.phase = Phase::Greeting;
        let hello = hello(&self.identity);
        self.send(HELLO, &hello);
        Ok(())
    }

    /// Looks for news from the network.
    pub fn poll(&mut self) -> Option<Event> {
        let stream = match &self.phase {
            Phase::Listening(listener) => match listener.accept() {
                Ok((stream, _)) => Some(Ok(stream)),
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return None,
                Err(error) => Some(Err(error)),
            },
            Phase::Connecting(receiver) => match receiver.try_recv() {
                Ok(stream) => Some(stream),
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => Some(Err(io::Error::other("no answer"))),
            },
            _ => None,
        };
        if let Some(stream) = stream
            && let Err(error) = stream.and_then(|stream| self.connected(stream))
        {
            return Some(Event::Ended(format!("Cannot connect: {error}")));
        }
        if let Phase::Sending(sent) = &self.phase {
            match sent.try_recv() {
                Ok(Ok(())) => {
                    self.phase = Phase::Preparing;
                    return Some(Event::Joined);
                }
                Ok(Err(error)) => {
                    return Some(Event::Ended(format!("Cannot send the disc: {error}")));
                }
                Err(_) => {}
            }
        }
        if let Some(sent) = &self.sending {
            match sent.try_recv() {
                Ok(Ok(())) => self.sending = None,
                Ok(Err(error)) => {
                    return Some(Event::Ended(format!("Cannot send the disc: {error}")));
                }
                Err(_) => {}
            }
        }
        loop {
            if let Some(reason) = self.failed.take() {
                return Some(Event::Ended(reason));
            }
            let (kind, payload) = match self.peer.as_ref()?.messages.try_recv() {
                Ok(message) => message,
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    return Some(Event::Ended("The other player left.".to_owned()));
                }
            };
            if let Some(event) = self.receive(kind, &payload) {
                return Some(event);
            }
        }
    }

    fn receive(&mut self, kind: u8, payload: &[u8]) -> Option<Event> {
        let nonsense = || Some(Event::Ended("The other side sent nonsense.".to_owned()));
        match (kind, &self.phase) {
            (HELLO, Phase::Greeting) => {
                if let Some(reason) = refusal(&self.identity, payload) {
                    self.send(REFUSE, reason.as_bytes());
                    return Some(Event::Ended(reason));
                }
                self.phase = Phase::Preparing;
                // It was checked: a greeting holds the disc after the BIOS.
                let mut bytes = Bytes(&payload[MAGIC.len() + 9..]);
                self.their_disc = bytes.u64().unwrap_or(0);
                self.shared.extend([self.identity.disc, self.their_disc]);
                let wanted = self.identity.disc != 0 && self.their_disc != self.identity.disc;
                self.host
                    .then_some(if wanted { Event::Wanted } else { Event::Joined })
            }
            (DISC, Phase::Preparing | Phase::Running) if !self.host && self.arriving.is_none() => {
                let during_play = matches!(self.phase, Phase::Running);
                self.arriving = Arriving::new(payload);
                match self.arriving {
                    Some(_) => during_play.then_some(Event::Receiving),
                    None => Some(Event::Ended("There is no room for the disc.".to_owned())),
                }
            }
            (SECTORS, Phase::Preparing | Phase::Running) if !self.host => {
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
            (REFUSE, _) => Some(Event::Ended(String::from_utf8_lossy(payload).into_owned())),
            (START, Phase::Preparing)
                if !self.host
                    && (self.their_disc == self.identity.disc
                        || self.their_disc == 0
                        || self.received.contains_key(&self.their_disc)) =>
            {
                match read_start(payload) {
                    Some(start) => {
                        self.begin(start.delay);
                        Some(Event::Begin(start))
                    }
                    None => nonsense(),
                }
            }
            (READY, Phase::Loading) => {
                self.phase = Phase::Running;
                Some(Event::Running)
            }
            (LID, Phase::Running) if !self.host => {
                let mut bytes = Bytes(payload);
                let (Some(frame), Some(tag), Some(disc)) = (bytes.u32(), bytes.u8(), bytes.u64())
                else {
                    return nonsense();
                };
                let lid = match tag {
                    0 => Lid::Open,
                    _ => Lid::Close(disc),
                };
                // Its disc has to have come before it.
                let known = match lid {
                    Lid::Close(disc) => {
                        disc == 0 || disc == self.identity.disc || self.received.contains_key(&disc)
                    }
                    Lid::Open => true,
                };
                if !known || frame < self.frame || self.lids.len() > 100 {
                    return nonsense();
                }
                self.lids.push_back((frame, lid));
                None
            }
            (INPUT, _) => {
                let mut bytes = Bytes(payload);
                let (Some(frame), Some(buttons), Some(sticks), Some(analog)) = (
                    bytes.u32(),
                    bytes.array().map(u16::from_le_bytes),
                    bytes.array(),
                    bytes.u8(),
                ) else {
                    return nonsense();
                };
                // They come in order, one for every frame.
                if frame != self.frame + self.theirs.len() as u32 || self.theirs.len() > 100 {
                    return nonsense();
                }
                self.theirs.push_back(State {
                    buttons,
                    sticks,
                    analog: analog != 0,
                });
                None
            }
            (CHECK, _) => {
                let mut bytes = Bytes(payload);
                let (Some(frame), Some(hash)) = (bytes.u32(), bytes.u64()) else {
                    return nonsense();
                };
                self.their_checks.push_back((frame, hash));
                self.compare()
            }
            _ => nonsense(),
        }
    }

    /// The first frames use no input: none has had time to arrive.
    fn begin(&mut self, delay: u8) {
        self.delay = delay;
        self.frame = 0;
        self.mine = (0..delay).map(|_| State::default()).collect();
        self.theirs = self.mine.clone();
    }

    /// Sends the game to the guest.
    pub fn start(&mut self, start: &Start) {
        self.begin(start.delay);
        self.send(START, &start_message(start));
        self.phase = Phase::Loading;
    }

    /// The guest has loaded the game.
    pub fn ready(&mut self) {
        self.send(READY, &[]);
        self.phase = Phase::Running;
    }

    /// The next frame, or `None` while the other player's input has not
    /// arrived or a disc is being sent. `local` is what is held now.
    pub fn turn(&mut self, local: State) -> Option<Turn> {
        // Nothing else may be written while the disc is.
        if !self.running() || self.sending.is_some() {
            return None;
        }
        self.analog |= local.analog;
        if self.mine.len() <= usize::from(self.delay) {
            let input = State {
                analog: std::mem::take(&mut self.analog),
                ..local
            };
            let frame = self.frame + self.mine.len() as u32;
            // Before the input, so that the guest knows of it in time.
            if let Some(lid) = self.wanted_lid.pop_front() {
                let (tag, disc) = match lid {
                    Lid::Open => (0, 0),
                    Lid::Close(disc) => (1, disc),
                };
                let mut payload = frame.to_le_bytes().to_vec();
                payload.push(tag);
                payload.extend(disc.to_le_bytes());
                self.send(LID, &payload);
                self.lids.push_back((frame, lid));
            }
            let mut payload = frame.to_le_bytes().to_vec();
            payload.extend(input.buttons.to_le_bytes());
            payload.extend(input.sticks);
            payload.push(u8::from(input.analog));
            self.send(INPUT, &payload);
            self.mine.push_back(input);
        }
        if self.theirs.is_empty() {
            return None;
        }
        let mine = self.mine.pop_front()?;
        let theirs = self.theirs.pop_front()?;
        let lid = self.lids.front().filter(|(frame, _)| *frame == self.frame);
        let lid = lid.map(|&(_, lid)| lid);
        if lid.is_some() {
            self.lids.pop_front();
        }
        self.frame += 1;
        Some(Turn {
            inputs: if self.host {
                [mine, theirs]
            } else {
                [theirs, mine]
            },
            lid,
        })
    }

    /// Call after running the frame. Now and then the consoles are compared.
    pub fn ran(&mut self, system: &System) -> Option<Event> {
        if !self.frame.is_multiple_of(CHECK_EVERY) {
            return None;
        }
        let check = (self.frame, hash(&system.save_state()));
        let mut payload = check.0.to_le_bytes().to_vec();
        payload.extend(check.1.to_le_bytes());
        self.send(CHECK, &payload);
        self.my_check = Some(check);
        self.compare()
    }

    fn compare(&mut self) -> Option<Event> {
        let (frame, mine) = self.my_check?;
        while let Some(&(their_frame, theirs)) = self.their_checks.front() {
            if their_frame > frame {
                break;
            }
            self.their_checks.pop_front();
            if their_frame == frame && theirs != mine {
                return Some(Event::Ended(
                    "The two consoles are no longer the same (desync).".to_owned(),
                ));
            }
        }
        None
    }
}

/// Gives the console the controllers of both players.
pub fn apply(system: &mut System, inputs: &[State; 2]) {
    let sio = &mut system.bus.sio;
    for (port, state) in inputs.iter().enumerate() {
        sio.set_pad(port, Some(state.buttons));
        sio.set_sticks(port, state.sticks);
        if state.analog {
            sio.toggle_analog(port);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn identity() -> Identity {
        Identity {
            version: "1.0.0".to_owned(),
            bios: 1,
            disc: 2,
        }
    }

    fn event(session: &mut Session) -> Event {
        let start = Instant::now();
        loop {
            if let Some(event) = session.poll() {
                return event;
            }
            assert!(start.elapsed() < Duration::from_secs(10), "no event");
            thread::sleep(Duration::from_millis(1));
        }
    }

    /// Two sessions connected through this computer.
    fn pair(guest_identity: Identity) -> (Session, Session) {
        let host = Session::host(0, identity()).unwrap();
        let Phase::Listening(listener) = &host.phase else {
            unreachable!()
        };
        let port = listener.local_addr().unwrap().port();
        (
            host,
            Session::join(&format!("127.0.0.1:{port}"), guest_identity),
        )
    }

    /// Both loaded with the same console.
    fn started() -> (Session, System, Session, System) {
        let (mut host, mut guest) = pair(identity());
        let mut console = System::without_bios();
        let start = Instant::now();
        while !matches!(host.poll(), Some(Event::Joined)) {
            assert!(guest.poll().is_none() && start.elapsed() < Duration::from_secs(10));
        }
        let mut card = MemCard::formatted().image().to_vec();
        card[5000] = 7;
        host.start(&Start {
            delay: 3,
            state: console.save_state(),
            cards: [Some(card.clone()), None],
        });
        let Event::Begin(received) = event(&mut guest) else {
            panic!("no game");
        };
        assert!(host.holding() && !host.running());
        assert_eq!(received.delay, 3);
        assert_eq!(received.cards, [Some(card), None]);
        let mut other = System::without_bios();
        other.load_state(&received.state).unwrap();
        console.load_state(&received.state).unwrap();
        guest.ready();
        assert!(matches!(event(&mut host), Event::Running));
        (host, console, guest, other)
    }

    /// Runs one frame on a side once its inputs are there.
    fn frame(session: &mut Session, system: &mut System, buttons: u16) -> Option<[State; 2]> {
        assert!(!matches!(session.poll(), Some(Event::Ended(_))));
        let local = State {
            buttons,
            ..State::default()
        };
        let Turn { inputs, .. } = session.turn(local)?;
        apply(system, &inputs);
        system.run_frame();
        assert!(session.ran(system).is_none());
        Some(inputs)
    }

    #[test]
    fn both_consoles_get_the_same_inputs_and_stay_the_same() {
        let (mut host, mut first, mut guest, mut second) = started();
        let mut seen = [Vec::new(), Vec::new()];
        let start = Instant::now();
        while seen.iter().any(|inputs| inputs.len() < 250) {
            assert!(start.elapsed() < Duration::from_secs(30), "stuck");
            if seen[0].len() < 250
                && let Some(inputs) = frame(&mut host, &mut first, 1 << 3)
            {
                seen[0].push(inputs.map(|state| state.buttons));
            }
            if seen[1].len() < 250
                && let Some(inputs) = frame(&mut guest, &mut second, 1 << 14)
            {
                seen[1].push(inputs.map(|state| state.buttons));
            }
        }
        assert_eq!(seen[0], seen[1]);
        // Nothing for the delay, then each player in their own port.
        assert_eq!(seen[0][2], [0, 0]);
        assert_eq!(seen[0][3], [1 << 3, 1 << 14]);
        assert!(first.save_state() == second.save_state());
    }

    #[test]
    fn nobody_runs_ahead_of_the_other_by_more_than_the_delay() {
        let (mut host, mut first, _guest, _second) = started();
        let mut ran = 0;
        for _ in 0..50 {
            ran += u32::from(frame(&mut host, &mut first, 0).is_some());
        }
        assert_eq!(ran, 3);
    }

    #[test]
    fn a_console_that_differs_is_noticed() {
        let (mut host, _, mut guest, _) = started();
        let one = System::without_bios();
        let mut other = System::without_bios();
        other.cpu.set_reg(5, 1);
        host.frame = CHECK_EVERY;
        guest.frame = CHECK_EVERY;
        assert!(host.ran(&one).is_none());
        // The host's check may or may not have arrived yet.
        let ended = guest.ran(&other).unwrap_or_else(|| event(&mut guest));
        assert!(matches!(ended, Event::Ended(reason) if reason.contains("desync")));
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

    #[test]
    fn a_guest_without_the_disc_is_sent_it() {
        let has = Identity {
            disc: disc_identity(Some(&mut disc())),
            ..identity()
        };
        let mut host = Session::host(0, has).unwrap();
        let Phase::Listening(listener) = &host.phase else {
            unreachable!()
        };
        let address = format!("127.0.0.1:{}", listener.local_addr().unwrap().port());
        let mut guest = Session::join(
            &address,
            Identity {
                disc: 0,
                ..identity()
            },
        );
        let start = Instant::now();
        while !matches!(host.poll(), Some(Event::Wanted)) {
            assert!(guest.poll().is_none() && start.elapsed() < Duration::from_secs(10));
        }
        host.send_disc(|| Ok(disc()));
        while !matches!(host.poll(), Some(Event::Joined)) {
            assert!(guest.poll().is_none() && start.elapsed() < Duration::from_secs(10));
        }
        host.start(&Start {
            delay: 2,
            state: vec![1, 2, 3],
            cards: [None, None],
        });
        assert!(matches!(event(&mut guest), Event::Begin(_)));
        let mut received = guest.host_disc().flatten().expect("a disc");
        assert_eq!(received.length(), 300);
        assert_eq!(received.tracks(), disc().tracks());
        let (mut sent, mut got) = ([0; SECTOR_SIZE], [0; SECTOR_SIZE]);
        assert!(disc().read(299, &mut sent) && received.read(299, &mut got));
        assert!(sent == got);
    }

    /// Runs one side until it has had so many frames, noting what was done to
    /// the lid before which.
    fn advance(session: &mut Session, frames: u32, lids: &mut Vec<(u32, Lid)>) {
        let _ = session.poll();
        if session.frame >= frames {
            return;
        }
        let number = session.frame;
        if let Some(turn) = session.turn(State::default())
            && let Some(lid) = turn.lid
        {
            lids.push((number, lid));
        }
    }

    #[test]
    fn the_lid_moves_on_both_sides_before_the_same_frame() {
        let (mut host, _, mut guest, _) = started();
        let other = disc_identity(Some(&mut disc()));
        let (mut first, mut second) = (Vec::new(), Vec::new());
        let start = Instant::now();
        let run = |host: &mut Session,
                   guest: &mut Session,
                   frames,
                   first: &mut Vec<_>,
                   second: &mut Vec<_>| {
            while host.frame < frames || guest.frame < frames {
                assert!(start.elapsed() < Duration::from_secs(30), "stuck");
                advance(host, frames, first);
                advance(guest, frames, second);
            }
        };
        run(&mut host, &mut guest, 10, &mut first, &mut second);
        host.open_lid();
        run(&mut host, &mut guest, 30, &mut first, &mut second);
        // The guest has no such disc, so it is sent before the lid closes.
        host.close_lid(other, || Ok(disc()));
        assert!(host.sending());
        run(&mut host, &mut guest, 60, &mut first, &mut second);
        assert_eq!(first, second);
        assert_eq!(
            first.iter().map(|&(_, lid)| lid).collect::<Vec<_>>(),
            [Lid::Open, Lid::Close(other)]
        );
        assert_eq!(guest.disc(other).expect("a disc").length(), 300);
        // Once there, it is not sent again.
        host.close_lid(other, || panic!("sent twice"));
        assert!(!host.sending());
    }

    #[test]
    fn another_bios_is_refused() {
        let (mut host, mut guest) = pair(Identity {
            bios: 3,
            ..identity()
        });
        let start = Instant::now();
        let (mut at_host, mut at_guest) = (None, None);
        while at_host.is_none() || at_guest.is_none() {
            assert!(start.elapsed() < Duration::from_secs(10));
            at_host = at_host.or_else(|| host.poll());
            at_guest = at_guest.or_else(|| guest.poll());
        }
        for event in [at_host, at_guest] {
            assert!(matches!(event, Some(Event::Ended(reason)) if reason.contains("BIOS")));
        }
    }
}
