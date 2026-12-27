//! Drawing of the main window: step bar, screen, disc deck and shelf.

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Shape, Stroke,
    StrokeKind, Ui, UiBuilder, Vec2, pos2, vec2,
};

use crate::deck::{Deck, Disc};

pub const PAGE: Color32 = Color32::from_rgb(0xDD, 0xE5, 0xDC);
pub const INK: Color32 = Color32::from_rgb(0x14, 0x21, 0x1B);
pub const SCREEN: Color32 = Color32::from_rgb(0x0E, 0x16, 0x13);
pub const ON_SCREEN: Color32 = Color32::from_rgb(0xEA, 0xF2, 0xEA);
const MUTED_ON_SCREEN: Color32 = Color32::from_rgb(0xB4, 0xC4, 0xB8);
const MUTED: Color32 = Color32::from_rgb(0x42, 0x54, 0x4A);
const CARD_ON_SCREEN: Color32 = Color32::from_rgb(0x1B, 0x29, 0x24);
pub const ORANGE: Color32 = Color32::from_rgb(0xFF, 0x7A, 0x3D);
const STEP_DONE: Color32 = Color32::from_rgb(0xBC, 0xD0, 0xC2);
const STEP_LATER: Color32 = Color32::from_rgb(0xED, 0xF2, 0xEC);
const BODY: Color32 = Color32::from_rgb(0x1F, 0x4D, 0x3F);
const BODY_SHADE: Color32 = Color32::from_rgb(0x15, 0x38, 0x2D);
const LID_OPEN: Color32 = Color32::from_rgb(0x2B, 0x64, 0x52);
const LID_CLOSED: Color32 = Color32::from_rgb(0x34, 0x7A, 0x64);

pub const CODES: [&str; 4] = [
    "Infinite lives",
    "All weapons",
    "Fly anywhere",
    "Start at any level",
];

/// The sample discs of the design, shown while the games folder is empty.
pub const SAMPLES: [&str; 6] = [
    "Cheat disc",
    "Dune Courier",
    "Night Ferry",
    "Paper Fortress",
    "Signal Runner",
    "Comet Alley",
];

/// Shelf artwork: background and ink, in the order of `SAMPLES`.
const COVERS: [(Color32, Color32); 6] = [
    (ORANGE, INK),
    (
        Color32::from_rgb(0xF2, 0xB8, 0x4B),
        Color32::from_rgb(0x8A, 0x3B, 0x12),
    ),
    (
        Color32::from_rgb(0x23, 0x40, 0x6E),
        Color32::from_rgb(0xBF, 0xD6, 0xF5),
    ),
    (
        Color32::from_rgb(0xD9, 0xC8, 0xE8),
        Color32::from_rgb(0x5A, 0x2F, 0x7E),
    ),
    (
        Color32::from_rgb(0xC2, 0xE0, 0xD3),
        Color32::from_rgb(0x0F, 0x5B, 0x46),
    ),
    (
        Color32::from_rgb(0xB8, 0x32, 0x3C),
        Color32::from_rgb(0xFF, 0xE0, 0xD2),
    ),
];

/// The cover of a disc. It depends only on the name, so it stays the same.
fn cover_index(disc: &Disc) -> usize {
    if disc.cheat {
        return 0;
    }
    SAMPLES
        .iter()
        .position(|&sample| sample == disc.name)
        .unwrap_or_else(|| 1 + disc.name.bytes().map(usize::from).sum::<usize>() % 5)
}

fn round(radius: u8) -> CornerRadius {
    CornerRadius::same(radius)
}

pub fn button(text: &str, fill: Color32, color: Color32) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_owned()).size(16.0).color(color))
        .fill(fill)
        .corner_radius(round(12))
}

