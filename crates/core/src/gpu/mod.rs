//! GPU: command ports, video timing and the displayed picture.
//!
//! Source: <https://psx-spx.consoledev.net/graphicsprocessingunitgpu/>
//!
//! Commands run instantly. Not emulated: texture cache, rectangle flips,
//! and command timing.
//!
//! For a sharper picture the GPU can also draw into a second, larger copy of
//! the video memory ([`Gpu::set_upscale`]). Games only ever see the real one.

mod raster;
mod record;
mod upscale;

pub use record::{Area, Command, Corner, Style, Texture};

use crate::irq::{self, Irq};
use crate::timers::VideoEvents;

pub const VRAM_WIDTH: usize = 1024;
pub const VRAM_HEIGHT: usize = 512;

/// Video cycles per CPU cycle are `numerator / CLOCK_DENOMINATOR`, so time is
/// kept in those parts of a video cycle. PAL: 11/7. NTSC: 53.693175 MHz over
/// 33.8688 MHz.
// UNVERIFIED: a console keeps the clock of its own region whatever the output
// mode; here the mode picks it, which is the same for a game of that region.
const CLOCK_DENOMINATOR: u32 = 451_584;
const PAL_NUMERATOR: u64 = 709_632;
const NTSC_NUMERATOR: u64 = 715_909;

/// A finished picture in RGBA, row by row.
pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

/// A rectangle of VRAM being filled or read one pixel at a time.
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
struct Transfer {
    x: usize,
    y: usize,
    width: usize,
    height: usize,
    done: usize,
}

impl Transfer {
    fn new(position: u32, size: u32) -> Self {
        let size_of = |value: u32, mask: u32| ((value.wrapping_sub(1) & mask) + 1) as usize;
        Self {
            x: (position & 0x3FF) as usize,
            y: ((position >> 16) & 0x1FF) as usize,
            width: size_of(size & 0xFFFF, 0x3FF),
            height: size_of(size >> 16, 0x1FF),
            done: 0,
        }
    }

    fn next(&mut self) -> Option<(usize, usize)> {
        if self.done == self.width * self.height {
            return None;
        }
        let x = self.x + self.done % self.width;
        let y = self.y + self.done / self.width;
        self.done += 1;
        Some((x % VRAM_WIDTH, y % VRAM_HEIGHT))
    }

