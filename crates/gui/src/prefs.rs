//! The choices on the Settings page, kept in settings.ini.

use borrowdisc_data::DataDir;

use crate::netplay::{DEFAULT_DELAY, DELAYS};

pub const STATE_SLOTS: u8 = 4;

/// How many times finer the graphics card can draw.
pub const CARD_SCALES: [u8; 3] = [2, 4, 8];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prefs {
    /// Stretch the picture over the whole screen instead of keeping 4:3.
    pub stretch: bool,
    /// Hard pixel edges instead of smoothing.
    pub sharp: bool,
    pub start_full_screen: bool,
    /// In percent.
    pub volume: u8,
    pub muted: bool,
    /// Whether a memory card is in each slot.
    pub cards: [bool; 2],
    /// Whether a multitap is in each controller port.
    pub multitap: [bool; 2],
    pub state_slot: u8,
    /// Whether the cheat scanner window is open.
    pub cheat_scanner: bool,
    /// Whether the memory card manager is open.
    pub memory_manager: bool,
    /// Whether the memory and register viewer is open.
    pub viewer: bool,
    /// Whether GDB may connect from this computer.
    pub gdb_server: bool,
    /// Whether moments are kept to go back to.
    pub rewind: bool,
    /// The host that was last joined.
    pub netplay_address: String,
    /// Frames between pressing and the game seeing it, when hosting.
    pub netplay_delay: u8,
    /// Draw twice as fine as the console does.
    pub upscale: bool,
    /// Let the graphics card draw the picture, `card_scale` times finer.
    pub graphics_card: bool,
    pub card_scale: u8,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            stretch: false,
            sharp: false,
            start_full_screen: false,
            volume: 100,
            muted: false,
            cards: [true; 2],
            multitap: [false; 2],
            state_slot: 1,
            cheat_scanner: false,
            memory_manager: false,
            viewer: false,
            gdb_server: false,
            rewind: false,
            netplay_address: String::new(),
            netplay_delay: DEFAULT_DELAY,
            upscale: false,
            graphics_card: false,
            card_scale: 4,
        }
    }
}

impl Prefs {
    pub fn load(data: &DataDir) -> Self {
        Self::from_values(|key| data.setting(key).ok().flatten())
    }

    /// A setting that is missing or makes no sense keeps its default.
    fn from_values(value: impl Fn(&str) -> Option<String>) -> Self {
        let default = Self::default();
        let yes = |key, default| match value(key).as_deref() {
            Some("yes") => true,
            Some("no") => false,
            _ => default,
        };
        let number = |key| value(key).and_then(|text| text.parse::<u8>().ok());
        Self {
            stretch: yes("stretch", default.stretch),
            sharp: yes("sharp", default.sharp),
            start_full_screen: yes("start_full_screen", default.start_full_screen),
            volume: number("volume").map_or(default.volume, |v| v.min(100)),
            muted: yes("muted", default.muted),
            cards: [yes("card1", true), yes("card2", true)],
            multitap: [yes("multitap1", false), yes("multitap2", false)],
            state_slot: number("state_slot")
                .filter(|slot| (1..=STATE_SLOTS).contains(slot))
                .unwrap_or(default.state_slot),
            cheat_scanner: yes("cheat_scanner", default.cheat_scanner),
            memory_manager: yes("memory_manager", default.memory_manager),
            viewer: yes("viewer", default.viewer),
            gdb_server: yes("gdb_server", default.gdb_server),
            rewind: yes("rewind", default.rewind),
            upscale: yes("upscale", default.upscale),
            graphics_card: yes("graphics_card", default.graphics_card),
            card_scale: number("card_scale")
                .filter(|scale| CARD_SCALES.contains(scale))
                .unwrap_or(default.card_scale),
            netplay_address: value("netplay_address").unwrap_or_default(),
            netplay_delay: number("netplay_delay")
                .filter(|delay| DELAYS.contains(delay))
                .unwrap_or(default.netplay_delay),
        }
    }

    fn values(&self) -> [(&'static str, String); 20] {
        let yes = |on: bool| if on { "yes" } else { "no" }.to_owned();
        [
            ("stretch", yes(self.stretch)),
            ("sharp", yes(self.sharp)),
            ("start_full_screen", yes(self.start_full_screen)),
            ("volume", self.volume.to_string()),
            ("muted", yes(self.muted)),
            ("card1", yes(self.cards[0])),
            ("card2", yes(self.cards[1])),
            ("multitap1", yes(self.multitap[0])),
            ("multitap2", yes(self.multitap[1])),
            ("state_slot", self.state_slot.to_string()),
            ("cheat_scanner", yes(self.cheat_scanner)),
            ("memory_manager", yes(self.memory_manager)),
            ("viewer", yes(self.viewer)),
            ("gdb_server", yes(self.gdb_server)),
            ("rewind", yes(self.rewind)),
            ("netplay_address", self.netplay_address.clone()),
            ("netplay_delay", self.netplay_delay.to_string()),
            ("upscale", yes(self.upscale)),
            ("graphics_card", yes(self.graphics_card)),
            ("card_scale", self.card_scale.to_string()),
        ]
    }

    pub fn save(&self, data: &DataDir) -> std::io::Result<()> {
        for (key, value) in self.values() {
            data.set_setting(key, &value)?;
        }
        Ok(())
    }

    /// The samples as they are to be heard.
    pub fn apply_volume(&self, samples: &mut [i16]) {
        let volume = if self.muted {
            0
        } else {
            i32::from(self.volume)
        };
        for sample in samples {
            *sample = (i32::from(*sample) * volume / 100) as i16;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_being_written_out() {
        let prefs = Prefs {
            stretch: true,
            volume: 35,
            cards: [true, false],
            state_slot: 3,
            netplay_address: "192.168.1.5".to_owned(),
            netplay_delay: 4,
            upscale: true,
            graphics_card: true,
            card_scale: 8,
            ..Prefs::default()
        };
        let values = prefs.values();
        let read = Prefs::from_values(|key| {
            let found = values.iter().find(|(name, _)| *name == key);
            found.map(|(_, value)| value.clone())
        });
        assert_eq!(read, prefs);
    }

    #[test]
    fn volume_scales_the_sound() {
        let mut samples = [1000, -1000];
        let mut prefs = Prefs {
            volume: 25,
            ..Prefs::default()
        };
        prefs.apply_volume(&mut samples);
        assert_eq!(samples, [250, -250]);
        prefs.muted = true;
        prefs.apply_volume(&mut samples);
        assert_eq!(samples, [0, 0]);
    }
}
