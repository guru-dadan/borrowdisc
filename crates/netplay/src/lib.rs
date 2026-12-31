//! Netplay over a local network, in lockstep, for a host and up to seven
//! guests.
//!
//! Each computer runs its own console. The host sends its console and memory
//! cards to a guest that joins; after that only the controllers cross the
//! network. Guests send their controller to the host, and the host sends every
//! console the controllers of each frame, so that all consoles stay the same.
//! An input is used a few frames after it is read, which is the time it has to
//! travel.
//!
//! The host says who holds which controller and who only watches, and need not
//! hold one itself. It does not wait for input that is late, but holds on to
//! what that controller did last. It never waits: a guest that falls a second
//! behind is given the game anew.
//!
//! A guest with another disc in the tray, or none, is sent the host's. It is
//! kept in memory only and is gone with the session. The lid is the host's.
//!
//! A host that uses the built-in BIOS also sends it to guests with another
//! one, so that different versions of it can play together.
//!
//! The crate knows nothing of windows or input devices: the program using it
//! gives it what its player holds, and gets the controllers of the next frame.

mod guest;
mod host;
#[cfg(test)]
mod tests;
mod wire;

use std::io;
use std::net::{IpAddr, Ipv4Addr, UdpSocket};

use borrowdisc_core::disc::{Disc, SECTOR_SIZE};
use borrowdisc_core::sio::PLAYERS;
use borrowdisc_core::system::System;

use guest::Guest;
use host::Host;

pub const PORT: u16 = 3334;
pub const DELAYS: std::ops::RangeInclusive<u8> = 1..=10;
pub const DEFAULT_DELAY: u8 = 2;
/// Guests a host takes.
pub const GUESTS: usize = 7;
/// The member number of the host.
pub const HOST: u32 = 0;

/// Frames between two comparisons of the consoles.
const CHECK_EVERY: u32 = 120;
/// Frames between two words from a guest on how far it is.
const REPORT_EVERY: u32 = 10;
/// Frames a guest may be behind the host before the host stops sending it
/// frames, and gives it the game anew once it has run those it has: one second.
/// The host itself never waits.
const MAX_LAG: u32 = 60;
/// The same for a guest that has not yet caught up since it was given the game,
/// which takes a moment.
const CATCHING_UP: u32 = 600;

/// Which builds can play together: those with the same number here, whatever
/// their version. Raise it when a change makes the emulation, the save state or
/// the messages differ from before; a test watches for most such changes.
pub const COMPAT: &str = "1";

/// What one player's controller is doing in a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct State {
    pub buttons: u16,
    /// Right x and y, then left x and y, as the controller sends them.
    pub sticks: [u8; 4],
    /// The Analog button was pressed.
    pub analog: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            buttons: 0,
            sticks: [0x80; 4],
            analog: false,
        }
    }
}

/// What the host does to the lid, and so to every console.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lid {
    Open,
    /// Close it on the disc with this identity; zero is an empty tray.
    Close(u64),
}

/// The next frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Turn {
    /// The controllers by player; `None` is unplugged.
    pub inputs: [Option<State>; PLAYERS],
    /// The multitap of each port.
    pub taps: [bool; 2],
    /// What to do to the lid before running the frame.
    pub lid: Option<Lid>,
}

/// What all must have the same.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    /// [`COMPAT`].
    pub compat: String,
    pub bios: u64,
    pub disc: u64,
    /// The BIOS itself, for a host to send to guests with another one. Only
    /// one that may be passed on, so one built into the program.
    pub shared_bios: Option<&'static [u8]>,
}

/// What the host's game begins with.
pub struct Start {
    pub delay: u8,
    /// A save state of the host's console.
    pub state: Vec<u8>,
    pub cards: [Option<Vec<u8>>; 2],
}

/// Someone in the game, as the host sees them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    /// [`HOST`] for the host.
    pub id: u32,
    pub name: String,
    /// The player whose controller this one holds; `None` only watches.
    pub seat: Option<usize>,
}

pub enum Event {
    /// The host: a guest waits for the game. Call [`Session::start`].
    Joined,
    /// The host: a guest is gone, for this reason.
    Left(String),
    /// The guest is to load this.
    Begin(Start),
    /// The guest is being sent another disc.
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

/// Gives the console the controllers of a frame. The lid is left to the
/// caller, who has the discs.
pub fn apply(system: &mut System, turn: &Turn) {
    let sio = &mut system.bus.sio;
    for (port, &tap) in turn.taps.iter().enumerate() {
        sio.set_multitap(port, tap);
    }
    for (player, state) in turn.inputs.iter().enumerate() {
        sio.set_pad(player, state.map(|state| state.buttons));
        if let Some(state) = state {
            sio.set_sticks(player, state.sticks);
            if state.analog {
                sio.toggle_analog(player);
            }
        }
    }
}

enum Side {
    Host(Box<Host>),
    Guest(Box<Guest>),
}

pub struct Session(Side);

impl Session {
    /// Lets others join.
    pub fn host(port: u16, identity: Identity) -> io::Result<Self> {
        Host::new(port, identity).map(|host| Self(Side::Host(Box::new(host))))
    }

