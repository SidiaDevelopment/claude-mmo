//! Small pictures for the types of elements.

use engine::egui::{
    vec2, Align2, Color32, FontId, Painter, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui,
};
use interface::screen::Kind;

/// Draws the picture of a type into a square.
pub fn kind(painter: &Painter, rect: Rect, kind: &Kind, color: Color32) {
    let rect = Rect::from_center_size(rect.center(), vec2(14.0, 14.0));
    let line = Stroke::new(1.5, color);
    match kind {
        Kind::Group => {
            let corners = [
                rect.left_top(),
                rect.right_top(),
                rect.right_bottom(),
                rect.left_bottom(),
                rect.left_top(),
            ];
            painter.extend(Shape::dashed_line(&corners, line, 3.0, 2.5));
        }
        Kind::Frame { .. } => {
            painter.rect_stroke(rect, 2.0, line, StrokeKind::Inside);
            let bar = rect.with_max_y(rect.top() + 4.0);
            painter.rect_filled(bar, 2.0, color);
        }
        Kind::Text { .. } => {
            let font = FontId::proportional(15.0);
            painter.text(rect.center(), Align2::CENTER_CENTER, "T", font, color);
        }
        Kind::Bar { .. } => {
            let bar = Rect::from_center_size(rect.center(), vec2(14.0, 6.0));
            painter.rect_stroke(bar, 1.0, Stroke::new(1.0, color), StrokeKind::Inside);
            painter.rect_filled(bar.with_max_x(bar.left() + 9.0), 1.0, color);
        }
        Kind::Badge { .. } => {
            painter.circle_stroke(rect.center(), 6.0, line);
            painter.circle_filled(rect.center(), 2.0, color);
        }
        Kind::Icon { .. } => {
            painter.circle_filled(rect.center(), 5.0, color);
        }
        Kind::Button { .. } => {
            let button = Rect::from_center_size(rect.center(), vec2(14.0, 9.0));
            painter.rect_filled(button, 4.0, color);
        }
        Kind::Divider { .. } => {
            painter.hline(rect.x_range(), rect.center().y, line);
            painter.circle_filled(rect.center(), 2.5, color);
        }
        Kind::Component { .. } => {
            painter.rect_stroke(rect, 2.0, Stroke::new(1.0, color), StrokeKind::Inside);
            for (x, y) in [(-3.0, -3.0), (3.0, -3.0), (-3.0, 3.0), (3.0, 3.0)] {
                painter.circle_filled(rect.center() + vec2(x, y), 1.5, color);
            }
        }
    }
}

/// A button with the picture of a type before its words.
pub fn button(ui: &mut Ui, of: &Kind, text: &str) -> Response {
    let font = FontId::proportional(13.5);
    let color = ui.visuals().text_color();
    let words = ui.painter().layout_no_wrap(text.to_owned(), font, color);
    let size = vec2(words.size().x + 36.0, 26.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let visuals = ui.style().interact(&response);
    ui.painter().rect(
        rect,
        visuals.corner_radius,
        visuals.weak_bg_fill,
        visuals.bg_stroke,
        StrokeKind::Inside,
    );
    let picture = Rect::from_min_size(rect.min + vec2(6.0, 4.0), vec2(18.0, 18.0));
    kind(ui.painter(), picture, of, visuals.text_color());
    let at = rect.left_center() + vec2(28.0, -words.size().y * 0.5);
    ui.painter().galley(at, words, visuals.text_color());
    response
}
