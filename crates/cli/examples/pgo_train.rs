//! The program the release build is trained on (profile-guided optimisation).
//!
//! It needs no BIOS and no game, so it can run on the build machines. The
//! compiler lays out the emulator by what runs here, and treats what never
//! runs as rarely needed, so this should use every busy part of the console:
//! CPU, interrupts, GTE, drawing, sound, CD-ROM, MDEC and DMA.
//!
//! It stops with an error if a part it means to train is not working.

use borrowdisc_core::bus::Width;
use borrowdisc_core::disc::{Disc, SECTOR_SIZE, SectorSource, Track};
use borrowdisc_core::rewind::Rewind;
use borrowdisc_core::system::System;

const FRAMES: u32 = 1800;

const PROGRAM: u32 = 0x8001_0000;
const DATA: u32 = 0x8002_0000;
const COUNTER: u32 = DATA + 0x1000;
const DRAW_LIST: u32 = 0x8010_0000;
const SECTOR_BUFFER: u32 = 0x8018_0000;
const MDEC_IN: u32 = 0x8019_0000;
const MDEC_OUT: u32 = 0x801A_0000;
const ORDER_TABLE: u32 = 0x801B_0000;

const GP0: u32 = 0x1F80_1810;
const GP1: u32 = 0x1F80_1814;
const CDROM: u32 = 0x1F80_1800;
const DMA: u32 = 0x1F80_1080;
const SPU: u32 = 0x1F80_1C00;

/// A data track whose every eighth sector is XA sound, then an audio track.
struct TestDisc;

const AUDIO_START: u32 = 2000;

impl SectorSource for TestDisc {
    fn read(&mut self, lba: u32, sector: &mut [u8; SECTOR_SIZE]) -> bool {
        for (n, byte) in sector.iter_mut().enumerate() {
            *byte = (n as u32 * 7 + lba * 13) as u8;
        }
        if lba < AUDIO_START {
            sector[0] = 0;
            sector[1..11].fill(0xFF);
            sector[11] = 0;
            sector[15] = 2;
            let sound = lba % 8 == 7;
            let subheader = [1, 0, if sound { 0x64 } else { 0x08 }, 0x01];
            sector[16..20].copy_from_slice(&subheader);
            sector[20..24].copy_from_slice(&subheader);
        }
        true
    }
}

/// Just enough of a MIPS assembler for the program below.
mod mips {
    pub const ZERO: u32 = 0;
    pub const V0: u32 = 2;
    pub const V1: u32 = 3;
    pub const A0: u32 = 4;
    pub const T0: u32 = 8;
    pub const T1: u32 = 9;
    pub const T2: u32 = 10;
    pub const T3: u32 = 11;
    pub const S0: u32 = 16;
    pub const S1: u32 = 17;
    pub const S2: u32 = 18;
    pub const S3: u32 = 19;
    pub const K0: u32 = 26;
    pub const K1: u32 = 27;
    pub const RA: u32 = 31;

    pub fn r(funct: u32, rd: u32, rs: u32, rt: u32) -> u32 {
        rs << 21 | rt << 16 | rd << 11 | funct
    }

    pub fn shift(funct: u32, rd: u32, rt: u32, amount: u32) -> u32 {
        rt << 16 | rd << 11 | amount << 6 | funct
    }

    pub fn i(op: u32, rt: u32, rs: u32, immediate: i32) -> u32 {
        op << 26 | rs << 21 | rt << 16 | (immediate as u32 & 0xFFFF)
    }

    /// Loads a 32-bit value.
    pub fn li(rt: u32, value: u32) -> [u32; 2] {
        [
            i(0x0F, rt, ZERO, (value >> 16) as i32),
            i(0x0D, rt, rt, value as i32),
        ]
    }

    /// Moves a register to or from a coprocessor.
    pub fn cop(z: u32, move_kind: u32, rt: u32, rd: u32) -> u32 {
        (0x10 + z) << 26 | move_kind << 21 | rt << 16 | rd << 11
    }
}

