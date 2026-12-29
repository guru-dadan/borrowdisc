//! Drawing of the main window: step bar, screen, disc deck and shelf.

use eframe::egui::{
    self, Align2, Color32, CornerRadius, Pos2, Rect, RichText, Sense, Shape, Stroke, StrokeKind,
    Ui, UiBuilder, Vec2, pos2, vec2,
};

use crate::deck::{Deck, Disc};
use crate::theme::{
    CARD, CARD_ON_SCREEN, HOVER, INK, LINE, MUTED, MUTED_ON_SCREEN, ON_SCREEN, ORANGE, PAGE,
    SCREEN, heading, text,
};

const STEP_DONE: Color32 = Color32::from_rgb(0xC9, 0xDA, 0xCE);
const BODY: Color32 = Color32::from_rgb(0x1F, 0x4D, 0x3F);
const BODY_SHADE: Color32 = Color32::from_rgb(0x15, 0x38, 0x2D);
const LID_OPEN: Color32 = Color32::from_rgb(0x2B, 0x64, 0x52);
const LID_CLOSED: Color32 = Color32::from_rgb(0x34, 0x7A, 0x64);

/// The height of the shelf card, smaller in a short window.
pub fn shelf_height(page: f32) -> f32 {
    if page < 760.0 { 196.0 } else { 232.0 }
}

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

pub fn button(label: &str, fill: Color32, color: Color32) -> egui::Button<'static> {
    let label = RichText::new(label.to_owned())
        .font(heading(15.0))
        .color(color);
    egui::Button::new(label).fill(fill).corner_radius(round(12))
}

/// The wide rectangle of video players, at `place` on the screen. It takes
/// no room from the layout.
pub fn theater_button(ui: &mut Ui, place: Rect) -> bool {
    let button = egui::Button::new("")
        .fill(CARD_ON_SCREEN)
        .corner_radius(round(10));
    // A child, so the row keeps its place for what comes under it.
    let mut child = ui.new_child(UiBuilder::new().max_rect(place));
    let response = child
        .add_sized(place.size(), button)
        .on_hover_text("Theater (T)");
    let icon = Rect::from_center_size(place.center(), vec2(22.0, 14.0));
    let stroke = Stroke::new(2.0, ON_SCREEN);
    child
        .painter()
        .rect_stroke(icon, round(3), stroke, StrokeKind::Middle);
    response.clicked()
}

/// A quiet button that only shows its background under the pointer.
pub fn tool_button(ui: &mut Ui, label: &str, enabled: bool) -> bool {
    flat_button(ui, label, enabled, egui::Sense::click()).clicked()
}

/// A tool button that acts for as long as it is held.
pub fn hold_button(ui: &mut Ui, label: &str) -> bool {
    flat_button(ui, label, true, egui::Sense::drag()).is_pointer_button_down_on()
}

fn flat_button(ui: &mut Ui, label: &str, enabled: bool, sense: egui::Sense) -> egui::Response {
    let color = if enabled { INK } else { MUTED };
    // Not in a scope: in a wrapping row the button itself has to be placed.
    let before = ui.visuals().widgets.clone();
    let widgets = &mut ui.visuals_mut().widgets;
    widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    widgets.inactive.bg_stroke = Stroke::NONE;
    widgets.hovered.weak_bg_fill = HOVER;
    widgets.hovered.bg_stroke = Stroke::NONE;
    widgets.active.weak_bg_fill = LINE;
    widgets.active.bg_stroke = Stroke::NONE;
    let label = RichText::new(label).font(text(15.0)).color(color);
    let button = egui::Button::new(label)
        .min_size(vec2(0.0, 36.0))
        .sense(sense);
    let response = ui.add_enabled(enabled, button);
    ui.visuals_mut().widgets = before;
    response
}

/// The background of a panel, with a soft shadow.
pub fn card(ui: &Ui, rect: Rect) {
    let shadow = egui::epaint::Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: Color32::from_black_alpha(22),
    };
    ui.painter().add(shadow.as_shape(rect, round(20)));
    ui.painter().rect_filled(rect, round(20), CARD);
}

