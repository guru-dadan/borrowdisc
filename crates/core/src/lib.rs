//! PS1 emulation core.
//!
//! This crate must stay deterministic and free of window, audio, clock and
//! thread dependencies. See `AGENTS.md`.

pub mod bus;
pub mod cop0;
pub mod cpu;
pub mod exe;
pub mod system;

/// R3000A clock rate in Hz (33.8688 MHz, 768 x 44100).
pub const CPU_CLOCK_HZ: u32 = 768 * 44_100;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_clock_matches_documented_rate() {
        assert_eq!(CPU_CLOCK_HZ, 33_868_800);
    }
}
