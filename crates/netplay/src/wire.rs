//! The messages, and the connection that carries them.

use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use borrowdisc_core::disc::{Disc, SECTOR_SIZE, SectorSource, Track};
use borrowdisc_core::sio::{MemCard, PLAYERS};

use crate::{DELAYS, Identity, Lid, PORT, Start, State, Turn};

const MAGIC: &[u8] = b"BDNP";
const PROTOCOL: u8 = 5;
/// A console and two cards are under 4 MB.
const LARGEST: usize = 16 << 20;
/// How long a connection stays open for reading once all is sent.
const LINGER: Duration = Duration::from_secs(2);
/// Sectors in one message of a disc.
const CHUNK: u32 = 256;
/// A hundred minutes, more than any CD holds.
const LONGEST_DISC: u32 = 100 * 60 * 75;
/// How long a write may take before the other side counts as gone.
const WRITE_LIMIT: Duration = Duration::from_secs(30);

/// A message that did not come over the network: sending failed.
pub const FAILED: u8 = 0;
pub const HELLO: u8 = 1;
pub const REFUSE: u8 = 2;
pub const START: u8 = 3;
pub const SEAT: u8 = 4;
pub const INPUT: u8 = 5;
pub const CHECK: u8 = 6;
pub const DISC: u8 = 7;
pub const SECTORS: u8 = 8;
pub const FRAME: u8 = 9;
pub const BIOS: u8 = 10;

/// Gives a disc to send, on the thread that sends it.
pub type Open = Arc<dyn Fn() -> Result<Disc, String> + Send + Sync>;

enum Job {
    Message(u8, Vec<u8>),
    /// The flag is set once the disc has gone out.
    Disc(Open, Arc<AtomicBool>),
}

/// The other side of a connection. It is read and written on threads of their
/// own, so that nobody ever waits for the network.
pub struct Peer {
    jobs: Sender<Job>,
    pub messages: Receiver<(u8, Vec<u8>)>,
    /// Set once nobody cares for a disc on its way.
    gone: Arc<AtomicBool>,
}

impl Peer {
    pub fn new(stream: TcpStream) -> io::Result<Self> {
        stream.set_nonblocking(false)?;
        stream.set_nodelay(true)?;
        stream.set_write_timeout(Some(WRITE_LIMIT))?;
        let mut reading = stream.try_clone()?;
        let (sender, messages) = mpsc::channel();
        let failures = sender.clone();
        thread::spawn(move || {
            while let Ok(message) = read_message(&mut reading) {
                if message.0 == FAILED {
                    break;
                }
                // Read on even when nobody listens any more: closing a socket
                // with unread data resets it, and what was said last is lost.
                let _ = sender.send(message);
            }
            // Tells that the connection is over, though the writer may still
            // hold the channel.
            let _ = sender.send((FAILED, Vec::new()));
        });
        let (jobs, queued) = mpsc::channel();
        let gone = Arc::new(AtomicBool::new(false));
        let cancelled = gone.clone();
        let mut writing = stream;
        thread::spawn(move || {
            // Ends once the peer is dropped and what it queued is out.
            while let Ok(job) = queued.recv() {
                let done = match job {
                    Job::Message(kind, payload) => {
                        write_message(&mut writing, kind, &payload).map_err(|e| e.to_string())
                    }
                    Job::Disc(open, sent) => open()
                        .and_then(|mut disc| write_disc(&mut writing, &mut disc, &cancelled))
                        .inspect(|()| sent.store(true, Ordering::Relaxed)),
                };
                if let Err(error) = done {
                    let _ = failures.send((FAILED, error.into_bytes()));
                    break;
                }
            }
            // Says that nothing more comes, then gives the other side time to
            // read what was said last before the reading thread is ended.
            let _ = writing.shutdown(Shutdown::Write);
            thread::sleep(LINGER);
            let _ = writing.shutdown(Shutdown::Both);
        });
        Ok(Self {
            jobs,
            messages,
            gone,
        })
    }

