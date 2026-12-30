//! The page that changes which key and gamepad button does what, drawn as a
//! controller: click a button on it to change it.

use eframe::egui::{
    self, Align2, Color32, CursorIcon, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2,
    vec2,
};

use crate::bindings::{ACTIONS, ANALOG, Bindings, Ports};
use crate::input::{Capture, Input, State};
use crate::theme;

/// The drawing is laid out on this size and shown a bit smaller.
const LAYOUT: Vec2 = vec2(600.0, 340.0);
const SCALE: f32 = 0.8;
const LIST_WIDTH: f32 = 390.0;
const GOOD: Color32 = Color32::from_rgb(0x1F, 0x8A, 0x4C);
const BAD: Color32 = Color32::from_rgb(0xC6, 0x34, 0x2C);
const PLAIN: Color32 = Color32::from_rgb(0x66, 0x72, 0x6E);
const BODY: Color32 = Color32::from_rgb(0x2E, 0x3A, 0x37);
const BUTTON: Color32 = Color32::from_rgb(0x55, 0x66, 0x61);
const HOVER: Color32 = Color32::from_rgb(0x72, 0x87, 0x80);
const HELD: Color32 = Color32::from_rgb(0x35, 0xC4, 0x75);
const MARK: Color32 = Color32::from_rgb(0xF2, 0xF5, 0xF3);

/// Which controller and which of its buttons are being looked at.
#[derive(Default)]
pub struct Controls {
    port: usize,
    selected: usize,
}

/// Where the gamepad button of an action comes from.
#[derive(Clone, Copy)]
enum Status {
    Chosen,
    Default,
    Empty,
}

impl Status {
    fn of(bindings: &Bindings, action: usize) -> Self {
        match bindings.pad[action] {
            None => Self::Empty,
            Some(_) if bindings.chosen[action] => Self::Chosen,
            Some(_) => Self::Default,
        }
    }

    fn color(self) -> Color32 {
        match self {
            Self::Chosen => GOOD,
            Self::Default => PLAIN,
            Self::Empty => BAD,
        }
    }
}

/// What is drawn on a button.
#[derive(Clone, Copy)]
enum Face {
    Text(&'static str),
    Arrow(Vec2),
    Triangle,
    Circle,
    Cross,
    Square,
}

/// Where each action sits on the drawing: action, center, size, what it shows.
/// The order of the actions is that of [`ACTIONS`].
#[rustfmt::skip]
const PARTS: [(usize, f32, f32, f32, f32, Face); 17] = [
    (0, 140.0, 126.0, 34.0, 36.0, Face::Arrow(vec2(0.0, -1.0))),
    (1, 140.0, 194.0, 34.0, 36.0, Face::Arrow(vec2(0.0, 1.0))),
    (2, 106.0, 160.0, 36.0, 34.0, Face::Arrow(vec2(-1.0, 0.0))),
    (3, 174.0, 160.0, 36.0, 34.0, Face::Arrow(vec2(1.0, 0.0))),
    (4, 460.0, 198.0, 38.0, 38.0, Face::Cross),
    (5, 498.0, 160.0, 38.0, 38.0, Face::Circle),
    (6, 422.0, 160.0, 38.0, 38.0, Face::Square),
    (7, 460.0, 122.0, 38.0, 38.0, Face::Triangle),
    (8, 140.0, 60.0, 130.0, 26.0, Face::Text("L1")),
    (9, 460.0, 60.0, 130.0, 26.0, Face::Text("R1")),
    (10, 140.0, 26.0, 130.0, 30.0, Face::Text("L2")),
    (11, 460.0, 26.0, 130.0, 30.0, Face::Text("R2")),
    (12, 230.0, 248.0, 76.0, 76.0, Face::Text("L3")),
    (13, 370.0, 248.0, 76.0, 76.0, Face::Text("R3")),
    (14, 330.0, 138.0, 48.0, 22.0, Face::Text("START")),
    (15, 270.0, 138.0, 48.0, 22.0, Face::Text("SELECT")),
    (ANALOG, 300.0, 180.0, 56.0, 20.0, Face::Text("ANALOG")),
];

impl Controls {
    /// Draws the controls, with the multitap of each port. Returns whether the
    /// bindings changed.
    pub fn show(&mut self, ui: &mut Ui, input: &mut Input, taps: &mut [bool; 2]) -> bool {
        let changed = input.finish_capture(ui.ctx());
        if let Some(capture) = input.capture {
            // The drawing follows the button being waited for.
            (self.port, self.selected) = (capture.port, capture.action);
        }
        // Gamepads do not wake the window up by themselves.
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(30));
        self.page(ui, input, taps) | changed
    }

