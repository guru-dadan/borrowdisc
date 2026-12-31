//! Software rasteriser for polygons, lines and rectangles.

use super::{Command, Corner, Gpu, VRAM_HEIGHT, VRAM_WIDTH};
use super::{Style as Recorded, Texture};

/// A colour that is about to be written.
#[derive(Clone, Copy)]
struct Source {
    parts: [i32; 3],
    transparent: bool,
    mask: u16,
}

/// Added to 8-bit channels before they are cut to 5 bits.
const DITHER: [[i32; 4]; 4] = [
    [-4, 0, -3, 1],
    [2, -2, 3, -1],
    [-3, 1, -4, 0],
    [3, -1, 2, -2],
];

#[derive(Clone, Copy, Default)]
struct Vertex {
    x: i32,
    y: i32,
    color: [i32; 3],
    u: i32,
    v: i32,
}

impl Vertex {
    fn corner(self) -> Corner {
        Corner {
            x: self.x,
            y: self.y,
            color: self.color.map(|channel| channel.clamp(0, 255) as u8),
            u: self.u,
            v: self.v,
        }
    }
}

/// How the pixels of one primitive are produced.
#[derive(Clone, Copy)]
struct Style {
    textured: bool,
    /// Texture colour is used as is, without the vertex colour.
    raw: bool,
    transparent: bool,
    dither: bool,
    clut_x: usize,
    clut_y: usize,
}

impl Style {
    fn new(command: u32) -> Self {
        let op = command >> 24;
        Self {
            textured: op & 0x04 != 0,
            raw: op & 0x05 == 0x05,
            transparent: op & 0x02 != 0,
            dither: false,
            clut_x: 0,
            clut_y: 0,
        }
    }

    fn set_clut(&mut self, word: u32) {
        let clut = word >> 16;
        self.clut_x = ((clut & 0x3F) * 16) as usize;
        self.clut_y = ((clut >> 6) & 0x1FF) as usize;
    }
}

fn channels(word: u32) -> [i32; 3] {
    [0, 8, 16].map(|shift| ((word >> shift) & 0xFF) as i32)
}

/// Sign-extends an 11-bit coordinate.
fn coordinate(value: u32) -> i32 {
    ((value << 21) as i32) >> 21
}

/// Twice the signed area of the triangle `a`, `b`, `(x, y)`.
fn edge(a: Vertex, b: Vertex, x: i32, y: i32) -> i64 {
    i64::from(b.x - a.x) * i64::from(y - a.y) - i64::from(b.y - a.y) * i64::from(x - a.x)
}

/// Calls `pixel` for every point inside a triangle and the drawing area, with
/// the colour and texture position there. `area` is positive.
fn scan(
    [a, b, c]: [Vertex; 3],
    area: i64,
    (left, top, right, bottom): (i32, i32, i32, i32),
    textured: bool,
    mut pixel: impl FnMut(i32, i32, [i32; 3], i32, i32),
) {
    // Pixels exactly on a right or bottom edge are not drawn.
    let bias = |from: Vertex, to: Vertex| {
        let top_left = (from.y == to.y && to.x > from.x) || to.y < from.y;
        i32::from(!top_left)
    };
    let biases = [bias(b, c), bias(c, a), bias(a, b)];
    let min_y = a.y.min(b.y).min(c.y).max(top);
    let max_y = a.y.max(b.y).max(c.y).min(bottom);
    let min_x = a.x.min(b.x).min(c.x).max(left);
    let max_x = a.x.max(b.x).max(c.x).min(right);
    // Polygons are small enough for all of this to fit in 32 bits, even drawn
    // finer, and dividing those is much faster.
    let area = area as i32;
    let sides = [(b, c), (c, a), (a, b)];
    let across = sides.map(|(from, to)| from.y - to.y);
    let down = sides.map(|(from, to)| to.x - from.x);
    let mut row = sides.map(|(from, to)| edge(from, to, min_x, min_y) as i32);
    // Colours are often the same all over, and then need no working out.
    let flat = a.color == b.color && a.color == c.color;
    for y in min_y..=max_y {
        let mut w = row;
        let mut entered = false;
        for x in min_x..=max_x {
            if w[0] >= biases[0] && w[1] >= biases[1] && w[2] >= biases[2] {
                entered = true;
                let mix = |p: i32, q: i32, r: i32| (p * w[0] + q * w[1] + r * w[2]) / area;
                let color = if flat {
                    a.color
                } else {
                    [0, 1, 2].map(|n| mix(a.color[n], b.color[n], c.color[n]))
                };
                let (u, v) = if textured {
                    (mix(a.u, b.u, c.u), mix(a.v, b.v, c.v))
                } else {
                    (0, 0)
                };
                pixel(x, y, color, u, v);
            } else if entered {
                // A triangle is convex: nothing more on this row.
                break;
            }
            w = [w[0] + across[0], w[1] + across[1], w[2] + across[2]];
        }
        row = [row[0] + down[0], row[1] + down[1], row[2] + down[2]];
    }
}

