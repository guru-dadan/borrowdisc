//! Geometry Transformation Engine (COP2): fixed-point 3D math.
//!
//! Source: <https://psx-spx.consoledev.net/geometrytransformationenginegte/>
//!
//! Command timing is not emulated: every command finishes at once.
//! Not yet checked against a hardware test ROM such as ps1-tests `gte`.

#[cfg(test)]
mod tests;

/// FLAG bits.
const MAC_POSITIVE: [u32; 3] = [1 << 30, 1 << 29, 1 << 28];
const MAC_NEGATIVE: [u32; 3] = [1 << 27, 1 << 26, 1 << 25];
const IR_SATURATED: [u32; 3] = [1 << 24, 1 << 23, 1 << 22];
const COLOR_SATURATED: [u32; 3] = [1 << 21, 1 << 20, 1 << 19];
const SZ_SATURATED: u32 = 1 << 18;
const DIVIDE_OVERFLOW: u32 = 1 << 17;
const MAC0_POSITIVE: u32 = 1 << 16;
const MAC0_NEGATIVE: u32 = 1 << 15;
const SX_SATURATED: u32 = 1 << 14;
const SY_SATURATED: u32 = 1 << 13;
const IR0_SATURATED: u32 = 1 << 12;
/// Bits that set the error summary in bit 31.
const ERROR_BITS: u32 = 0x7F87_E000;

/// Data register numbers.
const RGBC: usize = 6;
const OTZ: usize = 7;
const IR0: usize = 8;
const IR1: usize = 9;
const SXY0: usize = 12;
const SXY1: usize = 13;
const SXY2: usize = 14;
const SXYP: usize = 15;
const SZ0: usize = 16;
const SZ3: usize = 19;
const RGB0: usize = 20;
const RGB1: usize = 21;
const RGB2: usize = 22;
const MAC0: usize = 24;
const MAC1: usize = 25;
const IRGB: usize = 28;
const ORGB: usize = 29;
const LZCS: usize = 30;
const LZCR: usize = 31;

/// Control register numbers. The matrices take five registers each.
const ROTATION: usize = 0;
const LIGHT: usize = 8;
const LIGHT_COLOR: usize = 16;
const TRANSLATION: usize = 5;
const BACKGROUND: usize = 13;
const FAR_COLOR: usize = 21;
const OFX: usize = 24;
const OFY: usize = 25;
const H: usize = 26;
const DQA: usize = 27;
const DQB: usize = 28;
const ZSF3: usize = 29;
const ZSF4: usize = 30;
const FLAG: usize = 31;

/// Table for the Newton-Raphson division.
const UNR: [u8; 257] = {
    let mut table = [0; 257];
    let mut index = 0;
    while index < table.len() {
        let value = ((0x40000 / (index as i32 + 0x100) + 1) / 2) - 0x101;
        table[index] = if value > 0 { value as u8 } else { 0 };
        index += 1;
    }
    table
};

type Matrix = [[i64; 3]; 3];
type Vector = [i64; 3];

/// The fields of a command word.
#[derive(Clone, Copy)]
struct Command {
    /// Fraction shift: 12 when `sf` is set.
    shift: u32,
    /// Clamp IR1-3 to zero instead of -8000h.
    lm: bool,
    word: u32,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Gte {
    data: [u32; 32],
    control: [u32; 32],
}

impl Default for Gte {
    fn default() -> Self {
        let mut data = [0; 32];
        data[LZCR] = 32;
        Self {
            data,
            control: [0; 32],
        }
    }
}

fn low(value: u32) -> i64 {
    i64::from(value as i16)
}

fn high(value: u32) -> i64 {
    i64::from((value >> 16) as i16)
}

impl Gte {
    pub fn read_data(&self, index: usize) -> u32 {
        match index {
            SXYP => self.data[SXY2],
            IRGB | ORGB => (0..3).fold(0, |value, n| {
                let channel = (self.ir(n) >> 7).clamp(0, 0x1F) as u32;
                value | channel << (5 * n)
            }),
            _ => self.data[index],
        }
    }

