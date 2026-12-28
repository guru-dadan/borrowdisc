//! CD-ROM controller and drive, including the lid.
//!
//! Source: <https://psx-spx.consoledev.net/cdromdrive/>

mod audio;

pub use audio::CdAudio;

use std::collections::VecDeque;

use crate::CPU_CLOCK_HZ;
use crate::disc::{Disc, PREGAP, SECTOR_SIZE, SECTORS_PER_SECOND, Track, from_bcd, msf, to_bcd};
use crate::irq::{self, Irq};

const INT_DATA: u8 = 1;
const INT_COMPLETE: u8 = 2;
const INT_ACK: u8 = 3;
const INT_END: u8 = 4;
const INT_ERROR: u8 = 5;

const STAT_ERROR: u8 = 1 << 0;
const STAT_MOTOR: u8 = 1 << 1;
const STAT_SEEK_ERROR: u8 = 1 << 2;
const STAT_ID_ERROR: u8 = 1 << 3;
pub const STAT_SHELL_OPEN: u8 = 1 << 4;
const STAT_READ: u8 = 1 << 5;
const STAT_SEEK: u8 = 1 << 6;
const STAT_PLAY: u8 = 1 << 7;

const ERROR_SEEK: u8 = 0x04;
const ERROR_LID: u8 = 0x08;
const ERROR_PARAMETER: u8 = 0x10;
const ERROR_COUNT: u8 = 0x20;
const ERROR_COMMAND: u8 = 0x40;
const ERROR_NOT_READY: u8 = 0x80;

const MODE_DOUBLE_SPEED: u8 = 1 << 7;
const MODE_XA_ADPCM: u8 = 1 << 6;
const MODE_XA_FILTER: u8 = 1 << 3;
const MODE_REPORT: u8 = 1 << 2;
const MODE_AUTO_PAUSE: u8 = 1 << 1;
const MODE_WHOLE_SECTOR: u8 = 1 << 5;
const MODE_CDDA: u8 = 1 << 0;

// Average delays in CPU cycles, as measured in psx-spx.
const ACK_DELAY: u32 = 0xC4E1;
const INIT_ACK_DELAY: u32 = 0x1_3CCE;
const GET_ID_DELAY: u32 = 0x4A00;
const PAUSE_DELAY: u32 = 0x21_181C;
const PAUSE_DOUBLE_DELAY: u32 = 0x10_BD93;
const PAUSE_IDLE_DELAY: u32 = 0x1DF2;
const STOP_DELAY: u32 = 0xD3_8ACA;
const STOP_DOUBLE_DELAY: u32 = 0x18A_6076;
const STOP_IDLE_DELAY: u32 = 0x1D7B;
const SECTOR_DELAY: u32 = CPU_CLOCK_HZ / SECTORS_PER_SECOND;

// UNVERIFIED: psx-spx says these depend on the mechanism and gives no figure.
const SEEK_DELAY: u32 = CPU_CLOCK_HZ / 10;
const MOTOR_DELAY: u32 = CPU_CLOCK_HZ / 10;
/// Time from closing the lid until the table of contents is read.
pub const SPIN_UP_DELAY: u32 = CPU_CLOCK_HZ;
/// The end of that time, when the motor turns and the drive is reading the
/// table of contents.
// UNVERIFIED: the share of the spin-up this takes.
const CONTENTS_DELAY: u32 = SPIN_UP_DELAY / 2;
/// How long the disc keeps turning after the lid is opened.
// UNVERIFIED: the hardware log of ps1-tests `cdrom/disc-swap` shows the motor
// bit still set on the first Getstat after opening, but not for how long.
const SPIN_DOWN_DELAY: u32 = CPU_CLOCK_HZ / 4;

/// Sectors passed over after each one played, per step of the scan speed.
// UNVERIFIED: psx-spx gives no figure, only that sending the command again
// makes it faster.
const SCAN_SKIP: u32 = 8;
const FASTEST_SCAN: i8 = 4;

/// Submode bits of a sector that goes to the audio decoder: audio and real time.
const SUBMODE_XA: u8 = 0x44;

