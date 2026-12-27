//! Colours, fonts and widget style shared by every screen.

use std::sync::Arc;

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, vec2,
};

pub const PAGE: Color32 = Color32::from_rgb(0xDD, 0xE5, 0xDC);
pub const CARD: Color32 = Color32::from_rgb(0xEE, 0xF3, 0xED);
pub const HOVER: Color32 = Color32::from_rgb(0xCF, 0xDB, 0xD1);
pub const LINE: Color32 = Color32::from_rgb(0xC6, 0xD3, 0xC9);
pub const INK: Color32 = Color32::from_rgb(0x14, 0x21, 0x1B);
pub const MUTED: Color32 = Color32::from_rgb(0x52, 0x66, 0x5A);
pub const SCREEN: Color32 = Color32::from_rgb(0x0E, 0x16, 0x13);
pub const ON_SCREEN: Color32 = Color32::from_rgb(0xEA, 0xF2, 0xEA);
pub const MUTED_ON_SCREEN: Color32 = Color32::from_rgb(0x9F, 0xB2, 0xA5);
pub const CARD_ON_SCREEN: Color32 = Color32::from_rgb(0x1B, 0x29, 0x24);
pub const ORANGE: Color32 = Color32::from_rgb(0xFF, 0x7A, 0x3D);

/// The family for headings. It is the normal font where no bold one is found.
const HEADING: &str = "heading";

pub fn heading(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(HEADING.into()))
}

pub fn text(size: f32) -> FontId {
    FontId::proportional(size)
}

/// The system's own interface font, regular and semibold. It is read from the
/// computer at start, not shipped with BorrowDisc.
const SYSTEM_FONTS: [(&str, &str); 4] = [
    (
        "C:\\Windows\\Fonts\\segoeui.ttf",
        "C:\\Windows\\Fonts\\seguisb.ttf",
    ),
    (
        "/usr/share/fonts/truetype/ubuntu/Ubuntu-R.ttf",
        "/usr/share/fonts/truetype/ubuntu/Ubuntu-M.ttf",
    ),
    (
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    ),
    (
        "/System/Library/Fonts/SFNS.ttf",
        "/System/Library/Fonts/SFNS.ttf",
    ),
];

fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let mut add = |name: &str, path: &str| {
        let bytes = std::fs::read(path).ok()?;
        let data = Arc::new(FontData::from_owned(bytes));
        fonts.font_data.insert(name.to_owned(), data);
        Some(name.to_owned())
    };
    let found = SYSTEM_FONTS.iter().find_map(|(regular, bold)| {
        let regular = add("system", regular)?;
        Some((regular, add("system-bold", bold)))
    });
    let mut normal = fonts.families[&FontFamily::Proportional].clone();
    let mut bold = normal.clone();
    if let Some((regular, semibold)) = found {
        // The built-in fonts stay behind, for characters the system one lacks.
        bold.insert(0, semibold.unwrap_or_else(|| regular.clone()));
        normal.insert(0, regular);
    }
    fonts.families.insert(FontFamily::Proportional, normal);
    fonts
        .families
        .insert(FontFamily::Name(HEADING.into()), bold);
    fonts
}

pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Light);
    ctx.set_fonts(fonts());
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = vec2(10.0, 8.0);
        style.spacing.button_padding = vec2(16.0, 8.0);
        style.spacing.icon_width = 20.0;
        let visuals = &mut style.visuals;
        visuals.panel_fill = PAGE;
        visuals.selection.bg_fill = ORANGE;
        visuals.selection.stroke = Stroke::new(1.5, INK);
        let widgets = &mut visuals.widgets;
        for state in [
            &mut widgets.inactive,
            &mut widgets.hovered,
            &mut widgets.active,
        ] {
            state.corner_radius = CornerRadius::same(10);
        }
    });
}
