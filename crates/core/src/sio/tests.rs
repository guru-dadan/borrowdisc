use super::memcard::{BAD_CHECKSUM, GOOD};
use super::*;

/// Sends the bytes as the kernel does, and returns the replies and how many
/// of them were acknowledged.
fn talk(sio: &mut Sio, port: u16, bytes: &[u8]) -> (Vec<u8>, usize) {
    let mut irq = Irq::default();
    let control = TX_ENABLE | SELECT | ACK_IRQ_ENABLE | (port * SECOND_PORT);
    sio.write(0xE, 0x88);
    sio.write(0xA, control);
    let mut replies = Vec::new();
    let mut acknowledged = 0;
    for &byte in bytes {
        sio.write(0x0, u16::from(byte));
        for _ in 0..2000 {
            sio.tick(1, &mut irq);
        }
        replies.push(sio.read(0x0) as u8);
        if irq.status & irq::SIO0 != 0 {
            acknowledged += 1;
            irq.status = 0;
            sio.write(0xA, control | ACKNOWLEDGE);
        }
    }
    sio.write(0xA, 0);
    (replies, acknowledged)
}

#[test]
fn a_digital_pad_reports_pressed_buttons_as_zeros() {
    let mut sio = Sio::default();
    sio.set_pad(0, Some(button::START | button::CROSS));
    let (replies, acknowledged) = talk(&mut sio, 0, &[0x01, 0x42, 0, 0, 0]);
    assert_eq!(replies, [0xFF, 0x41, 0x5A, 0xF7, 0xBF]);
    // The last byte is not acknowledged.
    assert_eq!(acknowledged, 4);
}

#[test]
fn an_empty_port_stays_silent() {
    let mut sio = Sio::default();
    sio.set_pad(0, Some(0));
    let (replies, acknowledged) = talk(&mut sio, 1, &[0x01, 0x42, 0]);
    assert_eq!((replies, acknowledged), (vec![0xFF; 3], 0));
}

fn write_sector(sio: &mut Sio, sector: u8, value: u8, checksum: u8) -> u8 {
    let mut bytes = vec![0x81, b'W', 0, 0, 0, sector];
    bytes.extend_from_slice(&[value; 128]);
    bytes.extend_from_slice(&[checksum, 0, 0, 0]);
    *talk(sio, 0, &bytes).0.last().unwrap()
}

#[test]
fn a_written_sector_reads_back() {
    let mut sio = Sio::default();
    sio.cards[0] = Some(MemCard::formatted());
    // 128 equal bytes cancel out, leaving the sector number.
    assert_eq!(write_sector(&mut sio, 70, 0xAB, 70), GOOD);
    assert!(sio.cards[0].as_mut().unwrap().take_changes());

    let mut bytes = vec![0x81, b'R', 0, 0, 0, 70];
    bytes.resize(6 + 4 + 128 + 2, 0);
    let (replies, _) = talk(&mut sio, 0, &bytes);
    // The flag shows that the card has been written.
    assert_eq!(replies[1..10], [0, 0x5A, 0x5D, 0, 0, 0x5C, 0x5D, 0, 70]);
    assert_eq!(replies[10..138], [0xAB; 128]);
    assert_eq!(replies[138..], [70, GOOD]);
}

#[test]
fn a_bad_checksum_is_not_stored() {
    let mut sio = Sio::default();
    sio.cards[0] = Some(MemCard::formatted());
    assert_eq!(write_sector(&mut sio, 70, 0xAB, 0), BAD_CHECKSUM);
    assert!(!sio.cards[0].as_mut().unwrap().take_changes());
}

#[test]
fn a_new_card_is_formatted() {
    let card = MemCard::formatted();
    assert_eq!(&card.image()[..2], b"MC");
    assert_eq!(card.image()[127], 0x0E);
    assert_eq!(card.image()[128], 0xA0);
    assert!(MemCard::from_image(card.image()).is_some());
    assert!(MemCard::from_image(&[0; 4]).is_none());
}

/// A command with its data bytes, as the replies after the ID.
fn pad_command(sio: &mut Sio, command: u8, data: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0x01, command, 0];
    bytes.extend_from_slice(data);
    talk(sio, 0, &bytes).0.split_off(1)
}

fn configure(sio: &mut Sio, enter: bool) {
    pad_command(sio, 0x43, &[u8::from(enter), 0]);
}

#[test]
fn the_analog_button_adds_the_sticks() {
    let mut sio = Sio::default();
    sio.set_pad(0, Some(button::L3));
    sio.set_sticks(0, [1, 2, 3, 4]);
    // In digital mode the stick buttons do not exist.
    assert_eq!(
        pad_command(&mut sio, 0x42, &[0; 2]),
        [0x41, 0x5A, 0xFF, 0xFF]
    );
    sio.toggle_analog(0);
    assert_eq!(
        pad_command(&mut sio, 0x42, &[0; 6]),
        [0x73, 0x5A, 0xFD, 0xFF, 1, 2, 3, 4]
    );
}

