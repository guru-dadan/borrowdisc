//! Macroblock decoder, which unpacks the pictures of movies.
//!
//! Decoding is instant: a macroblock is worked out when its pixels are asked
//! for.
//!
//! Source: <https://psx-spx.consoledev.net/macroblockdecodermdec/>

#[cfg(test)]
mod tests;

/// Ends a block, and pads the data between blocks.
const END_OF_BLOCK: u16 = 0xFE00;
const CONTROL_RESET: u32 = 1 << 31;
const CONTROL_DATA_IN: u32 = 1 << 30;
const CONTROL_DATA_OUT: u32 = 1 << 29;

/// Where each value of a run-length coded block goes, in the order it arrives.
#[rustfmt::skip]
const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5,
    12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28,
    35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51,
    58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// Coefficients keep three fraction bits until the transform is done.
type Block = [i32; 64];

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Command {
    None,
    Decode,
    QuantTables,
    ScaleTable,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Mdec {
    command: Command,
    /// Bits 25-28 of the last command: depth, signedness and bit 15.
    format: u32,
    /// Parameter words still to come.
    remaining: u32,
    /// Parameters received and not used yet, as halfwords.
    input: Vec<u16>,
    used: usize,
    /// The decoded macroblock, one 8x8 block after the other.
    output: Vec<u32>,
    read: usize,
    #[serde(with = "serde_big_array::BigArray")]
    luminance: [u8; 64],
    #[serde(with = "serde_big_array::BigArray")]
    color: [u8; 64],
    #[serde(with = "serde_big_array::BigArray")]
    scale: [i16; 64],
    control: u32,
}

impl Default for Mdec {
    fn default() -> Self {
        Self {
            command: Command::None,
            format: 0,
            remaining: 0,
            input: Vec::new(),
            used: 0,
            output: Vec::new(),
            read: 0,
            luminance: [0; 64],
            color: [0; 64],
            scale: [0; 64],
            control: 0,
        }
    }
}

fn signed10(value: u16) -> i32 {
    i32::from((value << 6) as i16 >> 6)
}

/// Unpacks one block, or returns `None` if the data ends too early.
fn run_length(input: &[u16], used: &mut usize, quant: &[u8; 64]) -> Option<Block> {
    let mut next = || {
        let value = input.get(*used).copied();
        *used += 1;
        value
    };
    let mut block = [0; 64];
    let mut n = next()?;
    while n == END_OF_BLOCK {
        n = next()?;
    }
    let factor = i32::from(n >> 10);
    let mut k = 0;
    let mut value = signed10(n) * i32::from(quant[0]) * 8;
    loop {
        if factor == 0 {
            value = signed10(n) * 16;
        }
        let value_at = if factor == 0 { k } else { ZIGZAG[k] };
        block[value_at] = value.clamp(-0x400 * 8, 0x3FF * 8);
        // A full block needs no end code.
        if k == 63 {
            return Some(block);
        }
        n = next()?;
        k += usize::from(n >> 10) + 1;
        if k > 63 {
            return Some(block);
        }
        value = signed10(n) * i32::from(quant[k]) * factor;
    }
}

impl Mdec {
    fn depth(&self) -> u32 {
        (self.format >> 2) & 3
    }

    fn is_color(&self) -> bool {
        self.depth() >= 2
    }

    /// Words in one 8x8 block of the output.
    fn block_words(&self) -> usize {
        match self.depth() {
            0 => 8,
            1 => 16,
            2 => 48,
            _ => 32,
        }
    }

    /// Two passes of a matrix product with the scale table.
    ///
    // UNVERIFIED: the rounding was chosen as the closest match to the output of
    // a console in ps1-tests `mdec/4bit` and `mdec/8bit`; some pixels still
    // differ by one.
    fn inverse_transform(&self, block: &Block) -> Block {
        let pass = |source: &Block, shift: u32| -> Block {
            std::array::from_fn(|n| {
                let (x, y) = (n % 8, n / 8);
                let sum: i64 = (0..8)
                    .map(|z| i64::from(source[y + z * 8]) * i64::from(self.scale[x + z * 8] / 8))
                    .sum();
                ((sum + (1 << (shift - 1))) >> shift) as i32
            })
        };
        pass(&pass(block, 15), 14)
    }

    fn next_block(&self, used: &mut usize, quant: &[u8; 64]) -> Option<Block> {
        let block = run_length(&self.input, used, quant)?;
        Some(self.inverse_transform(&block))
    }

    /// Decodes the next macroblock into the output, if all of it has arrived.
    fn decode(&mut self) {
        if self.command != Command::Decode || self.read < self.output.len() {
            return;
        }
        let mut used = self.used;
        let words = if self.is_color() {
            self.decode_color(&mut used)
        } else {
            self.decode_mono(&mut used)
        };
        match words {
            Some(words) => {
                self.output = words;
                self.read = 0;
                self.used = used;
            }
            // What is left once everything has arrived is padding.
            None if self.remaining == 0 => {
                self.input.clear();
                self.used = 0;
            }
            None => {}
        }
    }

    fn decode_mono(&self, used: &mut usize) -> Option<Vec<u32>> {
        let block = self.next_block(used, &self.luminance)?;
        let unsigned = self.format & 2 == 0;
        let pixels: Vec<u8> = block
            .iter()
            .map(|&y| {
                // Clipped to nine bits, then saturated to eight.
                let y = ((y << 23) >> 23).clamp(-128, 127) as u8;
                if unsigned { y ^ 0x80 } else { y }
            })
            .collect();
        let bytes = if self.depth() == 1 {
            pixels
        } else {
            // Rounded to four bits, as the console does in ps1-tests `mdec/4bit`.
            let sign = if unsigned { 0 } else { 0x80 };
            let narrow = |pixel: u8| {
                let level = ((u16::from(pixel ^ sign) + 8) >> 4).min(15) as u8;
                level ^ (sign >> 4)
            };
            pixels
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&[low, high]| narrow(low) | narrow(high) << 4)
                .collect()
        };
        Some(to_words(&bytes))
    }

    fn decode_color(&self, used: &mut usize) -> Option<Vec<u32>> {
        let red_difference = self.next_block(used, &self.color)?;
        let blue_difference = self.next_block(used, &self.color)?;
        let unsigned = self.format & 2 == 0;
        let bit15 = u16::from(self.format & 1 != 0) << 15;
        let mut bytes = Vec::new();
        for quarter in 0..4 {
            let luminance = self.next_block(used, &self.luminance)?;
            for (n, &y) in luminance.iter().enumerate() {
                // The color blocks cover the macroblock at half resolution.
                let x = (n % 8 + 8 * (quarter % 2)) / 2;
                let row = (n / 8 + 8 * (quarter / 2)) / 2;
                let cr = red_difference[x + row * 8];
                let cb = blue_difference[x + row * 8];
                // UNVERIFIED: the precision of the conversion is not known.
                let offsets = [
                    (359 * cr + 0x80) >> 8,
                    (-88 * cb - 183 * cr + 0x80) >> 8,
                    (454 * cb + 0x80) >> 8,
                ];
                let [r, g, b] = offsets.map(|offset| {
                    let value = (y + offset).clamp(-128, 127) as u8;
                    if unsigned { value ^ 0x80 } else { value }
                });
                if self.depth() == 2 {
                    bytes.extend_from_slice(&[r, g, b]);
                } else {
                    // Rounded to five bits.
                    let sign = if unsigned { 0 } else { 0x80 };
                    let five = |value: u8| {
                        let level = ((u16::from(value ^ sign) + 4) >> 3).min(31);
                        level ^ u16::from(sign >> 3)
                    };
                    let pixel = five(r) | five(g) << 5 | five(b) << 10;
                    bytes.extend_from_slice(&(pixel | bit15).to_le_bytes());
                }
            }
        }
        Some(to_words(&bytes))
    }

    /// Whether a word of output can be read.
    pub fn has_output(&mut self) -> bool {
        self.decode();
        self.read < self.output.len()
    }

    /// Whether DMA may move a block out.
    pub fn output_requested(&mut self) -> bool {
        self.control & CONTROL_DATA_OUT != 0 && self.has_output()
    }

    /// One word for DMA, which puts the four luminance blocks of a color
    /// macroblock side by side.
    pub fn dma_read(&mut self) -> u32 {
        if !self.has_output() {
            return 0;
        }
        let at = self.read;
        self.read += 1;
        if !self.is_color() {
            return self.output[at];
        }
        // Eight pixels of one block, then eight of its neighbor.
        let run = self.block_words() / 8;
        let row = at / (2 * run);
        let half = at / run % 2;
        let block = row / 8 * 2 + half;
        self.output[block * self.block_words() + row % 8 * run + at % run]
    }

    /// Reads 1F801820h (`port` 0) or the status at 1F801824h (`port` 4).
    pub fn read(&mut self, port: u32) -> u32 {
        if port < 4 {
            let word = if self.has_output() {
                self.read += 1;
                self.output[self.read - 1]
            } else {
                0
            };
            return word;
        }
        let available = self.has_output();
        let block = if available && self.is_color() {
            (self.read / self.block_words()) as u32
        } else {
            4
        };
        let mut status = self.format << 23 | block << 16;
        status |= self.remaining.wrapping_sub(1) & 0xFFFF;
        status |= u32::from(!available) << 31;
        status |= u32::from(self.remaining > 0) << 29;
        status |= u32::from(self.control & CONTROL_DATA_IN != 0) << 28;
        status |= u32::from(self.control & CONTROL_DATA_OUT != 0 && available) << 27;
        status
    }

    /// Writes a command or parameter word (`port` 0) or the control register.
    pub fn write(&mut self, port: u32, value: u32) {
        if port < 4 {
            return self.write_data(value);
        }
        if value & CONTROL_RESET != 0 {
            *self = Self {
                luminance: self.luminance,
                color: self.color,
                scale: self.scale,
                ..Self::default()
            };
        }
        self.control = value;
    }

    pub fn write_data(&mut self, value: u32) {
        if self.remaining == 0 {
            return self.start(value);
        }
        self.remaining -= 1;
        // Drop what has been used, so that a long movie cannot pile up.
        if self.used > 0x1_0000 {
            self.input.drain(..self.used);
            self.used = 0;
        }
        self.input.extend([value as u16, (value >> 16) as u16]);
        if self.remaining == 0 {
            self.load_tables();
        }
    }

    fn start(&mut self, word: u32) {
        self.format = (word >> 25) & 0x0F;
        self.input.clear();
        self.used = 0;
        self.output.clear();
        self.read = 0;
        (self.command, self.remaining) = match word >> 29 {
            1 => (Command::Decode, word & 0xFFFF),
            // 64 bytes for brightness, and 64 more for color.
            2 => (Command::QuantTables, if word & 1 != 0 { 32 } else { 16 }),
            3 => (Command::ScaleTable, 32),
            _ => (Command::None, 0),
        };
    }

    fn load_tables(&mut self) {
        let bytes: Vec<u8> = match self.command {
            Command::QuantTables | Command::ScaleTable => self
                .input
                .iter()
                .flat_map(|half| half.to_le_bytes())
                .collect(),
            _ => return,
        };
        if self.command == Command::QuantTables {
            self.luminance.copy_from_slice(&bytes[..64]);
            if bytes.len() >= 128 {
                self.color.copy_from_slice(&bytes[64..128]);
            }
        } else {
            for (value, pair) in self.scale.iter_mut().zip(bytes.as_chunks::<2>().0) {
                *value = i16::from_le_bytes(*pair);
            }
        }
        self.command = Command::None;
        self.input.clear();
    }
}

fn to_words(bytes: &[u8]) -> Vec<u32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&word| u32::from_le_bytes(word))
        .collect()
}