    pub fn write_data(&mut self, index: usize, value: u32) {
        match index {
            // VZ0-2 and IR0-3 are signed halfwords.
            1 | 3 | 5 | 8..=11 => self.data[index] = i32::from(value as i16) as u32,
            // OTZ and the SZ FIFO are unsigned halfwords.
            7 | 16..=19 => self.data[index] = value & 0xFFFF,
            SXYP => self.push_sxy(value),
            IRGB => {
                for n in 0..3 {
                    self.data[IR1 + n] = ((value >> (5 * n)) & 0x1F) * 0x80;
                }
            }
            ORGB | LZCR => {}
            LZCS => {
                self.data[LZCS] = value;
                self.data[LZCR] = if value & 0x8000_0000 == 0 {
                    value.leading_zeros()
                } else {
                    value.leading_ones()
                };
            }
            _ => self.data[index] = value,
        }
    }

    pub fn read_control(&self, index: usize) -> u32 {
        match index {
            // H is unsigned, but reading it extends the sign by mistake.
            H => i32::from(self.control[H] as i16) as u32,
            _ => self.control[index],
        }
    }

    pub fn write_control(&mut self, index: usize, value: u32) {
        self.control[index] = match index {
            // RT33, L33, LB3, DQA, ZSF3 and ZSF4 are signed halfwords.
            // UNVERIFIED for DQA, ZSF3 and ZSF4: psx-spx does not say how
            // they read back.
            4 | 12 | 20 | DQA | ZSF3 | ZSF4 => i32::from(value as i16) as u32,
            H => value & 0xFFFF,
            FLAG => {
                let flags = value & 0x7FFF_F000;
                let error = u32::from(flags & ERROR_BITS != 0) << 31;
                flags | error
            }
            _ => value,
        };
    }

    /// Runs a command (the low 25 bits of a COP2 instruction).
    pub fn execute(&mut self, word: u32) {
        let command = Command {
            shift: if word & (1 << 19) != 0 { 12 } else { 0 },
            lm: word & (1 << 10) != 0,
            word,
        };
        self.control[FLAG] = 0;
        match word & 0x3F {
            0x01 => self.rtps(0, command, true),
            0x06 => self.nclip(),
            0x0C => self.outer_product(command),
            0x10 => {
                let color = self.color(RGBC);
                self.depth_cue_color(color, command);
            }
            0x11 => {
                let ir = self.ir_vector();
                self.interpolate(ir.map(|x| x << 12), command);
                self.push_color();
            }
            0x12 => self.mvmva(command),
            0x13 => self.normal_color_depth(0, command),
            0x14 => {
                self.light_color(command);
                self.color_depth(command);
            }
            0x16 => {
                for vertex in 0..3 {
                    self.normal_color_depth(vertex, command);
                }
            }
            0x1B => self.normal_color_color(0, command),
            0x1C => {
                self.light_color(command);
                self.color_color(command);
            }
            0x1E => self.normal_color(0, command),
            0x20 => {
                for vertex in 0..3 {
                    self.normal_color(vertex, command);
                }
            }
            0x28 => {
                let ir = self.ir_vector();
                self.set_result(ir.map(|x| x * x), command);
            }
            0x29 => self.color_depth(command),
            0x2A => {
                for _ in 0..3 {
                    // Each pass takes the oldest entry of the color FIFO.
                    let color = self.color(RGB0);
                    self.depth_cue_color(color, command);
                }
            }
            0x2D => self.average_z(ZSF3, 1),
            0x2E => self.average_z(ZSF4, 0),
            0x30 => {
                for vertex in 0..3 {
                    self.rtps(vertex, command, vertex == 2);
                }
            }
            0x3D => {
                let product = self.ir_times_ir0();
                self.set_result(product, command);
                self.push_color();
            }
            0x3E => {
                let product = self.ir_times_ir0();
                let sum = std::array::from_fn(|n| {
                    self.add44(n, (self.mac(n) << command.shift) + product[n])
                });
                self.set_result(sum, command);
                self.push_color();
            }
            0x3F => {
                for vertex in 0..3 {
                    self.normal_color_color(vertex, command);
                }
            }
            // UNVERIFIED: psx-spx lists the other numbers as not available.
            _ => {}
        }
        if self.control[FLAG] & ERROR_BITS != 0 {
            self.control[FLAG] |= 1 << 31;
        }
    }

    fn flag(&mut self, bit: u32) {
        self.control[FLAG] |= bit;
    }