impl Gpu {
    fn vertex(&self, position: u32) -> Vertex {
        Vertex {
            x: coordinate(position) + coordinate(self.draw_offset),
            y: coordinate(position >> 16) + coordinate(self.draw_offset >> 11),
            ..Vertex::default()
        }
    }

    /// The drawing area as inclusive (left, top, right, bottom).
    fn clip(&self) -> (i32, i32, i32, i32) {
        let x = |value: u32| (value & 0x3FF) as i32;
        let y = |value: u32| ((value >> 10) & 0x1FF) as i32;
        (
            x(self.area_top_left),
            y(self.area_top_left),
            x(self.area_bottom_right),
            y(self.area_bottom_right),
        )
    }

    /// The same shape as the list of commands describes it.
    fn recorded(&self, style: Style) -> Recorded {
        let depth = [4, 8, 16, 16][((self.draw_mode >> 7) & 3) as usize];
        Recorded {
            texture: style.textured.then(|| Texture {
                page: (
                    (self.draw_mode & 0xF) as u16 * 64,
                    ((self.draw_mode >> 4) & 1) as u16 * 256,
                ),
                clut: (style.clut_x as u16, style.clut_y as u16),
                depth,
                window: self.texture_window,
                raw: style.raw,
            }),
            blend: style
                .transparent
                .then_some(((self.draw_mode >> 5) & 3) as u8),
            dither: style.dither,
            set_mask: self.mask_bits & 1 != 0,
            check_mask: self.mask_bits & 2 != 0,
        }
    }

    fn texel(&self, u: i32, v: i32, style: Style) -> u16 {
        let window = self.texture_window;
        let apply = |value: i32, mask: u32, offset: u32| {
            let value = value as u32 & 0xFF;
            ((value & !(mask * 8)) | ((offset & mask) * 8)) as usize
        };
        let u = apply(u, window & 0x1F, (window >> 10) & 0x1F);
        let v = apply(v, (window >> 5) & 0x1F, (window >> 15) & 0x1F);
        let page_x = ((self.draw_mode & 0xF) * 64) as usize;
        let page_y = (((self.draw_mode >> 4) & 1) * 256) as usize;
        match (self.draw_mode >> 7) & 3 {
            0 => {
                let word = self.vram_pixel(page_x + u / 4, page_y + v);
                let index = (word >> ((u % 4) * 4)) & 0xF;
                self.vram_pixel(style.clut_x + usize::from(index), style.clut_y)
            }
            1 => {
                let word = self.vram_pixel(page_x + u / 2, page_y + v);
                let index = (word >> ((u % 2) * 8)) & 0xFF;
                self.vram_pixel(style.clut_x + usize::from(index), style.clut_y)
            }
            _ => self.vram_pixel(page_x + u, page_y + v),
        }
    }

    /// The colour of one pixel of a shape, or `None` for a hole.
    fn source(
        &self,
        (x, y): (usize, usize),
        color: [i32; 3],
        u: i32,
        v: i32,
        style: Style,
    ) -> Option<Source> {
        let dither = if style.dither {
            DITHER[y & 3][x & 3]
        } else {
            0
        };
        let finish = |value: i32| (value + dither).clamp(0, 255) >> 3;

        let mut transparent = style.transparent;
        let mut mask = 0;
        let parts = if style.textured {
            let texel = self.texel(u, v, style);
            // All-zero texels are holes.
            if texel == 0 {
                return None;
            }
            // In textures, bit 15 selects which texels are see-through.
            transparent &= texel & 0x8000 != 0;
            mask = texel & 0x8000;
            let parts = [0, 5, 10].map(|shift| i32::from((texel >> shift) & 0x1F));
            if style.raw {
                parts
            } else {
                [0, 1, 2].map(|n| finish((parts[n] * color[n]) >> 4))
            }
        } else {
            color.map(finish)
        };

        Some(Source {
            parts,
            transparent,
            mask,
        })
    }