pub fn step_bar(ui: &mut Ui, current: usize) {
    const LABELS: [&str; 4] = [
        "Insert cheat disc",
        "Choose codes",
        "Swap in the game",
        "Close lid and play",
    ];
    let gap = ui.spacing().item_spacing.x;
    let width = (ui.available_width() - 3.0 * gap) / 4.0;
    ui.horizontal(|ui| {
        for (index, label) in LABELS.iter().enumerate() {
            let (rect, _) = ui.allocate_exact_size(vec2(width, 48.0), Sense::hover());
            let (fill, color) = match index {
                _ if index == current => (INK, Color32::WHITE),
                _ if index < current => (STEP_DONE, INK),
                _ => (STEP_LATER, INK),
            };
            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, round(12), fill);
            let badge = pos2(rect.left() + 28.0, rect.center().y);
            painter.circle_stroke(badge, 14.0, Stroke::new(1.5, color));
            let font = FontId::proportional(15.0);
            if index < current {
                let tick = [(-5.0, 0.0), (-1.5, 4.0), (6.0, -4.0)].map(|(x, y)| badge + vec2(x, y));
                painter.line(tick.to_vec(), Stroke::new(2.0, color));
            } else {
                let number = (index + 1).to_string();
                painter.text(badge, Align2::CENTER_CENTER, number, font.clone(), color);
            }
            let at = pos2(rect.left() + 52.0, rect.center().y);
            painter.text(at, Align2::LEFT_CENTER, *label, font, color);
        }
    });
}

/// Runs `content` inside the padded area of the screen panel.
pub fn on_screen(ui: &mut Ui, rect: Rect, content: impl FnOnce(&mut Ui)) {
    let builder = UiBuilder::new()
        .max_rect(rect.shrink2(vec2(40.0, 36.0)))
        .layout(egui::Layout::top_down(egui::Align::Min));
    // A child that allocates nothing, so the panel keeps its place in the row.
    let mut child = ui.new_child(builder);
    child.visuals_mut().override_text_color = Some(ON_SCREEN);
    content(&mut child);
}

pub fn title(ui: &mut Ui, text: &str, size: f32) {
    ui.label(RichText::new(text).size(size).strong().color(ON_SCREEN));
}

pub fn muted(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(18.0).color(MUTED_ON_SCREEN));
}

/// Returns whether the user is done choosing.
pub fn codes_panel(ui: &mut Ui, codes: &mut [bool; 4]) -> bool {
    title(ui, "Choose your codes", 32.0);
    ui.add_space(12.0);
    for (label, on) in CODES.iter().zip(codes.iter_mut()) {
        egui::Frame::NONE
            .fill(CARD_ON_SCREEN)
            .corner_radius(round(12))
            .inner_margin(14)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.checkbox(on, RichText::new(*label).size(16.0).color(ON_SCREEN));
            });
    }
    ui.add_space(12.0);
    let count = codes.iter().filter(|&&on| on).count();
    let label = match count {
        0 => "Continue without codes".to_owned(),
        1 => "Continue with 1 code".to_owned(),
        n => format!("Continue with {n} codes"),
    };
    let done = ui.add(button(&label, ORANGE, INK).min_size(vec2(0.0, 48.0)));
    ui.add_space(8.0);
    muted(ui, "Preview: codes have no effect yet.");
    done.clicked()
}

pub fn swap_panel(ui: &mut Ui, deck: &Deck, codes: &[bool; 4]) {
    let game = deck.disc.as_ref().filter(|disc| !disc.cheat);
    let (heading, text) = match game {
        Some(disc) => (
            "Close the lid to play",
            format!(
                "{} is in the deck. Your codes load when the lid closes.",
                disc.name
            ),
        ),
        None if deck.lid_open => (
            "Now pick your game",
            "Choose a game from the shelf. It takes the place of the cheat disc.".to_owned(),
        ),
        None => (
            "Open the lid",
            "Your codes are in memory. Open the lid to take out the cheat disc.".to_owned(),
        ),
    };
    title(ui, heading, 46.0);
    ui.add_space(8.0);
    muted(ui, &text);
    ui.add_space(48.0);
    muted(ui, "Codes ready");
    ui.horizontal_wrapped(|ui| {
        let mut chosen = CODES.iter().zip(codes).filter(|(_, on)| **on).peekable();
        let none = chosen.peek().is_none();
        let labels = chosen
            .map(|(label, _)| *label)
            .chain(none.then_some("None"));
        for label in labels {
            egui::Frame::NONE
                .fill(CARD_ON_SCREEN)
                .corner_radius(round(10))
                .inner_margin(10)
                .show(ui, |ui| ui.label(RichText::new(label).color(ON_SCREEN)));
        }
    });
}