/// Acknowledges every interrupt and returns.
fn handler() -> Vec<u32> {
    use mips::*;
    let mut code = Vec::new();
    code.extend(li(K0, 0x1F80_1070));
    code.push(i(0x2B, ZERO, K0, 0)); // sw zero, I_STAT
    code.push(cop(0, 0, K1, 14)); // mfc0 k1, EPC
    code.push(0);
    code.push(r(0x08, 0, K1, 0)); // jr k1
    code.push(0x4200_0010); // rfe
    code
}

/// A loop of the things games do all day.
fn program() -> Vec<u32> {
    use mips::*;
    let mut code = Vec::new();
    // Coprocessor 2 on, VBlank interrupt enabled.
    code.extend(li(T0, 0x4000_0401));
    code.push(cop(0, 4, T0, 12));
    code.extend(li(T0, 0x1F80_1074));
    code.push(i(0x09, T1, ZERO, 1));
    code.push(i(0x2B, T1, T0, 0));
    code.extend(li(S0, DATA));
    code.extend(li(S1, 0x1F80_0000)); // scratchpad
    code.extend(li(S3, 0x1F80_0000));
    // A rotation, a translation and a screen for the GTE.
    for (register, value) in [
        (0, 0x0000_1000),
        (1, 0),
        (2, 0x0000_1000),
        (3, 0),
        (4, 0x1000),
        (7, 0x800),
        (24, 160 << 16),
        (25, 120 << 16),
        (26, 0x200),
        (29, 0x155),
        (30, 0x100),
    ] {
        code.extend(li(T0, value));
        code.push(cop(2, 6, T0, register)); // ctc2
    }

    // The function called from the loop.
    let over = code.len();
    code.push(0); // j main, filled in below
    code.push(0);
    let function = PROGRAM + 4 * code.len() as u32;
    code.push(r(0x21, V0, A0, A0)); // addu
    code.push(r(0x26, V0, V0, S2)); // xor
    code.push(shift(0x00, V1, V0, 3)); // sll
    code.push(shift(0x02, T3, V0, 5)); // srl
    code.push(r(0x25, V0, V1, T3)); // or
    code.push(r(0x08, 0, RA, 0)); // jr ra
    code.push(r(0x2A, V1, V0, S2)); // slt, in the delay slot

    let main = PROGRAM + 4 * code.len() as u32;
    code[over] = 0x0800_0000 | (main >> 2) & 0x03FF_FFFF;
    code.push(i(0x09, S2, ZERO, 0));
    let outer = code.len();
    code.push(i(0x09, T2, ZERO, 0)); // index
    let inner = code.len();
    code.push(shift(0x00, T0, T2, 2));
    code.push(r(0x21, T0, T0, S0));
    code.push(i(0x23, T1, T0, 0)); // lw
    code.push(0);
    code.push(r(0x21, S2, S2, T1));
    code.push(i(0x2B, S2, T0, 0x400)); // sw
    code.push(i(0x21, T3, T0, 2)); // lh
    code.push(i(0x29, T3, T0, 0x800)); // sh
    code.push(i(0x24, T3, T0, 1)); // lbu
    code.push(i(0x28, T3, T0, 0x802)); // sb
    code.push(i(0x22, T1, T0, 7)); // lwl
    code.push(i(0x26, T1, T0, 4)); // lwr
    code.push(i(0x2B, T1, S1, 0x10));
    code.push(i(0x23, T1, S1, 0x10));
    code.push(r(0x19, 0, S2, T1)); // multu
    code.push(r(0x12, T3, 0, 0)); // mflo
    code.push(r(0x1B, 0, T3, T2)); // divu
    code.push(r(0x10, V1, 0, 0)); // mfhi
    code.push(r(0x23, S2, S2, V1)); // subu
    code.push(0x0C00_0000 | (function >> 2) & 0x03FF_FFFF); // jal
    code.push(r(0x21, A0, T3, ZERO));
    // A vertex through the GTE, then culling, depth and light.
    code.push(cop(2, 4, S2, 0));
    code.push(cop(2, 4, T2, 1));
    code.push(cop(2, 4, T3, 2));
    code.push(cop(2, 4, T2, 3));
    code.push(cop(2, 4, V1, 4));
    code.push(cop(2, 4, T2, 5));
    for command in [0x0018_0001, 0x0028_0030, 0x0140_0006, 0x0158_002D] {
        code.push(0x4A00_0000 | command);
        code.push(cop(2, 0, V0, 14)); // mfc2
    }
    code.push(0x4A00_0000 | 0x0008_0012); // MVMVA
    code.push(0x4A00_0000 | 0x00E8_0413); // NCDS
    code.push(cop(2, 0, V0, 22));
    code.push(i(0x09, T2, T2, 1));
    code.push(i(0x0A, T0, T2, 200)); // slti
    let back = inner as i32 - code.len() as i32 - 1;
    code.push(i(0x05, ZERO, T0, back)); // bne
    code.push(0);
    // Poll the timers, the GPU and the sound, as waiting games do.
    for (address, width) in [
        (0x1100, 0x25),
        (0x1070, 0x23),
        (0x1814, 0x23),
        (0x1DAE, 0x25),
    ] {
        code.push(i(width, T0, S3, address));
        code.push(0);
    }
    code.extend(li(T0, COUNTER));
    code.push(i(0x2B, S2, T0, 4));
    code.push(i(0x23, T1, T0, 0));
    code.push(0);
    code.push(i(0x09, T1, T1, 1));
    code.push(i(0x2B, T1, T0, 0));
    code.push(0x0800_0000 | ((PROGRAM + 4 * outer as u32) >> 2) & 0x03FF_FFFF);
    code.push(0);
    code
}

