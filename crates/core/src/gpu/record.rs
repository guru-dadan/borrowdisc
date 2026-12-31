//! A list of what the GPU drew, for a program that draws it again elsewhere,
//! finer, with a graphics card.
//!
//! The GPU here still draws everything itself and stays the only one the game
//! sees. The list is just for the picture and is no part of the state.
//!
//! Textures are read from a copy of the video memory at its real size, which
//! the program drawing the list keeps. What was drawn as shapes is missing
//! from that copy until [`Command::Sync`] brings it, which happens before the
//! first shape that reads it.

use super::{Gpu, VRAM_HEIGHT, VRAM_WIDTH};

/// The size of the squares of video memory that are brought up to date.
const TILE: usize = 64;
const TILES_ACROSS: usize = VRAM_WIDTH / TILE;
const TILES_DOWN: usize = VRAM_HEIGHT / TILE;

/// A list nobody takes is dropped beyond these.
const MOST_COMMANDS: usize = 100_000;
const MOST_PIXELS: usize = 8 * VRAM_WIDTH * VRAM_HEIGHT;

/// A rectangle of the video memory, inside its edges.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

impl Area {
    const WHOLE: Self = Self {
        x: 0,
        y: 0,
        width: VRAM_WIDTH,
        height: VRAM_HEIGHT,
    };

    /// The parts of a rectangle that may run off the right or bottom edge and
    /// come back on the other side.
    fn wrapped(x: usize, y: usize, width: usize, height: usize) -> impl Iterator<Item = Self> {
        let split = |start: usize, length: usize, size: usize| {
            let first = length.min(size - start);
            [(start, first), (0, length - first)]
        };
        let columns = split(x % VRAM_WIDTH, width.min(VRAM_WIDTH), VRAM_WIDTH);
        let rows = split(y % VRAM_HEIGHT, height.min(VRAM_HEIGHT), VRAM_HEIGHT);
        rows.into_iter().flat_map(move |(y, height)| {
            columns.into_iter().filter_map(move |(x, width)| {
                (width > 0 && height > 0).then_some(Self {
                    x,
                    y,
                    width,
                    height,
                })
            })
        })
    }

    /// The tiles this rectangle touches, one bit each.
    fn tiles(self) -> u128 {
        let mut tiles = 0;
        for row in self.y / TILE..(self.y + self.height).div_ceil(TILE) {
            for column in self.x / TILE..(self.x + self.width).div_ceil(TILE) {
                tiles |= 1 << (row * TILES_ACROSS + column);
            }
        }
        tiles
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Corner {
    /// Position in the video memory, the drawing offset included.
    pub x: i32,
    pub y: i32,
    pub color: [u8; 3],
    /// Position in the texture page.
    pub u: i32,
    pub v: i32,
}

/// How a texture is read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Texture {
    /// Top left of the texture page.
    pub page: (u16, u16),
    /// Start of the palette.
    pub clut: (u16, u16),
    /// Bits for each texel: 4, 8 or 16.
    pub depth: u8,
    /// The texture window register, GP0(E2h).
    pub window: u32,
    /// The texel is used as it is, without the vertex colour.
    pub raw: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub texture: Option<Texture>,
    /// How a see-through shape is mixed with what is under it: 0 is half of
    /// each, 1 adds, 2 subtracts, 3 adds a quarter. `None` is solid.
    pub blend: Option<u8>,
    pub dither: bool,
    /// Drawn pixels are marked as masked.
    pub set_mask: bool,
    /// Masked pixels are not drawn over.
    pub check_mask: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// A triangle, drawn inside `clip` (inclusive left, top, right, bottom).
    Triangle {
        corners: [Corner; 3],
        style: Style,
        clip: [i32; 4],
    },
    /// A rectangle already cut to the drawing area. `corner` is its top left.
    Rectangle {
        corner: Corner,
        width: i32,
        height: i32,
        style: Style,
    },
    /// Pixels that are now in the video memory as they are given here.
    Write { area: Area, pixels: Vec<u16> },
    /// Pixels drawn earlier as shapes, only for reading textures.
    Sync { area: Area, pixels: Vec<u16> },
    /// A copy inside the video memory. What was drawn finer can stay finer.
    Copy { from: Area, to: (usize, usize) },
}

#[derive(Default)]
pub(super) struct Recorder {
    commands: Vec<Command>,
    /// Pixels held by the commands.
    held: usize,
    /// Tiles whose shapes the copy for textures does not have yet.
    stale: u128,
    /// The list is not the whole story any more: start over.
    lost: bool,
}

impl Recorder {
    fn new() -> Self {
        Self {
            lost: true,
            ..Self::default()
        }
    }