/// Draws the console in a 340x440 area. Returns true if the lid was clicked.
pub fn console(ui: &mut Ui, deck: &Deck) -> bool {
    let (area, _) = ui.allocate_exact_size(vec2(340.0, 440.0), Sense::hover());
    let painter = ui.painter_at(area.expand(20.0));
    let at = |x: f32, y: f32| area.min + vec2(x, y);
    let rect = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(at(x, y), vec2(w, h));

    let body = rect(0.0, 114.0, 340.0, 326.0);
    painter.rect_filled(body.translate(vec2(0.0, 16.0)), round(34), BODY_SHADE);
    painter.rect_filled(body, round(34), BODY);
    let well = rect(28.0, 140.0, 284.0, 274.0);
    painter.rect_filled(well, round(24), SCREEN);

    let center = well.center();
    match &deck.disc {
        Some(disc) => {
            painter.circle_filled(center, 123.0, COVERS[cover_index(disc)].0);
        }
        None => {
            painter.circle_stroke(center, 122.0, Stroke::new(2.0, MUTED));
        }
    }
    painter.circle_filled(center, 39.0, SCREEN);
    painter.circle_filled(center, 19.0, PAGE);

    // The lid is hinged along its top edge and swings up to 100 degrees.
    let open = ui
        .ctx()
        .animate_bool_with_time(egui::Id::unique("lid"), deck.lid_open, 0.35);
    let angle = (open * 100.0).to_radians();
    let (hinge, length) = (132.0, 290.0);
    let height = length * angle.cos();
    // The far edge widens slightly as it lifts, for perspective.
    let flare = 14.0 * angle.sin();
    let corners = [
        at(20.0, hinge),
        at(320.0, hinge),
        at(320.0 + flare, hinge + height),
        at(20.0 - flare, hinge + height),
    ];
    let face = if deck.lid_open { LID_OPEN } else { LID_CLOSED };
    let lid = Rect::from_points(&corners);
    if open < 0.02 {
        painter.rect_filled(lid, round(28), face);
        let icon = lid.center() + vec2(0.0, 14.0);
        let stroke = Stroke::new(7.0, PAGE);
        painter.circle_stroke(icon, 42.0, stroke);
        painter.circle_stroke(icon, 9.0, stroke);
        painter.line_segment(
            [icon + vec2(-42.0, -54.0), icon + vec2(42.0, -70.0)],
            stroke,
        );
    } else {
        let mut points = corners.to_vec();
        // The outline must keep the same winding when the lid passes upright.
        if height < 0.0 {
            points.reverse();
        }
        painter.add(Shape::convex_polygon(points, face, Stroke::NONE));
    }
    ui.interact(lid, egui::Id::unique("lid-click"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

/// The pattern on a cover, in the 190x130 space of the design.
fn cover_art(painter: &egui::Painter, rect: Rect, index: usize) {
    let (back, ink) = COVERS[index];
    painter.rect_filled(rect, round(12), back);
    let scale = vec2(rect.width() / 190.0, rect.height() / 130.0);
    let at = |x: f32, y: f32| rect.min + vec2(x, y) * scale;
    let block = |x: f32, y: f32, w: f32, h: f32| {
        painter.rect_filled(Rect::from_min_max(at(x, y), at(x + w, y + h)), 0.0, ink);
    };
    let polygon = |points: &[(f32, f32)]| {
        let points: Vec<Pos2> = points.iter().map(|&(x, y)| at(x, y)).collect();
        painter.add(Shape::convex_polygon(points, ink, Stroke::NONE));
    };
    let dot = |x: f32, y: f32, radius: f32| {
        painter.circle_filled(at(x, y), radius * scale.x.min(scale.y), ink);
    };
    match index {
        0 => {
            for (y, width) in [(40.0, 70.0), (62.0, 46.0), (84.0, 58.0)] {
                block(38.0, y, 14.0, 14.0);
                block(60.0, y, width, 14.0);
            }
        }
        1 => {
            polygon(&[
                (0.0, 96.0),
                (40.0, 70.0),
                (96.0, 92.0),
                (96.0, 130.0),
                (0.0, 130.0),
            ]);
            polygon(&[(96.0, 92.0), (190.0, 76.0), (190.0, 130.0), (96.0, 130.0)]);
            dot(132.0, 38.0, 18.0);
        }
        2 => {
            polygon(&[(30.0, 78.0), (160.0, 78.0), (142.0, 104.0), (48.0, 104.0)]);
            block(62.0, 56.0, 60.0, 18.0);
            block(84.0, 34.0, 16.0, 20.0);
            block(0.0, 114.0, 190.0, 5.0);
        }
        3 => {
            block(40.0, 60.0, 116.0, 52.0);
            for x in [40.0, 74.0, 108.0, 140.0] {
                block(x, 48.0, 18.0, 14.0);
            }
            painter.rect_filled(
                Rect::from_min_max(at(84.0, 84.0), at(112.0, 112.0)),
                round(8),
                back,
            );
        }
        4 => {
            for (x, y) in [(28.0, 74.0), (60.0, 54.0), (92.0, 34.0), (124.0, 62.0)] {
                block(x, y, 20.0, 98.0 - y);
            }
        }
        _ => {
            dot(120.0, 56.0, 22.0);
            polygon(&[(30.0, 96.0), (98.0, 62.0), (104.0, 72.0)]);
            polygon(&[(56.0, 112.0), (106.0, 76.0), (114.0, 82.0)]);
        }
    }
}

/// A grid of disc covers. Returns the disc that was clicked.
pub fn shelf(ui: &mut Ui, discs: &[Disc], in_deck: Option<&Disc>) -> Option<Disc> {
    let mut picked = None;
    let gap = ui.spacing().item_spacing.x;
    let columns = ((ui.available_width() + gap) / (170.0 + gap))
        .floor()
        .max(1.0);
    let width = (ui.available_width() - (columns - 1.0) * gap) / columns;
    ui.horizontal_wrapped(|ui| {
        for disc in discs {
            let art = vec2(width, width * 130.0 / 190.0);
            let size = art + Vec2::new(0.0, 48.0);
            let (rect, response) = ui.allocate_exact_size(size, Sense::click());
            let lift = if response.hovered() { -4.0 } else { 0.0 };
            let cover = Rect::from_min_size(rect.min + vec2(0.0, lift), art);
            let painter = ui.painter();
            cover_art(painter, cover, cover_index(disc));
            let selected = in_deck == Some(disc);
            if selected || response.has_focus() {
                let stroke = Stroke::new(4.0, INK);
                painter.rect_stroke(cover, round(12), stroke, StrokeKind::Outside);
            }
            let note = match (selected, disc.cheat) {
                (true, _) => "In the deck",
                (false, true) => "Loads codes first",
                (false, false) => "Game",
            };
            let name_at = pos2(rect.left(), rect.top() + art.y + 10.0);
            let painter = ui.painter_at(rect);
            painter.text(
                name_at,
                Align2::LEFT_TOP,
                &disc.name,
                FontId::proportional(16.0),
                INK,
            );
            painter.text(
                name_at + vec2(0.0, 20.0),
                Align2::LEFT_TOP,
                note,
                FontId::proportional(14.0),
                MUTED,
            );
            if response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                picked = Some(disc.clone());
            }
        }
    });
    picked
}
