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
    let expected = vec![STAT_SHELL_OPEN | STAT_ERROR, ERROR_LID];
    assert_eq!(drive.response(), (INT_ERROR, expected));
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
