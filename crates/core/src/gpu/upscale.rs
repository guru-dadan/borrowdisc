//! The larger copy of the video memory, for a sharper picture.
//!
//! Shapes are drawn into it with their corners at the same places and more
//! points in between. Textures are still read from the real video memory.

use super::{Gpu, VRAM_HEIGHT, VRAM_WIDTH};

pub(super) struct Larger {
    scale: usize,
    pixels: Vec<u16>,
}

impl Larger {
    pub fn scale(&self) -> usize {
        self.scale
    }

    fn index(&self, x: usize, y: usize) -> usize {
        let width = VRAM_WIDTH * self.scale;
        (y % (VRAM_HEIGHT * self.scale)) * width + x % width
    }

    /// A pixel by its own position.
    pub fn pixel(&self, x: usize, y: usize) -> u16 {
        self.pixels[self.index(x, y)]
    }

    /// Writes a pixel by its own position, honouring the mask settings.
    pub fn put(&mut self, x: usize, y: usize, value: u16, mask_bits: u32) {
        let index = self.index(x, y);
        if mask_bits & 2 != 0 && self.pixels[index] & 0x8000 != 0 {
            return;
        }
        self.pixels[index] = value | ((mask_bits & 1) as u16) << 15;
    }

    /// The pixels that stand for a real one, by their positions.
    fn block(&self, x: usize, y: usize) -> impl Iterator<Item = (usize, usize)> + use<> {
        let scale = self.scale;
        (0..scale * scale).map(move |n| (x * scale + n % scale, y * scale + n / scale))
    }

    /// Writes a real pixel position in one colour.
    pub fn store(&mut self, x: usize, y: usize, value: u16, mask_bits: u32) {
        for (x, y) in self.block(x, y) {
            self.put(x, y, value, mask_bits);
        }
    }

    pub fn fill(&mut self, x: usize, y: usize, value: u16) {
        self.store(x, y, value, 0);
    }

    /// Copies what stands for one real pixel to another.
    pub fn copy(&mut self, from: (usize, usize), to: (usize, usize), mask_bits: u32) {
        for (source, destination) in self.block(from.0, from.1).zip(self.block(to.0, to.1)) {
            let value = self.pixel(source.0, source.1);
            self.put(destination.0, destination.1, value, mask_bits);
        }
    }
}

impl Gpu {
    /// Draws `scale` times finer from now on, or not at all for 1. What is in
    /// the video memory already starts out as blocks. Cheap to call again.
    pub fn set_upscale(&mut self, scale: usize) {
        if self.larger.as_ref().map_or(1, Larger::scale) == scale {
            return;
        }
        self.larger = (scale > 1).then(|| {
            let mut larger = Larger {
                scale,
                pixels: vec![0; VRAM_WIDTH * VRAM_HEIGHT * scale * scale],
            };
            for (index, &value) in self.vram.iter().enumerate() {
                larger.fill(index % VRAM_WIDTH, index / VRAM_WIDTH, value);
            }
            larger
        });
    }
}