    pub fn send(&self, kind: u8, payload: Vec<u8>) {
        // A writer that is gone has said why.
        let _ = self.jobs.send(Job::Message(kind, payload));
    }

    /// Returns a flag that is set once the disc has gone out.
    pub fn send_disc(&self, open: Open) -> Arc<AtomicBool> {
        let sent = Arc::new(AtomicBool::new(false));
        let _ = self.jobs.send(Job::Disc(open, sent.clone()));
        sent
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        self.gone.store(true, Ordering::Relaxed);
    }
}

/// A host name or address, with or without a port.
pub fn resolve(address: &str) -> io::Result<SocketAddr> {
    let address = address.trim();
    let found = address
        .to_socket_addrs()
        .or_else(|_| (address, PORT).to_socket_addrs())?
        .find(SocketAddr::is_ipv4);
    found.ok_or_else(|| io::Error::other("no such address"))
}

/// A disc held in memory.
pub struct MemoryDisc(pub Arc<Vec<u8>>);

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
pub struct Arriving {
    pub tracks: Vec<Track>,
    pub length: u32,
    pub sectors: Vec<u8>,
}

impl Arriving {
    /// From the message that describes a disc.
    pub fn new(payload: &[u8]) -> Option<Self> {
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

    pub fn size(&self) -> usize {
        self.length as usize * SECTOR_SIZE
    }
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

fn write_disc(
    stream: &mut TcpStream,
    disc: &mut Disc,
    cancelled: &AtomicBool,
) -> Result<(), String> {
    let lost = |error: io::Error| error.to_string();
    write_message(stream, DISC, &disc_message(disc)).map_err(lost)?;
    let mut sector = [0; SECTOR_SIZE];
    let mut chunk = Vec::with_capacity(CHUNK as usize * SECTOR_SIZE);
    for lba in 0..disc.length() {
        if cancelled.load(Ordering::Relaxed) {
            return Ok(());
        }
        if !disc.read(lba, &mut sector) {
            return Err("Cannot read the disc.".to_owned());
        }
        chunk.extend_from_slice(&sector);
        if chunk.len() == chunk.capacity() || lba + 1 == disc.length() {
            write_message(stream, SECTORS, &chunk).map_err(lost)?;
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
pub struct Bytes<'a>(pub &'a [u8]);

impl<'a> Bytes<'a> {
    pub fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    pub fn u8(&mut self) -> Option<u8> {
        self.array::<1>().map(|bytes| bytes[0])
    }

    pub fn u32(&mut self) -> Option<u32> {
        self.array().map(u32::from_le_bytes)
    }

    pub fn u64(&mut self) -> Option<u64> {
        self.array().map(u64::from_le_bytes)
    }

    pub fn state(&mut self) -> Option<State> {
        Some(State {
            buttons: u16::from_le_bytes(self.array()?),
            sticks: self.array()?,
            analog: self.u8()? != 0,
        })
    }
}

pub fn push_state(payload: &mut Vec<u8>, state: &State) {
    payload.extend(state.buttons.to_le_bytes());
    payload.extend(state.sticks);
    payload.push(u8::from(state.analog));
}

pub fn hello(identity: &Identity) -> Vec<u8> {
    let mut payload = MAGIC.to_vec();
    payload.push(PROTOCOL);
    payload.extend(identity.bios.to_le_bytes());
    payload.extend(identity.disc.to_le_bytes());
    payload.push(u8::from(identity.shared_bios.is_some()));
    payload.extend(identity.compat.as_bytes());
    payload
}

/// What the other side said of itself.
pub struct Greeting {
    pub bios: u64,
    /// The disc in its tray.
    pub disc: u64,
    /// Whether it can send its BIOS.
    pub shares_bios: bool,
}

pub const OTHER_BIOS: &str = "All need the same BIOS.";

/// What the other side said, or why the two cannot play together. The BIOS is
/// left to the caller, as only the host can send one.
pub fn greeting(mine: &Identity, theirs: &[u8]) -> Result<Greeting, String> {
    let mut bytes = Bytes(theirs);
    let ours = bytes.take(MAGIC.len()) == Some(MAGIC) && bytes.u8() == Some(PROTOCOL);
    let (Some(bios), Some(disc)) = (bytes.u64(), bytes.u64()) else {
        return Err("The other side is not a BorrowDisc that can play with this one.".to_owned());
    };
    let shares_bios = bytes.u8() == Some(1);
    if !ours || bytes.0 != mine.compat.as_bytes() {
        Err("These versions of BorrowDisc cannot play together. Update all of them.".to_owned())
    } else {
        Ok(Greeting {
            bios,
            disc,
            shares_bios,
        })
    }
}

/// No controller.
const NOBODY: u8 = 0xFF;

pub fn seat_byte(seat: Option<usize>) -> u8 {
    seat.map_or(NOBODY, |seat| seat as u8)
}

pub fn read_seat(byte: u8) -> Option<usize> {
    Some(usize::from(byte)).filter(|&seat| seat < PLAYERS)
}

/// What comes before the game in the message that starts it.
pub struct Opening {
    /// Which start this is, so that what was said before it can be told apart.
    pub epoch: u32,
    pub seat: Option<usize>,
    /// The disc in the host's tray.
    pub disc: u64,
}

pub fn start_message(opening: &Opening, start: &Start) -> Vec<u8> {
    let mut payload = opening.epoch.to_le_bytes().to_vec();
    payload.push(seat_byte(opening.seat));
    payload.extend(opening.disc.to_le_bytes());
    payload.push(start.delay);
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

pub fn read_start(payload: &[u8]) -> Option<(Opening, Start)> {
    let mut bytes = Bytes(payload);
    let opening = Opening {
        epoch: bytes.u32()?,
        seat: read_seat(bytes.u8()?),
        disc: bytes.u64()?,
    };
    let delay = bytes.u8().filter(|delay| DELAYS.contains(delay))?;
    let length = bytes.u32()? as usize;
    let state = bytes.take(length)?.to_vec();
    let mut cards = [None, None];
    for card in &mut cards {
        if bytes.u8()? != 0 {
            *card = Some(bytes.take(MemCard::SIZE)?.to_vec());
        }
    }
    let start = Start {
        delay,
        state,
        cards,
    };
    Some((opening, start))
}

pub fn frame_message(epoch: u32, frame: u32, turn: &Turn) -> Vec<u8> {
    let mut payload = epoch.to_le_bytes().to_vec();
    payload.extend(frame.to_le_bytes());
    payload.push(u8::from(turn.taps[0]) | u8::from(turn.taps[1]) << 1);
    let (tag, disc) = match turn.lid {
        None => (0, 0),
        Some(Lid::Open) => (1, 0),
        Some(Lid::Close(disc)) => (2, disc),
    };
    payload.push(tag);
    payload.extend(disc.to_le_bytes());
    for input in &turn.inputs {
        payload.push(u8::from(input.is_some()));
        if let Some(state) = input {
            push_state(&mut payload, state);
        }
    }
    payload
}

/// The epoch, the number of the frame, and what it holds.
pub fn read_frame(payload: &[u8]) -> Option<(u32, u32, Turn)> {
    let mut bytes = Bytes(payload);
    let (epoch, frame) = (bytes.u32()?, bytes.u32()?);
    let taps = bytes.u8()?;
    let (tag, disc) = (bytes.u8()?, bytes.u64()?);
    let lid = match tag {
        0 => None,
        1 => Some(Lid::Open),
        _ => Some(Lid::Close(disc)),
    };
    let mut inputs = [None; PLAYERS];
    for input in &mut inputs {
        if bytes.u8()? != 0 {
            *input = Some(bytes.state()?);
        }
    }
    let turn = Turn {
        inputs,
        taps: [taps & 1 != 0, taps & 2 != 0],
        lid,
    };
    Some((epoch, frame, turn))
}
