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
        Kind::Text { .. } => {
            let font = FontId::proportional(15.0);
            painter.text(rect.center(), Align2::CENTER_CENTER, "T", font, color);
        }
        Kind::Bar { .. } => {
            let bar = Rect::from_center_size(rect.center(), vec2(14.0, 6.0));
            painter.rect_stroke(bar, 1.0, Stroke::new(1.0, color), StrokeKind::Inside);
            painter.rect_filled(bar.with_max_x(bar.left() + 9.0), 1.0, color);
        }
        Kind::Image { .. } => {
            painter.rect_stroke(rect, 2.0, line, StrokeKind::Inside);
            let bar = rect.with_max_y(rect.top() + 4.0);
            painter.rect_filled(bar, 2.0, color);
        }
        Kind::Button { .. } => {
            // Something to click: a pointer in its place.
            let button = Rect::from_center_size(rect.center(), vec2(14.0, 9.0));
            painter.rect_stroke(button, 4.0, line, StrokeKind::Inside);
            painter.circle_filled(rect.center(), 2.0, color);
        }
        Kind::Instance { .. } => {
            // A piece in its component.
            painter.rect_stroke(rect, 2.0, Stroke::new(1.0, color), StrokeKind::Inside);
            painter.rect_filled(rect.shrink(3.5), 1.0, color);
        }
        Kind::GamePart { .. } => {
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

/// What a file of the assets is, for its picture in the Project panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum File {
    Folder,
    Screen,
    Component,
    Styles,
    Effect,
    /// A named set of settings of an effect.
    Variant,
    /// What persons say, and quests.
    Story,
    /// Boxes that several stories use.
    Piece,
    /// What the players walk on.
    Map,
    Picture,
    Sound,
    Model,
    Data,
    Other,
}

impl File {
    /// Many of them, in a sentence.
    pub fn plural(self) -> &'static str {
        match self {
            Self::Folder => "folders",
            Self::Screen => "screens",
            Self::Component => "components",
            Self::Styles => "styles",
            Self::Effect => "effects",
            Self::Variant => "variants",
            Self::Story => "stories",
            Self::Piece => "pieces of stories",
            Self::Map => "maps",
            Self::Picture => "pictures",
            Self::Sound => "sounds",
            Self::Model => "models",
            Self::Data => "data files",
            Self::Other => "files of this kind",
        }
    }

    /// The colour that tells the sorts apart at a glance.
    fn tint(self) -> Option<Color32> {
        match self {
            Self::Folder => Some(Color32::from_rgb(214, 180, 110)),
            Self::Screen => Some(Color32::from_rgb(120, 180, 240)),
            Self::Component => Some(Color32::from_rgb(110, 200, 190)),
            Self::Styles => Some(Color32::from_rgb(210, 150, 220)),
            Self::Effect => Some(Color32::from_rgb(245, 160, 90)),
            Self::Variant => Some(Color32::from_rgb(245, 200, 150)),
            Self::Story => Some(Color32::from_rgb(150, 205, 120)),
            Self::Piece => Some(Color32::from_rgb(190, 215, 150)),
            Self::Map => Some(Color32::from_rgb(235, 140, 130)),
            _ => None,
        }
    }
}

