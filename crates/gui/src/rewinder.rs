//! When to remember a moment, and how fast to go back through them.

use std::time::{Duration, Instant};

use borrowdisc_core::rewind::Rewind;
use borrowdisc_core::system::System;

/// Frames between two moments, a quarter of a second.
const EVERY: u32 = 15;
/// A minute of them.
const MOMENTS: usize = 240;
const BYTES: usize = 128 << 20;
/// Time between two steps back, so going back runs at about twice the speed.
const STEP: Duration = Duration::from_millis(120);

pub struct Rewinder {
    moments: Rewind,
    frames: u32,
    stepped: Option<Instant>,
    /// Whether the pointer holds the Rewind button.
    pub button_held: bool,
}

impl Default for Rewinder {
    fn default() -> Self {
        Self {
            moments: Rewind::new(MOMENTS, BYTES),
            frames: 0,
            stepped: None,
            button_held: false,
        }
    }
}

impl Rewinder {
    pub fn clear(&mut self) {
        self.moments.clear();
        self.frames = 0;
    }

    /// Counts a frame the console has run.
    pub fn frame(&mut self, system: &mut System) {
        self.frames += 1;
        if self.moments.is_empty() || self.frames >= EVERY {
            self.frames = 0;
            self.moments.record(system);
        }
    }

    /// Goes one moment back, unless it just did. True if the console changed.
    pub fn back(&mut self, system: &mut System) -> bool {
        if self.stepped.is_some_and(|last| last.elapsed() < STEP) {
            return false;
        }
        self.stepped = Some(Instant::now());
        self.frames = 0;
        self.moments.back(system)
    }
}
