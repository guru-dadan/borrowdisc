//! Which key and which gamepad button works each button of the controller, and
//! the text it is kept as.

use borrowdisc_core::sio::button;
use eframe::egui::Key;
use gilrs::Button;

/// The controller's buttons, then the Analog button.
pub const COUNT: usize = 17;
pub const ANALOG: usize = 16;
/// Controllers that can be set up: a multitap in both ports of the console.
pub const PORTS: usize = borrowdisc_core::sio::PLAYERS;

/// Keys the window uses itself.
pub const RESERVED_KEYS: [Key; 8] = [
    Key::L,
    Key::T,
    Key::F5,
    Key::F7,
    Key::F8,
    Key::F11,
    Key::F12,
    Key::Escape,
];

/// Name in the file, name on screen, and the switch bit (none for Analog).
pub const ACTIONS: [(&str, &str, u16); COUNT] = [
    ("up", "Up", button::UP),
    ("down", "Down", button::DOWN),
    ("left", "Left", button::LEFT),
    ("right", "Right", button::RIGHT),
    ("cross", "Cross", button::CROSS),
    ("circle", "Circle", button::CIRCLE),
    ("square", "Square", button::SQUARE),
    ("triangle", "Triangle", button::TRIANGLE),
    ("l1", "L1", button::L1),
    ("r1", "R1", button::R1),
    ("l2", "L2", button::L2),
    ("r2", "R2", button::R2),
    ("l3", "L3", button::L3),
    ("r3", "R3", button::R3),
    ("start", "Start", button::START),
    ("select", "Select", button::SELECT),
    ("analog", "Analog mode", 0),
];

