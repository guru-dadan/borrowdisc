//! The sound the drive feeds to the SPU: CD-DA sectors and XA-ADPCM.
//!
//! Sources: <https://psx-spx.consoledev.net/cdromformat/> (XA-ADPCM) and
//! <https://psx-spx.consoledev.net/cdromdrive/> (volume and mute).

use std::collections::VecDeque;

use crate::disc::SECTOR_SIZE;

/// Frames waiting at most, a second of sound.
const LIMIT: usize = 44_100;
const FILTERS: [(i32, i32); 4] = [(0, 0), (60, 0), (115, -52), (98, -55)];

/// Seven interpolation filters that turn six samples at 37800 Hz into seven at
/// 44100 Hz; one row per tap, one column per output.
#[rustfmt::skip]
const ZIGZAG: [[i16; 7]; 29] = [
    [0, 0, 0, 0, -0x0001, 0x0002, -0x0005],
    [0, 0, 0, -0x0001, 0x0003, -0x0008, 0x0011],
    [0, 0, -0x0001, 0x0003, -0x0008, 0x0010, -0x0023],
    [0, -0x0002, 0x0003, -0x0008, 0x0011, -0x0023, 0x0046],
    [0, 0, -0x0002, 0x0006, -0x0010, 0x002B, -0x0017],
    [-0x0002, 0x0003, -0x0005, 0x0005, 0x000A, 0x001A, -0x0044],
    [0x000A, -0x0013, 0x001F, -0x001B, 0x006B, -0x00EB, 0x015B],
    [-0x0022, 0x003C, -0x004A, 0x00A6, -0x016D, 0x027B, -0x0347],
    [0x0041, -0x004B, 0x00B3, -0x01A8, 0x0350, -0x0548, 0x080E],
    [-0x0054, 0x00A2, -0x0192, 0x0372, -0x0623, 0x0AFA, -0x1249],
    [0x0034, -0x00E3, 0x02B1, -0x05BF, 0x0BCD, -0x16FA, 0x3C07],
    [0x0009, 0x0132, -0x039E, 0x09B8, -0x1780, 0x53E0, 0x53E0],
    [-0x010A, -0x0043, 0x04F8, -0x11B4, 0x6794, 0x3C07, -0x16FA],
    [0x0400, -0x0267, -0x05A6, 0x74BB, 0x234C, -0x1249, 0x0AFA],
    [-0x0A78, 0x0C9D, 0x7939, 0x0C9D, -0x0A78, 0x080E, -0x0548],
    [0x234C, 0x74BB, -0x05A6, -0x0267, 0x0400, -0x0347, 0x027B],
    [0x6794, -0x11B4, 0x04F8, -0x0043, -0x010A, 0x015B, -0x00EB],
    [-0x1780, 0x09B8, -0x039E, 0x0132, 0x0009, -0x0044, 0x001A],
    [0x0BCD, -0x05BF, 0x02B1, -0x00E3, 0x0034, -0x0017, 0x002B],
    [-0x0623, 0x0372, -0x0192, 0x00A2, -0x0054, 0x0046, -0x0023],
    [0x0350, -0x01A8, 0x00B3, -0x004B, 0x0041, -0x0023, 0x0010],
    [-0x016D, 0x00A6, -0x004A, 0x003C, -0x0022, 0x0011, -0x0008],
    [0x006B, -0x001B, 0x001F, -0x0013, 0x000A, -0x0005, 0x0002],
    [0x000A, 0x0005, -0x0005, 0x0003, -0x0001, 0, 0],
    [-0x0010, 0x0006, -0x0002, 0, 0, 0, 0],
    [0x0011, -0x0008, 0x0003, -0x0002, 0x0001, 0, 0],
    [-0x0008, 0x0003, -0x0001, 0, 0, 0, 0],
    [0x0003, -0x0001, 0, 0, 0, 0, 0],
    [-0x0001, 0, 0, 0, 0, 0, 0],
];