/// The disc of the application icon.
pub fn logo(ui: &mut Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, round(10), BODY);
    painter.circle_filled(rect.center(), size * 0.34, PAGE);
    painter.circle_filled(rect.center(), size * 0.15, ORANGE);
    painter.circle_filled(rect.center(), size * 0.055, BODY);
}

pub fn step_bar(ui: &mut Ui, current: usize) {
    const LABELS: [&str; 4] = [
        "Insert cheat disc",
        "Choose codes",
        "Swap in the game",
        "Close lid and play",
    ];
    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
    card(ui, bar);
    let width = (bar.width() - 8.0) / 4.0;
    for (index, label) in LABELS.iter().enumerate() {
        let min = bar.min + vec2(4.0 + width * index as f32, 4.0);
        let rect = Rect::from_min_size(min, vec2(width, bar.height() - 8.0));
        let (fill, color) = match index {
            _ if index == current => (INK, Color32::WHITE),
            _ => (
                Color32::TRANSPARENT,
                if index < current { INK } else { MUTED },
            ),
        };
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, round(16), fill);

        let galley = painter.layout_no_wrap((*label).to_owned(), heading(14.0), color);
        // The number and the label are centred together.
        let start = rect.center().x - (26.0 + 10.0 + galley.size().x) / 2.0;
        let badge = pos2(start + 13.0, rect.center().y);
        if index < current {
            painter.circle_filled(badge, 12.0, STEP_DONE);
            let tick = [(-5.0, 0.0), (-1.5, 3.5), (5.0, -3.5)].map(|(x, y)| badge + vec2(x, y));
            painter.line(tick.to_vec(), Stroke::new(2.0, INK));
        } else {
            let ring = if index == current { ORANGE } else { LINE };
            painter.circle_stroke(badge, 12.0, Stroke::new(1.5, ring));
            let number = (index + 1).to_string();
            painter.text(badge, Align2::CENTER_CENTER, number, text(13.0), color);
        }
        let at = pos2(start + 36.0, rect.center().y - galley.size().y / 2.0);
        painter.galley(at, galley, color);
    }
}

/// The dark panel that stands for the television.
pub fn screen_back(ui: &Ui, rect: Rect) {
    card(ui, rect);
    ui.painter()
        .rect_filled(rect.shrink(10.0), round(14), SCREEN);
}

/// What the screen shows before there is a disc.
pub fn empty_screen(ui: &mut Ui) {
    let center = ui.max_rect().center();
    let painter = ui.painter();
    let ring = Stroke::new(2.0, CARD_ON_SCREEN);
    let disc = center - vec2(0.0, 56.0);
    painter.circle_stroke(disc, 58.0, Stroke::new(14.0, CARD_ON_SCREEN));
    painter.circle_stroke(disc, 16.0, ring);
    painter.text(
        center + vec2(0.0, 44.0),
        Align2::CENTER_CENTER,
        "No disc",
        heading(28.0),
        ON_SCREEN,
    );
    painter.text(
        center + vec2(0.0, 80.0),
        Align2::CENTER_CENTER,
        "Pick a disc from the shelf, then close the lid.",
        text(16.0),
        MUTED_ON_SCREEN,
    );
}

/// Runs `content` inside the padded area of the screen panel.
pub fn on_screen(ui: &mut Ui, rect: Rect, content: impl FnOnce(&mut Ui)) {
    let builder = UiBuilder::new()
        .max_rect(rect.shrink2(vec2(36.0, 28.0)))
        .layout(egui::Layout::top_down(egui::Align::Min));
    // A child that allocates nothing, so the panel keeps its place in the row.
    let mut child = ui.new_child(builder);
    child.visuals_mut().override_text_color = Some(ON_SCREEN);
    child.spacing_mut().item_spacing.y = 8.0;
    content(&mut child);
}

pub fn title(ui: &mut Ui, label: &str, size: f32) {
    ui.label(RichText::new(label).font(heading(size)).color(ON_SCREEN));
}

