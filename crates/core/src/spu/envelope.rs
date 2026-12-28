//! The volume generator shared by ADSR envelopes and volume sweeps.

#[derive(Clone, Copy)]
pub struct Rate {
    /// 0 is the fastest, 1Fh the slowest.
    pub shift: u32,
    /// Picks one of the four step sizes.
    pub step: u32,
    pub decreasing: bool,
    pub exponential: bool,
    /// Sweeps only: move towards negative volumes.
    pub negative: bool,
}

/// Advances `level` by one 44.1 kHz sample. `counter` keeps the time between
/// steps and must be zeroed when the rate's purpose changes.
pub fn advance(level: &mut i32, counter: &mut u32, rate: Rate) {
    let mut step = 7 - rate.step as i32;
    if rate.decreasing != rate.negative {
        step = !step;
    }
    step <<= 11_u32.saturating_sub(rate.shift);
    let mut increment = 0x8000_u32 >> rate.shift.saturating_sub(11);
    if rate.exponential && !rate.decreasing && *level > 0x6000 {
        if rate.shift < 10 {
            step >>= 2;
        } else if rate.shift >= 11 {
            increment >>= 2;
        } else {
            step >>= 1;
            increment >>= 1;
        }
    } else if rate.exponential && rate.decreasing {
        step = (step * *level) >> 15;
    }
    // With every rate bit set the volume never moves.
    if rate.shift << 2 | rate.step != 0x7F {
        increment = increment.max(1);
    }
    *counter += increment;
    if *counter & 0x8000 == 0 {
        return;
    }
    *counter &= 0x7FFF;
    let next = *level + step;
    *level = if !rate.decreasing {
        next.clamp(-0x8000, 0x7FFF)
    } else if rate.negative {
        next.clamp(-0x8000, 0)
    } else {
        next.max(0)
    };
}

/// A volume register: either a fixed level or a sweep from the current one.
#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub struct Volume {
    register: u16,
    level: i32,
    counter: u32,
}

impl Volume {
    pub fn set(&mut self, register: u16) {
        self.register = register;
        self.counter = 0;
        if register & 0x8000 == 0 {
            // The register holds half the volume.
            self.level = i32::from((register << 1) as i16);
        }
    }

    pub fn level(&self) -> i32 {
        self.level
    }

    pub fn tick(&mut self) {
        let register = u32::from(self.register);
        if register & 0x8000 == 0 {
            return;
        }
        let rate = Rate {
            shift: (register >> 2) & 0x1F,
            step: register & 3,
            decreasing: register & 0x2000 != 0,
            exponential: register & 0x4000 != 0,
            negative: register & 0x1000 != 0,
        };
        advance(&mut self.level, &mut self.counter, rate);
    }
}