/// Draws the picture of a sort of file into a square.
pub fn file(painter: &Painter, rect: Rect, sort: File, color: Color32) {
    let rect = Rect::from_center_size(rect.center(), vec2(14.0, 14.0));
    let color = match sort.tint() {
        // Chosen rows are white on the colour of the choice.
        Some(tint) if color != Color32::WHITE => tint,
        _ => color,
    };
    let thin = Stroke::new(1.0, color);
    let line = Stroke::new(1.5, color);
    let c = rect.center();
    match sort {
        File::Folder => {
            let tab = Rect::from_min_size(rect.left_top() + vec2(0.0, 1.0), vec2(6.0, 3.0));
            painter.rect_filled(tab, 1.0, color);
            let body = Rect::from_min_max(
                rect.left_top() + vec2(0.0, 3.5),
                rect.right_bottom() - vec2(0.0, 1.0),
            );
            painter.rect_filled(body, 1.5, color);
        }
        File::Screen => {
            painter.rect_stroke(rect.shrink2(vec2(0.0, 1.5)), 1.5, line, StrokeKind::Inside);
            let bar = Rect::from_min_size(rect.left_top() + vec2(0.0, 1.5), vec2(14.0, 3.5));
            painter.rect_filled(bar, 1.5, color);
        }
        File::Component => {
            painter.rect_stroke(rect, 2.0, thin, StrokeKind::Inside);
            painter.rect_filled(rect.shrink(3.5), 1.0, color);
        }
        File::Styles => {
            for (x, y) in [(-3.5, -3.5), (3.5, -3.5), (-3.5, 3.5), (3.5, 3.5)] {
                let swatch = Rect::from_center_size(c + vec2(x, y), vec2(5.5, 5.5));
                painter.rect_filled(swatch, 1.5, color);
            }
        }
        File::Effect => {
            // A spark: four rays around a point.
            for (x, y) in [(0.0, 7.0), (7.0, 0.0)] {
                painter.line_segment([c - vec2(x, y), c + vec2(x, y)], line);
            }
            for (x, y) in [(3.5, 3.5), (3.5, -3.5)] {
                painter.line_segment([c - vec2(x, y), c + vec2(x, y)], thin);
            }
        }
        File::Variant => {
            painter.circle_stroke(c, 3.5, line);
        }
        File::Story => {
            // Two boxes and the line from one to the next.
            let first = Rect::from_min_size(rect.left_top(), vec2(7.0, 5.0));
            let second = Rect::from_min_size(rect.right_bottom() - vec2(7.0, 5.0), vec2(7.0, 5.0));
            painter.rect_filled(first, 1.0, color);
            painter.rect_filled(second, 1.0, color);
            let turn = engine::egui::pos2(first.center().x, second.center().y);
            painter.line_segment([first.center_bottom(), turn], thin);
            painter.line_segment([turn, second.left_center()], thin);
        }
        File::Piece => {
            painter.rect_stroke(rect.shrink2(vec2(0.0, 2.5)), 2.0, thin, StrokeKind::Inside);
            painter.circle_filled(c + vec2(-3.0, 0.0), 1.5, color);
            painter.circle_filled(c + vec2(3.0, 0.0), 1.5, color);
        }
        File::Map => {
            // A folded map.
            let x = [-6.5, -2.2, 2.2, 6.5].map(|x| c.x + x);
            let y = |i: usize| if i.is_multiple_of(2) { -1.2 } else { 1.2 };
            let top: Vec<_> = (0..4)
                .map(|i| engine::egui::pos2(x[i], c.y - 5.0 + y(i)))
                .collect();
            let mut around = top.clone();
            around.extend(top.iter().rev().map(|at| *at + vec2(0.0, 10.0)));
            painter.add(Shape::closed_line(around, thin));
            for at in &top[1..3] {
                painter.line_segment([*at, *at + vec2(0.0, 10.0)], thin);
            }
        }
        File::Picture => {
            painter.rect_stroke(rect.shrink2(vec2(0.0, 1.5)), 1.5, thin, StrokeKind::Inside);
            painter.circle_filled(c + vec2(-3.0, -1.5), 1.5, color);
            let hill = [c + vec2(-5.0, 4.0), c + vec2(1.0, -1.0), c + vec2(5.0, 4.0)];
            painter.add(Shape::convex_polygon(hill.to_vec(), color, Stroke::NONE));
        }
        File::Sound => {
            for (x, half) in [(-5.0, 2.0), (-2.5, 5.0), (0.0, 3.0), (2.5, 6.0), (5.0, 2.5)] {
                painter.line_segment([c + vec2(x, -half), c + vec2(x, half)], line);
            }
        }
        File::Model => {
            let top = [
                c + vec2(0.0, -7.0),
                c + vec2(6.0, -3.5),
                c + vec2(0.0, 0.0),
                c + vec2(-6.0, -3.5),
            ];
            painter.add(Shape::closed_line(top.to_vec(), thin));
            painter.line_segment([c + vec2(-6.0, -3.5), c + vec2(-6.0, 3.5)], thin);
            painter.line_segment([c + vec2(6.0, -3.5), c + vec2(6.0, 3.5)], thin);
            painter.line_segment([c, c + vec2(0.0, 7.0)], thin);
            painter.line_segment([c + vec2(-6.0, 3.5), c + vec2(0.0, 7.0)], thin);
            painter.line_segment([c + vec2(6.0, 3.5), c + vec2(0.0, 7.0)], thin);
        }
        File::Data | File::Other => {
            let page = rect.shrink2(vec2(2.0, 0.0));
            painter.rect_stroke(page, 1.5, thin, StrokeKind::Inside);
            if sort == File::Data {
                for y in [-3.0, 0.0, 3.0] {
                    painter.line_segment([c + vec2(-2.5, y), c + vec2(2.5, y)], thin);
                }
            }
        }
    }
}

/// The signs of a player.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Sign {
    Play,
    Pause,
    Restart,
}

/// A square button with a sign on it.
pub fn sign(ui: &mut Ui, sign: Sign) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(30.0, 26.0), Sense::click());
    let visuals = ui.style().interact(&response);
    ui.painter().rect(
        rect,
        visuals.corner_radius,
        visuals.weak_bg_fill,
        visuals.bg_stroke,
        StrokeKind::Inside,
    );
    let color = visuals.text_color();
    let c = rect.center();
    let painter = ui.painter();
    match sign {
        Sign::Play => {
            let points = vec![
                c + vec2(-4.0, -6.0),
                c + vec2(6.0, 0.0),
                c + vec2(-4.0, 6.0),
            ];
            painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
        }
        Sign::Pause => {
            for x in [-3.5, 3.5] {
                let bar = Rect::from_center_size(c + vec2(x, 0.0), vec2(3.5, 12.0));
                painter.rect_filled(bar, 0.5, color);
            }
        }
        Sign::Restart => {
            let bar = Rect::from_center_size(c + vec2(-5.0, 0.0), vec2(2.5, 12.0));
            painter.rect_filled(bar, 0.5, color);
            let points = vec![c + vec2(6.0, -6.0), c + vec2(-3.0, 0.0), c + vec2(6.0, 6.0)];
            painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
        }
    }
    response
}