    /// The pixel to write over `under`.
    fn mix(&self, source: Source, under: u16) -> u16 {
        let mut front = source.parts;
        if source.transparent {
            let back = [0, 5, 10].map(|shift| i32::from((under >> shift) & 0x1F));
            let mode = (self.draw_mode >> 5) & 3;
            front = [0, 1, 2].map(|n| {
                let (b, f) = (back[n], front[n]);
                match mode {
                    0 => (b + f) / 2,
                    1 => b + f,
                    2 => b - f,
                    _ => b + f / 4,
                }
                .clamp(0, 31)
            });
        }
        let pixel = front[0] | front[1] << 5 | front[2] << 10;
        pixel as u16 | source.mask
    }

    /// Shades and writes one pixel that is already inside the drawing area.
    fn plot(&mut self, x: i32, y: i32, color: [i32; 3], u: i32, v: i32, style: Style) {
        let (x, y) = (x as usize % VRAM_WIDTH, y as usize % VRAM_HEIGHT);
        if let Some(source) = self.source((x, y), color, u, v, style) {
            let pixel = self.mix(source, self.vram_pixel(x, y));
            self.store_native(x, y, pixel);
        }
    }

    /// The same for one pixel of the larger copy. `x` and `y` are its own.
    fn plot_larger(&mut self, x: i32, y: i32, color: [i32; 3], u: i32, v: i32, style: Style) {
        let Some(larger) = &self.larger else {
            return;
        };
        let scale = larger.scale();
        let (x, y) = (
            x as usize % (VRAM_WIDTH * scale),
            y as usize % (VRAM_HEIGHT * scale),
        );
        let under = larger.pixel(x, y);
        // Dithered as the pixel it is a part of.
        if let Some(source) = self.source((x / scale, y / scale), color, u, v, style) {
            let pixel = self.mix(source, under);
            if let Some(larger) = &mut self.larger {
                larger.put(x, y, pixel, self.mask_bits);
            }
        }
    }

    /// A pixel of a rectangle or line, which are as blocky in the larger copy.
    fn block(&mut self, x: i32, y: i32, color: [i32; 3], u: i32, v: i32, style: Style) {
        // Before the pixel itself changes what a texture may hold.
        if let Some(scale) = self.larger.as_ref().map(|larger| larger.scale() as i32) {
            for down in 0..scale {
                for across in 0..scale {
                    let at = (x * scale + across, y * scale + down);
                    self.plot_larger(at.0, at.1, color, u, v, style);
                }
            }
        }
        self.plot(x, y, color, u, v, style);
    }

    pub(super) fn polygon(&mut self, words: &[u32]) {
        let op = words[0] >> 24;
        let shaded = op & 0x10 != 0;
        let count = if op & 0x08 != 0 { 4 } else { 3 };
        let mut style = Style::new(words[0]);
        let mut vertices = [Vertex::default(); 4];
        let mut next = 0;
        for (index, vertex) in vertices.iter_mut().take(count).enumerate() {
            let color = if shaded || index == 0 {
                next += 1;
                channels(words[next - 1])
            } else {
                channels(words[0])
            };
            let mut built = self.vertex(words[next]);
            built.color = color;
            next += 1;
            if style.textured {
                let word = words[next];
                next += 1;
                built.u = (word & 0xFF) as i32;
                built.v = ((word >> 8) & 0xFF) as i32;
                match index {
                    0 => style.set_clut(word),
                    1 => {
                        // The texture page bits replace those of GP0(E1h).
                        self.draw_mode = (self.draw_mode & !0x09FF) | ((word >> 16) & 0x09FF);
                    }
                    _ => {}
                }
            }
            *vertex = built;
        }
        style.dither = self.draw_mode & 0x200 != 0 && (shaded || (style.textured && !style.raw));
        self.triangle([vertices[0], vertices[1], vertices[2]], style);
        if count == 4 {
            self.triangle([vertices[1], vertices[2], vertices[3]], style);
        }
    }