pub fn muted(ui: &mut Ui, label: &str) {
    ui.label(RichText::new(label).size(16.0).color(MUTED_ON_SCREEN));
}

/// Returns whether the user is done choosing.
pub fn codes_panel(ui: &mut Ui, codes: &mut [bool; 4]) -> bool {
    title(ui, "Choose your codes", 28.0);
    ui.add_space(12.0);
    for (label, on) in CODES.iter().zip(codes.iter_mut()) {
        egui::Frame::NONE
            .fill(CARD_ON_SCREEN)
            .corner_radius(round(12))
            .inner_margin(egui::Margin::symmetric(14, 10))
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
    let (headline, explanation) = match game {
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
    title(ui, headline, 36.0);
    ui.add_space(8.0);
    muted(ui, &explanation);
    ui.add_space(36.0);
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

/// The size of the console drawing: the design without the empty space above
/// the open lid.
pub const CONSOLE: Vec2 = vec2(340.0, 370.0);

/// Draws the console, `scale` times its size. Returns true if the lid
/// was clicked.
pub fn console(ui: &mut Ui, deck: &Deck, scale: f32) -> bool {
    let size = CONSOLE * scale;
    let (area, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter_at(area.expand(20.0));
    let at = |x: f32, y: f32| area.min + vec2(x, y - 70.0) * scale;
    let rect = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_max(at(x, y), at(x + w, y + h));
    let corner = |radius: f32| round((radius * scale) as u8);

    let body = rect(0.0, 114.0, 340.0, 310.0);
    painter.rect_filled(
        body.translate(vec2(0.0, 16.0 * scale)),
        corner(34.0),
        BODY_SHADE,
    );
    painter.rect_filled(body, corner(34.0), BODY);
    let well = rect(28.0, 136.0, 284.0, 266.0);
    painter.rect_filled(well, corner(24.0), SCREEN);

    let center = well.center();
    match &deck.disc {
        Some(disc) => {
            let color = COVERS[cover_index(disc)].0;
            painter.circle_filled(center, 120.0 * scale, color);
            let shine = Stroke::new(1.0, Color32::from_white_alpha(70));
            painter.circle_stroke(center, 92.0 * scale, shine);
            painter.circle_stroke(center, 56.0 * scale, shine);
        }
        None => {
            let stroke = Stroke::new(2.0, CARD_ON_SCREEN);
            painter.circle_stroke(center, 119.0 * scale, stroke);
        }
    }
    painter.circle_filled(center, 37.0 * scale, SCREEN);
    painter.circle_filled(center, 18.0 * scale, PAGE);

    // The lid is hinged along its top edge and swings up to 100 degrees.
    let open = ui
        .ctx()
        .animate_bool_with_time(egui::Id::unique("lid"), deck.lid_open, 0.35);
    let angle = (open * 100.0).to_radians();
    let (hinge, length) = (132.0, 278.0);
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
        painter.rect_filled(lid, corner(28.0), face);
        let icon = lid.center() + vec2(0.0, 14.0 * scale);
        let stroke = Stroke::new(7.0 * scale, PAGE);
        painter.circle_stroke(icon, 42.0 * scale, stroke);
        painter.circle_stroke(icon, 9.0 * scale, stroke);
        let slash = [vec2(-42.0, -54.0), vec2(42.0, -70.0)].map(|end| icon + end * scale);
        painter.line_segment(slash, stroke);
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
            // The bottom corners, as round as the cover's.
            let radius = 12.0 / scale.x;
            let arc = |center: f32, from: f32| {
                (0..=4).map(move |step| {
                    let angle = (from + 22.5 * step as f32).to_radians();
                    (
                        center + radius * angle.cos(),
                        130.0 - radius + radius * angle.sin(),
                    )
                })
            };
            let mut left = vec![(0.0, 96.0), (40.0, 70.0), (96.0, 92.0), (96.0, 130.0)];
            left.extend(arc(radius, 90.0));
            polygon(&left);
            let mut right = vec![(96.0, 92.0), (190.0, 76.0)];
            right.extend(arc(190.0 - radius, 0.0));
            right.push((96.0, 130.0));
            polygon(&right);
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

/// A row of disc covers that scrolls sideways. Returns the disc that was
/// clicked.
pub fn shelf(
    ui: &mut Ui,
    discs: &[Disc],
    in_deck: Option<&Disc>,
    hint: &str,
    height: f32,
    cover: &mut dyn FnMut(&Disc) -> Option<egui::TextureHandle>,
) -> Option<Disc> {
    let size = vec2(ui.available_width(), height);
    let (area, _) = ui.allocate_exact_size(size, Sense::hover());
    card(ui, area);
    let inner = area.shrink2(vec2(20.0, 14.0));
    let builder = UiBuilder::new()
        .max_rect(inner)
        .layout(egui::Layout::top_down(egui::Align::Min));
    let mut child = ui.new_child(builder);
    let ui = &mut child;
    ui.horizontal(|ui| {
        ui.label(RichText::new("Shelf").font(heading(18.0)));
        ui.label(RichText::new(hint).size(13.0).color(MUTED));
    });

    let mut picked = None;
    egui::ScrollArea::horizontal()
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                // Room for the outline of the first cover.
                ui.add_space(0.0);
                for disc in discs {
                    let picture = cover(disc);
                    if shelf_item(
                        ui,
                        disc,
                        picture.as_ref(),
                        in_deck.is_some_and(|d| same_game(d, disc)),
                        height - 120.0,
                    ) {
                        picked = Some(disc.clone());
                    }
                }
            });
        });
    picked
}

/// Any disc of a multi-disc game marks its case on the shelf.
fn same_game(a: &Disc, b: &Disc) -> bool {
    a.name == b.name && a.set == b.set
}

/// A picture of a box, as large as fits in `rect` without changing its shape.
pub fn box_art(painter: &egui::Painter, rect: Rect, picture: &egui::TextureHandle) {
    let size = picture.resolution_vec2();
    let scale = (rect.width() / size.x).min(rect.height() / size.y);
    let place = Rect::from_center_size(rect.center(), size * scale);
    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    painter.image(picture.id(), place, whole, egui::Color32::WHITE);
}

fn shelf_item(
    ui: &mut Ui,
    disc: &Disc,
    picture: Option<&egui::TextureHandle>,
    selected: bool,
    art_height: f32,
) -> bool {
    let art = vec2(art_height * 190.0 / 130.0, art_height);
    let (rect, response) = ui.allocate_exact_size(art + vec2(0.0, 52.0), Sense::click());
    let lift = ui.ctx().animate_bool(response.id, response.hovered());
    let cover = Rect::from_min_size(rect.min + vec2(0.0, 6.0 - 4.0 * lift), art);
    match picture {
        Some(picture) => {
            ui.painter().rect_filled(cover, round(12), SCREEN);
            box_art(ui.painter(), cover.shrink(4.0), picture);
        }
        None => cover_art(ui.painter(), cover, cover_index(disc)),
    }
    if selected || response.has_focus() {
        let stroke = Stroke::new(3.0, INK);
        ui.painter()
            .rect_stroke(cover, round(12), stroke, StrokeKind::Outside);
    }
    let note = match (selected, disc.cheat) {
        (true, _) => "In the deck",
        (false, true) => "Loads codes first",
        (false, false) => "Game",
    };
    let name_at = pos2(rect.left(), rect.top() + art.y + 14.0);
    let painter = ui.painter_at(rect);
    painter.text(name_at, Align2::LEFT_TOP, &disc.name, heading(14.0), INK);
    let below = name_at + vec2(0.0, 19.0);
    painter.text(below, Align2::LEFT_TOP, note, text(12.0), MUTED);
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    // A long file name is cut off under its cover.
    if disc.file.is_some() {
        response.on_hover_text(&disc.name).clicked()
    } else {
        response.clicked()
    }
}
