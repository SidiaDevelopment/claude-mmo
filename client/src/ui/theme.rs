//! The look of the game: colours, fonts, frames and the widgets shared by all
//! panels.
//!
//! Everything is laid out for a window of 2560 x 1440 pixels, one point per
//! pixel. [`fit`] scales that to the window there is.

use engine::egui::{
    self, pos2, vec2, Color32, CornerRadius, FontId, Frame, InnerResponse, Margin, Response,
    RichText, Sense, Shape, Stroke, Ui,
};

use crate::game::entities::{Entity, Kind};

pub use interface::skin::*;

/// Space between a panel's frame and what is in it.
pub const PANEL_MARGIN: i8 = 14;
/// From the edges of the window to the frames.
pub const EDGE_GAP: f32 = 16.0;

/// The window height everything is laid out for, and the width that must fit.
const REFERENCE: egui::Vec2 = vec2(1920.0, 1440.0);
/// Smaller than this, text can no longer be read.
const SMALLEST_SCALE: f32 = 0.6;

/// Scales the interface to the window: as on a window 1440 pixels high, but
/// never so wide that 1920 points no longer fit. Call once per frame.
pub fn fit(ctx: &egui::Context) {
    let pixels = ctx.content_rect().size() * ctx.pixels_per_point();
    if pixels.min_elem() < 1.0 {
        return;
    }
    let scale = (pixels.y / REFERENCE.y).min(pixels.x / REFERENCE.x);
    let scale = scale.clamp(SMALLEST_SCALE, 4.0);
    let zoom = scale / ctx.native_pixels_per_point().unwrap_or(1.0);
    if (ctx.zoom_factor() - zoom).abs() > 0.002 {
        ctx.set_zoom_factor(zoom);
    }
}

// ------------------------------------------------------------- painting ---

// -------------------------------------------------------------- widgets ---

/// See [`panel`].
#[derive(Clone, Copy)]
pub struct Panel {
    margin: Margin,
}

/// The frame of a window. Used like an `egui::Frame`.
pub fn panel() -> Panel {
    Panel {
        margin: Margin::same(PANEL_MARGIN),
    }
}

impl Panel {
    pub fn inner_margin(mut self, margin: impl Into<Margin>) -> Self {
        self.margin = margin.into();
        self
    }

    pub fn show<R>(self, ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
        // The frame is behind what is in it, but its size is only known after.
        let behind = ui.painter().add(Shape::Noop);
        let shown = Frame::new().inner_margin(self.margin).show(ui, add);
        let frame = Shape::Vec(panel_shapes(shown.response.rect));
        ui.painter().set(behind, frame);
        shown
    }
}

pub fn problem(ui: &mut Ui, text: &str) {
    let shown = Frame::new()
        .fill(Color32::from_rgb(64, 24, 20))
        .stroke(Stroke::new(1.0, Color32::from_rgb(130, 52, 42)))
        .corner_radius(CornerRadius::same(3))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(text).color(Color32::from_rgb(255, 205, 195)));
        });
    let rect = shown.response.rect;
    let strip = rect.with_max_x(rect.left() + 3.0);
    ui.painter().rect_filled(strip, 0.0, PROBLEM);
}

pub fn health_color(entity: &Entity) -> Color32 {
    match entity.kind {
        Kind::Monster { .. } => ENEMY_HEALTH,
        _ => HEALTH,
    }
}

/// A wide bar with the numbers on it.
pub fn bar_row(ui: &mut Ui, size: egui::Vec2, part: f32, text: &str, color: Color32) -> Response {
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    bar_at(ui.painter(), rect, part, text, color);
    response
}

pub fn health_row(ui: &mut Ui, width: f32, hp: u32, max_hp: u32, color: Color32) -> Response {
    let part = hp as f32 / max_hp.max(1) as f32;
    let text = format!("{hp} / {max_hp}");
    bar_row(ui, vec2(width, 22.0), part, &text, color)
}

/// Adds things at the right end of a row.
pub fn right<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), add)
        .inner
}

/// A small box, ticked or empty.
pub fn tick_box(painter: &egui::Painter, rect: egui::Rect, ticked: bool, color: Color32) {
    painter.rect_stroke(
        rect,
        2.0,
        Stroke::new(1.5, color.gamma_multiply(0.7)),
        egui::StrokeKind::Inside,
    );
    if ticked {
        let at = |x: f32, y: f32| rect.min + rect.size() * vec2(x, y);
        let points = vec![at(0.2, 0.5), at(0.43, 0.75), at(0.95, 0.05)];
        painter.add(Shape::line(points, Stroke::new(2.5, color)));
    }
}

/// A dark band behind words over the world, which fades out sideways.
pub fn band(painter: &egui::Painter, band: egui::Rect, fade: f32) {
    let dark = Color32::from_black_alpha((150.0 * fade) as u8);
    let mut mesh = egui::Mesh::default();
    for (part, color) in [
        (0.0, Color32::TRANSPARENT),
        (0.3, dark),
        (0.7, dark),
        (1.0, Color32::TRANSPARENT),
    ] {
        let x = band.left() + band.width() * part;
        mesh.colored_vertex(pos2(x, band.top()), color);
        mesh.colored_vertex(pos2(x, band.bottom()), color);
    }
    for i in 0..3 {
        mesh.add_triangle(i * 2, i * 2 + 1, i * 2 + 2);
        mesh.add_triangle(i * 2 + 1, i * 2 + 2, i * 2 + 3);
    }
    painter.add(Shape::mesh(mesh));
}

pub fn note(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(SMALL).color(MUTED));
}

/// A word above a group of things.
pub fn caption(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(SMALL).color(TRIM_LIGHT));
}

/// A coin and an amount of gold.
pub fn gold_label(ui: &mut Ui, amount: u64, size: f32) -> Response {
    let font = FontId::proportional(size);
    let text = thousands(amount);
    let words = ui.painter().layout_no_wrap(text, font, GOLD);
    let coin_size = size * 0.92;
    let total = vec2(
        coin_size + 6.0 + words.size().x,
        words.size().y.max(coin_size),
    );
    let (rect, response) = ui.allocate_exact_size(total, Sense::hover());
    let painter = ui.painter();
    coin(
        painter,
        rect.left_center() + vec2(coin_size * 0.5, 0.0),
        coin_size,
    );
    let at = pos2(
        rect.left() + coin_size + 6.0,
        rect.center().y - words.size().y * 0.5,
    );
    painter.galley(at, words, GOLD);
    response
}

/// "1,234"
fn thousands(amount: u64) -> String {
    let digits = amount.to_string();
    let mut text = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// "1,234 gold"
pub fn gold(amount: u64) -> String {
    thousands(amount) + " gold"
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

    #[test]
    fn shades_stay_colours() {
        let color = Color32::from_rgb(200, 100, 0);
        assert_eq!(shade(color, 2.0), Color32::from_rgb(255, 200, 0));
        assert_eq!(shade(color, 0.5), Color32::from_rgb(100, 50, 0));
    }
}