    pub fn lose(&mut self) {
        self.commands.clear();
        self.held = 0;
        self.stale = 0;
        self.lost = true;
    }

    fn push(&mut self, command: Command) {
        if let Command::Write { pixels, .. } | Command::Sync { pixels, .. } = &command {
            self.held += pixels.len();
        }
        self.commands.push(command);
        if self.commands.len() > MOST_COMMANDS || self.held > MOST_PIXELS {
            self.lose();
        }
    }
}

fn read(vram: &[u16], area: Area) -> Vec<u16> {
    let mut pixels = Vec::with_capacity(area.width * area.height);
    for row in area.y..area.y + area.height {
        let start = row * VRAM_WIDTH + area.x;
        pixels.extend_from_slice(&vram[start..start + area.width]);
    }
    pixels
}

impl Gpu {
    /// Keeps a list of what is drawn from now on, or stops. Cheap to call
    /// again. A new list starts with the whole video memory.
    pub fn set_recording(&mut self, on: bool) {
        match (&self.recorder, on) {
            (None, true) => self.recorder = Some(Recorder::new()),
            (Some(_), false) => self.recorder = None,
            _ => {}
        }
    }

    /// What was drawn since the last call.
    pub fn take_commands(&mut self) -> Vec<Command> {
        let Some(recorder) = &mut self.recorder else {
            return Vec::new();
        };
        if std::mem::take(&mut recorder.lost) {
            recorder.commands.clear();
            recorder.held = 0;
            recorder.stale = 0;
            return vec![Command::Write {
                area: Area::WHOLE,
                pixels: self.vram.to_vec(),
            }];
        }
        recorder.held = 0;
        std::mem::take(&mut recorder.commands)
    }

    fn recording(&mut self) -> Option<&mut Recorder> {
        self.recorder.as_mut().filter(|recorder| !recorder.lost)
    }

    /// Call after the video memory in `area` was written other than by drawing
    /// a shape.
    pub(super) fn record_write(&mut self, x: usize, y: usize, width: usize, height: usize) {
        for area in Area::wrapped(x, y, width, height) {
            if self.recording().is_none() {
                return;
            }
            let pixels = read(&self.vram, area);
            if let Some(recorder) = self.recording() {
                recorder.push(Command::Write { area, pixels });
            }
        }
    }

    /// Call after a copy inside the video memory.
    pub(super) fn record_copy(&mut self, from: Area, to: (usize, usize)) {
        let fits =
            |x: usize, y: usize| x + from.width <= VRAM_WIDTH && y + from.height <= VRAM_HEIGHT;
        // A copy that wraps or minds the mask is sent as its outcome.
        if self.mask_bits != 0 || !fits(from.x, from.y) || !fits(to.0, to.1) {
            self.record_write(to.0, to.1, from.width, from.height);
            return;
        }
        let Some(recorder) = self.recording() else {
            return;
        };
        let destination = Area {
            x: to.0,
            y: to.1,
            ..from
        };
        recorder.stale |= destination.tiles();
        recorder.push(Command::Copy { from, to });
    }

