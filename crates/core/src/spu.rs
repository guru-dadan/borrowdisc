//! Sound processing unit: 24 ADPCM voices, envelopes, noise, reverb and 512 KB
//! of sound RAM. One stereo sample is produced every 768 CPU cycles.
//!
//! Source: <https://psx-spx.consoledev.net/soundprocessingunitspu/>

mod envelope;
mod reverb;
mod tables;
#[cfg(test)]
mod tests;

use crate::cdrom::CdAudio;
use crate::irq::{self, Irq};
use envelope::{Rate, Volume};
use reverb::Reverb;
use tables::GAUSS;

pub const RAM_SIZE: usize = 512 * 1024;
pub const SAMPLE_RATE: u32 = 44_100;
const CYCLES_PER_SAMPLE: u32 = 768;
/// Samples kept for the caller, so that nobody collecting them cannot grow the
/// buffer without end.
const OUTPUT_LIMIT: usize = SAMPLE_RATE as usize * 2;
const VOICES: usize = 24;
const BLOCK_SAMPLES: u32 = 28;
const FIFO_SIZE: usize = 32;

// Register offsets from 1F801C00h.
const MAIN_VOLUME: u32 = 0x180;
const REVERB_VOLUME: u32 = 0x184;
const KEY_ON: u32 = 0x188;
const KEY_OFF: u32 = 0x18C;
const PITCH_MODULATION: u32 = 0x190;
const NOISE: u32 = 0x194;
const REVERB_ON: u32 = 0x198;
const ENDED: u32 = 0x19C;
const REVERB_BASE: u32 = 0x1A2;
const IRQ_ADDRESS: u32 = 0x1A4;
const TRANSFER_ADDRESS: u32 = 0x1A6;
const FIFO: u32 = 0x1A8;
const CONTROL: u32 = 0x1AA;
const TRANSFER_CONTROL: u32 = 0x1AC;
const STATUS: u32 = 0x1AE;
const CURRENT_MAIN_VOLUME: u32 = 0x1B8;
const CD_VOLUME: u32 = 0x1B0;
const REVERB_REGISTERS: u32 = 0x1C0;
const VOICE_VOLUMES: u32 = 0x200;
/// Registers that have a plain backing store.
const STORED: usize = 0x200 / 2;

const CONTROL_ENABLE: u16 = 1 << 15;
const CONTROL_UNMUTE: u16 = 1 << 14;
const CONTROL_REVERB: u16 = 1 << 7;
const CONTROL_IRQ: u16 = 1 << 6;
const CONTROL_CD_REVERB: u16 = 1 << 2;
const CONTROL_CD: u16 = 1 << 0;
const MANUAL_WRITE: u16 = 1;

/// Pairs of weights for the previous two samples, in 64ths.
const FILTERS: [(i32, i32); 5] = [(0, 0), (60, 0), (115, -52), (98, -55), (122, -60)];

const BLOCK_END: u8 = 1;
const BLOCK_REPEAT: u8 = 2;
const BLOCK_LOOP_START: u8 = 4;

fn saturate(value: i32) -> i32 {
    value.clamp(-0x8000, 0x7FFF)
}

#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Phase {
    #[default]
    Off,
    Attack,
    Decay,
    Sustain,
    Release,
}

#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
struct Voice {
    volume: [Volume; 2],
    pitch: u16,
    /// Addresses are in 8-byte units, as in the registers.
    start: u16,
    repeat: u16,
    adsr: u32,
    /// Byte address of the block being played.
    address: usize,
    /// Position in the block, with 12 fraction bits.
    position: u32,
    /// The block's samples, after the last three of the block before.
    samples: [i16; 31],
    flags: u8,
    decoded: bool,
    phase: Phase,
    level: i32,
    counter: u32,
    /// Output after the envelope, which modulates the next voice.
    #[serde(skip)]
    output: i32,
}

impl Voice {
    fn key_on(&mut self) {
        self.address = usize::from(self.start) * 8;
        self.position = 0;
        self.samples = [0; 31];
        self.decoded = false;
        self.level = 0;
        self.enter(Phase::Attack);
    }