    fn triangle(&mut self, [a, mut b, mut c]: [Vertex; 3], style: Style) {
        let mut area = edge(a, b, c.x, c.y);
        if area == 0 {
            return;
        }
        // Keep one winding so that "inside" is always positive.
        if area < 0 {
            std::mem::swap(&mut b, &mut c);
            area = -area;
        }
        let min_x = a.x.min(b.x).min(c.x);
        let max_x = a.x.max(b.x).max(c.x);
        let min_y = a.y.min(b.y).min(c.y);
        let max_y = a.y.max(b.y).max(c.y);
        // Oversized polygons are dropped.
        if max_x - min_x > 1023 || max_y - min_y > 511 {
            return;
        }
        let (left, top, right, bottom) = self.clip();
        let command = Command::Triangle {
            corners: [a, b, c].map(Vertex::corner),
            style: self.recorded(style),
            clip: [left, top, right, bottom],
        };
        let bounds = [
            min_x.max(left),
            min_y.max(top),
            max_x.min(right),
            max_y.min(bottom),
        ];
        self.record_shape(command, bounds);
        if let Some(scale) = self.larger.as_ref().map(|larger| larger.scale() as i32) {
            let finer = |vertex: Vertex| Vertex {
                x: vertex.x * scale,
                y: vertex.y * scale,
                ..vertex
            };
            let clip = (
                left * scale,
                top * scale,
                right * scale + scale - 1,
                bottom * scale + scale - 1,
            );
            let corners = [finer(a), finer(b), finer(c)];
            scan(
                corners,
                area * i64::from(scale * scale),
                clip,
                style.textured,
                |x, y, color, u, v| {
                    self.plot_larger(x, y, color, u, v, style);
                },
            );
        }
        scan(
            [a, b, c],
            area,
            (left, top, right, bottom),
            style.textured,
            |x, y, color, u, v| self.plot(x, y, color, u, v, style),
        );
    }

    pub(super) fn lines(&mut self, words: &[u32]) {
        let shaded = words[0] >> 24 & 0x10 != 0;
        let mut style = Style::new(words[0]);
        style.textured = false;
        style.dither = self.draw_mode & 0x200 != 0;

        let mut previous: Option<Vertex> = None;
        let mut color = channels(words[0]);
        let mut rest = &words[1..];
        while let Some((&first, tail)) = rest.split_first() {
            // In shaded lines every vertex after the first has its own colour.
            let position = match (shaded && previous.is_some(), tail.split_first()) {
                (true, Some((&position, tail))) => {
                    color = channels(first);
                    rest = tail;
                    position
                }
                _ => {
                    rest = tail;
                    first
                }
            };
            let mut vertex = self.vertex(position);
            vertex.color = color;
            if let Some(start) = previous {
                self.line(start, vertex, style);
            }
            previous = Some(vertex);
        }
    }

    fn line(&mut self, a: Vertex, b: Vertex, style: Style) {
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        if dx.abs() > 1023 || dy.abs() > 511 {
            return;
        }
        let steps = dx.abs().max(dy.abs()).max(1);
        let (left, top, right, bottom) = self.clip();
        for step in 0..=dx.abs().max(dy.abs()) {
            let along = |from: i32, delta: i32| from + (delta * step + steps / 2).div_euclid(steps);
            let (x, y) = (along(a.x, dx), along(a.y, dy));
            if (left..=right).contains(&x) && (top..=bottom).contains(&y) {
                let color = [0, 1, 2].map(|n| along(a.color[n], b.color[n] - a.color[n]));
                let point = Vertex {
                    x,
                    y,
                    color,
                    ..Vertex::default()
                };
                let command = Command::Rectangle {
                    corner: point.corner(),
                    width: 1,
                    height: 1,
                    style: self.recorded(style),
                };
                self.record_shape(command, [x, y, x, y]);
                self.block(x, y, color, 0, 0, style);
            }
        }
    }

