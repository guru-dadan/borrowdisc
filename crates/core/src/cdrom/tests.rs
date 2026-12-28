use super::*;
use crate::disc::{SectorSource, Track, raw_from_data};

/// A data disc whose sectors are filled with their own number.
struct Pattern {
    region: &'static str,
}

impl SectorSource for Pattern {
    fn read(&mut self, lba: u32, sector: &mut [u8; SECTOR_SIZE]) -> bool {
        let mut data = [lba as u8; 2048];
        if lba == 4 {
            data.fill(0);
            data[..self.region.len()].copy_from_slice(self.region.as_bytes());
        }
        raw_from_data(lba, &data, sector);
        true
    }
}

fn disc(region: &'static str) -> Option<Disc> {
    let track = Track {
        number: 1,
        audio: false,
        start: 0,
    };
    Disc::new(vec![track], 1000, Box::new(Pattern { region }))
}

const LICENSE: &str = "Licensed by Sony Computer Entertainment Amer ica";

struct Drive {
    cdrom: Cdrom,
    irq: Irq,
}

impl Drive {
    fn new(disc: Option<Disc>) -> Self {
        let mut drive = Self {
            cdrom: Cdrom::default(),
            irq: Irq::default(),
        };
        drive.cdrom.load(disc);
        drive.write(0, 1);
        drive.write(2, 0x1F);
        drive
    }

    fn write(&mut self, port: u32, value: u8) {
        self.cdrom.write(port, value, &mut self.irq);
    }

    fn command(&mut self, command: u8, parameters: &[u8]) {
        self.write(0, 0);
        for &parameter in parameters {
            self.write(2, parameter);
        }
        self.write(1, command);
    }

    /// Runs until the next interrupt, acknowledges it and returns it.
    fn response(&mut self) -> (u8, Vec<u8>) {
        for _ in 0..1_000_000 {
            self.cdrom.tick(100, &mut self.irq);
            self.write(0, 1);
            let interrupt = self.cdrom.read(3) & 0x1F;
            if interrupt == 0 {
                continue;
            }
            assert_ne!(self.irq.status & irq::CDROM, 0);
            let mut bytes = Vec::new();
            while self.cdrom.read(0) & 0x20 != 0 {
                bytes.push(self.cdrom.read(1));
            }
            self.write(3, 0x1F);
            self.irq.status = 0;
            return (interrupt, bytes);
        }
        panic!("no interrupt");
    }

    fn get_stat(&mut self) -> u8 {
        self.command(0x01, &[]);
        let (interrupt, bytes) = self.response();
        assert_eq!(interrupt, INT_ACK);
        bytes[0]
    }

    fn get_id(&mut self) -> (u8, Vec<u8>) {
        self.command(0x1A, &[]);
        let first = self.response();
        if first.0 == INT_ERROR {
            return first;
        }
        self.response()
    }

    fn first_data_byte(&mut self) -> u8 {
        self.write(0, 0);
        self.write(3, 0x80);
        let byte = self.cdrom.read(2);
        self.write(3, 0);
        byte
    }
}

#[test]
fn identifies_the_disc_in_the_tray() {
    let (interrupt, bytes) = Drive::new(disc(LICENSE)).get_id();
    assert_eq!(interrupt, INT_COMPLETE);
    assert_eq!(bytes, b"\x02\x00\x20\x00SCEA");

    let (interrupt, bytes) = Drive::new(disc("home made")).get_id();
    assert_eq!((interrupt, bytes[1]), (INT_ERROR, 0x80));

    let (interrupt, bytes) = Drive::new(None).get_id();
    assert_eq!((interrupt, &bytes[..2]), (INT_ERROR, &[0x08, 0x40][..]));
}

#[test]
fn reads_sectors_from_the_location_that_was_set() {
    let mut drive = Drive::new(disc(LICENSE));
    drive.command(0x02, &[0x00, 0x02, 0x16]);
    assert_eq!(drive.response().0, INT_ACK);
    drive.command(0x06, &[]);
    assert_eq!(drive.response().0, INT_ACK);
    for lba in [16, 17] {
        let (interrupt, bytes) = drive.response();
        assert_eq!((interrupt, bytes[0]), (INT_DATA, STAT_READ | STAT_MOTOR));
        assert_eq!(drive.first_data_byte(), lba);
    }
    drive.command(0x09, &[]);
    assert_eq!(drive.response().0, INT_ACK);
    assert_eq!(drive.response(), (INT_COMPLETE, vec![STAT_MOTOR]));
}

