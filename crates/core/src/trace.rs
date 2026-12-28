//! A record of the last commands the GPU and the CD-ROM got, for the debugging
//! tools. It is off unless asked for, and is no part of the console's state.
//!
//! Source: <https://psx-spx.consoledev.net/graphicsprocessingunitgpu/> and
//! <https://psx-spx.consoledev.net/cdromdrive/>

use std::collections::VecDeque;

/// Entries kept; the oldest go first.
const CAPACITY: usize = 4000;
/// Words or bytes of a command kept: enough for the largest polygon.
const KEPT: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Gp0,
    Gp1,
    Command,
    /// An interrupt of the CD-ROM, with its response.
    Response,
}

#[derive(Debug)]
pub struct Entry {
    pub frame: u64,
    kind: Kind,
    /// The command or interrupt number of the CD-ROM.
    code: u8,
    words: Vec<u32>,
}

#[derive(Default)]
pub struct Log {
    on: bool,
    /// The frame new entries belong to.
    pub(crate) frame: u64,
    entries: VecDeque<Entry>,
}

impl Log {
    /// Turning the log off forgets what it holds.
    pub fn set(&mut self, on: bool) {
        self.on = on;
        if !on {
            self.entries.clear();
        }
    }

    pub fn entries(&self) -> &VecDeque<Entry> {
        &self.entries
    }

    pub(crate) fn add(&mut self, kind: Kind, code: u8, words: impl Iterator<Item = u32>) {
        if !self.on {
            return;
        }
        if self.entries.len() == CAPACITY {
            self.entries.pop_front();
        }
        self.entries.push_back(Entry {
            frame: self.frame,
            kind,
            code,
            words: words.take(KEPT).collect(),
        });
    }
}

fn gp0_name(word: u32) -> String {
    let op = word >> 24;
    let flag = |bit: u32, name: &'static str| if op & bit != 0 { name } else { "" };
    match op >> 5 {
        0 => match op {
            0x00 => "nop".into(),
            0x01 => "clear texture cache".into(),
            0x02 => "fill rectangle".into(),
            0x1F => "interrupt request".into(),
            _ => "unknown".into(),
        },
        1 => format!(
            "{}{}{}{}",
            flag(0x10, "shaded "),
            flag(0x04, "textured "),
            flag(0x02, "transparent "),
            if op & 0x08 != 0 { "quad" } else { "triangle" }
        ),
        2 => format!(
            "{}{}",
            flag(0x10, "shaded "),
            if op & 0x08 != 0 { "polyline" } else { "line" }
        ),
        3 => format!(
            "{}{}rectangle {}",
            flag(0x04, "textured "),
            flag(0x02, "transparent "),
            ["any size", "1x1", "8x8", "16x16"][(op as usize >> 3) & 3]
        ),
        4 => "copy within VRAM".into(),
        5 => "copy to VRAM".into(),
        6 => "copy from VRAM".into(),
        _ => match op {
            0xE1 => "draw mode".into(),
            0xE2 => "texture window".into(),
            0xE3 => "drawing area top left".into(),
            0xE4 => "drawing area bottom right".into(),
            0xE5 => "drawing offset".into(),
            0xE6 => "mask setting".into(),
            _ => "unknown".into(),
        },
    }
}

fn gp1_name(word: u32) -> &'static str {
    match (word >> 24) & 0x3F {
        0x00 => "reset",
        0x01 => "reset command buffer",
        0x02 => "acknowledge interrupt",
        0x03 => "display on or off",
        0x04 => "DMA direction",
        0x05 => "display start",
        0x06 => "horizontal range",
        0x07 => "vertical range",
        0x08 => "display mode",
        0x10..=0x1F => "read a register",
        _ => "unknown",
    }
}

fn command_name(code: u8) -> &'static str {
    match code {
        0x01 => "Getstat",
        0x02 => "Setloc",
        0x03 => "Play",
        0x04 => "Forward",
        0x05 => "Backward",
        0x06 => "ReadN",
        0x07 => "MotorOn",
        0x08 => "Stop",
        0x09 => "Pause",
        0x0A => "Init",
        0x0B => "Mute",
        0x0C => "Demute",
        0x0D => "Setfilter",
        0x0E => "Setmode",
        0x0F => "Getparam",
        0x10 => "GetlocL",
        0x11 => "GetlocP",
        0x12 => "SetSession",
        0x13 => "GetTN",
        0x14 => "GetTD",
        0x15 => "SeekL",
        0x16 => "SeekP",
        0x19 => "Test",
        0x1A => "GetID",
        0x1B => "ReadS",
        0x1C => "Reset",
        0x1E => "ReadTOC",
        _ => "unknown",
    }
}

impl Entry {
    /// One line for a person to read.
    pub fn describe(&self) -> String {
        let (name, digits) = match self.kind {
            Kind::Gp0 => (
                format!("GP0 {}", gp0_name(self.words.first().copied().unwrap_or(0))),
                8,
            ),
            Kind::Gp1 => (
                format!("GP1 {}", gp1_name(self.words.first().copied().unwrap_or(0))),
                8,
            ),
            Kind::Command => (format!("{:02X} {}", self.code, command_name(self.code)), 2),
            Kind::Response => {
                let kind = match self.code {
                    1 => "data ready",
                    2 => "complete",
                    3 => "acknowledge",
                    4 => "data end",
                    5 => "error",
                    _ => "unknown",
                };
                (format!("   INT{} {kind}", self.code), 2)
            }
        };
        let words: Vec<String> = self
            .words
            .iter()
            .map(|word| format!("{word:0digits$X}"))
            .collect();
        format!("{:>7}  {name}  {}", self.frame, words.join(" "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_log_holds_the_last_commands_only_while_on() {
        let mut log = Log::default();
        log.add(Kind::Command, 0x01, std::iter::empty());
        assert!(log.entries().is_empty());
        log.set(true);
        log.add(Kind::Command, 0x02, [0, 2, 0x16].into_iter());
        log.add(Kind::Gp0, 0, [0x3C00_0000].into_iter());
        assert_eq!(log.entries()[0].describe(), "      0  02 Setloc  00 02 16");
        assert_eq!(
            log.entries()[1].describe(),
            "      0  GP0 shaded textured quad  3C000000"
        );
        for _ in 0..CAPACITY {
            log.add(Kind::Gp1, 0, [0].into_iter());
        }
        assert_eq!(log.entries().len(), CAPACITY);
        log.set(false);
        assert!(log.entries().is_empty());
    }
}