fn saturate(value: i32) -> i16 {
    value.clamp(-0x8000, 0x7FFF) as i16
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct CdAudio {
    /// Stereo frames at 44100 Hz.
    frames: VecDeque<[i16; 2]>,
    /// Volumes L to L, L to R, R to R and R to L; 80h is unchanged.
    volume: [u8; 4],
    /// Written volumes, applied on request.
    pending: [u8; 4],
    /// Set by the `Mute` command.
    muted: bool,
    /// Set through the decoder's control register; silences XA-ADPCM only.
    adpcm_muted: bool,
    /// The previous two decoded samples of each side.
    history: [[i32; 2]; 2],
    ring: [[i16; 32]; 2],
    ring_next: usize,
    until_output: u32,
    /// Whether the queued frames were decoded from XA-ADPCM.
    adpcm: bool,
}

impl Default for CdAudio {
    fn default() -> Self {
        Self {
            frames: VecDeque::new(),
            volume: [0x80, 0, 0x80, 0],
            pending: [0x80, 0, 0x80, 0],
            muted: false,
            adpcm_muted: false,
            history: [[0; 2]; 2],
            ring: [[0; 32]; 2],
            ring_next: 0,
            until_output: 6,
            adpcm: false,
        }
    }
}

impl CdAudio {
    pub(super) fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
    }

    pub(super) fn set_volume(&mut self, index: usize, value: u8) {
        self.pending[index] = value;
    }

    pub(super) fn control(&mut self, value: u8) {
        self.adpcm_muted = value & 0x01 != 0;
        if value & 0x20 != 0 {
            self.volume = self.pending;
        }
    }

    /// Drops what has not been played.
    pub(super) fn stop(&mut self) {
        self.frames.clear();
    }

    fn push(&mut self, frame: [i16; 2]) {
        if self.frames.len() < LIMIT {
            self.frames.push_back(frame);
        }
    }

    pub(super) fn push_cdda(&mut self, sector: &[u8; SECTOR_SIZE]) {
        self.adpcm = false;
        for frame in sector.as_chunks::<4>().0 {
            self.push([
                i16::from_le_bytes([frame[0], frame[1]]),
                i16::from_le_bytes([frame[2], frame[3]]),
            ]);
        }
    }

    /// Takes a sample at 37800 Hz and queues what it yields at 44100 Hz.
    fn resample(&mut self, frame: [i16; 2]) {
        for (ring, sample) in self.ring.iter_mut().zip(frame) {
            ring[self.ring_next % 32] = sample;
        }
        self.ring_next = (self.ring_next + 1) % 32;
        self.until_output -= 1;
        if self.until_output > 0 {
            return;
        }
        self.until_output = 6;
        let outputs: [[i16; 2]; 7] = std::array::from_fn(|phase| {
            std::array::from_fn(|side| {
                let ring = &self.ring[side];
                let sum = ZIGZAG
                    .iter()
                    .enumerate()
                    .map(|(tap, weights)| {
                        let sample = ring[(self.ring_next + 31 - tap) % 32];
                        i32::from(sample) * i32::from(weights[phase]) / 0x8000
                    })
                    .sum();
                saturate(sum)
            })
        });
        for output in outputs {
            self.push(output);
        }
    }

    /// Decodes one raw XA-ADPCM sector.
    pub(super) fn push_xa(&mut self, sector: &[u8; SECTOR_SIZE]) {
        self.adpcm = true;
        let coding = sector[19];
        let stereo = coding & 0x03 == 1;
        // Half the rate: every sample is used twice.
        let repeat = if coding & 0x04 != 0 { 2 } else { 1 };
        let bits8 = coding & 0x30 == 0x10;
        let units = if bits8 { 4 } else { 8 };
        // Eighteen groups of 128 bytes follow the headers of the sector.
        for group in sector[24..24 + 18 * 128].as_chunks::<128>().0 {
            let mut decoded = [[0; 28]; 8];
            for (unit, samples) in decoded.iter_mut().enumerate().take(units) {
                let header = group[4 + unit];
                // Reserved shifts act like 9.
                let shift = match header & 0x0F {
                    13.. => 9,
                    shift => shift,
                };
                let (first, second) = FILTERS[usize::from((header >> 4) & 3)];
                let side = if stereo { unit % 2 } else { 0 };
                let [mut old, mut older] = self.history[side];
                for (n, out) in samples.iter_mut().enumerate() {
                    let raw = if bits8 {
                        u16::from(group[16 + unit + 4 * n]) << 8
                    } else {
                        let byte = group[16 + unit / 2 + 4 * n];
                        u16::from((byte >> (4 * (unit % 2))) & 0x0F) << 12
                    };
                    let sample = saturate(
                        i32::from((raw as i16) >> shift) + (old * first + older * second + 32) / 64,
                    );
                    *out = sample;
                    older = old;
                    old = i32::from(sample);
                }
                self.history[side] = [old, older];
            }
            let step = if stereo { 2 } else { 1 };
            for unit in (0..units).step_by(step) {
                for n in 0..28 {
                    let left = decoded[unit][n];
                    let right = if stereo { decoded[unit + 1][n] } else { left };
                    for _ in 0..repeat {
                        self.resample([left, right]);
                    }
                }
            }
        }
    }

    /// The next frame for the SPU, after the drive's volume matrix.
    pub(crate) fn next_frame(&mut self) -> [i16; 2] {
        let [left, right] = self.frames.pop_front().unwrap_or_default();
        if self.muted || (self.adpcm && self.adpcm_muted) {
            return [0, 0];
        }
        let [left_left, left_right, right_right, right_left] = self.volume.map(i32::from);
        let (left, right) = (i32::from(left), i32::from(right));
        [
            saturate((left * left_left + right * right_left) >> 7),
            saturate((right * right_right + left * left_right) >> 7),
        ]
    }
}