    fn ir(&self, n: usize) -> i64 {
        i64::from(self.data[IR1 + n] as i32)
    }

    fn ir_vector(&self) -> Vector {
        std::array::from_fn(|n| self.ir(n))
    }

    fn mac(&self, n: usize) -> i64 {
        i64::from(self.data[MAC1 + n] as i32)
    }

    fn color(&self, register: usize) -> Vector {
        std::array::from_fn(|n| i64::from((self.data[register] >> (8 * n)) & 0xFF))
    }

    fn vector(&self, vertex: usize) -> Vector {
        let xy = self.data[2 * vertex];
        [low(xy), high(xy), low(self.data[2 * vertex + 1])]
    }

    fn matrix(&self, base: usize) -> Matrix {
        std::array::from_fn(|row| {
            std::array::from_fn(|column| {
                let element = 3 * row + column;
                let register = self.control[base + element / 2];
                if element % 2 == 0 {
                    low(register)
                } else {
                    high(register)
                }
            })
        })
    }

    fn translation(&self, base: usize) -> Vector {
        std::array::from_fn(|n| i64::from(self.control[base + n] as i32))
    }

    /// Checks a MAC1-3 sum against the 44-bit accumulator and wraps it.
    fn add44(&mut self, n: usize, value: i64) -> i64 {
        if value >= 1 << 43 {
            self.flag(MAC_POSITIVE[n]);
        } else if value < -(1 << 43) {
            self.flag(MAC_NEGATIVE[n]);
        }
        (value << 20) >> 20
    }

    fn set_mac(&mut self, n: usize, value: i64, shift: u32) -> i64 {
        let result = (value >> shift) as i32;
        self.data[MAC1 + n] = result as u32;
        i64::from(result)
    }

    fn set_ir(&mut self, n: usize, value: i64, lm: bool) {
        let minimum = if lm { 0 } else { -0x8000 };
        if value < minimum || value > 0x7FFF {
            self.flag(IR_SATURATED[n]);
        }
        self.data[IR1 + n] = value.clamp(minimum, 0x7FFF) as i32 as u32;
    }

    /// Stores unshifted sums in MAC1-3 and IR1-3.
    fn set_result(&mut self, sums: Vector, command: Command) {
        for (n, sum) in sums.into_iter().enumerate() {
            let mac = self.set_mac(n, sum, command.shift);
            self.set_ir(n, mac, command.lm);
        }
    }

    fn set_mac0(&mut self, value: i64) {
        if value > i64::from(i32::MAX) {
            self.flag(MAC0_POSITIVE);
        } else if value < i64::from(i32::MIN) {
            self.flag(MAC0_NEGATIVE);
        }
        self.data[MAC0] = value as u32;
    }

    fn saturate(&mut self, value: i64, minimum: i64, maximum: i64, bit: u32) -> i64 {
        if value < minimum || value > maximum {
            self.flag(bit);
        }
        value.clamp(minimum, maximum)
    }

    /// `translation * 1000h + matrix * vector`, without the fraction shift.
    fn transform(&mut self, matrix: &Matrix, vector: Vector, translation: Vector) -> Vector {
        std::array::from_fn(|row| {
            let mut sum = translation[row] << 12;
            for column in 0..3 {
                sum = self.add44(row, sum + matrix[row][column] * vector[column]);
            }
            sum
        })
    }

    fn push_sxy(&mut self, value: u32) {
        self.data[SXY0] = self.data[SXY1];
        self.data[SXY1] = self.data[SXY2];
        self.data[SXY2] = value;
    }

    fn push_color(&mut self) {
        let mut color = self.data[RGBC] & 0xFF00_0000;
        for (n, &bit) in COLOR_SATURATED.iter().enumerate() {
            let channel = self.saturate(self.mac(n) >> 4, 0, 0xFF, bit);
            color |= (channel as u32) << (8 * n);
        }
        self.data[RGB0] = self.data[RGB1];
        self.data[RGB1] = self.data[RGB2];
        self.data[RGB2] = color;
    }