fn write(system: &mut System, address: u32, width: Width, value: u32) {
    system
        .bus
        .write(address, width, value)
        .expect("a mapped address");
}

fn word(system: &mut System, address: u32, value: u32) {
    write(system, address, Width::Word, value);
}

fn half(system: &mut System, address: u32, value: u16) {
    write(system, address, Width::Half, u32::from(value));
}

fn byte(system: &mut System, address: u32, value: u8) {
    write(system, address, Width::Byte, u32::from(value));
}

fn load(system: &mut System, address: u32, words: &[u32]) {
    for (n, &value) in words.iter().enumerate() {
        word(system, address + 4 * n as u32, value);
    }
}

fn start_dma(system: &mut System, channel: u32, address: u32, blocks: u32, control: u32) {
    let base = DMA + 0x10 * channel;
    word(system, base, address & 0x00FF_FFFF);
    word(system, base + 4, blocks);
    word(system, base + 8, control);
}

/// A simple random number, so that shapes differ from frame to frame.
fn random(seed: &mut u32) -> u32 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 17;
    *seed ^= *seed << 5;
    *seed
}

fn point(seed: &mut u32) -> u32 {
    let at = random(seed);
    ((at % 240) << 16) | ((at >> 8) % 320)
}

/// One frame of drawing commands as a linked list in RAM.
fn draw_list(system: &mut System, seed: &mut u32) {
    let mut at = DRAW_LIST;
    let mut push = |system: &mut System, words: &[u32]| {
        let next = at + 4 * (words.len() as u32 + 1);
        word(
            system,
            at,
            (words.len() as u32) << 24 | (next & 0x00FF_FFFF),
        );
        load(system, at + 4, words);
        at = next;
    };
    // Drawing area, offset, window and mask, then a clear.
    push(
        system,
        &[0xE300_0000, 0xE403_BD3F, 0xE500_0000, 0xE200_0000],
    );
    push(system, &[0xE600_0000, 0x0220_2020, 0, 0x00F0_0140]);
    for n in 0..220_u32 {
        // Texture page at x 640, in 4, 8 and 15 bits, with and without dithering.
        let page = 0x000A | (n % 3) << 7 | (n % 4) << 5 | (n & 4) << 7;
        push(system, &[0xE100_0000 | page]);
        let color = random(seed) & 0x00FF_FFFF;
        let clut = 0x7800_0000;
        let uv = random(seed) & 0x3F3F;
        let flags = (n % 2) << 1 | u32::from(n % 5 == 0);
        let code = |base: u32| (base | flags) << 24 | color;
        let (a, b, c, d) = (point(seed), point(seed), point(seed), point(seed));
        // Small shapes are far more common than large ones.
        let near = |corner: u32, x: u32, y: u32| corner.wrapping_add(y << 16 | x);
        let (b, c, d) = if n % 8 == 0 {
            (b, c, d)
        } else {
            (near(a, 30, 2), near(a, 3, 28), near(a, 32, 30))
        };
        let texel = |offset: u32| clut | (uv + offset);
        let tpage = page << 16;
        match n % 14 {
            0 => push(system, &[code(0x20), a, b, c]),
            1 => push(
                system,
                &[code(0x24), a, texel(0), b, tpage | 0x1F, c, 0x1F00],
            ),
            2 => push(system, &[code(0x28), a, b, c, d]),
            3 => push(
                system,
                &[
                    code(0x2C),
                    a,
                    texel(0),
                    b,
                    tpage | 0x1F,
                    c,
                    0x1F00,
                    d,
                    0x1F1F,
                ],
            ),
            4 => push(system, &[code(0x30), a, color, b, color >> 1, c]),
            5 => push(
                system,
                &[
                    code(0x34),
                    a,
                    texel(0),
                    color,
                    b,
                    tpage | 0x1F,
                    color,
                    c,
                    0x1F00,
                ],
            ),
            6 => push(
                system,
                &[code(0x38), a, color, b, 0x00FF_0000, c, 0xFF00, d],
            ),
            7 => push(
                system,
                &[
                    code(0x3C),
                    a,
                    texel(0),
                    color,
                    b,
                    tpage | 0x1F,
                    color,
                    c,
                    0x1F00,
                    color,
                    d,
                    0x1F1F,
                ],
            ),
            8 => push(system, &[code(0x40) & !0x0100_0000, a, b]),
            9 => push(
                system,
                &[0x5800_0000 | color, a, color, b, 0xFF, c, 0x5555_5555],
            ),
            10 => push(system, &[code(0x60) & !0x0100_0000, a, 0x0018_0020]),
            11 => push(system, &[code(0x64), a, texel(0), 0x0020_0020]),
            12 => push(system, &[code(0x74), a, texel(0)]),
            _ => push(system, &[code(0x7C), a, texel(0)]),
        }
    }
    // Copy part of the picture, and end the list.
    push(system, &[0x8000_0000, 0, 0x0000_0200, 0x0040_0040]);
    word(system, at, 0x00FF_FFFF);
}