/// The drive, as seen by someone looking at the console.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriveState {
    Open,
    SpinningUp,
    Empty,
    Ready,
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Activity {
    Idle,
    Reading,
    Playing,
    /// Playing while skipping, forward for a positive speed. Kept last, so
    /// that states saved without it still load.
    Scanning(i8),
}

impl Activity {
    fn plays(self) -> bool {
        matches!(self, Self::Playing | Self::Scanning(_))
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Response {
    interrupt: u8,
    bytes: Vec<u8>,
    /// The sector that becomes readable with a data interrupt.
    #[serde(with = "crate::state::optional_sector")]
    sector: Option<Box<[u8; SECTOR_SIZE]>>,
}

/// What a second response does when its time comes.
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
enum Later {
    Complete,
    /// Stop the motor, then complete.
    Stopped,
    Identify,
    SeekFailed,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Cdrom {
    #[serde(skip)]
    disc: Option<Disc>,
    lid_open: bool,
    /// Cycles left until the drive is ready after closing the lid.
    spin_up: u32,
    /// Cycles left until a disc stops turning under an opened lid.
    spin_down: u32,
    /// Stays set after closing until `Getstat` reads it.
    shell_opened: bool,
    motor: bool,
    activity: Activity,
    mode: u8,
    filter: [u8; 2],
    /// Target set by `Setloc` and not yet used.
    target: Option<u32>,
    position: u32,
    /// Header and subheader of the last sector read.
    last_header: [u8; 8],

    index: u8,
    parameters: Vec<u8>,
    command: Option<(u8, u32)>,
    later: Option<(Later, u32)>,
    /// Cycles until the next sector arrives.
    read_delay: u32,
    queue: VecDeque<Response>,
    interrupt: u8,
    interrupt_mask: u8,
    irq_line: bool,
    result: [u8; 16],
    result_length: usize,
    result_position: usize,
    #[serde(with = "crate::state::sector")]
    sector: Box<[u8; SECTOR_SIZE]>,
    data: Vec<u8>,
    data_position: usize,
    /// Sound on its way to the SPU.
    pub audio: CdAudio,
    /// The track that `Play` is in, for auto pause.
    play_track: u8,
    #[serde(skip)]
    pub trace: crate::trace::Log,
}

impl Default for Cdrom {
    fn default() -> Self {
        Self {
            disc: None,
            lid_open: false,
            spin_up: 0,
            spin_down: 0,
            shell_opened: false,
            motor: false,
            activity: Activity::Idle,
            mode: 0,
            filter: [0; 2],
            target: None,
            position: 0,
            last_header: [0; 8],
            index: 0,
            parameters: Vec::new(),
            command: None,
            later: None,
            read_delay: 0,
            queue: VecDeque::new(),
            interrupt: 0,
            interrupt_mask: 0,
            irq_line: false,
            result: [0; 16],
            result_length: 0,
            result_position: 0,
            sector: Box::new([0; SECTOR_SIZE]),
            data: Vec::new(),
            data_position: 0,
            audio: CdAudio::default(),
            play_track: 0,
            trace: Default::default(),
        }
    }
}

impl Cdrom {
    /// Puts the image of the disc a loaded state was made with in the drive,
    /// leaving the drive as the state has it.
    pub fn attach(&mut self, disc: Option<Disc>) {
        self.disc = disc;
    }

    /// Moves the disc of another drive into this one, for a loaded state.
    pub(crate) fn take_disc(&mut self, from: &mut Cdrom) {
        self.disc = from.disc.take();
    }

    /// For the debugging tools: the mode, the interrupt waiting and the sector
    /// under the head.
    pub(crate) fn peek(&self) -> [(&'static str, u32); 3] {
        [
            ("Mode", u32::from(self.mode)),
            ("Interrupt", u32::from(self.interrupt)),
            ("Sector", self.position),
        ]
    }

    pub fn state(&self) -> DriveState {
        if self.lid_open {
            DriveState::Open
        } else if self.spin_up > 0 {
            DriveState::SpinningUp
        } else if self.disc.is_none() {
            DriveState::Empty
        } else {
            DriveState::Ready
        }
    }

    /// Puts a disc in before power on: the lid is closed and the motor runs.
    pub fn load(&mut self, disc: Option<Disc>) {
        self.lid_open = false;
        self.spin_up = 0;
        self.spin_down = 0;
        self.motor = disc.is_some();
        self.disc = disc;
    }

    /// Opens the lid, at any time.
    pub fn open_lid(&mut self) {
        if self.lid_open {
            return;
        }
        let turning = self.motor;
        self.lid_open = true;
        self.shell_opened = true;
        self.spin_up = 0;
        self.motor = false;
        self.activity = Activity::Idle;
        self.audio.stop();
        self.later = None;
        self.queue.clear();
        // Sent whether or not a command is running, but not by a drive that
        // was stopped first. UNVERIFIED: psx-spx does not say either way. The
        // CDX 3 cheat disc stops the motor and then waits for the lid through
        // the kernel, which gives up for good on an error interrupt.
        if turning {
            self.spin_down = SPIN_DOWN_DELAY;
            // Only the error bit, as in the hardware log of `cdrom/disc-swap`.
            // psx-spx says the shell bit is set here as well.
            self.send(INT_ERROR, vec![STAT_ERROR, ERROR_LID]);
        }
    }

    /// Changes the disc in the tray. Only works while the lid is open.
    pub fn set_disc(&mut self, disc: Option<Disc>) -> bool {
        if self.lid_open {
            self.disc = disc;
        }
        self.lid_open
    }

    pub fn close_lid(&mut self) {
        if !self.lid_open {
            return;
        }
        self.lid_open = false;
        self.spin_up = SPIN_UP_DELAY;
        self.spin_down = 0;
        self.position = 0;
        self.target = None;
    }

    pub fn tick(&mut self, cycles: u32, irq: &mut Irq) {
        self.spin_down = self.spin_down.saturating_sub(cycles);
        if self.spin_up > 0 {
            self.spin_up = self.spin_up.saturating_sub(cycles);
            if self.spin_up == 0 {
                self.motor = self.disc.is_some();
            }
        }
        if let Some((command, delay)) = self.command {
            let delay = delay.saturating_sub(cycles);
            // A command is answered only once the previous interrupt has been
            // acknowledged.
            if delay == 0 && self.interrupt == 0 && self.queue.is_empty() {
                self.command = None;
                self.execute(command);
                self.parameters.clear();
            } else {
                self.command = Some((command, delay));
            }
        }
        if let Some((later, delay)) = self.later {
            let delay = delay.saturating_sub(cycles);
            if delay == 0 {
                self.later = None;
                self.finish(later);
            } else {
                self.later = Some((later, delay));
            }
        }
        if self.activity != Activity::Idle {
            self.read_delay = self.read_delay.saturating_sub(cycles);
            if self.read_delay == 0 {
                if self.activity == Activity::Reading {
                    self.read_next_sector();
                } else {
                    self.play_next_sector();
                }
            }
        }
        self.deliver();
        self.update_irq(irq);
    }

    fn deliver(&mut self) {
        if self.interrupt != 0 {
            return;
        }
        let Some(response) = self.queue.pop_front() else {
            return;
        };
        self.interrupt = response.interrupt;
        self.trace.add(
            crate::trace::Kind::Response,
            response.interrupt,
            response.bytes.iter().map(|&byte| u32::from(byte)),
        );
        self.result = [0; 16];
        self.result_length = response.bytes.len().min(16);
        self.result[..self.result_length].copy_from_slice(&response.bytes[..self.result_length]);
        self.result_position = 0;
        if let Some(sector) = response.sector {
            self.sector = sector;
        }
    }

    /// The interrupt is raised when the line goes from low to high.
    fn update_irq(&mut self, irq: &mut Irq) {
        let line = self.interrupt & self.interrupt_mask != 0;
        if line && !self.irq_line {
            irq.raise(irq::CDROM);
        }
        self.irq_line = line;
    }

    fn send(&mut self, interrupt: u8, bytes: Vec<u8>) {
        self.queue.push_back(Response {
            interrupt,
            bytes,
            sector: None,
        });
    }

    fn stat(&self) -> u8 {
        let mut stat = match self.activity {
            Activity::Idle => 0,
            Activity::Reading => STAT_READ,
            Activity::Playing | Activity::Scanning(_) => STAT_PLAY,
        };
        if self.motor || self.spin_down > 0 {
            stat |= STAT_MOTOR;
        }
        if self.shell_opened {
            stat |= STAT_SHELL_OPEN;
        }
        // The CDX 3 cheat disc waits for this after the lid is closed.
        if self.disc.is_some() && (1..=CONTENTS_DELAY).contains(&self.spin_up) {
            stat |= STAT_MOTOR | STAT_SEEK;
        }
        stat
    }

    fn acknowledge(&mut self) {
        let stat = self.stat();
        self.send(INT_ACK, vec![stat]);
    }

    fn fail(&mut self, code: u8) {
        let stat = self.stat() | STAT_ERROR;
        self.send(INT_ERROR, vec![stat, code]);
    }

    fn ready(&self) -> bool {
        self.state() == DriveState::Ready
    }

    fn pause_delay(&self) -> u32 {
        if self.activity == Activity::Idle {
            PAUSE_IDLE_DELAY
        } else if self.mode & MODE_DOUBLE_SPEED != 0 {
            PAUSE_DOUBLE_DELAY
        } else {
            PAUSE_DELAY
        }
    }

    fn sector_delay(&self) -> u32 {
        if self.mode & MODE_DOUBLE_SPEED != 0 {
            SECTOR_DELAY / 2
        } else {
            SECTOR_DELAY
        }
    }

    /// Moves to the `Setloc` target. Returns whether the head had to move.
    fn seek(&mut self) -> bool {
        match self.target.take() {
            Some(target) => {
                let moved = target != self.position;
                self.position = target;
                moved
            }
            None => false,
        }
    }

    fn execute(&mut self, command: u8) {
        let parameters = self.parameters.clone();
        let count = parameters.len();
        self.trace.add(
            crate::trace::Kind::Command,
            command,
            parameters.iter().map(|&byte| u32::from(byte)),
        );
        let allowed = match command {
            0x02 => count == 3,
            0x0D => count == 2,
            0x0E | 0x12 | 0x14 => count == 1,
            0x03 => count <= 1,
            0x19 => count >= 1,
            // Reset accepts anything.
            0x1C => true,
            _ => count == 0,
        };
        let known = matches!(
            command,
            0x01..=0x16 | 0x19..=0x1C | 0x1E
        );
        if !known {
            return self.fail(ERROR_COMMAND);
        }
        if !allowed {
            return self.fail(ERROR_COUNT);
        }
        // These need a disc that is ready to be read.
        let needs_disc = matches!(command, 0x03..=0x07 | 0x10..=0x16 | 0x1B | 0x1E);
        if needs_disc && !self.ready() {
            return self.fail(ERROR_NOT_READY);
        }
        match command {
            // Getstat also forgets that the lid was opened, once it is closed.
            0x01 => {
                self.acknowledge();
                self.shell_opened = self.lid_open;
            }
            0x02 => self.set_location(&parameters),
            0x03 => self.play(parameters.first().copied()),
            0x04 => self.scan(1),
            0x05 => self.scan(-1),
            0x06 | 0x1B => {
                self.motor = true;
                self.acknowledge();
                let seek = if self.seek() { SEEK_DELAY } else { 0 };
                self.activity = Activity::Reading;
                self.read_delay = seek + self.sector_delay();
            }
            0x07 => {
                if self.motor {
                    return self.fail(ERROR_COUNT);
                }
                self.acknowledge();
                self.motor = true;
                self.later = Some((Later::Complete, MOTOR_DELAY));
            }
            0x08 => {
                let delay = if !self.motor {
                    STOP_IDLE_DELAY
                } else if self.mode & MODE_DOUBLE_SPEED != 0 {
                    STOP_DOUBLE_DELAY
                } else {
                    STOP_DELAY
                };
                self.activity = Activity::Idle;
                self.audio.stop();
                self.position = 0;
                self.acknowledge();
                self.later = Some((Later::Stopped, delay));
            }
            0x09 => {
                let delay = self.pause_delay();
                // The first response still shows what was going on.
                self.acknowledge();
                self.activity = Activity::Idle;
                self.audio.stop();
                self.queue.retain(|response| response.interrupt != INT_DATA);
                self.later = Some((Later::Complete, delay));
            }
            0x0A => {
                self.acknowledge();
                // UNVERIFIED: the BIOS kernel gives up and repeats Init if the
                // second response is slow while the motor already spins.
                let delay = if self.motor {
                    INIT_ACK_DELAY
                } else {
                    MOTOR_DELAY
                };
                self.mode = 0x20;
                self.activity = Activity::Idle;
                self.audio.stop();
                self.audio.set_muted(false);
                self.motor = self.ready();
                self.target = None;
                self.later = Some((Later::Complete, delay));
            }
            0x0B | 0x0C => {
                self.audio.set_muted(command == 0x0B);
                self.acknowledge();
            }
            0x0D => {
                self.filter = [parameters[0], parameters[1]];
                self.acknowledge();
            }
            0x0E => {
                self.mode = parameters[0];
                self.acknowledge();
            }
            0x0F => {
                let [file, channel] = self.filter;
                let bytes = vec![self.stat(), self.mode, 0, file, channel];
                self.send(INT_ACK, bytes);
            }
            0x10 => {
                if self.activity.plays() {
                    return self.fail(ERROR_NOT_READY);
                }
                self.send(INT_ACK, self.last_header.to_vec());
            }
            0x11 => self.get_location(),
            0x12 => self.set_session(parameters[0]),
            0x13 | 0x14 => self.table_of_contents(command, &parameters),
            0x15 | 0x16 => {
                self.activity = Activity::Idle;
                self.motor = true;
                let stat = self.stat() | STAT_SEEK;
                self.send(INT_ACK, vec![stat]);
                let past_end = self
                    .target
                    .is_some_and(|t| self.disc.as_ref().is_some_and(|d| t >= d.length()));
                self.seek();
                let later = if past_end {
                    Later::SeekFailed
                } else {
                    Later::Complete
                };
                self.later = Some((later, SEEK_DELAY));
            }
            0x19 => self.test(parameters[0]),
            0x1A => self.get_id(),
            0x1C => {
                self.mode = 0;
                self.activity = Activity::Idle;
                self.target = None;
                self.later = None;
                self.acknowledge();
            }
            0x1E => {
                self.acknowledge();
                self.later = Some((Later::Complete, SPIN_UP_DELAY));
            }
            _ => unreachable!("checked above"),
        }
    }

    /// Plays from the given track, else from a pending `Setloc` target, else from
    /// where the head is.
    fn play(&mut self, track: Option<u8>) {
        let seek = if self.seek() { SEEK_DELAY } else { 0 };
        let track = track.and_then(from_bcd);
        if let Some(disc) = &self.disc {
            let found = disc.tracks().iter().find(|t| Some(t.number) == track);
            if let Some(found) = found {
                self.position = found.start;
            }
            self.play_track = disc.track_at(self.position).number;
        }
        self.motor = true;
        self.activity = Activity::Playing;
        self.read_delay = seek + self.sector_delay();
        self.acknowledge();
    }

    /// Fast forward and backward, which only work on a disc that is playing.
    /// `Play` returns to normal speed where the scan has got to.
    fn scan(&mut self, direction: i8) {
        let speed = match self.activity {
            Activity::Playing => 0,
            Activity::Scanning(speed) => speed,
            _ => return self.fail(ERROR_NOT_READY),
        };
        let faster = if speed.signum() == direction {
            (speed + direction).clamp(-FASTEST_SCAN, FASTEST_SCAN)
        } else {
            direction
        };
        self.activity = Activity::Scanning(faster);
        self.acknowledge();
    }

    /// Moves the head on after a sector has been played.
    fn advance(&mut self) {
        let Activity::Scanning(speed) = self.activity else {
            self.position += 1;
            return;
        };
        let skip = SCAN_SKIP * u32::from(speed.unsigned_abs());
        if speed > 0 {
            self.position += 1 + skip;
            return;
        }
        // Backward ends in normal play at the start of the first track.
        let start = self.disc.as_ref().and_then(|d| d.tracks().first());
        let start = start.map_or(0, |track| track.start);
        if self.position.saturating_sub(start) <= skip {
            self.position = start;
            self.activity = Activity::Playing;
        } else {
            self.position -= skip;
        }
    }

    fn play_next_sector(&mut self) {
        self.read_delay = self.sector_delay();
        let mut sector = Box::new([0; SECTOR_SIZE]);
        let Some(disc) = &mut self.disc else {
            return;
        };
        let track = disc.track_at(self.position);
        if !disc.read(self.position, &mut sector) {
            // The end of the disc stops the motor.
            self.activity = Activity::Idle;
            self.motor = false;
            let stat = self.stat();
            return self.send(INT_END, vec![stat]);
        }
        if self.mode & MODE_AUTO_PAUSE != 0 && track.number != self.play_track {
            self.activity = Activity::Idle;
            let stat = self.stat();
            return self.send(INT_END, vec![stat]);
        }
        let position = self.position;
        let scanning = matches!(self.activity, Activity::Scanning(_));
        self.advance();
        // A data track is silent. So is a scan: psx-spx calls its sound very
        // muffled and almost inaudible.
        if track.audio && !scanning {
            self.audio.push_cdda(&sector);
        }
        if self.mode & MODE_REPORT != 0 {
            self.report(position, track, &sector);
        }
    }

    /// Every tenth sector, tells where playback is: alternately on the disc and
    /// within the track.
    fn report(&mut self, position: u32, track: Track, sector: &[u8; SECTOR_SIZE]) {
        let absolute = msf(position + PREGAP);
        if absolute[2] & 0x0F != 0 {
            return;
        }
        let time = if absolute[2] & 0x10 == 0 {
            absolute
        } else {
            let [minutes, seconds, frames] = msf(position.abs_diff(track.start));
            [minutes, seconds | 0x80, frames]
        };
        // UNVERIFIED: the peak is that of this sector's left channel.
        let peak = sector
            .as_chunks::<4>()
            .0
            .iter()
            .map(|frame| i16::from_le_bytes([frame[0], frame[1]]).unsigned_abs())
            .max()
            .unwrap_or(0)
            .min(0x7FFF);
        let [peak_low, peak_high] = peak.to_le_bytes();
        let index = u8::from(position >= track.start);
        let bytes = vec![
            self.stat(),
            to_bcd(track.number),
            index,
            time[0],
            time[1],
            time[2],
            peak_low,
            peak_high,
        ];
        self.queue.retain(|response| response.interrupt != INT_DATA);
        self.send(INT_DATA, bytes);
    }

    fn set_location(&mut self, parameters: &[u8]) {
        let time: Vec<u32> = parameters
            .iter()
            .filter_map(|&value| from_bcd(value).map(u32::from))
            .collect();
        match time[..] {
            [minutes, seconds, frames] if seconds < 60 && frames < SECTORS_PER_SECOND => {
                let sectors = (minutes * 60 + seconds) * SECTORS_PER_SECOND + frames;
                self.target = Some(sectors.saturating_sub(PREGAP));
                self.acknowledge();
            }
            _ => self.fail(ERROR_PARAMETER),
        }
    }

    fn get_location(&mut self) {
        let Some(disc) = &self.disc else {
            return self.fail(ERROR_NOT_READY);
        };
        let track = disc.track_at(self.position);
        let [minutes, seconds, frames] = msf(self.position.abs_diff(track.start));
        let [disc_minutes, disc_seconds, disc_frames] = msf(self.position + PREGAP);
        let index = u8::from(self.position >= track.start);
        let bytes = vec![
            to_bcd(track.number),
            index,
            minutes,
            seconds,
            frames,
            disc_minutes,
            disc_seconds,
            disc_frames,
        ];
        self.send(INT_ACK, bytes);
    }

    fn set_session(&mut self, session: u8) {
        if session == 0 {
            return self.fail(ERROR_PARAMETER);
        }
        if self.activity != Activity::Idle {
            return self.fail(ERROR_NOT_READY);
        }
        self.acknowledge();
        // Images describe a single session.
        let later = if session == 1 {
            Later::Complete
        } else {
            Later::SeekFailed
        };
        self.later = Some((later, SEEK_DELAY));
    }

    fn table_of_contents(&mut self, command: u8, parameters: &[u8]) {
        let stat = self.stat();
        let Some(disc) = &self.disc else {
            return self.fail(ERROR_NOT_READY);
        };
        let tracks = disc.tracks();
        let (first, last) = (tracks[0].number, tracks[tracks.len() - 1].number);
        if command == 0x13 {
            return self.send(INT_ACK, vec![stat, to_bcd(first), to_bcd(last)]);
        }
        let number = from_bcd(parameters[0]);
        // Track 0 means the end of the disc.
        let start = match number {
            Some(0) => Some(disc.length()),
            Some(number) => tracks.iter().find(|t| t.number == number).map(|t| t.start),
            None => None,
        };
        match start {
            Some(start) => {
                let [minutes, seconds, _] = msf(start + PREGAP);
                self.send(INT_ACK, vec![stat, minutes, seconds]);
            }
            None => self.fail(ERROR_PARAMETER),
        }
    }

    fn test(&mut self, function: u8) {
        match function {
            // UNVERIFIED: which of the listed controller versions an SCPH-1001
            // has is not stated; this is the vC1 (a) one.
            0x20 => self.send(INT_ACK, vec![0x95, 0x05, 0x16, 0xC1]),
            0x04 => self.acknowledge(),
            0x05 => {
                let stat = self.stat();
                self.send(INT_ACK, vec![stat, 0]);
            }
            _ => self.fail(ERROR_PARAMETER),
        }
    }

    fn get_id(&mut self) {
        match self.state() {
            DriveState::Open => {
                let stat = self.stat() | STAT_ERROR;
                self.send(INT_ERROR, vec![stat, ERROR_NOT_READY]);
            }
            DriveState::SpinningUp => self.send(INT_ERROR, vec![STAT_ERROR, ERROR_NOT_READY]),
            DriveState::Empty | DriveState::Ready => {
                self.acknowledge();
                self.later = Some((Later::Identify, GET_ID_DELAY));
            }
        }
    }

    fn finish(&mut self, later: Later) {
        match later {
            Later::Complete => {
                let stat = self.stat();
                self.send(INT_COMPLETE, vec![stat]);
            }
            Later::Stopped => {
                self.motor = false;
                let stat = self.stat();
                self.send(INT_COMPLETE, vec![stat]);
            }
            Later::Identify => self.identify(),
            Later::SeekFailed => {
                let stat = self.stat() | STAT_SEEK_ERROR;
                self.send(INT_ERROR, vec![stat, ERROR_SEEK]);
            }
        }
    }

    fn identify(&mut self) {
        let stat = self.stat();
        let Some(disc) = &mut self.disc else {
            return self.send(INT_ERROR, vec![0x08, 0x40, 0, 0, 0, 0, 0, 0]);
        };
        let audio = disc.tracks()[0].audio;
        match disc.license_region() {
            Some(region) if !audio => {
                let mut bytes = vec![stat, 0x00, 0x20, 0x00];
                bytes.extend_from_slice(region);
                self.send(INT_COMPLETE, bytes);
            }
            _ => {
                let (flags, kind) = if audio { (0x90, 0) } else { (0x80, 0x20) };
                let bytes = vec![stat | STAT_ID_ERROR, flags, kind, 0, 0, 0, 0, 0];
                self.send(INT_ERROR, bytes);
            }
        }
    }

    fn read_next_sector(&mut self) {
        self.read_delay = self.sector_delay();
        let mut sector = Box::new([0; SECTOR_SIZE]);
        let Some(disc) = &mut self.disc else {
            return;
        };
        let audio = disc.track_at(self.position).audio;
        if !disc.read(self.position, &mut sector) {
            self.activity = Activity::Idle;
            let stat = self.stat();
            return self.send(INT_END, vec![stat]);
        }
        if audio && self.mode & MODE_CDDA == 0 {
            self.activity = Activity::Idle;
            return self.fail(ERROR_COMMAND);
        }
        self.position += 1;
        self.last_header.copy_from_slice(&sector[12..20]);
        // XA-ADPCM sectors go to the SPU and not to the CPU.
        let audio_sector = sector[15] == 2 && sector[18] & SUBMODE_XA == SUBMODE_XA;
        let filtered = self.mode & MODE_XA_FILTER != 0;
        if audio_sector && self.mode & MODE_XA_ADPCM != 0 {
            let [file, channel] = self.filter;
            if !filtered || (sector[16] == file && sector[17] & 0x1F == channel) {
                return self.audio.push_xa(&sector);
            }
        }
        if audio_sector && filtered {
            return;
        }
        // A sector that was not collected in time is replaced by the new one.
        self.queue.retain(|response| response.interrupt != INT_DATA);
        let stat = self.stat();
        self.queue.push_back(Response {
            interrupt: INT_DATA,
            bytes: vec![stat],
            sector: Some(sector),
        });
    }

    fn data_ready(&self) -> bool {
        self.data_position < self.data.len()
    }

    /// Reads one byte from the data FIFO.
    pub fn read_data(&mut self) -> u8 {
        if let Some(&byte) = self.data.get(self.data_position) {
            self.data_position += 1;
            return byte;
        }
        // Past the end, one of the last bytes repeats.
        let back = if self.data.len() == 0x800 { 8 } else { 4 };
        self.data
            .len()
            .checked_sub(back)
            .map_or(0, |index| self.data[index])
    }

    /// Reads a register; `port` is the offset from 0x1F801800.
    pub fn read(&mut self, port: u32) -> u8 {
        match port & 3 {
            0 => {
                let mut status = self.index;
                if self.parameters.is_empty() {
                    status |= 0x08;
                }
                if self.parameters.len() < 16 {
                    status |= 0x10;
                }
                if self.result_position < self.result_length {
                    status |= 0x20;
                }
                if self.data_ready() {
                    status |= 0x40;
                }
                if self.command.is_some() {
                    status |= 0x80;
                }
                status
            }
            1 => {
                let byte = self.result[self.result_position % 16];
                self.result_position += 1;
                byte
            }
            2 => self.read_data(),
            _ if self.index & 1 == 0 => 0xE0 | self.interrupt_mask,
            _ => 0xE0 | self.interrupt,
        }
    }

    /// Writes a register; `port` is the offset from 0x1F801800.
    pub fn write(&mut self, port: u32, value: u8, irq: &mut Irq) {
        match (port & 3, self.index) {
            (0, _) => self.index = value & 3,
            (1, 0) => {
                let delay = if value == 0x0A {
                    INIT_ACK_DELAY
                } else {
                    ACK_DELAY
                };
                self.command = Some((value, delay));
            }
            (2, 0) => {
                if self.parameters.len() < 16 {
                    self.parameters.push(value);
                }
            }
            (2, 1) => self.interrupt_mask = value & 0x1F,
            (3, 0) => {
                if value & 0x80 == 0 {
                    self.data.clear();
                    self.data_position = 0;
                } else if !self.data_ready() {
                    self.load_data();
                }
            }
            (3, 1) => {
                self.interrupt &= !(value & 0x1F);
                if value & 0x40 != 0 {
                    self.parameters.clear();
                }
            }
            (2, 2) => self.audio.set_volume(0, value),
            (3, 2) => self.audio.set_volume(1, value),
            (1, 3) => self.audio.set_volume(2, value),
            (2, 3) => self.audio.set_volume(3, value),
            (3, 3) => self.audio.control(value),
            // Sound map registers.
            _ => {}
        }
        self.update_irq(irq);
    }

    fn load_data(&mut self) {
        // UNVERIFIED offsets: data of a Mode 2 Form 1 sector (or Mode 1), or
        // everything after the sync bytes.
        let range = if self.mode & MODE_WHOLE_SECTOR != 0 {
            12..SECTOR_SIZE
        } else if self.sector[15] == 1 {
            16..16 + 0x800
        } else {
            24..24 + 0x800
        };
        self.data = self.sector[range].to_vec();
        self.data_position = 0;
    }
}

#[cfg(test)]
mod tests;