    fn page(&mut self, ui: &mut Ui, input: &mut Input, taps: &mut [bool; 2]) -> bool {
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.label("Multitap");
            for (port, tap) in taps.iter_mut().enumerate() {
                let label = format!("Port {}", port + 1);
                if ui.selectable_label(*tap, label).clicked() {
                    *tap = !*tap;
                    input.capture = None;
                }
            }
        });
        // A multitap makes a port take four controllers instead of one.
        let players = taps.iter().map(|&tap| if tap { 4 } else { 1 }).sum();
        self.port = self.port.min(players - 1);
        let wide = ui.available_width() >= LAYOUT.x * SCALE + LIST_WIDTH;
        ui.horizontal_wrapped(|ui| {
            for port in 0..players {
                let label = format!("Controller {}", port + 1);
                if ui.selectable_label(self.port == port, label).clicked() {
                    self.port = port;
                    input.capture = None;
                }
            }
        });
        let gamepad = input.gamepad_name(self.port);
        ui.horizontal(|ui| {
            ui.label(match &gamepad {
                Some(name) => format!("Gamepad: {name}"),
                None => "No gamepad. Press a button on one to wake it.".to_owned(),
            });
            let next = (self.port + 1) % players;
            let any = input.gamepad_name(self.port).is_some() || input.gamepad_name(next).is_some();
            let label = format!("Swap gamepads with controller {}", next + 1);
            if any && ui.button(label).clicked() {
                input.swap_gamepads(self.port, next);
            }
        });
        let state = input.state(ui.ctx(), self.port);
        // The list goes under the drawing in a narrow window.
        if wide {
            ui.horizontal_top(|ui| self.body(ui, input, &state, gamepad.is_some()));
        } else {
            self.body(ui, input, &state, gamepad.is_some());
        }
        ui.separator();
        ui.horizontal(|ui| {
            let all = input.capture.is_some_and(|capture| capture.all);
            if all {
                ui.strong(format!(
                    "{} of {}: press {} on the gamepad.",
                    self.selected + 1,
                    ACTIONS.len(),
                    ACTIONS[self.selected].1
                ));
                if ui.button("Skip").clicked() {
                    input.next_capture();
                }
                if ui.button("Stop").clicked() {
                    input.capture = None;
                }
            } else {
                let button = egui::Button::new("Set all gamepad buttons");
                if ui.add_enabled(gamepad.is_some(), button).clicked() {
                    input.capture_all(self.port);
                }
                if ui.button("Restore defaults").clicked() {
                    input.ports.0[self.port] = Ports::default().0[self.port].clone();
                    input.capture = None;
                    changed = true;
                }
            }
        });
        changed
    }

    /// The drawing and the list.
    fn body(&mut self, ui: &mut Ui, input: &mut Input, state: &State, gamepad: bool) {
        ui.vertical(|ui| {
            ui.set_width(LAYOUT.x * SCALE);
            self.drawing(ui, input, state, gamepad);
            legend(ui, &input.ports.0[self.port]);
            ui.label("Click a button on the drawing and press the gamepad.");
            ui.label("Click a box in the list to change it. Esc cancels.");
        });
        ui.vertical(|ui| self.list(ui, input));
    }

    /// Every button with what works it.
    fn list(&mut self, ui: &mut Ui, input: &mut Input) {
        let spacing = ui.spacing_mut();
        spacing.button_padding = vec2(6.0, 1.0);
        spacing.interact_size.y = 20.0;
        spacing.item_spacing.y = 3.0;
        let port = self.port;
        egui::Grid::new("bindings").striped(true).show(ui, |ui| {
            ui.strong("Button");
            ui.strong("Gamepad");
            ui.strong("Keyboard");
            ui.end_row();
            for (action, (_, label, _)) in ACTIONS.iter().enumerate() {
                let bindings = &input.ports.0[port];
                let status = Status::of(bindings, action);
                let button = bindings.pad[action].map(|button| button.label());
                let key = bindings.keys[action].map(|key| key.name().to_owned());
                if ui
                    .selectable_label(self.selected == action, *label)
                    .clicked()
                {
                    self.selected = action;
                    input.capture = None;
                }
                let text = button.unwrap_or_else(|| "Not set".to_owned());
                let text = egui::RichText::new(text).color(status.color());
                if slot(ui, input, port, action, true, text, 180.0) {
                    self.selected = action;
                }
                let text = key.unwrap_or_else(|| "—".to_owned());
                if slot(ui, input, port, action, false, text.into(), 90.0) {
                    self.selected = action;
                }
                ui.end_row();
            }
        });
    }

    fn drawing(&mut self, ui: &mut Ui, input: &mut Input, state: &State, gamepad: bool) {
        let (area, _) = ui.allocate_exact_size(LAYOUT * SCALE, Sense::hover());
        let at = |x: f32, y: f32| area.min + vec2(x, y) * SCALE;
        let painter = ui.painter().clone();
        // The body and its two grips.
        for x in [118.0, 482.0] {
            painter.circle_filled(at(x, 250.0), 80.0 * SCALE, BODY);
        }
        let body = Rect::from_min_max(at(48.0, 82.0), at(552.0, 270.0));
        painter.rect_filled(body, 50, BODY);

        for (action, x, y, width, height, face) in PARTS {
            let rect = Rect::from_center_size(at(x, y), vec2(width, height) * SCALE);
            let response = ui
                .interact(rect, ui.scope_id().with(("part", action)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(ACTIONS[action].1);
            if response.clicked() {
                self.selected = action;
                // Straight to waiting for the gamepad, when there is one.
                input.capture = gamepad.then_some(Capture {
                    port: self.port,
                    action,
                    gamepad: true,
                    all: false,
                });
            }
            let held = match action {
                ANALOG => state.analog,
                _ => state.buttons & ACTIONS[action].2 != 0,
            };
            let fill = if held {
                HELD
            } else if response.hovered() {
                HOVER
            } else {
                BUTTON
            };
            let outline = if self.selected == action {
                Stroke::new(3.0, theme::ORANGE)
            } else {
                Stroke::NONE
            };
            let mut center = rect.center();
            if matches!(action, 12 | 13) {
                // The cap moves with the stick.
                let axis = if action == 12 { 2 } else { 0 };
                let tilt = |value: u8| (f32::from(value) - 128.0) / 128.0 * 14.0 * SCALE;
                painter.circle(center, 38.0 * SCALE, Color32::BLACK, outline);
                center += vec2(tilt(state.sticks[axis]), tilt(state.sticks[axis + 1]));
                painter.circle_filled(center, 26.0 * SCALE, fill);
            } else if matches!(
                face,
                Face::Cross | Face::Circle | Face::Triangle | Face::Square
            ) {
                painter.circle(center, width / 2.0 * SCALE, fill, outline);
            } else {
                painter.rect(rect, 8, fill, outline, StrokeKind::Outside);
            }
            draw_face(&painter, center, face);
            let status = Status::of(&input.ports.0[self.port], action);
            let corner = rect.right_top() + vec2(-2.0, 2.0);
            painter.circle(corner, 5.0, status.color(), Stroke::new(1.0, MARK));
        }
    }
}

fn draw_face(painter: &egui::Painter, center: Pos2, face: Face) {
    let line = Stroke::new(2.5, MARK);
    let point = |x: f32, y: f32| center + vec2(x, y);
    match face {
        Face::Text(text) => {
            let font = FontId::proportional(12.0);
            painter.text(center, Align2::CENTER_CENTER, text, font, MARK);
        }
        Face::Arrow(way) => {
            let across = vec2(way.y, way.x);
            let tip = center + way * 8.0;
            let base = center - way * 5.0;
            let corners = vec![tip, base + across * 7.0, base - across * 7.0];
            painter.add(egui::Shape::convex_polygon(corners, MARK, Stroke::NONE));
        }
        Face::Triangle => {
            let corners = vec![point(0.0, -10.0), point(9.0, 6.0), point(-9.0, 6.0)];
            painter.add(egui::Shape::closed_line(corners, line));
        }
        Face::Circle => {
            painter.circle_stroke(center, 9.0, line);
        }
        Face::Cross => {
            painter.line_segment([point(-8.0, -8.0), point(8.0, 8.0)], line);
            painter.line_segment([point(-8.0, 8.0), point(8.0, -8.0)], line);
        }
        Face::Square => {
            let corners = [(-8.0, -8.0), (8.0, -8.0), (8.0, 8.0), (-8.0, 8.0)];
            let corners: Vec<Pos2> = corners.iter().map(|&(x, y)| point(x, y)).collect();
            painter.add(egui::Shape::closed_line(corners, line));
        }
    }
}

/// How many buttons are in which state.
fn legend(ui: &mut Ui, bindings: &Bindings) {
    let mut counts = [0; 3];
    for action in 0..ACTIONS.len() {
        counts[Status::of(bindings, action) as usize] += 1;
    }
    let kinds = [
        (Status::Chosen, "set by you"),
        (Status::Default, "default"),
        (Status::Empty, "not set"),
    ];
    ui.horizontal(|ui| {
        for (status, name) in kinds {
            let count = counts[status as usize];
            ui.colored_label(status.color(), format!("● {count} {name}"));
        }
    });
}

/// A box that waits for a key or button when clicked. Returns whether it was.
fn slot(
    ui: &mut Ui,
    input: &mut Input,
    port: usize,
    action: usize,
    gamepad: bool,
    text: egui::RichText,
    width: f32,
) -> bool {
    let waiting = input.capture.is_some_and(|current| {
        (current.port, current.action, current.gamepad) == (port, action, gamepad)
    });
    let text = if waiting { "Press…".into() } else { text };
    let button = egui::Button::new(text)
        .min_size(vec2(width, 0.0))
        .selected(waiting);
    let clicked = ui.add(button).clicked();
    if clicked {
        input.capture = Some(Capture {
            port,
            action,
            gamepad,
            all: false,
        });
    }
    clicked
}