    pub(super) fn rectangle(&mut self, words: &[u32]) {
        let op = words[0] >> 24;
        let mut style = Style::new(words[0]);
        let color = channels(words[0]);
        let origin = self.vertex(words[1]);
        let (mut u0, mut v0) = (0, 0);
        if style.textured {
            u0 = (words[2] & 0xFF) as i32;
            v0 = ((words[2] >> 8) & 0xFF) as i32;
            style.set_clut(words[2]);
        }
        let (width, height) = match (op >> 3) & 3 {
            0 => {
                let size = words[words.len() - 1];
                ((size & 0x3FF) as i32, ((size >> 16) & 0x1FF) as i32)
            }
            1 => (1, 1),
            2 => (8, 8),
            _ => (16, 16),
        };
        let (left, top, right, bottom) = self.clip();
        let across = origin.x.max(left)..(origin.x + width).min(right + 1);
        let down = origin.y.max(top)..(origin.y + height).min(bottom + 1);
        if !across.is_empty() && !down.is_empty() {
            let first = Vertex {
                x: across.start,
                y: down.start,
                color,
                u: u0 + across.start - origin.x,
                v: v0 + down.start - origin.y,
            };
            let command = Command::Rectangle {
                corner: first.corner(),
                width: across.end - across.start,
                height: down.end - down.start,
                style: self.recorded(style),
            };
            let bounds = [across.start, down.start, across.end - 1, down.end - 1];
            self.record_shape(command, bounds);
        }
        for y in down {
            for x in across.clone() {
                self.block(x, y, color, u0 + x - origin.x, v0 + y - origin.y, style);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: u16 = 0x001F;

    /// A GPU whose drawing area is the top left 64x64 pixels.
    fn gpu() -> Gpu {
        let mut gpu = Gpu::default();
        gpu.gp0(0xE300_0000);
        gpu.gp0(0xE400_0000 | 63 | 63 << 10);
        gpu
    }

    fn send(gpu: &mut Gpu, words: &[u32]) {
        for &word in words {
            gpu.gp0(word);
        }
    }

    fn xy(x: u32, y: u32) -> u32 {
        x | y << 16
    }

    #[test]
    fn a_quad_excludes_its_right_and_bottom_edges() {
        let mut gpu = gpu();
        send(
            &mut gpu,
            &[0x2800_00FF, xy(2, 2), xy(6, 2), xy(2, 6), xy(6, 6)],
        );
        let drawn: Vec<_> = (0..8 * 8)
            .filter(|i| gpu.vram_pixel(i % 8, i / 8) == RED)
            .collect();
        assert_eq!(drawn.len(), 16);
        assert_eq!(gpu.vram_pixel(2, 2), RED);
        assert_eq!(gpu.vram_pixel(5, 5), RED);
        assert_eq!(gpu.vram_pixel(6, 5), 0);
    }

    #[test]
    fn a_larger_copy_has_finer_edges_and_changes_nothing_else() {
        let triangle = [0x2000_00FF, xy(0, 0), xy(8, 0), xy(0, 8)];
        let mut plain = gpu();
        send(&mut plain, &triangle);
        let mut fine = gpu();
        fine.set_upscale(2);
        send(&mut fine, &triangle);
        assert_eq!(fine.vram(), plain.vram());

        // Along the slope, one pixel is only partly covered.
        fine.display_mode = 0;
        fine.display_disabled = false;
        let picture = fine.upscaled_frame();
        assert_eq!(picture.width, 512);
        let red = |x: usize, y: usize| picture.rgba[(y * picture.width + x) * 4] != 0;
        assert!(red(14, 0) && !red(15, 1) && red(13, 1));
        // What the CPU uploads is there too, as blocks.
        send(
            &mut fine,
            &[0xA000_0000, xy(20, 20), xy(1, 1), u32::from(RED)],
        );
        let picture = fine.upscaled_frame();
        let red = |x: usize, y: usize| picture.rgba[(y * picture.width + x) * 4] != 0;
        assert!(red(40, 40) && red(41, 41) && !red(42, 42));
    }

    #[test]
    fn a_polyline_ends_at_its_terminator() {
        let mut gpu = gpu();
        send(
            &mut gpu,
            &[0x4800_00FF, xy(0, 0), xy(3, 0), xy(3, 3), 0x5555_5555],
        );
        assert_eq!(gpu.vram_pixel(2, 0), RED);
        assert_eq!(gpu.vram_pixel(3, 3), RED);
        // The next command is read from the start again.
        send(&mut gpu, &[0x6800_00FF, xy(10, 10)]);
        assert_eq!(gpu.vram_pixel(10, 10), RED);
    }

    #[test]
    fn a_4_bit_texture_uses_its_palette_and_skips_holes() {
        let mut gpu = gpu();
        // Palette at (0, 100): entry 0 is a hole, entry 1 is red.
        send(
            &mut gpu,
            &[0xA000_0000, xy(0, 100), xy(2, 1), u32::from(RED) << 16],
        );
        // Texture page at x = 128: texels 0 1 0 1.
        send(&mut gpu, &[0xA000_0000, xy(128, 0), xy(1, 1), 0x1010]);
        send(&mut gpu, &[0xE100_0002]);
        // A raw textured 4x1 rectangle at (0, 0).
        send(
            &mut gpu,
            &[0x6500_0000, xy(0, 0), (100 << 6) << 16, xy(4, 1)],
        );
        let row: Vec<_> = (0..4).map(|x| gpu.vram_pixel(x, 0)).collect();
        assert_eq!(row, [0, RED, 0, RED]);
    }

    #[test]
    fn vram_download_returns_what_was_uploaded() {
        let mut gpu = gpu();
        send(&mut gpu, &[0xA000_0000, xy(5, 5), xy(2, 1), 0xABCD_1234]);
        send(&mut gpu, &[0xC000_0000, xy(5, 5), xy(2, 1)]);
        assert_eq!(gpu.read(), 0xABCD_1234);
    }
}