#[test]
fn opening_the_lid_while_reading_stops_with_an_error() {
    let mut drive = Drive::new(disc(LICENSE));
    drive.command(0x06, &[]);
    assert_eq!(drive.response().0, INT_ACK);
    assert_eq!(drive.response().0, INT_DATA);

    drive.cdrom.open_lid();
    assert_eq!(drive.response(), (INT_ERROR, vec![STAT_ERROR, ERROR_LID]));
    // The disc is still turning; the status then settles as on hardware.
    assert_eq!(drive.get_stat(), STAT_SHELL_OPEN | STAT_MOTOR);
    drive.cdrom.tick(SPIN_DOWN_DELAY, &mut drive.irq);
    // While open, reading the status does not clear the lid bit.
    assert_eq!(drive.get_stat(), STAT_SHELL_OPEN);
    assert_eq!(drive.get_stat(), STAT_SHELL_OPEN);
}

#[test]
fn swapping_a_disc_takes_time_and_is_remembered_until_getstat() {
    let mut drive = Drive::new(disc(LICENSE));
    assert!(!drive.cdrom.set_disc(None), "the lid is closed");

    drive.cdrom.open_lid();
    assert_eq!(drive.response().0, INT_ERROR);
    assert!(drive.cdrom.set_disc(disc("home made")));
    drive.cdrom.close_lid();
    assert_eq!(drive.cdrom.state(), DriveState::SpinningUp);
    assert_eq!(
        drive.get_id(),
        (INT_ERROR, vec![STAT_ERROR, ERROR_NOT_READY])
    );

    drive.cdrom.tick(SPIN_UP_DELAY, &mut drive.irq);
    assert_eq!(drive.cdrom.state(), DriveState::Ready);
    // The first Getstat still reports the lid, the next one does not.
    assert_eq!(drive.get_stat(), STAT_SHELL_OPEN | STAT_MOTOR);
    assert_eq!(drive.get_stat(), STAT_MOTOR);
    assert_eq!(drive.get_id().0, INT_ERROR);
}

#[test]
fn a_stopped_drive_opens_quietly_and_seeks_after_closing() {
    let mut drive = Drive::new(disc(LICENSE));
    drive.command(0x08, &[]);
    assert_eq!(drive.response().0, INT_ACK);
    assert_eq!(drive.response().0, INT_COMPLETE);

    drive.cdrom.open_lid();
    drive.cdrom.tick(SPIN_UP_DELAY, &mut drive.irq);
    assert_eq!(drive.irq.status, 0, "no error interrupt");
    assert_eq!(drive.get_stat(), STAT_SHELL_OPEN);

    drive.cdrom.close_lid();
    assert_eq!(drive.get_stat(), STAT_SHELL_OPEN);
    assert_eq!(drive.get_stat(), 0);
    drive.cdrom.tick(SPIN_UP_DELAY / 2, &mut drive.irq);
    assert_eq!(drive.get_stat(), STAT_MOTOR | STAT_SEEK);
    drive.cdrom.tick(SPIN_UP_DELAY / 2, &mut drive.irq);
    assert_eq!(drive.get_stat(), STAT_MOTOR);
}

#[test]
fn bad_commands_report_why() {
    let mut drive = Drive::new(None);
    for (command, parameters, code) in [
        (0x17, &[][..], ERROR_COMMAND),
        (0x02, &[0x00][..], ERROR_COUNT),
        (0x06, &[][..], ERROR_NOT_READY),
    ] {
        drive.command(command, parameters);
        let (interrupt, bytes) = drive.response();
        assert_eq!((interrupt, bytes[1]), (INT_ERROR, code));
    }
}

/// A sound disc of two tracks: every sample of a sector has the same value.
struct Music;

impl SectorSource for Music {
    fn read(&mut self, _: u32, sector: &mut [u8; SECTOR_SIZE]) -> bool {
        for sample in sector.as_chunks_mut::<2>().0 {
            *sample = 1000_i16.to_le_bytes();
        }
        true
    }
}

fn music() -> Option<Disc> {
    let track = |number, start| Track {
        number,
        audio: true,
        start,
    };
    Disc::new(vec![track(1, 0), track(2, 12)], 100, Box::new(Music))
}

/// A disc with nothing but XA-ADPCM sectors of file 1, channel 0.
struct Speech;

impl SectorSource for Speech {
    fn read(&mut self, lba: u32, sector: &mut [u8; SECTOR_SIZE]) -> bool {
        raw_from_data(lba, &[0x11; 2048], sector);
        sector[16..24].copy_from_slice(&[1, 0, 0x64, 0x01, 1, 0, 0x64, 0x01]);
        true
    }
}