/// Buttons gilrs has a name for. Face buttons are named by where they sit.
const STANDARD: [(Button, &str, &str); 19] = [
    (Button::DPadUp, "DPadUp", "D-pad up"),
    (Button::DPadDown, "DPadDown", "D-pad down"),
    (Button::DPadLeft, "DPadLeft", "D-pad left"),
    (Button::DPadRight, "DPadRight", "D-pad right"),
    (Button::South, "South", "Bottom button"),
    (Button::East, "East", "Right button"),
    (Button::West, "West", "Left button"),
    (Button::North, "North", "Top button"),
    (Button::LeftTrigger, "LeftTrigger", "Left shoulder"),
    (Button::RightTrigger, "RightTrigger", "Right shoulder"),
    (Button::LeftTrigger2, "LeftTrigger2", "Left trigger"),
    (Button::RightTrigger2, "RightTrigger2", "Right trigger"),
    (Button::LeftThumb, "LeftThumb", "Left stick press"),
    (Button::RightThumb, "RightThumb", "Right stick press"),
    (Button::Start, "Start", "Start"),
    (Button::Select, "Select", "Select"),
    (Button::Mode, "Mode", "Guide"),
    (Button::C, "C", "C"),
    (Button::Z, "Z", "Z"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PadButton {
    Standard(Button),
    /// The code of a button the system has no name for.
    Raw(u32),
}

impl PadButton {
    pub fn label(self) -> String {
        match self {
            Self::Standard(button) => STANDARD
                .iter()
                .find(|(known, ..)| *known == button)
                .map_or_else(|| format!("{button:?}"), |(.., label)| (*label).to_owned()),
            Self::Raw(code) => format!("Button {code}"),
        }
    }

    fn name(self) -> String {
        match self {
            Self::Standard(button) => format!("{button:?}"),
            Self::Raw(code) => format!("#{code}"),
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        if let Some(code) = name.strip_prefix('#') {
            return code.parse().ok().map(Self::Raw);
        }
        let found = STANDARD.iter().find(|(_, known, _)| *known == name);
        found.map(|(button, ..)| Self::Standard(*button))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bindings {
    pub keys: [Option<Key>; COUNT],
    pub pad: [Option<PadButton>; COUNT],
    /// The gamepad buttons the player chose, as opposed to the defaults.
    pub chosen: [bool; COUNT],
}

impl Default for Bindings {
    fn default() -> Self {
        use Button as B;
        let keys = [
            Some(Key::ArrowUp),
            Some(Key::ArrowDown),
            Some(Key::ArrowLeft),
            Some(Key::ArrowRight),
            Some(Key::X),
            Some(Key::C),
            Some(Key::Z),
            Some(Key::S),
            Some(Key::Q),
            Some(Key::E),
            Some(Key::Num1),
            Some(Key::Num3),
            None,
            None,
            Some(Key::Enter),
            Some(Key::Backspace),
            Some(Key::A),
        ];
        let pad = [
            B::DPadUp,
            B::DPadDown,
            B::DPadLeft,
            B::DPadRight,
            B::South,
            B::East,
            B::West,
            B::North,
            B::LeftTrigger,
            B::RightTrigger,
            B::LeftTrigger2,
            B::RightTrigger2,
            B::LeftThumb,
            B::RightThumb,
            B::Start,
            B::Select,
            B::Mode,
        ]
        .map(|button| Some(PadButton::Standard(button)));
        Self {
            keys,
            pad,
            chosen: [false; COUNT],
        }
    }
}

impl Bindings {
    /// The other controllers start without keys: the first one has them.
    fn without_keys() -> Self {
        Self {
            keys: [None; COUNT],
            ..Self::default()
        }
    }

    /// Gives a gamepad button to an action, taking it away from any other.
    pub fn set_pad(&mut self, action: usize, button: PadButton) {
        for (other, chosen) in self.pad.iter_mut().zip(&mut self.chosen) {
            if other.take_if(|bound| *bound == button).is_some() {
                *chosen = false;
            }
        }
        self.pad[action] = Some(button);
        self.chosen[action] = true;
    }
}

/// The bindings of every controller.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ports(pub [Bindings; PORTS]);

impl Default for Ports {
    fn default() -> Self {
        Self(std::array::from_fn(|port| match port {
            0 => Bindings::default(),
            _ => Bindings::without_keys(),
        }))
    }
}

impl Ports {
    /// Gives a key to an action. There is one keyboard, so the key is taken
    /// from every other action of both controllers.
    pub fn set_key(&mut self, port: usize, action: usize, key: Key) {
        for bindings in &mut self.0 {
            for other in &mut bindings.keys {
                other.take_if(|bound| *bound == key);
            }
        }
        self.0[port].keys[action] = Some(key);
    }

    /// One `port.action=key,button` line each.
    pub fn to_text(&self) -> String {
        let mut text = String::new();
        for (port, bindings) in self.0.iter().enumerate() {
            for (action, (name, ..)) in ACTIONS.iter().enumerate() {
                let key = bindings.keys[action].map_or("", |key| key.name());
                let pad = bindings.pad[action].map_or_else(String::new, PadButton::name);
                let mark = if bindings.chosen[action] { "*" } else { "" };
                text.push_str(&format!("{}.{name}={key},{pad}{mark}\n", port + 1));
            }
        }
        text
    }

    /// Actions the text does not mention keep their defaults. A line without
    /// a port number is about the first controller.
    pub fn from_text(text: &str) -> Self {
        let mut ports = Self::default();
        for line in text.lines() {
            let Some((name, rest)) = line.split_once('=') else {
                continue;
            };
            let name = name.trim();
            let (port, name) = match name.split_once('.') {
                Some((number, name)) => {
                    let number = number.parse::<usize>().ok();
                    let Some(port) = number.filter(|n| (1..=PORTS).contains(n)) else {
                        continue;
                    };
                    (port - 1, name)
                }
                None => (0, name),
            };
            let action = ACTIONS.iter().position(|(known, ..)| *known == name);
            if let (Some(action), Some((key, pad))) = (action, rest.rsplit_once(',')) {
                ports.0[port].keys[action] = Key::from_name(key.trim());
                let (pad, marked) = match pad.trim().strip_suffix('*') {
                    Some(pad) => (pad, true),
                    None => (pad.trim(), false),
                };
                let pad = PadButton::from_name(pad);
                // Files from before the mark: anything changed was chosen.
                ports.0[port].chosen[action] =
                    pad.is_some() && (marked || pad != Ports::default().0[port].pad[action]);
                ports.0[port].pad[action] = pad;
            }
        }
        ports
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bindings_survive_being_written_out() {
        let mut ports = Ports::default();
        ports.0[0].set_pad(4, PadButton::Raw(65_537));
        // The same button as the default still counts as chosen.
        ports.0[0].set_pad(5, PadButton::Standard(Button::East));
        ports.set_key(1, 5, Key::Comma);
        ports.set_key(7, 4, Key::Period);
        assert_eq!(Ports::from_text(&ports.to_text()), ports);
    }

    #[test]
    fn a_key_or_button_works_one_action_only() {
        let mut ports = Ports::default();
        // The second controller takes the Cross key of the first.
        ports.set_key(1, 4, Key::X);
        assert_eq!(ports.0[0].keys[4], None);
        // Cross takes the button Circle had.
        ports.0[0].set_pad(4, PadButton::Standard(Button::East));
        assert_eq!(ports.0[0].pad[5], None);
    }
}
