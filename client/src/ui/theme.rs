//! The look of the game: colours, fonts, frames and the widgets shared by all
//! panels.
//!
//! Everything is laid out for a window of 2560 x 1440 pixels, one point per
//! pixel. [`fit`] scales that to the window there is.

use engine::egui::{
    self, pos2, vec2, Align2, Color32, CornerRadius, FontId, Frame, InnerResponse, Margin, Painter,
    Pos2, Rect, Response, RichText, Sense, Shape, Stroke, StrokeKind, Ui,
};

use super::{Action, Dock, BESIDE_DOCK, DOCK_TOP, DOCK_WIDTH};
use crate::game::entities::{Entity, Kind};

pub use interface::skin::*;

/// Space between a panel's frame and what is in it.
pub const PANEL_MARGIN: i8 = 14;
pub const MAIN_BUTTON_HEIGHT: f32 = 44.0;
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

/// The one thing to press on a screen.
pub fn main_button(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    let font = display(ui.ctx(), 19.0);
    ui.add_enabled(enabled, |ui: &mut Ui| {
        let words = ui
            .painter()
            .layout_no_wrap(text.to_owned(), font.clone(), Color32::WHITE)
            .size();
        let size = vec2((words.x + 52.0).max(170.0), MAIN_BUTTON_HEIGHT);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        let painter = ui.painter();
        let (top, bottom) = if response.is_pointer_button_down_on() {
            ((112, 78, 30), (150, 108, 44))
        } else if response.hovered() {
            ((206, 156, 70), (128, 90, 36))
        } else {
            ((176, 130, 56), (104, 72, 28))
        };
        painter.rect_filled(rect, 4.0, EDGE);
        let face = rect.shrink(1.5);
        painter.add(gradient(
            face,
            Color32::from_rgb(top.0, top.1, top.2),
            Color32::from_rgb(bottom.0, bottom.1, bottom.2),
        ));
        let rim = Stroke::new(1.0, Color32::from_rgb(240, 204, 128));
        painter.rect_stroke(face, 3.0, rim, StrokeKind::Inside);
        let inner = Stroke::new(1.0, Color32::from_black_alpha(70));
        painter.rect_stroke(face.shrink(1.0), 2.0, inner, StrokeKind::Inside);
        let color = Color32::from_rgb(255, 244, 214);
        let at = rect.center();
        shadowed(painter, at, Align2::CENTER_CENTER, text, font, color);
        response
    })
}

/// A small square button with a cross. True if it was clicked.
pub fn close_button(ui: &mut Ui, hint: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
    let painter = ui.painter();
    slot(painter, rect, response.hovered(), false);
    let color = if response.hovered() { GOLD } else { MUTED };
    let reach = 5.5;
    for side in [-1.0, 1.0] {
        let arm = vec2(reach, reach * side);
        let ends = [rect.center() - arm, rect.center() + arm];
        painter.line_segment(ends, Stroke::new(2.0, color));
    }
    response.on_hover_text(hint).clicked()
}

/// A title in the display font.
pub fn title_text(ui: &Ui, text: &str) -> RichText {
    RichText::new(text)
        .font(display(ui.ctx(), TITLE_SIZE))
        .color(TITLE)
}

/// A line that fades out at both ends, with a diamond in the middle.
pub fn divider(ui: &mut Ui) {
    let size = vec2(ui.available_width(), 9.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ornament(ui.painter(), rect.center(), rect.width(), 1.0);
}

/// The line of [`divider`], `width` wide around `center`.
pub fn ornament(painter: &Painter, center: Pos2, width: f32, opacity: f32) {
    let metal = TRIM.gamma_multiply(opacity);
    let half = width * 0.5;
    let gap = 9.0;
    let line = |from: f32, to: f32| {
        Rect::from_min_max(
            pos2(center.x + from.min(to), center.y - 0.5),
            pos2(center.x + from.max(to), center.y + 0.5),
        )
    };
    painter.add(sideways(line(-half, -gap), Color32::TRANSPARENT, metal));
    painter.add(sideways(line(gap, half), metal, Color32::TRANSPARENT));
    let reach = 4.0;
    let diamond = vec![
        center - vec2(reach, 0.0),
        center - vec2(0.0, reach),
        center + vec2(reach, 0.0),
        center + vec2(0.0, reach),
    ];
    let fill = TRIM_LIGHT.gamma_multiply(opacity);
    painter.add(Shape::convex_polygon(diamond, fill, Stroke::NONE));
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
    let size = last.map_or(vec2(width, 0.0), |rect| rect.size());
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

/// A panel in the middle of the window, under its title.
pub fn centered_dialog(ctx: &egui::Context, id: &str, title: &str, add: impl FnOnce(&mut Ui)) {
    egui::Area::new(egui::Id::unique(id))
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 30.0))
        .show(ctx, |ui| {
            panel().inner_margin(Margin::same(30)).show(ui, |ui| {
                ui.set_width(460.0);
                ui.vertical_centered(|ui| {
                    let font = display(ui.ctx(), 30.0);
                    ui.label(RichText::new(title).font(font).color(TITLE));
                });
                divider(ui);
                ui.add_space(6.0);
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
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    bar_at(ui.painter(), rect, part, text, color);
    response
}

pub fn health_row(ui: &mut Ui, width: f32, hp: u32, max_hp: u32, color: Color32) -> Response {
    let part = hp as f32 / max_hp.max(1) as f32;
    let text = format!("{hp} / {max_hp}");
    bar_row(ui, vec2(width, 22.0), part, &text, color)
}

/// A panel at the right edge.
pub fn dock(ctx: &egui::Context, id: &str, add: impl FnOnce(&mut Ui)) {
    egui::Area::new(egui::Id::unique(id))
        .anchor(Align2::RIGHT_TOP, [-EDGE_GAP, DOCK_TOP])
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

/// A title with a button that closes its window; `close` says how else to.
/// True if the button was clicked.
pub fn title_row(ui: &mut Ui, title: &str, close: &str) -> bool {
    let clicked = ui
        .horizontal(|ui| {
            ui.label(title_text(ui, title));
            right(ui, |ui| close_button(ui, close))
        })
        .inner;
    divider(ui);
    clicked
}

/// Adds things at the right end of a row.
pub fn right<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), add)
        .inner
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