    pub fn join(address: &str, identity: Identity) -> Self {
        Self(Side::Guest(Box::new(Guest::new(address, identity))))
    }

    pub fn is_host(&self) -> bool {
        matches!(self.0, Side::Host(_))
    }

    /// Whether the consoles are in step: for the host, once someone joined.
    pub fn running(&self) -> bool {
        match &self.0 {
            Side::Host(host) => host.running(),
            Side::Guest(guest) => guest.running(),
        }
    }

    /// Looks for news from the network.
    pub fn poll(&mut self) -> Option<Event> {
        match &mut self.0 {
            Side::Host(host) => host.poll(),
            Side::Guest(guest) => guest.poll(),
        }
    }

    /// The next frame, or `None` while it cannot be run yet. `local` is what
    /// this computer's player holds now.
    pub fn turn(&mut self, local: State) -> Option<Turn> {
        match &mut self.0 {
            Side::Host(host) => host.turn(local),
            Side::Guest(guest) => guest.turn(local),
        }
    }

    /// Call after running the frame. Now and then the consoles are compared.
    pub fn ran(&mut self, system: &System) {
        match &mut self.0 {
            Side::Host(host) => host.ran(system),
            Side::Guest(guest) => guest.ran(system),
        }
    }

    /// Frames that have arrived and wait to be run. A console with several is
    /// behind and is to hurry.
    pub fn backlog(&self) -> usize {
        match &self.0 {
            Side::Host(_) => 0,
            Side::Guest(guest) => guest.backlog(),
        }
    }

    /// The player whose controller this computer holds, if any.
    pub fn seat(&self) -> Option<usize> {
        match &self.0 {
            Side::Host(host) => host.seat,
            Side::Guest(guest) => guest.seat,
        }
    }

    pub fn status(&self) -> String {
        match &self.0 {
            Side::Host(host) => host.status(),
            Side::Guest(guest) => guest.status(),
        }
    }

    /// The host: the multitaps of its console, which decide how many can hold
    /// a controller.
    pub fn set_taps(&mut self, taps: [bool; 2]) {
        if let Side::Host(host) = &mut self.0 {
            host.set_taps(taps);
        }
    }

    /// The host: everyone in the game, itself first. Empty for a guest.
    pub fn members(&self) -> Vec<Member> {
        match &self.0 {
            Side::Host(host) => host.members(),
            Side::Guest(_) => Vec::new(),
        }
    }

    /// The host: gives a member a controller, or has them watch. Whoever held
    /// it gets what this member had.
    pub fn set_seat(&mut self, id: u32, seat: Option<usize>) {
        if let Side::Host(host) = &mut self.0 {
            host.set_seat(id, seat);
        }
    }

    /// The host: whether a guest waits for the game.
    pub fn guest_waiting(&self) -> bool {
        matches!(&self.0, Side::Host(host) if host.guest_waiting())
    }

    /// The host: sends the game to every guest, those already playing too, so
    /// that all go on from the same. The host is to load it as well. `open`
    /// gives the disc in the tray, for those without it.
    pub fn start(
        &mut self,
        start: &Start,
        open: impl Fn() -> Result<Disc, String> + Send + Sync + 'static,
    ) {
        if let Side::Host(host) = &mut self.0 {
            host.start(start, std::sync::Arc::new(open));
        }
    }

    /// The host: opens the lid of every console.
    pub fn open_lid(&mut self) {
        if let Side::Host(host) = &mut self.0 {
            host.open_lid();
        }
    }

    /// The host: closes the lid of every console on the disc with this
    /// identity. Those who do not have it are sent it while the others play
    /// on, and then wait in [`Session::guest_waiting`] for the game.
    pub fn close_lid(
        &mut self,
        disc: u64,
        open: impl Fn() -> Result<Disc, String> + Send + Sync + 'static,
    ) {
        if let Side::Host(host) = &mut self.0 {
            host.close_lid(disc, std::sync::Arc::new(open));
        }
    }

    /// The guest, with another disc than the host: what to play instead of its
    /// own. `Some(None)` is an empty tray.
    pub fn host_disc(&self) -> Option<Option<Disc>> {
        match &self.0 {
            Side::Host(_) => None,
            Side::Guest(guest) => guest.host_disc(),
        }
    }

    /// The guest, with another BIOS than the host: what to start the console
    /// with in place of its own.
    pub fn host_bios(&self) -> Option<&[u8]> {
        match &self.0 {
            Side::Host(_) => None,
            Side::Guest(guest) => guest.host_bios.as_deref(),
        }
    }

    /// The guest: a disc the host has sent.
    pub fn disc(&self, disc: u64) -> Option<Disc> {
        match &self.0 {
            Side::Host(_) => None,
            Side::Guest(guest) => guest.disc(disc),
        }
    }

    /// The identity of the disc this computer had in the tray at the start.
    pub fn own_disc(&self) -> u64 {
        match &self.0 {
            Side::Host(host) => host.identity.disc,
            Side::Guest(guest) => guest.identity.disc,
        }
    }
}