    fn enter(&mut self, phase: Phase) {
        self.phase = phase;
        self.counter = 0;
    }

    fn decode(&mut self, ram: &[u8]) {
        let block: [u8; 16] = std::array::from_fn(|n| ram[(self.address + n) % RAM_SIZE]);
        let shift = block[0] & 0x0F;
        // Reserved shifts act like 9.
        let shift = if shift > 12 { 9 } else { shift };
        let (first, second) = FILTERS[usize::from((block[0] >> 4) & 7).min(4)];
        self.samples.copy_within(28.., 0);
        // The filter continues from the previous block.
        let mut old = i32::from(self.samples[2]);
        let mut older = i32::from(self.samples[1]);
        for n in 0..28 {
            let nibble = (block[2 + n / 2] >> (4 * (n & 1))) & 0x0F;
            let raw = i32::from((u16::from(nibble) << 12) as i16) >> shift;
            let sample = saturate(raw + (old * first + older * second + 32) / 64);
            self.samples[3 + n] = sample as i16;
            older = old;
            old = sample;
        }
        self.flags = block[1];
        if self.flags & BLOCK_LOOP_START != 0 {
            self.repeat = (self.address / 8) as u16;
        }
        self.decoded = true;
    }

    fn interpolate(&self) -> i32 {
        let index = (self.position >> 12) as usize;
        let fraction = ((self.position >> 4) & 0xFF) as usize;
        let weights = [
            GAUSS[0xFF - fraction],
            GAUSS[0x1FF - fraction],
            GAUSS[0x100 + fraction],
            GAUSS[fraction],
        ];
        weights
            .iter()
            .zip(&self.samples[index..index + 4])
            .map(|(&weight, &sample)| (i32::from(weight) * i32::from(sample)) >> 15)
            .sum()
    }