/// Textures and a palette in video memory.
fn upload_textures(system: &mut System, seed: &mut u32) {
    for (x, y, width, height) in [(640_u32, 0_u32, 256_u32, 256_u32), (0, 480, 256, 1)] {
        word(system, GP0, 0xA000_0000);
        word(system, GP0, y << 16 | x);
        word(system, GP0, height << 16 | width);
        for _ in 0..width * height / 2 {
            let value = random(seed) | 0x0001_0001;
            word(system, GP0, value);
        }
    }
}

/// Every voice playing a looping sample, with reverb.
fn start_sound(system: &mut System, seed: &mut u32) {
    half(system, SPU + 0x1AA, 0xC010);
    half(system, SPU + 0x1A6, 0x1000 / 8);
    for block in 0..64_u32 {
        let flags = match block {
            0 => 0x04,
            63 => 0x03,
            _ => 0x00,
        };
        half(
            system,
            SPU + 0x1A8,
            (flags << 8 | (block % 5) << 4 | 2) as u16,
        );
        for _ in 0..7 {
            half(system, SPU + 0x1A8, random(seed) as u16);
        }
    }
    for voice in 0..24_u32 {
        let base = SPU + 16 * voice;
        half(system, base, 0x1000);
        half(system, base + 2, 0x1000);
        half(system, base + 4, 0x0800 + 0x0111 * voice as u16);
        half(system, base + 6, 0x1000 / 8);
        half(system, base + 8, 0x00FF);
        half(system, base + 10, 0x0000);
    }
    for offset in (0x1C0..0x200).step_by(2) {
        half(system, SPU + offset, 0x0100 + offset as u16);
    }
    for (offset, value) in [
        (0x180, 0x3FFF),
        (0x182, 0x3FFF),
        (0x184, 0x2000),
        (0x186, 0x2000),
        (0x1A2, 0xF000),
        (0x198, 0x0FFF),
        (0x19A, 0x0000),
        (0x194, 0x0001),
        (0x1B0, 0x3FFF),
        (0x1B2, 0x3FFF),
        (0x1AA, 0xC081),
        (0x188, 0xFFFF),
        (0x18A, 0x00FF),
    ] {
        half(system, SPU + offset, value);
    }
}

