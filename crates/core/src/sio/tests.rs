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