#[test]
fn software_switches_to_analog_and_locks_it() {
    let mut sio = Sio::default();
    sio.set_pad(0, Some(0));
    // Commands of the configuration mode get no answer outside it.
    assert_eq!(pad_command(&mut sio, 0x44, &[1, 3])[1], 0xFF);
    configure(&mut sio, true);
    assert_eq!(pad_command(&mut sio, 0x44, &[1, 3, 0, 0, 0, 0])[0], 0xF3);
    assert_eq!(
        pad_command(&mut sio, 0x45, &[0; 6])[2..],
        [0x01, 0x02, 0x01, 0x02, 0x01, 0x00]
    );
    assert_eq!(
        pad_command(&mut sio, 0x46, &[1, 0, 0, 0, 0, 0])[2..],
        [0, 0, 0x01, 0x01, 0x01, 0x14]
    );
    configure(&mut sio, false);
    sio.toggle_analog(0);
    assert!(sio.analog(0));
}

#[test]
fn the_motors_follow_the_mapping() {
    let mut sio = Sio::default();
    sio.set_pad(0, Some(0));
    // The old way drives one motor.
    pad_command(&mut sio, 0x42, &[0x40, 0x01]);
    assert_eq!(sio.motors(0), [0xFF, 0]);

    configure(&mut sio, true);
    let old = pad_command(&mut sio, 0x4D, &[0, 1, 0xFF, 0xFF, 0xFF, 0xFF]);
    assert_eq!(old[2..], [0xFF; 6]);
    configure(&mut sio, false);
    pad_command(&mut sio, 0x42, &[0x01, 0x80]);
    assert_eq!(sio.motors(0), [0xFF, 0x80]);
    pad_command(&mut sio, 0x42, &[0, 0]);
    assert_eq!(sio.motors(0), [0, 0]);
}

#[test]
fn a_multitap_adds_three_controllers_to_its_port() {
    let mut sio = Sio::default();
    assert_eq!(sio.players(), 2);
    sio.set_multitap(0, true);
    assert_eq!(sio.players(), 5);
    sio.set_pad(1, Some(button::CROSS));
    // The player after the four of the first port is in the second.
    sio.set_pad(4, Some(button::START));
    let (second, _) = talk(&mut sio, 0, &[0x02, 0x42, 0, 0, 0]);
    assert_eq!(second, [0xFF, 0x41, 0x5A, 0xFF, 0xBF]);
    let (other, _) = talk(&mut sio, 1, &[0x01, 0x42, 0, 0, 0]);
    assert_eq!(other, [0xFF, 0x41, 0x5A, 0xF7, 0xFF]);
    // Nothing is in the third slot.
    let (third, acknowledged) = talk(&mut sio, 0, &[0x03, 0x42, 0]);
    assert_eq!((third, acknowledged), (vec![0xFF; 3], 0));
    sio.set_multitap(0, false);
    assert_eq!(sio.players(), 2);
    let (gone, _) = talk(&mut sio, 0, &[0x02, 0x42, 0]);
    assert_eq!(gone, [0xFF; 3]);
}

#[test]
fn a_multitap_answers_for_all_four_when_the_read_before_asked() {
    let mut sio = Sio::default();
    sio.set_multitap(0, true);
    sio.set_pad(0, Some(button::START));
    sio.set_pad(2, Some(button::CROSS));
    // The request does not change the answer that carries it.
    let (first, _) = talk(&mut sio, 0, &[0x01, 0x42, 1, 0, 0]);
    assert_eq!(first, [0xFF, 0x41, 0x5A, 0xF7, 0xFF]);

    let mut bytes = vec![0x01, 0x42, 0];
    bytes.resize(35, 0);
    let (long, acknowledged) = talk(&mut sio, 0, &bytes);
    assert_eq!(long[..3], [0xFF, 0x80, 0x5A]);
    assert_eq!(
        long[3..11],
        [0x41, 0x5A, 0xF7, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]
    );
    assert_eq!(long[11..19], [0xFF; 8]);
    assert_eq!(
        long[19..27],
        [0x41, 0x5A, 0xFF, 0xBF, 0xFF, 0xFF, 0xFF, 0xFF]
    );
    assert_eq!(long[27..], [0xFF; 8]);
    assert_eq!(acknowledged, 34);

    // Without asking again, the first controller answers alone.
    let (short, _) = talk(&mut sio, 0, &[0x01, 0x42, 0, 0, 0]);
    assert_eq!(short, [0xFF, 0x41, 0x5A, 0xF7, 0xFF]);
}
