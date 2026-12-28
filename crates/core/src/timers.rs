//! The three root counters.
//!
//! Source: <https://psx-spx.consoledev.net/timers/>
//!
//! Not emulated: the short pauses after a reset, and the HBlank
//! synchronisation modes of timer 0.

use crate::irq::{Irq, TIMER0};

const SYNC_ENABLE: u16 = 1 << 0;
const RESET_AT_TARGET: u16 = 1 << 3;
const IRQ_AT_TARGET: u16 = 1 << 4;
const IRQ_AT_OVERFLOW: u16 = 1 << 5;
const IRQ_REPEAT: u16 = 1 << 6;
const IRQ_TOGGLE: u16 = 1 << 7;
const NO_IRQ_REQUEST: u16 = 1 << 10;
const REACHED_TARGET: u16 = 1 << 11;
const REACHED_OVERFLOW: u16 = 1 << 12;

/// What happened on the video side during one tick.
#[derive(Clone, Copy, Default)]
pub struct VideoEvents {
    pub dots: u32,
    pub hblanks: u32,
    pub vblank_started: bool,
    pub in_vblank: bool,
}

#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
struct Timer {
    counter: u16,
    mode: u16,
    target: u16,
    /// A one-shot timer has already raised its interrupt.
    fired: bool,
    /// System clocks not yet counted by the divide-by-8 prescaler.
    remainder: u32,
    /// Sync mode 3: the awaited blank has happened.
    released: bool,
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct Timers {
    timers: [Timer; 3],
}

impl Timer {
    /// Returns how many of `ticks` count, given the synchronisation mode.
    fn gate(&mut self, index: usize, ticks: u32, video: VideoEvents) -> u32 {
        if self.mode & SYNC_ENABLE == 0 {
            return ticks;
        }
        let sync = (self.mode >> 1) & 3;
        match index {
            // Modes 0 and 3 stop timer 2.
            2 if sync == 0 || sync == 3 => 0,
            // Timer 1 synchronises with VBlank.
            1 => {
                if video.vblank_started {
                    self.released = true;
                    if sync == 1 || sync == 2 {
                        self.counter = 0;
                    }
                }
                let counting = match sync {
                    0 => !video.in_vblank,
                    1 => true,
                    2 => video.in_vblank,
                    _ => self.released,
                };
                if counting { ticks } else { 0 }
            }
            _ => ticks,
        }
    }

    /// Advances the counter. Returns whether an interrupt is requested.
    fn advance(&mut self, ticks: u32) -> bool {
        let mut request = false;
        for _ in 0..ticks {
            self.counter = self.counter.wrapping_add(1);
            if self.counter == self.target {
                self.mode |= REACHED_TARGET;
                request |= self.mode & IRQ_AT_TARGET != 0;
            }
            if self.counter == 0xFFFF {
                self.mode |= REACHED_OVERFLOW;
                request |= self.mode & IRQ_AT_OVERFLOW != 0;
            }
            // The counter shows the target for one tick before wrapping.
            if self.mode & RESET_AT_TARGET != 0 && self.counter == self.target.wrapping_add(1) {
                self.counter = 0;
            }
        }
        if !request || (self.mode & IRQ_REPEAT == 0 && self.fired) {
            return false;
        }
        self.fired = true;
        if self.mode & IRQ_TOGGLE != 0 {
            self.mode ^= NO_IRQ_REQUEST;
            self.mode & NO_IRQ_REQUEST == 0
        } else {
            true
        }
    }
}

impl Timers {
    pub fn tick(&mut self, cycles: u32, video: VideoEvents, irq: &mut Irq) {
        for (index, timer) in self.timers.iter_mut().enumerate() {
            let source = (timer.mode >> 8) & 3;
            let ticks = match index {
                0 if source & 1 != 0 => video.dots,
                1 if source & 1 != 0 => video.hblanks,
                2 if source & 2 != 0 => {
                    timer.remainder += cycles;
                    let ticks = timer.remainder / 8;
                    timer.remainder %= 8;
                    ticks
                }
                _ => cycles,
            };
            let ticks = timer.gate(index, ticks, video);
            if timer.advance(ticks) {
                irq.raise(TIMER0 << index);
            }
        }
    }

    /// Counter, mode and target of a timer, leaving the reached flags set.
    pub(crate) fn peek(&self, n: usize) -> [u32; 3] {
        let timer = &self.timers[n];
        [timer.counter, timer.mode, timer.target].map(u32::from)
    }

    /// `offset` is relative to 0x1F801100.
    pub fn read(&mut self, offset: u32) -> u32 {
        let Some(timer) = self.timers.get_mut((offset >> 4) as usize) else {
            return 0;
        };
        match offset & 0xF {
            0x0 => u32::from(timer.counter),
            0x4 => {
                let mode = timer.mode;
                timer.mode &= !(REACHED_TARGET | REACHED_OVERFLOW);
                u32::from(mode)
            }
            0x8 => u32::from(timer.target),
            _ => 0,
        }
    }

    pub fn write(&mut self, offset: u32, value: u32) {
        let Some(timer) = self.timers.get_mut((offset >> 4) as usize) else {
            return;
        };
        match offset & 0xF {
            0x0 => timer.counter = value as u16,
            // Writing the mode restarts the counter.
            0x4 => {
                *timer = Timer {
                    mode: (value as u16 & 0x03FF) | NO_IRQ_REQUEST,
                    target: timer.target,
                    ..Timer::default()
                };
            }
            0x8 => timer.target = value as u16,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_to_the_target_then_wraps_and_interrupts() {
        let mut timers = Timers::default();
        let mut irq = Irq::default();
        timers.write(0x28, 3);
        timers.write(0x24, u32::from(RESET_AT_TARGET | IRQ_AT_TARGET));
        timers.tick(3, VideoEvents::default(), &mut irq);
        assert_eq!(timers.read(0x20), 3);
        assert_eq!(irq.status, TIMER0 << 2);
        timers.tick(1, VideoEvents::default(), &mut irq);
        assert_eq!(timers.read(0x20), 0);
        assert_ne!(timers.read(0x24) & u32::from(REACHED_TARGET), 0);
        assert_eq!(timers.read(0x24) & u32::from(REACHED_TARGET), 0);
    }
}
