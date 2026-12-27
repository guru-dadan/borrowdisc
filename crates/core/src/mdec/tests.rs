use super::*;

/// Loads quantization values of 2 and the usual first row of the scale table,
/// which is all a flat block needs.
fn decoder() -> Mdec {
    let mut mdec = Mdec::default();
    mdec.write(0, 2 << 29 | 1);
    for _ in 0..32 {
        mdec.write(0, 0x0202_0202);
    }
    mdec.write(0, 3 << 29);
    for n in 0..32 {
        // The first row is all 5A82h.
        mdec.write(0, if n < 4 { 0x5A82_5A82 } else { 0 });
    }
    mdec
}

/// A block of one DC value, followed by the end code.
fn flat(dc: u16) -> u32 {
    u32::from(1 << 10 | dc) | u32::from(END_OF_BLOCK) << 16
}

#[test]
fn a_flat_block_decodes_to_one_shade() {
    let mut mdec = decoder();
    mdec.write(0, 1 << 29 | 1 << 27 | 1);
    mdec.write(0, flat(64));
    for _ in 0..16 {
        assert_eq!(mdec.read(0), 0x9090_9090);
    }
    assert!(!mdec.has_output());
}

#[test]
fn status_follows_the_command() {
    let mut mdec = decoder();
    mdec.write(4, CONTROL_RESET);
    assert_eq!(mdec.read(4), 0x8004_0000 | 0xFFFF);
    mdec.write(4, CONTROL_DATA_IN | CONTROL_DATA_OUT);
    mdec.write(0, 1 << 29 | 1 << 27 | 2);
    // Busy, waiting for two words, and nothing to read yet.
    assert_eq!(mdec.read(4) & 0xF800_FFFF, 0xB000_0001);
    mdec.write(0, flat(0));
    assert!(mdec.output_requested());
}

#[test]
fn dma_puts_the_luminance_blocks_side_by_side() {
    let mut mdec = decoder();
    // One color macroblock at 15 bits: no color, and four shades of gray.
    mdec.write(0, 1 << 29 | 3 << 27 | 6);
    for dc in [0, 0, 0, 64, 128, 192] {
        mdec.write(0, flat(dc));
    }
    let words: Vec<u32> = (0..128).map(|_| mdec.dma_read()).collect();
    let gray = |y: u32| {
        let level = (y + 128 + 4) >> 3;
        (level | level << 5 | level << 10) * 0x0001_0001
    };
    // Eight pixels of the upper left block, then eight of the upper right one.
    assert_eq!(words[0..8], [[gray(0); 4], [gray(16); 4]].concat());
    assert_eq!(words[64..72], [[gray(32); 4], [gray(48); 4]].concat());
    assert!(!mdec.has_output());
}