    /// Returns `(H * 20000h / SZ3 + 1) / 2`, the way the hardware computes it.
    fn divide(&mut self) -> i64 {
        let h = u64::from(self.control[H] & 0xFFFF);
        let sz = u64::from(self.data[SZ3] & 0xFFFF);
        if h >= sz * 2 {
            self.flag(DIVIDE_OVERFLOW);
            return 0x1FFFF;
        }
        let zeros = (sz as u16).leading_zeros();
        let n = h << zeros;
        let d = sz << zeros;
        let u = u64::from(UNR[((d - 0x7FC0) >> 7) as usize]) + 0x101;
        let d = (0x200_0080 - d * u) >> 8;
        let d = (0x80 + d * u) >> 8;
        ((n * d + 0x8000) >> 16).min(0x1FFFF) as i64
    }

    /// Rotates, translates and projects one vertex. The depth cue (MAC0, IR0
    /// and their flags) is only computed for the `last` vertex of a command.
    fn rtps(&mut self, vertex: usize, command: Command, last: bool) {
        let matrix = self.matrix(ROTATION);
        let translation = self.translation(TRANSLATION);
        let sums = self.transform(&matrix, self.vector(vertex), translation);
        for (n, &sum) in sums.iter().enumerate().take(2) {
            let mac = self.set_mac(n, sum, command.shift);
            self.set_ir(n, mac, command.lm);
        }
        let mac3 = self.set_mac(2, sums[2], command.shift);
        // The IR3 flag always looks at the value shifted by 12 and at the
        // signed range, whatever `sf` and `lm` say.
        let depth = sums[2] >> 12;
        if !(-0x8000..=0x7FFF).contains(&depth) {
            self.flag(IR_SATURATED[2]);
        }
        let minimum = if command.lm { 0 } else { -0x8000 };
        self.data[IR1 + 2] = mac3.clamp(minimum, 0x7FFF) as i32 as u32;

        let z = self.saturate(depth, 0, 0xFFFF, SZ_SATURATED);
        for register in SZ0..SZ3 {
            self.data[register] = self.data[register + 1];
        }
        self.data[SZ3] = z as u32;

        let scale = self.divide();
        let offset_x = i64::from(self.control[OFX] as i32);
        let offset_y = i64::from(self.control[OFY] as i32);
        let x = scale * self.ir(0) + offset_x;
        self.set_mac0(x);
        let x = self.saturate(x >> 16, -0x400, 0x3FF, SX_SATURATED);
        let y = scale * self.ir(1) + offset_y;
        self.set_mac0(y);
        let y = self.saturate(y >> 16, -0x400, 0x3FF, SY_SATURATED);
        self.push_sxy((x as u32 & 0xFFFF) | (y as u32) << 16);

        if !last {
            return;
        }
        let cue = scale * low(self.control[DQA]) + i64::from(self.control[DQB] as i32);
        self.set_mac0(cue);
        let factor = self.saturate(cue >> 12, 0, 0x1000, IR0_SATURATED);
        self.data[IR0] = factor as u32;
    }

    /// Twice the signed area of the triangle on screen.
    fn nclip(&mut self) {
        let [a, b, c] = [SXY0, SXY1, SXY2].map(|n| (low(self.data[n]), high(self.data[n])));
        self.set_mac0(a.0 * (b.1 - c.1) + b.0 * (c.1 - a.1) + c.0 * (a.1 - b.1));
    }

    fn average_z(&mut self, scale: usize, first: usize) {
        let sum: i64 = (SZ0 + first..=SZ3)
            .map(|n| i64::from(self.data[n] & 0xFFFF))
            .sum();
        let value = low(self.control[scale]) * sum;
        self.set_mac0(value);
        let z = self.saturate(value >> 12, 0, 0xFFFF, SZ_SATURATED);
        self.data[OTZ] = z as u32;
    }

    /// Cross product of IR and the diagonal of the rotation matrix.
    fn outer_product(&mut self, command: Command) {
        let matrix = self.matrix(ROTATION);
        let [d1, d2, d3] = [matrix[0][0], matrix[1][1], matrix[2][2]];
        let [ir1, ir2, ir3] = self.ir_vector();
        self.set_result(
            [
                ir3 * d2 - ir2 * d3,
                ir1 * d3 - ir3 * d1,
                ir2 * d1 - ir1 * d2,
            ],
            command,
        );
    }

