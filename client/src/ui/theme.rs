//! Colours and widgets shared by all panels.

use engine::egui::{
    self, Align2, Button, Color32, CornerRadius, FontId, Frame, Margin, Rect, Response, RichText,
    Sense, Shadow, Stroke, TextStyle, Ui,
};

use super::{Action, Dock, BESIDE_DOCK, DOCK_TOP, DOCK_WIDTH};
use crate::game::entities::{Entity, Kind};

pub const TEXT: Color32 = Color32::from_rgb(232, 228, 218);
pub const MUTED: Color32 = Color32::from_rgb(165, 160, 150);
pub const GOLD: Color32 = Color32::from_rgb(255, 214, 92);
pub const PROBLEM: Color32 = Color32::from_rgb(255, 138, 118);
pub const GAIN: Color32 = Color32::from_rgb(150, 226, 130);
pub const OWN_NAME: Color32 = Color32::from_rgb(170, 240, 170);
pub const PLAYER_NAME: Color32 = Color32::from_rgb(140, 200, 255);
pub const MONSTER_NAME: Color32 = Color32::from_rgb(255, 170, 140);
pub const NPC_NAME: Color32 = Color32::from_rgb(255, 226, 150);
pub const PORTAL_NAME: Color32 = Color32::from_rgb(150, 210, 255);
pub const MANA: Color32 = Color32::from_rgb(58, 112, 200);
pub const EXPERIENCE: Color32 = Color32::from_rgb(150, 98, 190);
pub const RED_BUTTON: Color32 = Color32::from_rgb(140, 40, 32);
pub const GREEN_BUTTON: Color32 = Color32::from_rgb(50, 110, 52);
pub const HEALTH: Color32 = Color32::from_rgb(82, 178, 76);
pub const ENEMY_HEALTH: Color32 = Color32::from_rgb(208, 62, 50);
const PANEL: Color32 = Color32::from_rgba_premultiplied(21, 23, 27, 246);
const BORDER: Color32 = Color32::from_rgb(92, 80, 58);
pub const ACCENT: Color32 = Color32::from_rgb(142, 104, 44);
/// Over the world while it cannot be used: black at 20 %.
pub const SHADE: Color32 = Color32::from_black_alpha(51);
/// Behind a page that fills the window. The world shines through, to see what
/// an option does.
pub const PAGE: Color32 = Color32::from_rgba_premultiplied(14, 15, 17, 165);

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

/// A sheet over the whole window. It keeps the mouse from the world and from
/// everything else on the screen. `add` gets the window's rectangle.
///
/// What belongs in front of the sheet must be added here, not as an area of its
/// own: a click on the sheet would bring the sheet in front of that.
pub fn sheet(ctx: &egui::Context, id: &str, fill: Color32, add: impl FnOnce(&mut Ui, Rect)) {
    let window = ctx.content_rect();
    egui::Area::new(egui::Id::unique(id))
        .order(egui::Order::Foreground)
        .fixed_pos(window.min)
        .movable(false)
        .show(ctx, |ui| {
            ctx.memory_mut(|m| m.set_modal_layer(ui.layer_id()));
            ui.allocate_rect(window, Sense::click_and_drag());
            ui.painter().rect_filled(window, 0.0, fill);
            add(ui, window);
        });
}

/// A panel of a fixed width exactly in the middle of a [`sheet`]. Its height
/// is only known once it is drawn, so its place comes from the frame before.
/// The first frame of a sheet is invisible, so nobody sees it jump.
pub fn centered(ui: &mut Ui, window: Rect, width: f32, add: impl FnOnce(&mut Ui)) {
    let id = centered_id(ui.layer_id().id);
    let last = ui.data(|d| d.get_temp::<Rect>(id));
    let size = last.map_or(egui::vec2(width, 0.0), |rect| rect.size());
    let place = Rect::from_min_size(window.center() - size * 0.5, window.size());
    let drawn = ui
        .scope_builder(egui::UiBuilder::new().max_rect(place), |ui| {
            panel().show(ui, |ui| {
                ui.set_width(width);
                ui.vertical_centered(add);
            })
        })
        .inner
        .response
        .rect;
    ui.data_mut(|d| d.insert_temp(id, drawn));
    if last.is_none_or(|rect| (rect.size() - drawn.size()).length() > 0.5) {
        ui.ctx().request_repaint();
    }
}

/// Where the panel of a sheet was drawn last is remembered under this.
pub fn centered_id(sheet: egui::Id) -> egui::Id {
    sheet.with("centered")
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

/// A wide bar with the numbers on it.
pub fn bar_row(ui: &mut Ui, size: egui::Vec2, part: f32, text: &str, color: Color32) -> Response {
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
    crate::view::nameplates::bar(ui.painter(), rect, part, color);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::proportional((size.y - 4.0).clamp(10.0, 13.0)),
        Color32::WHITE,
    );
    response
}

pub fn health_row(ui: &mut Ui, width: f32, hp: u32, max_hp: u32, color: Color32) -> Response {
    let part = hp as f32 / max_hp.max(1) as f32;
    let text = format!("{hp} / {max_hp}");
    bar_row(ui, egui::vec2(width, 18.0), part, &text, color)
}

/// A panel at the right edge.
pub fn dock(ctx: &egui::Context, id: &str, add: impl FnOnce(&mut Ui)) {
    egui::Area::new(egui::Id::unique(id))
        .anchor(Align2::RIGHT_TOP, [-12.0, DOCK_TOP])
        .show(ctx, |ui| {
            panel().show(ui, |ui| {
                ui.set_width(DOCK_WIDTH);
                add(ui);
            });
        });
}

/// A window next to the dock.
pub fn beside_dock(ctx: &egui::Context, id: &str, width: f32, add: impl FnOnce(&mut Ui)) {
    egui::Area::new(egui::Id::unique(id))
        .anchor(Align2::RIGHT_TOP, [BESIDE_DOCK, DOCK_TOP])
        .show(ctx, |ui| {
            panel().show(ui, |ui| {
                ui.set_width(width);
                add(ui);
            });
        });
}

/// Title and close button of a dock panel.
pub fn dock_title(ui: &mut Ui, title: &str, close: &str, dock: Dock, actions: &mut Vec<Action>) {
    if title_row(ui, title, close) {
        actions.push(Action::Toggle(dock));
    }
}

/// True if the button was clicked.
pub fn title_row(ui: &mut Ui, title: &str, close: &str) -> bool {
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).size(18.0).strong());
        right(ui, |ui| ui.small_button(close).clicked())
    })
    .inner
}

/// Adds things at the right end of a row.
pub fn right<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), add)
        .inner
}

pub fn note(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(13.0).color(MUTED));
}

/// "1,234 gold"
pub fn gold(amount: u64) -> String {
    let digits = amount.to_string();
    let mut text = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text + " gold"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gold_is_readable() {
        assert_eq!(gold(0), "0 gold");
        assert_eq!(gold(999), "999 gold");
        assert_eq!(gold(1_234_567), "1,234,567 gold");
    }
}