    fn finished(self) -> bool {
        self.done == self.width * self.height
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Gpu {
    vram: Box<[u16]>,
    /// Words of the command being collected.
    command: Vec<u32>,
    upload: Option<Transfer>,
    download: Option<Transfer>,
    read_latch: u32,

    // Drawing state (GP0 E1h..E6h).
    draw_mode: u32,
    texture_window: u32,
    area_top_left: u32,
    area_bottom_right: u32,
    draw_offset: u32,
    mask_bits: u32,

    // Display state (GP1).
    display_disabled: bool,
    dma_direction: u32,
    display_start: u32,
    horizontal_range: u32,
    vertical_range: u32,
    display_mode: u32,
    irq: bool,
    irq_edge: bool,

    // Video timing.
    clock: u64,
    line: u32,
    dot_clock: u64,
    frames: u64,

    #[serde(skip)]
    pub trace: crate::trace::Log,

    /// Only for the picture, so it is no part of the state of the machine.
    #[serde(skip)]
    larger: Option<upscale::Larger>,

    /// What was drawn, for a finer picture made elsewhere. Also no state.
    #[serde(skip)]
    recorder: Option<record::Recorder>,
}

impl Default for Gpu {
    fn default() -> Self {
        let mut gpu = Self {
            vram: vec![0; VRAM_WIDTH * VRAM_HEIGHT].into_boxed_slice(),
            command: Vec::new(),
            upload: None,
            download: None,
            read_latch: 0,
            draw_mode: 0,
            texture_window: 0,
            area_top_left: 0,
            area_bottom_right: 0,
            draw_offset: 0,
            mask_bits: 0,
            display_disabled: true,
            dma_direction: 0,
            display_start: 0,
            horizontal_range: 0,
            vertical_range: 0,
            display_mode: 0,
            irq: false,
            irq_edge: false,
            clock: 0,
            line: 0,
            dot_clock: 0,
            frames: 0,
            trace: Default::default(),
            larger: None,
            recorder: None,
        };
        gpu.reset();
        gpu
    }
}

/// How many words the command starting with `word` takes, polylines aside.
fn command_length(word: u32) -> usize {
    let op = word >> 24;
    let textured = usize::from(op & 0x04 != 0);
    let shaded = usize::from(op & 0x10 != 0);
    match op >> 5 {
        0 if op == 0x02 => 3,
        1 => {
            let vertices = if op & 0x08 != 0 { 4 } else { 3 };
            1 + vertices * (1 + textured) + shaded * (vertices - 1)
        }
        2 => 3 + shaded,
        3 => 2 + textured + usize::from(op & 0x18 == 0),
        4 => 4,
        5 | 6 => 3,
        _ => 1,
    }
}

impl Gpu {
    pub(crate) fn has_its_memory(&self) -> bool {
        self.vram.len() == VRAM_WIDTH * VRAM_HEIGHT
    }

    pub(crate) fn swap_memory(&mut self, vram: Box<[u16]>) -> Box<[u16]> {
        if let Some(recorder) = &mut self.recorder {
            recorder.lose();
        }
        std::mem::replace(&mut self.vram, vram)
    }

    fn reset(&mut self) {
        self.command.clear();
        self.upload = None;
        self.download = None;
        self.draw_mode = 0;
        self.texture_window = 0;
        self.area_top_left = 0;
        self.area_bottom_right = 0;
        self.draw_offset = 0;
        self.mask_bits = 0;
        self.display_disabled = true;
        self.dma_direction = 0;
        self.display_start = 0;
        self.horizontal_range = 0x200 | (0x200 + 2560) << 12;
        self.vertical_range = 0x10 | (0x10 + 240) << 10;
        self.display_mode = 0;
        self.irq = false;
    }

    /// Number of frames completed so far (counted at VBlank).
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// The whole video memory, 1024 by 512 pixels.
    pub fn vram(&self) -> &[u16] {
        &self.vram
    }

    pub fn vram_pixel(&self, x: usize, y: usize) -> u16 {
        self.vram[(y % VRAM_HEIGHT) * VRAM_WIDTH + x % VRAM_WIDTH]
    }

    /// Writes a pixel that was not drawn as part of a shape, in both copies.
    fn store(&mut self, x: usize, y: usize, value: u16) {
        self.store_native(x, y, value);
        if let Some(larger) = &mut self.larger {
            larger.store(x, y, value, self.mask_bits);
        }
    }

    /// Writes a pixel, honouring the mask settings.
    fn store_native(&mut self, x: usize, y: usize, value: u16) {
        let index = y * VRAM_WIDTH + x;
        if self.mask_bits & 2 != 0 && self.vram[index] & 0x8000 != 0 {
            return;
        }
        self.vram[index] = value | ((self.mask_bits & 1) as u16) << 15;
    }

    /// GP0: drawing and transfer commands.
    pub fn gp0(&mut self, word: u32) {
        if let Some(mut upload) = self.upload {
            for half in [word as u16, (word >> 16) as u16] {
                if let Some((x, y)) = upload.next() {
                    self.store(x, y, half);
                }
            }
            self.upload = (!upload.finished()).then_some(upload);
            if upload.finished() {
                self.record_write(upload.x, upload.y, upload.width, upload.height);
            }
            return;
        }

        self.command.push(word);
        let first = self.command[0];
        let op = first >> 24;
        let length = self.command.len();
        if op >> 5 == 2 && op & 0x08 != 0 {
            // A polyline ends at a marker where the next vertex would start.
            let shaded = op & 0x10 != 0;
            let at_vertex = if shaded {
                length >= 5 && length % 2 == 1
            } else {
                length >= 4
            };
            if at_vertex && word & 0xF000_F000 == 0x5000_5000 {
                self.command.pop();
                self.finish_command();
            }
        } else if length == command_length(first) {
            self.finish_command();
        }
    }

    fn finish_command(&mut self) {
        let words = std::mem::take(&mut self.command);
        self.trace
            .add(crate::trace::Kind::Gp0, 0, words.iter().copied());
        self.execute(&words);
        // Keep the allocation.
        self.command = words;
        self.command.clear();
    }

    fn execute(&mut self, words: &[u32]) {
        let first = words[0];
        let op = first >> 24;
        match op >> 5 {
            0 => match op {
                0x02 => self.fill(words),
                0x1F => {
                    self.irq_edge |= !self.irq;
                    self.irq = true;
                }
                _ => {}
            },
            1 => self.polygon(words),
            2 => self.lines(words),
            3 => self.rectangle(words),
            4 => self.copy(words[1], words[2], words[3]),
            5 => self.upload = Some(Transfer::new(words[1], words[2])),
            6 => self.download = Some(Transfer::new(words[1], words[2])),
            _ => match op {
                0xE1 => self.draw_mode = first & 0x3FFF,
                0xE2 => self.texture_window = first & 0x000F_FFFF,
                0xE3 => self.area_top_left = first & 0x000F_FFFF,
                0xE4 => self.area_bottom_right = first & 0x000F_FFFF,
                0xE5 => self.draw_offset = first & 0x003F_FFFF,
                0xE6 => self.mask_bits = first & 3,
                _ => {}
            },
        }
    }

    fn fill(&mut self, words: &[u32]) {
        let color = words[0];
        let pixel =
            ((color >> 3) & 0x1F) | ((color >> 11) & 0x1F) << 5 | ((color >> 19) & 0x1F) << 10;
        let x = (words[1] & 0x3F0) as usize;
        let y = ((words[1] >> 16) & 0x1FF) as usize;
        let width = (((words[2] & 0x3FF) + 0x0F) & !0x0F) as usize;
        let height = ((words[2] >> 16) & 0x1FF) as usize;
        for row in 0..height {
            for column in 0..width {
                let index = ((y + row) % VRAM_HEIGHT) * VRAM_WIDTH + (x + column) % VRAM_WIDTH;
                self.vram[index] = pixel as u16;
                if let Some(larger) = &mut self.larger {
                    larger.fill(index % VRAM_WIDTH, index / VRAM_WIDTH, pixel as u16);
                }
            }
        }
        self.record_write(x, y, width, height);
    }

    fn copy(&mut self, source: u32, destination: u32, size: u32) {
        let mut from = Transfer::new(source, size);
        let mut to = Transfer::new(destination, size);
        while let (Some((sx, sy)), Some((dx, dy))) = (from.next(), to.next()) {
            let value = self.vram_pixel(sx, sy);
            self.store_native(dx, dy, value);
            // What was drawn finer stays finer.
            if let Some(larger) = &mut self.larger {
                larger.copy((sx, sy), (dx, dy), self.mask_bits);
            }
        }
        let area = Area {
            x: from.x,
            y: from.y,
            width: from.width,
            height: from.height,
        };
        self.record_copy(area, (to.x, to.y));
    }

    /// GPUREAD: VRAM download data, or the last GP1(10h) answer.
    pub fn read(&mut self) -> u32 {
        if let Some(mut download) = self.download {
            let mut value = 0;
            for shift in [0, 16] {
                if let Some((x, y)) = download.next() {
                    value |= u32::from(self.vram_pixel(x, y)) << shift;
                }
            }
            self.download = (!download.finished()).then_some(download);
            self.read_latch = value;
        }
        self.read_latch
    }

    /// GP1: display control.
    pub fn gp1(&mut self, word: u32) {
        self.trace
            .add(crate::trace::Kind::Gp1, 0, std::iter::once(word));
        let value = word & 0x00FF_FFFF;
        match (word >> 24) & 0x3F {
            0x00 => self.reset(),
            0x01 => {
                self.command.clear();
                self.upload = None;
            }
            0x02 => self.irq = false,
            0x03 => self.display_disabled = value & 1 != 0,
            0x04 => self.dma_direction = value & 3,
            0x05 => self.display_start = value & 0x0007_FFFF,
            0x06 => self.horizontal_range = value,
            0x07 => self.vertical_range = value & 0x000F_FFFF,
            0x08 => self.display_mode = value & 0xFF,
            0x10..=0x1F => match value & 0x0F {
                0x02 => self.read_latch = self.texture_window,
                0x03 => self.read_latch = self.area_top_left,
                0x04 => self.read_latch = self.area_bottom_right,
                0x05 => self.read_latch = self.draw_offset,
                0x07 => self.read_latch = 2,
                0x08 => self.read_latch = 0,
                _ => {}
            },
            _ => {}
        }
    }

    pub fn status(&self) -> u32 {
        let mode = self.display_mode;
        let reading = u32::from(self.download.is_some());
        let request = match self.dma_direction {
            0 => 0,
            3 => reading,
            _ => 1,
        };
        let odd = if self.in_vblank() {
            0
        } else if self.interlaced_480() {
            (self.frames & 1) as u32
        } else {
            self.line & 1
        };
        (self.draw_mode & 0x7FF)
            | self.mask_bits << 11
            | 1 << 13
            | ((mode >> 6) & 1) << 16
            | (mode & 0x3F) << 17
            | u32::from(self.display_disabled) << 23
            | u32::from(self.irq) << 24
            | request << 25
            | 1 << 26
            | reading << 27
            | 1 << 28
            | self.dma_direction << 29
            | odd << 31
    }

    fn pal(&self) -> bool {
        self.display_mode & 0x08 != 0
    }

    fn interlaced_480(&self) -> bool {
        self.display_mode & 0x24 == 0x24
    }

    fn vblank_line(&self) -> u32 {
        let end = (self.vertical_range >> 10) & 0x3FF;
        let lines = if self.pal() { 314 } else { 263 };
        end.clamp(1, lines - 1)
    }

    fn in_vblank(&self) -> bool {
        self.line >= self.vblank_line()
    }

    /// Video cycles per pixel for the current horizontal resolution.
    fn dot_divider(&self) -> u32 {
        if self.display_mode & 0x40 != 0 {
            7
        } else {
            [10, 8, 5, 4][(self.display_mode & 3) as usize]
        }
    }

    /// Advances video timing by `cycles` CPU cycles.
    pub fn tick(&mut self, cycles: u32, irq: &mut Irq) -> VideoEvents {
        let (lines, per_line) = if self.pal() { (314, 3406) } else { (263, 3413) };
        let per_line = u64::from(per_line * CLOCK_DENOMINATOR);
        let numerator = if self.pal() {
            PAL_NUMERATOR
        } else {
            NTSC_NUMERATOR
        };
        let elapsed = u64::from(cycles) * numerator;
        let mut events = VideoEvents::default();

        self.dot_clock += elapsed;
        let per_dot = u64::from(self.dot_divider() * CLOCK_DENOMINATOR);
        events.dots = (self.dot_clock / per_dot) as u32;
        self.dot_clock %= per_dot;

        self.clock += elapsed;
        while self.clock >= per_line {
            self.clock -= per_line;
            events.hblanks += 1;
            self.line = (self.line + 1) % lines;
            if self.line == self.vblank_line() {
                self.frames += 1;
                events.vblank_started = true;
                irq.raise(irq::VBLANK);
            }
        }
        events.in_vblank = self.in_vblank();
        if std::mem::take(&mut self.irq_edge) {
            irq.raise(irq::GPU);
        }
        events
    }

    /// The part of the video memory that is on the screen, or `None` while
    /// the screen is off or shows 24 bits for each pixel, which only
    /// [`Gpu::frame`] can do.
    pub fn display_area(&self) -> Option<Area> {
        if self.display_disabled || self.display_mode & 0x10 != 0 {
            return None;
        }
        let (width, height) = self.picture_size();
        Some(Area {
            x: (self.display_start & 0x3FF) as usize,
            y: ((self.display_start >> 10) & 0x1FF) as usize,
            width,
            height,
        })
    }

    fn picture_size(&self) -> (usize, usize) {
        let width = if self.display_mode & 0x40 != 0 {
            368
        } else {
            [256, 320, 512, 640][(self.display_mode & 3) as usize]
        };
        let start = self.vertical_range & 0x3FF;
        let end = (self.vertical_range >> 10) & 0x3FF;
        let mut height = end.saturating_sub(start).clamp(1, 288) as usize;
        if self.interlaced_480() {
            height *= 2;
        }
        (width, height)
    }

    /// The picture currently sent to the television.
    pub fn frame(&self) -> Frame {
        self.scan_out(1, |x, y| self.vram_pixel(x, y))
    }

    /// The same picture from the larger copy, if there is one. A picture with
    /// 24 bits for each pixel is never drawn, so it has no larger copy.
    pub fn upscaled_frame(&self) -> Frame {
        match &self.larger {
            Some(larger) if self.display_mode & 0x10 == 0 => {
                self.scan_out(larger.scale(), |x, y| larger.pixel(x, y))
            }
            _ => self.frame(),
        }
    }

    /// `pixel` reads the video memory that is `scale` times the real size.
    fn scan_out(&self, scale: usize, pixel_at: impl Fn(usize, usize) -> u16) -> Frame {
        let (width, height) = self.picture_size();
        let (width, height) = (width * scale, height * scale);
        let mut rgba = Vec::with_capacity(width * height * 4);
        let left = (self.display_start & 0x3FF) as usize * scale;
        let top = ((self.display_start >> 10) & 0x1FF) as usize * scale;
        let deep = self.display_mode & 0x10 != 0;
        for y in 0..height {
            for x in 0..width {
                let color = if self.display_disabled {
                    [0; 3]
                } else if deep {
                    // Three bytes per pixel, packed into the 16-bit words.
                    let byte = |offset: usize| {
                        let half = self.vram_pixel(left + offset / 2, top + y);
                        half.to_le_bytes()[offset % 2]
                    };
                    [byte(3 * x), byte(3 * x + 1), byte(3 * x + 2)]
                } else {
                    let pixel = pixel_at(left + x, top + y);
                    let expand = |shift: u16| {
                        let value = ((pixel >> shift) & 0x1F) as u8;
                        value << 3 | value >> 2
                    };
                    [expand(0), expand(5), expand(10)]
                };
                rgba.extend_from_slice(&[color[0], color[1], color[2], 0xFF]);
            }
        }
        Frame {
            width,
            height,
            rgba,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// CPU cycles from one vertical blank to the next.
    fn frame_cycles(gpu: &mut Gpu) -> u32 {
        let mut irq = Irq::default();
        while !gpu.tick(1, &mut irq).vblank_started {}
        let mut cycles = 1;
        while !gpu.tick(1, &mut irq).vblank_started {
            cycles += 1;
        }
        cycles
    }

    #[test]
    fn a_frame_lasts_as_long_as_on_the_console() {
        let mut gpu = Gpu::default();
        // 33.8688 MHz at 59.826 Hz, then at 49.761 Hz.
        assert!(frame_cycles(&mut gpu).abs_diff(566_122) < 100);
        gpu.display_mode = 0x08;
        assert!(frame_cycles(&mut gpu).abs_diff(680_630) < 100);
    }
}