#[test]
fn play_sends_the_track_to_the_audio_output() {
    let mut drive = Drive::new(music());
    drive.command(0x03, &[0x02]);
    assert_eq!(drive.response().0, INT_ACK);
    drive.cdrom.tick(SECTOR_DELAY * 2, &mut drive.irq);
    drive.cdrom.tick(SECTOR_DELAY, &mut drive.irq);
    assert_eq!(drive.cdrom.audio.next_frame(), [1000, 1000]);
    assert_eq!(drive.cdrom.position, 13 + 1);
}

#[test]
fn forward_skips_and_play_returns_to_normal_speed() {
    let mut drive = Drive::new(music());
    drive.command(0x04, &[]);
    let (interrupt, bytes) = drive.response();
    assert_eq!(
        (interrupt, bytes[1]),
        (INT_ERROR, ERROR_NOT_READY),
        "not playing"
    );

    drive.command(0x03, &[]);
    drive.response();
    drive.command(0x04, &[]);
    assert_eq!(drive.response().0, INT_ACK);
    let before = drive.cdrom.position;
    drive.cdrom.tick(SECTOR_DELAY, &mut drive.irq);
    assert_eq!(drive.cdrom.position, before + 1 + SCAN_SKIP);

    drive.command(0x03, &[]);
    drive.response();
    let before = drive.cdrom.position;
    drive.cdrom.tick(SECTOR_DELAY, &mut drive.irq);
    assert_eq!(drive.cdrom.position, before + 1);
}

#[test]
fn backward_ends_in_play_at_the_first_track() {
    let mut drive = Drive::new(music());
    drive.command(0x03, &[]);
    drive.response();
    drive.command(0x05, &[]);
    drive.response();
    for _ in 0..3 {
        drive.cdrom.tick(SECTOR_DELAY, &mut drive.irq);
    }
    assert!(matches!(drive.cdrom.activity, Activity::Playing));
    assert!(drive.cdrom.position < 4);
}

#[test]
fn mute_silences_and_demute_restores() {
    let mut drive = Drive::new(music());
    drive.command(0x03, &[]);
    drive.response();
    drive.command(0x0B, &[]);
    drive.response();
    drive.cdrom.tick(SECTOR_DELAY, &mut drive.irq);
    assert_eq!(drive.cdrom.audio.next_frame(), [0, 0]);
    drive.command(0x0C, &[]);
    drive.response();
    assert_eq!(drive.cdrom.audio.next_frame(), [1000, 1000]);
}

#[test]
fn auto_pause_stops_at_the_next_track() {
    let mut drive = Drive::new(music());
    drive.command(0x0E, &[MODE_AUTO_PAUSE]);
    drive.response();
    drive.command(0x03, &[]);
    drive.response();
    assert_eq!(drive.response().0, INT_END);
    assert_eq!(drive.cdrom.position, 12);
}

#[test]
fn the_volume_matrix_is_applied_on_request() {
    let mut drive = Drive::new(music());
    drive.command(0x03, &[]);
    drive.response();
    drive.cdrom.tick(SECTOR_DELAY * 2, &mut drive.irq);
    // Swap the sides off: left only, at half volume.
    for (index, port, value) in [(2, 2, 0x40), (2, 3, 0), (3, 1, 0), (3, 2, 0)] {
        drive.write(0, index);
        drive.write(port, value);
    }
    assert_eq!(drive.cdrom.audio.next_frame(), [1000, 1000]);
    drive.write(0, 3);
    drive.write(3, 0x20);
    assert_eq!(drive.cdrom.audio.next_frame(), [500, 0]);
}

#[test]
fn xa_sectors_play_instead_of_reaching_the_cpu() {
    let mut drive = Drive::new(Disc::new(
        vec![Track {
            number: 1,
            audio: false,
            start: 0,
        }],
        100,
        Box::new(Speech),
    ));
    drive.command(0x0E, &[MODE_XA_ADPCM]);
    drive.response();
    drive.command(0x06, &[]);
    drive.response();
    drive.cdrom.tick(SECTOR_DELAY * 2, &mut drive.irq);
    drive.cdrom.tick(SECTOR_DELAY, &mut drive.irq);
    assert_eq!(drive.cdrom.interrupt, 0);
    assert!((0..100).any(|_| drive.cdrom.audio.next_frame()[0] != 0));
}