    fn envelope(&mut self) {
        let low = self.adsr & 0xFFFF;
        let high = self.adsr >> 16;
        let rate = match self.phase {
            Phase::Off => return,
            Phase::Attack => Rate {
                shift: (low >> 10) & 0x1F,
                step: (low >> 8) & 3,
                decreasing: false,
                exponential: low & 0x8000 != 0,
                negative: false,
            },
            Phase::Decay => Rate {
                shift: (low >> 4) & 0x0F,
                step: 0,
                decreasing: true,
                exponential: true,
                negative: false,
            },
            Phase::Sustain => Rate {
                shift: (high >> 8) & 0x1F,
                step: (high >> 6) & 3,
                decreasing: high & 0x4000 != 0,
                exponential: high & 0x8000 != 0,
                negative: false,
            },
            Phase::Release => Rate {
                shift: high & 0x1F,
                step: 0,
                decreasing: true,
                exponential: high & 0x20 != 0,
                negative: false,
            },
        };
        envelope::advance(&mut self.level, &mut self.counter, rate);
        let sustain = ((low & 0x0F) as i32 + 1) * 0x800;
        match self.phase {
            Phase::Attack if self.level >= 0x7FFF => self.enter(Phase::Decay),
            Phase::Decay if self.level <= sustain => self.enter(Phase::Sustain),
            Phase::Release if self.level <= 0 => self.enter(Phase::Off),
            _ => {}
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Spu {
    ram: Box<[u8]>,
    #[serde(with = "serde_big_array::BigArray")]
    registers: [u16; STORED],
    voices: [Voice; VOICES],
    main_volume: [Volume; 2],
    reverb: Reverb,
    key_on: u32,
    key_off: u32,
    ended: u32,
    noise_level: u16,
    noise_timer: i32,
    transfer_address: usize,
    fifo: Vec<u16>,
    irq_flag: bool,
    /// Byte position in the four capture buffers.
    capture: usize,
    cycles: u32,
    #[serde(skip)]
    output: Vec<i16>,
}

impl Default for Spu {
    fn default() -> Self {
        Self {
            ram: vec![0; RAM_SIZE].into_boxed_slice(),
            registers: [0; STORED],
            voices: [Voice::default(); VOICES],
            main_volume: [Volume::default(); 2],
            reverb: Reverb::default(),
            key_on: 0,
            key_off: 0,
            ended: 0,
            noise_level: 0,
            noise_timer: 0,
            transfer_address: 0,
            fifo: Vec::new(),
            irq_flag: false,
            capture: 0,
            cycles: 0,
            output: Vec::new(),
        }
    }
}

impl Spu {
    pub(crate) fn has_its_memory(&self) -> bool {
        self.ram.len() == RAM_SIZE
    }

    pub(crate) fn swap_memory(&mut self, ram: Box<[u8]>) -> Box<[u8]> {
        std::mem::replace(&mut self.ram, ram)
    }

    fn register(&self, offset: u32) -> u16 {
        self.registers[offset as usize / 2]
    }

    /// A pair of registers holding one bit per voice.
    fn voice_bits(&self, offset: u32) -> u32 {
        u32::from(self.register(offset)) | u32::from(self.register(offset + 2)) << 16
    }

    fn control(&self) -> u16 {
        self.register(CONTROL)
    }

    /// Returns and clears the stereo samples produced so far, left first.
    pub fn take_samples(&mut self) -> Vec<i16> {
        std::mem::take(&mut self.output)
    }

    /// Reads the halfword at `offset` from 1F801C00h.
    pub fn read(&self, offset: u32) -> u16 {
        let offset = offset & !1;
        if offset < MAIN_VOLUME {
            let voice = &self.voices[offset as usize / 16];
            match offset & 0x0E {
                0x0C => return voice.level as u16,
                0x0E => return voice.repeat,
                _ => {}
            }
        }
        match offset {
            ENDED => self.ended as u16,
            0x19E => (self.ended >> 16) as u16,
            STATUS => self.status(),
            CURRENT_MAIN_VOLUME => self.main_volume[0].level() as u16,
            0x1BA => self.main_volume[1].level() as u16,
            VOICE_VOLUMES..0x260 => {
                let n = (offset - VOICE_VOLUMES) as usize / 2;
                self.voices[n / 2].volume[n % 2].level() as u16
            }
            _ if (offset as usize) < 2 * STORED => self.register(offset),
            _ => 0,
        }
    }

    /// Writes the halfword at `offset` from 1F801C00h.
    pub fn write(&mut self, offset: u32, value: u16, irq: &mut Irq) {
        let offset = offset & !1;
        if offset as usize >= 2 * STORED {
            return;
        }
        self.registers[offset as usize / 2] = value;
        if offset < MAIN_VOLUME {
            let voice = &mut self.voices[offset as usize / 16];
            match offset & 0x0E {
                0x0 => voice.volume[0].set(value),
                0x2 => voice.volume[1].set(value),
                0x4 => voice.pitch = value,
                0x6 => voice.start = value,
                0x8 => voice.adsr = (voice.adsr & 0xFFFF_0000) | u32::from(value),
                0xA => voice.adsr = (voice.adsr & 0xFFFF) | u32::from(value) << 16,
                0xC => voice.level = i32::from(value as i16),
                _ => voice.repeat = value,
            }
            return;
        }
        match offset {
            MAIN_VOLUME => self.main_volume[0].set(value),
            0x182 => self.main_volume[1].set(value),
            KEY_ON => self.key_on |= u32::from(value),
            0x18A => self.key_on |= u32::from(value) << 16,
            KEY_OFF => self.key_off |= u32::from(value),
            0x18E => self.key_off |= u32::from(value) << 16,
            REVERB_BASE => self.reverb.set_base(value),
            TRANSFER_ADDRESS => self.transfer_address = usize::from(value) * 8,
            FIFO => {
                if self.fifo.len() < FIFO_SIZE {
                    self.fifo.push(value);
                }
                self.flush_fifo(irq);
            }
            CONTROL => {
                if value & CONTROL_IRQ == 0 {
                    self.irq_flag = false;
                }
                self.flush_fifo(irq);
            }
            REVERB_REGISTERS..VOICE_VOLUMES => {
                self.reverb.registers[(offset - REVERB_REGISTERS) as usize / 2] = value;
            }
            _ => {}
        }
    }

    /// UNVERIFIED: the hardware applies mode changes and empties the FIFO with a
    /// delay; both happen at once here, so the busy flag never shows.
    fn status(&self) -> u16 {
        let control = self.control();
        let mode = (control >> 4) & 3;
        let mut status = control & 0x3F;
        status |= (control & 0x20) << 2;
        status |= u16::from(self.irq_flag) << 6;
        status |= u16::from(mode == 2) << 8;
        status |= u16::from(mode == 3) << 9;
        status |= u16::from(self.capture >= 0x200) << 11;
        status
    }

    fn check_irq(&mut self, address: usize, length: usize, irq: &mut Irq) {
        let target = usize::from(self.register(IRQ_ADDRESS)) * 8;
        let enabled = self.control() & (CONTROL_ENABLE | CONTROL_IRQ);
        if enabled == (CONTROL_ENABLE | CONTROL_IRQ)
            && !self.irq_flag
            && (address..address + length).contains(&target)
        {
            self.irq_flag = true;
            irq.raise(irq::SPU);
        }
    }

    fn store(&mut self, value: u16, irq: &mut Irq) {
        let address = self.transfer_address % RAM_SIZE;
        self.check_irq(address, 2, irq);
        self.ram[address..address + 2].copy_from_slice(&value.to_le_bytes());
        self.transfer_address = (address + 2) % RAM_SIZE;
    }

    fn flush_fifo(&mut self, irq: &mut Irq) {
        if (self.control() >> 4) & 3 != MANUAL_WRITE {
            return;
        }
        for value in std::mem::take(&mut self.fifo) {
            self.store(value, irq);
        }
    }

    /// One word from main RAM, moved by DMA.
    pub fn dma_write(&mut self, word: u32, irq: &mut Irq) {
        self.store(word as u16, irq);
        self.store((word >> 16) as u16, irq);
    }

    /// One word to main RAM, moved by DMA.
    pub fn dma_read(&mut self, irq: &mut Irq) -> u32 {
        let mut halves = [0; 2];
        for half in &mut halves {
            let address = self.transfer_address % RAM_SIZE;
            self.check_irq(address, 2, irq);
            *half = u32::from(u16::from_le_bytes([
                self.ram[address],
                self.ram[address + 1],
            ]));
            self.transfer_address = (address + 2) % RAM_SIZE;
        }
        halves[0] | halves[1] << 16
    }

    /// Advances by `cycles` CPU cycles, taking the CD's sound from `cd`.
    pub fn tick(&mut self, cycles: u32, irq: &mut Irq, cd: &mut CdAudio) {
        self.cycles += cycles;
        while self.cycles >= CYCLES_PER_SAMPLE {
            self.cycles -= CYCLES_PER_SAMPLE;
            let [left, right] = self.sample(irq, cd.next_frame());
            if self.output.len() < OUTPUT_LIMIT {
                self.output.extend([left, right]);
            }
        }
    }

    fn update_noise(&mut self) {
        let control = self.control();
        let period = 0x2_0000 >> ((control >> 10) & 0x0F);
        self.noise_timer -= i32::from(4 + ((control >> 8) & 3));
        if self.noise_timer < 0 {
            let level = self.noise_level;
            let parity = ((level >> 15) ^ (level >> 12) ^ (level >> 11) ^ (level >> 10) ^ 1) & 1;
            self.noise_level = level << 1 | parity;
            self.noise_timer += period;
            if self.noise_timer < 0 {
                self.noise_timer += period;
            }
        }
    }

    fn apply_keys(&mut self) {
        let key_on = std::mem::take(&mut self.key_on);
        let key_off = std::mem::take(&mut self.key_off);
        for (n, voice) in self.voices.iter_mut().enumerate() {
            if key_on & (1 << n) != 0 {
                voice.key_on();
                self.ended &= !(1 << n);
            }
            if key_off & (1 << n) != 0 && voice.phase != Phase::Off {
                voice.enter(Phase::Release);
            }
        }
    }

    /// Plays one voice for one sample and returns its output before the volume.
    fn play(&mut self, n: usize, irq: &mut Irq) -> i32 {
        if !self.voices[n].decoded {
            self.check_irq(self.voices[n].address, 16, irq);
            self.voices[n].decode(&self.ram);
        }
        let noise = self.voice_bits(NOISE) & (1 << n) != 0;
        let modulated = n > 0 && self.voice_bits(PITCH_MODULATION) & (1 << n) != 0;
        let previous = if modulated {
            self.voices[n - 1].output
        } else {
            0
        };
        let noise_level = self.noise_level;
        let voice = &mut self.voices[n];
        let raw = if noise {
            i32::from(noise_level as i16)
        } else {
            voice.interpolate()
        };
        voice.output = (raw * voice.level) >> 15;
        voice.envelope();

        let mut step = u32::from(voice.pitch);
        if modulated {
            step = ((step * (previous + 0x8000) as u32) >> 15) & 0xFFFF;
        }
        voice.position += step.min(0x4000);
        if voice.position >= BLOCK_SAMPLES << 12 {
            voice.position -= BLOCK_SAMPLES << 12;
            voice.address = (voice.address + 16) % RAM_SIZE;
            voice.decoded = false;
            if voice.flags & BLOCK_END != 0 {
                self.ended |= 1 << n;
                voice.address = usize::from(voice.repeat) * 8;
                if voice.flags & BLOCK_REPEAT == 0 && !noise {
                    voice.level = 0;
                    voice.enter(Phase::Off);
                }
            }
        }
        voice.output
    }

    /// The capture buffers record CD audio and voices 1 and 3.
    fn record(&mut self, irq: &mut Irq, cd: [i16; 2]) {
        let samples = [
            i32::from(cd[0]),
            i32::from(cd[1]),
            self.voices[1].output,
            self.voices[3].output,
        ];
        let watch = self.register(TRANSFER_CONTROL) & 0x0C != 0;
        for (buffer, sample) in samples.into_iter().enumerate() {
            let address = buffer * 0x400 + self.capture;
            if watch {
                self.check_irq(address, 2, irq);
            }
            self.ram[address..address + 2].copy_from_slice(&(sample as i16).to_le_bytes());
        }
        self.capture = (self.capture + 2) % 0x400;
    }

    fn sample(&mut self, irq: &mut Irq, cd: [i16; 2]) -> [i16; 2] {
        self.apply_keys();
        self.update_noise();
        let control = self.control();
        let reverb_voices = self.voice_bits(REVERB_ON);
        let mut dry = [0; 2];
        let mut send = [0; 2];
        for n in 0..VOICES {
            if control & CONTROL_ENABLE == 0 {
                self.voices[n].level = 0;
                self.voices[n].enter(Phase::Off);
            }
            let output = self.play(n, irq);
            for side in 0..2 {
                let volume = &mut self.voices[n].volume[side];
                let scaled = (output * volume.level()) >> 15;
                volume.tick();
                dry[side] += scaled;
                if reverb_voices & (1 << n) != 0 {
                    send[side] += scaled;
                }
            }
        }
        for side in 0..2 {
            let volume = i32::from(self.register(CD_VOLUME + 2 * side as u32) as i16);
            let scaled = (i32::from(cd[side]) * volume) >> 15;
            if control & CONTROL_CD != 0 {
                dry[side] += scaled;
                if control & CONTROL_CD_REVERB != 0 {
                    send[side] += scaled;
                }
            }
        }
        self.record(irq, cd);
        let wet = self
            .reverb
            .tick(&mut self.ram, send, control & CONTROL_REVERB != 0);
        std::array::from_fn(|side| {
            let volume = i32::from(self.register(REVERB_VOLUME + 2 * side as u32) as i16);
            // UNVERIFIED: the reverb is added before the main volume.
            let mixed = saturate(saturate(dry[side]) + ((wet[side] * volume) >> 15));
            let scaled = saturate((mixed * self.main_volume[side].level()) >> 15);
            self.main_volume[side].tick();
            if control & CONTROL_UNMUTE == 0 {
                0
            } else {
                scaled as i16
            }
        })
    }
}
