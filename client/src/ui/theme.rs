//! Colours and widgets shared by all panels.

use engine::egui::{
    self, Align2, Button, Color32, CornerRadius, FontId, Frame, Margin, Response, RichText, Shadow,
    Stroke, TextStyle, Ui,
};

use crate::game::entities::{Entity, Kind};

pub const TEXT: Color32 = Color32::from_rgb(232, 228, 218);
pub const MUTED: Color32 = Color32::from_rgb(165, 160, 150);
pub const GOLD: Color32 = Color32::from_rgb(255, 214, 92);
pub const PROBLEM: Color32 = Color32::from_rgb(255, 138, 118);
pub const GAIN: Color32 = Color32::from_rgb(150, 226, 130);
pub const OWN_NAME: Color32 = Color32::from_rgb(170, 240, 170);
pub const PLAYER_NAME: Color32 = Color32::from_rgb(140, 200, 255);
pub const MONSTER_NAME: Color32 = Color32::from_rgb(255, 170, 140);
pub const HEALTH: Color32 = Color32::from_rgb(82, 178, 76);
pub const ENEMY_HEALTH: Color32 = Color32::from_rgb(208, 62, 50);
const PANEL: Color32 = Color32::from_rgba_premultiplied(20, 22, 26, 232);
const BORDER: Color32 = Color32::from_rgb(92, 80, 58);
const ACCENT: Color32 = Color32::from_rgb(142, 104, 44);

pub fn apply(ctx: &egui::Context) {
    ctx.set_visuals(egui::Visuals::dark());
    ctx.all_styles_mut(|style| {
        for (kind, size) in [
            (TextStyle::Body, 15.0),
            (TextStyle::Button, 15.0),
            (TextStyle::Heading, 20.0),
            (TextStyle::Small, 12.0),
        ] {
            style.text_styles.insert(kind, FontId::proportional(size));
        }
        style.spacing.item_spacing = egui::vec2(8.0, 7.0);
        style.spacing.button_padding = egui::vec2(12.0, 6.0);
        // Labels in a game are not for copying.
        style.interaction.selectable_labels = false;
        let v = &mut style.visuals;
        v.override_text_color = Some(TEXT);
        v.window_fill = PANEL;
        v.panel_fill = PANEL;
        v.window_stroke = Stroke::new(1.0, BORDER);
        v.window_corner_radius = CornerRadius::same(6);
        v.window_shadow = Shadow::NONE;
        v.selection.bg_fill = ACCENT;
        v.widgets.inactive.weak_bg_fill = Color32::from_rgb(56, 52, 46);
        v.widgets.hovered.weak_bg_fill = Color32::from_rgb(82, 72, 56);
        v.widgets.active.weak_bg_fill = ACCENT;
    });
}

pub fn panel() -> Frame {
    Frame::new()
        .fill(PANEL)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::same(10))
}

/// The one thing to press on a screen.
pub fn main_button(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    let button = Button::new(RichText::new(text).strong())
        .fill(ACCENT)
        .min_size(egui::vec2(120.0, 32.0));
    ui.add_enabled(enabled, button)
}

pub fn problem(ui: &mut Ui, text: &str) {
    Frame::new()
        .fill(Color32::from_rgb(70, 28, 24))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(text).color(Color32::from_rgb(255, 205, 195)));
        });
}

/// A panel in the middle of the window.
pub fn centered_dialog(ctx: &egui::Context, id: &str, add: impl FnOnce(&mut Ui)) {
    egui::Area::new(egui::Id::unique(id))
        .anchor(Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            panel().inner_margin(Margin::same(22)).show(ui, |ui| {
                ui.set_width(330.0);
                add(ui);
            });
        });
}

pub fn health_color(entity: &Entity) -> Color32 {
    match entity.kind {
        Kind::Monster { .. } => ENEMY_HEALTH,
        _ => HEALTH,
    }
}

/// A wide health bar with the numbers on it.
pub fn health_row(ui: &mut Ui, width: f32, hp: u32, max_hp: u32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 18.0), egui::Sense::hover());
    crate::view::nameplates::health_bar(ui.painter(), rect, hp, max_hp, color);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        format!("{hp} / {max_hp}"),
        FontId::proportional(13.0),
        Color32::WHITE,
    );
}