    fn mvmva(&mut self, command: Command) {
        let word = command.word;
        let matrix = match (word >> 17) & 3 {
            0 => self.matrix(ROTATION),
            1 => self.matrix(LIGHT),
            2 => self.matrix(LIGHT_COLOR),
            // The missing fourth matrix yields this mix of registers.
            _ => {
                let red = i64::from(self.data[RGBC] & 0xFF) << 4;
                let rotation = self.matrix(ROTATION);
                [
                    [-red, red, low(self.data[IR0])],
                    [rotation[0][2]; 3],
                    [rotation[1][1]; 3],
                ]
            }
        };
        let vector = match (word >> 15) & 3 {
            3 => self.ir_vector(),
            vertex => self.vector(vertex as usize),
        };
        let sums = match (word >> 13) & 3 {
            0 => {
                let translation = self.translation(TRANSLATION);
                self.transform(&matrix, vector, translation)
            }
            1 => {
                let translation = self.translation(BACKGROUND);
                self.transform(&matrix, vector, translation)
            }
            // With the far color the hardware drops the translation and the
            // first column from the result.
            2 => {
                let translation = self.translation(FAR_COLOR);
                std::array::from_fn(|row| {
                    // UNVERIFIED: which flags the dropped part sets.
                    let dropped =
                        self.add44(row, (translation[row] << 12) + matrix[row][0] * vector[0]);
                    self.set_ir(row, i64::from((dropped >> command.shift) as i32), false);
                    let sum = self.add44(row, matrix[row][1] * vector[1]);
                    self.add44(row, sum + matrix[row][2] * vector[2])
                })
            }
            _ => self.transform(&matrix, vector, [0; 3]),
        };
        self.set_result(sums, command);
    }

    /// Moves `input` towards the far color by IR0, into MAC1-3 and IR1-3.
    fn interpolate(&mut self, input: Vector, command: Command) {
        let far = self.translation(FAR_COLOR);
        let factor = low(self.data[IR0]);
        for n in 0..3 {
            let difference = self.add44(n, (far[n] << 12) - input[n]);
            self.set_ir(n, i64::from((difference >> command.shift) as i32), false);
            let sum = self.add44(n, self.ir(n) * factor + input[n]);
            let mac = self.set_mac(n, sum, command.shift);
            self.set_ir(n, mac, command.lm);
        }
    }

    fn ir_times_ir0(&self) -> Vector {
        let factor = low(self.data[IR0]);
        self.ir_vector().map(|x| x * factor)
    }

    /// The light matrix applied to a normal vector.
    fn normal_to_light(&mut self, vertex: usize, command: Command) {
        let matrix = self.matrix(LIGHT);
        let sums = self.transform(&matrix, self.vector(vertex), [0; 3]);
        self.set_result(sums, command);
    }

    /// The background color plus the light color matrix applied to IR.
    fn light_color(&mut self, command: Command) {
        let matrix = self.matrix(LIGHT_COLOR);
        let background = self.translation(BACKGROUND);
        let sums = self.transform(&matrix, self.ir_vector(), background);
        self.set_result(sums, command);
    }

    /// The vertex color multiplied by IR, still with its fraction.
    fn lit_color(&self) -> Vector {
        let color = self.color(RGBC);
        std::array::from_fn(|n| (color[n] * self.ir(n)) << 4)
    }

    fn color_color(&mut self, command: Command) {
        let product = self.lit_color();
        self.set_result(product, command);
        self.push_color();
    }

    fn color_depth(&mut self, command: Command) {
        let product = self.lit_color();
        self.interpolate(product, command);
        self.push_color();
    }

    fn depth_cue_color(&mut self, color: Vector, command: Command) {
        self.interpolate(color.map(|c| c << 16), command);
        self.push_color();
    }

    fn normal_color(&mut self, vertex: usize, command: Command) {
        self.normal_to_light(vertex, command);
        self.light_color(command);
        self.push_color();
    }

    fn normal_color_color(&mut self, vertex: usize, command: Command) {
        self.normal_to_light(vertex, command);
        self.light_color(command);
        self.color_color(command);
    }

    fn normal_color_depth(&mut self, vertex: usize, command: Command) {
        self.normal_to_light(vertex, command);
        self.light_color(command);
        self.color_depth(command);
    }
}