fn disc_command(system: &mut System, command: u8, parameters: &[u8]) {
    byte(system, CDROM, 0);
    for &parameter in parameters {
        byte(system, CDROM + 2, parameter);
    }
    byte(system, CDROM + 1, command);
}

/// Takes whatever the drive has, and copies a sector to RAM.
fn serve_disc(system: &mut System) {
    byte(system, CDROM, 1);
    let interrupt = system.bus.read(CDROM + 3, Width::Byte).unwrap_or(0) & 7;
    if interrupt == 0 {
        return;
    }
    byte(system, CDROM + 3, 0x1F);
    if interrupt == 1 {
        byte(system, CDROM, 0);
        byte(system, CDROM + 3, 0x80);
        start_dma(system, 3, SECTOR_BUFFER, 0x0001_0200, 0x1100_0000);
        byte(system, CDROM, 0);
        byte(system, CDROM + 3, 0);
    }
}

/// Decodes a strip of macroblocks, as a movie does.
fn decode_picture(system: &mut System, seed: &mut u32, deep: bool) {
    const BLOCKS: u32 = 120;
    let mdec = 0x1F80_1820;
    word(system, mdec + 4, 0x8000_0000);
    word(system, mdec + 4, 0x6000_0000);
    word(system, mdec, 2 << 29 | 1);
    for _ in 0..32 {
        word(system, mdec, 0x1010_1010);
    }
    word(system, mdec, 3 << 29);
    for n in 0..32 {
        word(system, mdec, 0x5A82_5A82 ^ (n * 0x0101));
    }
    // A DC value, two more coefficients and the end code per block.
    let mut words = Vec::new();
    for _ in 0..BLOCKS * 6 {
        let value = random(seed);
        words.push((1 << 10 | value & 0x1FF) | (0x0400 | value >> 9 & 0x3F) << 16);
        words.push((0x0800 | value >> 20 & 0x3F) | 0xFE00 << 16);
    }
    load(system, MDEC_IN, &words);
    let depth = if deep { 2 } else { 3 };
    word(system, mdec, 1 << 29 | depth << 27 | words.len() as u32);
    start_dma(
        system,
        0,
        MDEC_IN,
        (words.len() as u32 / 32) << 16 | 32,
        0x0100_0201,
    );
    let pixels: u32 = if deep { 192 } else { 128 };
    start_dma(
        system,
        1,
        MDEC_OUT,
        (BLOCKS * pixels / 32) << 16 | 32,
        0x0100_0200,
    );
}

