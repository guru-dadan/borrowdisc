//! The reverb unit: reflections, comb and all-pass filters at 22.05 kHz over a
//! ring buffer in sound RAM.

use super::tables::REVERB_FIR;
use super::{RAM_SIZE, saturate};

// Positions in the 32 reverb registers at 1F801DC0h.
const D_APF1: usize = 0;
const D_APF2: usize = 1;
const V_IIR: usize = 2;
const V_COMB1: usize = 3;
const V_WALL: usize = 7;
const V_APF1: usize = 8;
const V_APF2: usize = 9;
const M_SAME: [usize; 2] = [10, 11];
const M_COMB1: [usize; 2] = [12, 13];
const M_COMB2: [usize; 2] = [14, 15];
const D_SAME: [usize; 2] = [16, 17];
const M_DIFF: [usize; 2] = [18, 19];
const M_COMB3: [usize; 2] = [20, 21];
const M_COMB4: [usize; 2] = [22, 23];
const D_DIFF: [usize; 2] = [24, 25];
const M_APF1: [usize; 2] = [26, 27];
const M_APF2: [usize; 2] = [28, 29];
const V_IN: [usize; 2] = [30, 31];

/// The last 39 samples on one side, for the resampling filter.
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
struct History {
    #[serde(with = "serde_big_array::BigArray")]
    samples: [i32; 39],
    next: usize,
}

impl Default for History {
    fn default() -> Self {
        Self {
            samples: [0; 39],
            next: 0,
        }
    }
}

impl History {
    fn push(&mut self, sample: i32) {
        self.samples[self.next] = sample;
        self.next = (self.next + 1) % self.samples.len();
    }

    fn filter(&self) -> i32 {
        let sum: i64 = REVERB_FIR
            .iter()
            .enumerate()
            .map(|(n, &weight)| {
                let sample = self.samples[(self.next + n) % self.samples.len()];
                i64::from(sample) * i64::from(weight)
            })
            .sum();
        (sum >> 15) as i32
    }
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct Reverb {
    pub registers: [u16; 32],
    /// Start of the work area, in bytes.
    base: usize,
    current: usize,
    input: [History; 2],
    output: [History; 2],
    second_half: bool,
}

struct Buffer<'a> {
    ram: &'a mut [u8],
    base: usize,
    current: usize,
    write: bool,
}

impl Buffer<'_> {
    fn address(&self, offset: i64) -> usize {
        let size = (RAM_SIZE - self.base) as i64;
        let position = (self.current - self.base) as i64 + offset;
        self.base + position.rem_euclid(size) as usize
    }

    fn read(&self, offset: i64) -> i32 {
        let address = self.address(offset) & !1;
        i32::from(i16::from_le_bytes([
            self.ram[address],
            self.ram[address + 1],
        ]))
    }

    fn set(&mut self, offset: i64, value: i32) {
        if self.write {
            let address = self.address(offset) & !1;
            self.ram[address..address + 2].copy_from_slice(&(value as i16).to_le_bytes());
        }
    }
}

impl Reverb {
    pub fn set_base(&mut self, register: u16) {
        self.base = (usize::from(register) * 8).min(RAM_SIZE - 2);
        self.current = self.base;
    }

    /// Takes one 44.1 kHz input sample per side and returns the wet signal.
    /// `write` is the reverb master enable.
    ///
    /// UNVERIFIED: the hardware alternates sides over the two samples; both are
    /// worked out together here.
    pub fn tick(&mut self, ram: &mut [u8], input: [i32; 2], write: bool) -> [i32; 2] {
        for (history, sample) in self.input.iter_mut().zip(input) {
            history.push(saturate(sample));
        }
        self.second_half = !self.second_half;
        let wet = if self.second_half {
            [0, 0]
        } else {
            let input = [self.input[0].filter(), self.input[1].filter()];
            let wet = self.process(ram, input, write);
            self.current = self.base.max((self.current + 2) & (RAM_SIZE - 2));
            wet
        };
        std::array::from_fn(|side| {
            self.output[side].push(wet[side]);
            // Every other input is zero, so the filter's gain is doubled.
            saturate(self.output[side].filter() * 2)
        })
    }

    fn process(&self, ram: &mut [u8], input: [i32; 2], write: bool) -> [i32; 2] {
        let volume = |n: usize| i32::from(self.registers[n] as i16);
        let offset = |n: usize| i64::from(self.registers[n]) * 8;
        let times = |a: i32, b: i32| (a * b) >> 15;
        let mut buffer = Buffer {
            ram,
            base: self.base,
            current: self.current,
            write,
        };
        let input: [i32; 2] =
            std::array::from_fn(|side| times(saturate(input[side]), volume(V_IN[side])));

        // The same-side reflections, then the ones from the other side.
        for (target, source) in [(M_SAME, D_SAME), (M_DIFF, [D_DIFF[1], D_DIFF[0]])] {
            for side in 0..2 {
                let old = buffer.read(offset(target[side]) - 2);
                let reflected = times(buffer.read(offset(source[side])), volume(V_WALL));
                let mix = saturate(input[side] + reflected - old);
                let value = saturate(times(mix, volume(V_IIR)) + old);
                buffer.set(offset(target[side]), value);
            }
        }

        std::array::from_fn(|side| {
            let combs = [M_COMB1, M_COMB2, M_COMB3, M_COMB4];
            let mut out = saturate(
                combs
                    .iter()
                    .enumerate()
                    .map(|(n, comb)| times(volume(V_COMB1 + n), buffer.read(offset(comb[side]))))
                    .sum(),
            );
            for (address, delay, gain) in [(M_APF1, D_APF1, V_APF1), (M_APF2, D_APF2, V_APF2)] {
                let delayed = buffer.read(offset(address[side]) - offset(delay));
                out = saturate(out - times(volume(gain), delayed));
                buffer.set(offset(address[side]), out);
                out = saturate(times(out, volume(gain)) + delayed);
            }
            out
        })
    }
}