    /// Call before a shape is drawn that covers `bounds` (inclusive) at most.
    pub(super) fn record_shape(&mut self, command: Command, bounds: [i32; 4]) {
        if self.recording().is_none() {
            return;
        }
        let texture = match &command {
            Command::Triangle { style, .. } | Command::Rectangle { style, .. } => style.texture,
            _ => None,
        };
        if let Some(texture) = texture {
            self.sync_texture(texture);
        }
        let [left, top, right, bottom] = bounds;
        let (left, top) = (left.max(0), top.max(0));
        let right = right.min(VRAM_WIDTH as i32 - 1);
        let bottom = bottom.min(VRAM_HEIGHT as i32 - 1);
        if left > right || top > bottom {
            return;
        }
        if let Some(recorder) = self.recording() {
            let covered = Area {
                x: left as usize,
                y: top as usize,
                width: (right - left + 1) as usize,
                height: (bottom - top + 1) as usize,
            };
            recorder.stale |= covered.tiles();
            recorder.push(command);
        }
    }

    /// Brings the copy for textures up to date where `texture` reads.
    fn sync_texture(&mut self, texture: Texture) {
        let page_width = match texture.depth {
            4 => 64,
            8 => 128,
            _ => 256,
        };
        let page = (texture.page.0 as usize, texture.page.1 as usize);
        let mut read_tiles = 0;
        for area in Area::wrapped(page.0, page.1, page_width, 256) {
            read_tiles |= area.tiles();
        }
        if texture.depth < 16 {
            let clut = (texture.clut.0 as usize, texture.clut.1 as usize);
            for area in Area::wrapped(clut.0, clut.1, 1 << texture.depth, 1) {
                read_tiles |= area.tiles();
            }
        }
        for tile in 0..TILES_ACROSS * TILES_DOWN {
            let Some(recorder) = self.recording() else {
                return;
            };
            if recorder.stale & read_tiles & (1 << tile) == 0 {
                continue;
            }
            recorder.stale &= !(1 << tile);
            let area = Area {
                x: tile % TILES_ACROSS * TILE,
                y: tile / TILES_ACROSS * TILE,
                width: TILE,
                height: TILE,
            };
            let pixels = read(&self.vram, area);
            if let Some(recorder) = self.recording() {
                recorder.push(Command::Sync { area, pixels });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn send(gpu: &mut Gpu, words: &[u32]) {
        for &word in words {
            gpu.gp0(word);
        }
    }

    fn recording() -> Gpu {
        let mut gpu = Gpu::default();
        send(&mut gpu, &[0xE300_0000, 0xE400_0000 | 1023 | 511 << 10]);
        gpu.set_recording(true);
        gpu.take_commands();
        gpu
    }

    #[test]
    fn a_new_list_starts_with_the_whole_memory() {
        let mut gpu = Gpu::default();
        gpu.set_recording(true);
        let commands = gpu.take_commands();
        assert!(matches!(
            &commands[..],
            [Command::Write {
                area: Area::WHOLE,
                ..
            }]
        ));
        assert!(gpu.take_commands().is_empty());
    }

    #[test]
    fn a_texture_that_was_drawn_is_synced_before_it_is_read() {
        let mut gpu = recording();
        // A red 8x8 rectangle at (128, 0), then a sprite that reads the page
        // starting there as 16-bit texels.
        send(&mut gpu, &[0x7000_00FF, 128]);
        send(&mut gpu, &[0xE100_0102, 0x6500_0000, 600, 0, 4 | 4 << 16]);
        let commands = gpu.take_commands();
        let kinds: Vec<_> = commands
            .iter()
            .map(|command| match command {
                Command::Rectangle { .. } => "rectangle",
                Command::Sync { area, .. } => {
                    assert_eq!((area.x, area.y), (128, 0));
                    "sync"
                }
                _ => "other",
            })
            .collect();
        assert_eq!(kinds, ["rectangle", "sync", "rectangle"]);
        // Nothing changed there since: no second sync.
        send(&mut gpu, &[0x6500_0000, 600, 0, 4 | 4 << 16]);
        assert_eq!(gpu.take_commands().len(), 1);
    }

    #[test]
    fn a_write_that_wraps_is_split_at_the_edges() {
        let mut gpu = recording();
        send(&mut gpu, &[0xA000_0000, 1023, 2 | 1 << 16, 0x0002_0001]);
        let areas: Vec<_> = gpu
            .take_commands()
            .iter()
            .map(|command| match command {
                Command::Write { area, pixels } => (area.x, pixels.clone()),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(areas, [(1023, vec![1]), (0, vec![2])]);
    }
}