fn main() {
    let mut seed = 0x1234_5678;
    let mut system = System::without_bios();
    let tracks = vec![
        Track {
            number: 1,
            audio: false,
            start: 0,
        },
        Track {
            number: 2,
            audio: true,
            start: AUDIO_START,
        },
    ];
    let disc = Disc::new(tracks, 4000, Box::new(TestDisc)).expect("a disc with tracks");
    system.bus.cdrom.load(Some(disc));
    system.bus.sio.set_pad(0, Some(0));
    load(&mut system, 0x8000_0080, &handler());
    load(&mut system, PROGRAM, &program());
    for n in 0..256 {
        let value = random(&mut seed);
        word(&mut system, DATA + 4 * n, value);
    }
    system.cpu.jump_to(PROGRAM);

    word(&mut system, 0x1F80_10F0, 0x0888_8888);
    word(&mut system, GP1, 0x0000_0000);
    word(&mut system, GP1, 0x0300_0000);
    word(&mut system, GP1, 0x0400_0002);
    for (timer, mode) in [(0, 0x0100), (1, 0x0148), (2, 0x0258)] {
        word(&mut system, 0x1F80_1100 + 16 * timer + 8, 0x1000);
        word(&mut system, 0x1F80_1100 + 16 * timer, mode);
    }
    upload_textures(&mut system, &mut seed);
    start_sound(&mut system, &mut seed);
    byte(&mut system, CDROM, 1);
    byte(&mut system, CDROM + 2, 0x1F);

    let mut rewind = Rewind::new(8, 16 << 20);
    let (mut sound, mut lit, mut sectors) = (false, false, false);
    for frame in 0..FRAMES {
        match frame % 600 {
            // Data with XA sound, then CD music.
            10 => disc_command(&mut system, 0x0E, &[0xE0]),
            20 => disc_command(&mut system, 0x02, &[0x00, 0x04, 0x00]),
            30 => disc_command(&mut system, 0x1B, &[]),
            400 => disc_command(&mut system, 0x09, &[]),
            430 => disc_command(&mut system, 0x03, &[0x02]),
            590 => disc_command(&mut system, 0x09, &[]),
            _ => {}
        }
        // 320, 640 and PAL pictures.
        if frame % 500 == 0 {
            let mode = [0x01, 0x27, 0x09][(frame / 500) as usize % 3];
            word(&mut system, GP1, 0x0800_0000 | mode);
        }
        draw_list(&mut system, &mut seed);
        start_dma(&mut system, 6, ORDER_TABLE + 4 * 1023, 1024, 0x1100_0002);
        start_dma(&mut system, 2, DRAW_LIST, 0, 0x0100_0401);
        if frame % 3 == 0 {
            decode_picture(&mut system, &mut seed, frame % 2 == 0);
        }
        if frame % 40 == 0 {
            half(&mut system, SPU + 0x188, 0x0F0F);
            start_dma(&mut system, 4, MDEC_IN, 0x0010_0010, 0x0100_0201);
        }
        system.run_frame();
        serve_disc(&mut system);
        system.take_tty();
        sound |= system.bus.spu.take_samples().iter().any(|&s| s != 0);
        if frame % 100 == 0 {
            lit |= system.bus.gpu.frame().rgba.chunks(4).any(|p| p[0] > 64);
        }
        if frame % 15 == 0 {
            rewind.record(&mut system);
        }
        if frame == 45 {
            sectors = system.bus.ram()[(SECTOR_BUFFER & 0x1F_FFFF) as usize..][..2048]
                .iter()
                .any(|&b| b != 0);
        }
    }
    rewind.back(&mut system);
    let state = system.save_state();
    system.load_state(&state).expect("its own state");

    let loops = system.peek_word(COUNTER).unwrap_or(0);
    assert!(loops > 1000, "the program did not run: {loops} loops");
    assert!(lit, "nothing was drawn");
    assert!(sound, "there was no sound");
    assert!(sectors, "nothing was read from the disc");
    println!("trained: {FRAMES} frames, {loops} loops");
}
