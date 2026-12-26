//! How boxes, their fields, pins and lines are painted. Nothing here decides
//! anything: what is where is worked out in `boxes` and `ways`.

use engine::egui::{
    self, pos2, vec2, Align, Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Shape,
    Stroke, StrokeKind, Vec2,
};
use story::SlotType;

use super::boxes::{self, corner, Drawn, Place, CAPTION_TEXT, FIELD_TEXT, PAD};
use super::canvas::View;
use super::fields::Looks;
use super::graph::Group;
use super::words::Tone;
use crate::workspace::CHOSEN;

pub const PROBLEM: Color32 = Color32::from_rgb(255, 92, 80);
pub const WARNING: Color32 = Color32::from_rgb(255, 190, 70);
pub const LIT: Color32 = Color32::from_rgb(255, 232, 150);
pub const PAPER: Color32 = Color32::from_rgb(24, 24, 27);
pub const YES: Color32 = Color32::from_rgb(96, 214, 120);
pub const NO: Color32 = Color32::from_rgb(238, 98, 92);

/// Below this scale fields are only to be read.
pub const USABLE: f32 = 0.55;

pub fn color(group: Group) -> Color32 {
    let (r, g, b) = match group {
        Group::Begins => (48, 112, 62),
        Group::Conversation => (48, 84, 138),
        Group::Deciding => (30, 108, 112),
        Group::Remembering => (104, 98, 34),
        Group::Items => (138, 84, 36),
        Group::Quest => (136, 48, 66),
        Group::Ready | Group::Conditions => (104, 66, 156),
        Group::Pieces => (70, 92, 96),
        Group::Values | Group::Sums => (40, 104, 114),
    };
    Color32::from_rgb(r, g, b)
}

/// The colour of all that has to do with this type of value.
pub fn type_color(type_: SlotType) -> Color32 {
    let (r, g, b) = match type_ {
        SlotType::Number => (80, 208, 224),
        SlotType::Item => (244, 156, 72),
        SlotType::Monster => (178, 214, 64),
        SlotType::Person => (255, 150, 205),
        SlotType::YesNo => (190, 146, 255),
        SlotType::Place | SlotType::Area => (120, 220, 170),
        SlotType::Object => (214, 190, 140),
        SlotType::Variable => (230, 214, 90),
        SlotType::Story => (190, 190, 190),
    };
    Color32::from_rgb(r, g, b)
}

pub struct Style {
    pub chosen: bool,
    pub hovered: bool,
    /// Some(true): an error.
    pub problem: Option<bool>,
    pub visited: bool,
    pub current: bool,
    /// A value box behind the pin that is looked at.
    pub in_tree: bool,
    /// What a yes or no box says in a try-out.
    pub answer: Option<bool>,
}

impl Style {
    fn edge(&self) -> Stroke {
        match (self.chosen, self.problem) {
            (true, _) => Stroke::new(2.5, CHOSEN),
            (_, Some(true)) => Stroke::new(2.5, PROBLEM),
            (_, Some(false)) => Stroke::new(1.5, WARNING),
            _ if self.hovered => Stroke::new(1.5, Color32::from_gray(190)),
            _ => Stroke::new(1.0, Color32::from_gray(78)),
        }
    }
}

fn tone_color(tone: Tone) -> Color32 {
    match tone {
        Tone::Name => Color32::from_rgb(255, 226, 150),
        Tone::Text | Tone::Output => Color32::from_gray(225),
        Tone::Empty => Color32::from_rgb(240, 150, 130),
        Tone::Condition => Color32::from_rgb(200, 170, 250),
        Tone::Caption => Color32::from_gray(172),
    }
}

/// The size of letters: in steps, so that zooming does not fill the memory
/// with letters of every size; rounded down, so that the words stay in the
/// box. None: too small to be read.
pub fn font(size: f32, scale: f32, ppp: f32) -> Option<FontId> {
    let size = (size * scale * 4.0).floor() / 4.0;
    (size * ppp >= 5.0).then(|| FontId::proportional(size))
}

/// One line of text, cut where the room ends.
pub fn elided(
    painter: &Painter,
    text: &str,
    font: FontId,
    color: Color32,
    room: f32,
) -> std::sync::Arc<egui::Galley> {
    let format = egui::TextFormat::simple(font, color);
    let mut job = egui::text::LayoutJob::single_section(text.to_owned(), format);
    job.wrap = egui::text::TextWrapping::truncate_at_width(room);
    painter.layout_job(job)
}

pub fn dotted(painter: &Painter, path: &[Pos2], color: Color32, width: f32) {
    let stroke = Stroke::new(width, color);
    painter.extend(Shape::dashed_line(path, stroke, 4.0, 3.0));
}

pub fn curve(painter: &Painter, path: Vec<Pos2>, color: Color32, width: f32, dashed: bool) {
    let stroke = Stroke::new(width, color);
    if dashed {
        painter.extend(Shape::dashed_line(&path, stroke, 7.0, 5.0));
    } else {
        painter.add(Shape::line(path, stroke));
    }
}

/// A pin of a flow line.
pub fn pin(painter: &Painter, at: Pos2, scale: f32, full: bool, hot: bool) {
    let size = (5.0 * scale).clamp(2.0, 9.0) * if hot { 1.6 } else { 1.0 };
    let color = if hot { CHOSEN } else { Color32::from_gray(205) };
    let fill = if full || hot { color } else { PAPER };
    painter.circle(at, size, fill, Stroke::new(1.5, color));
}

/// How a pin of a value looks.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Light {
    Normal,
    /// The mouse is on it.
    Hot,
    /// The line that is drawn may end here.
    Fits,
    /// It may not.
    Dim,
}

/// A pin for values: a diamond for yes and no, and a square for all else.
pub fn mark(
    painter: &Painter,
    at: Pos2,
    scale: f32,
    type_: SlotType,
    color: Color32,
    full: bool,
    light: Light,
) {
    let diamond = type_ == SlotType::YesNo;
    let size = if diamond { 6.0 } else { 4.2 };
    let mut size = (size * scale).clamp(1.8, 11.0);
    let mut color = color;
    match light {
        Light::Normal => {}
        Light::Hot => size *= 1.45,
        Light::Fits => {
            size *= 1.4;
            painter.circle_filled(at, size * 2.1, color.gamma_multiply(0.3));
        }
        Light::Dim => color = color.gamma_multiply(0.35),
    }
    let fill = if full { color } else { PAPER };
    let points = if diamond {
        vec![
            at - vec2(0.0, size),
            at + vec2(size, 0.0),
            at + vec2(0.0, size),
            at - vec2(size, 0.0),
        ]
    } else {
        vec![
            at + vec2(-size, -size),
            at + vec2(size, -size),
            at + vec2(size, size),
            at + vec2(-size, size),
        ]
    };
    painter.add(Shape::convex_polygon(points, fill, Stroke::new(1.5, color)));
}

/// The mark of a box that has a problem.
fn exclamation(painter: &Painter, at: Pos2, error: bool, scale: f32) {
    let color = if error { PROBLEM } else { WARNING };
    let size = (9.0 * scale).clamp(5.0, 16.0);
    painter.circle_filled(at, size, color);
    let font = FontId::proportional(size * 1.5);
    painter.text(at, Align2::CENTER_CENTER, "!", font, Color32::BLACK);
}

/// A few words on a coloured ground, with their middle at `at`: what a value
/// is now. Returns where it is.
pub fn chip(painter: &Painter, at: Pos2, text: &str, color: Color32, scale: f32) -> Rect {
    let words = chip_words(painter, text, scale);
    let size = words.size() + vec2(9.0, 3.0) * scale.max(0.6);
    let badge = Rect::from_center_size(at, size);
    painter.rect(
        badge,
        badge.height() * 0.5,
        color,
        Stroke::new(1.5, PAPER),
        StrokeKind::Outside,
    );
    let corner = badge.center() - words.size() * 0.5;
    painter.galley(corner, words, Color32::BLACK);
    badge
}

/// How wide such a chip is.
pub fn chip_width(painter: &Painter, text: &str, scale: f32) -> f32 {
    chip_words(painter, text, scale).size().x + 9.0 * scale.max(0.6)
}

fn chip_words(painter: &Painter, text: &str, scale: f32) -> std::sync::Arc<egui::Galley> {
    let size = (11.5 * scale).clamp(8.0, 20.0);
    let font = FontId::proportional((size * 4.0).floor() / 4.0);
    elided(painter, text, font, Color32::BLACK, 150.0 * scale.max(0.6))
}

/// A box as it lies in the window.
struct Lying<'a> {
    painter: &'a Painter,
    drawn: &'a Drawn,
    at: [i32; 2],
    view: View,
    ppp: f32,
}

impl Lying<'_> {
    fn point(&self, at: Vec2) -> Pos2 {
        self.view.to_window(corner(self.at) + at)
    }

    fn rows(&self, rows: &[boxes::Row]) {
        for row in rows {
            let size = match row.tone {
                Tone::Caption => CAPTION_TEXT,
                _ => self.drawn.shape.text_size(),
            };
            let Some(font) = font(size, self.view.scale, self.ppp) else {
                continue;
            };
            let side = match row.side {
                Align::Min => Align2::LEFT_CENTER,
                Align::Center => Align2::CENTER_CENTER,
                Align::Max => Align2::RIGHT_CENTER,
            };
            let color = tone_color(row.tone);
            self.painter
                .text(self.point(row.at), side, &row.text, font, color);
        }
    }

    fn fields(&self, hovered: Option<super::fields::Field>) {
        let by = corner(self.at).to_vec2();
        for place in &self.drawn.fields {
            let rect = self.view.rect(place.rect.translate(by));
            self.field(place, rect, hovered == Some(place.field));
        }
    }

    fn field(&self, place: &Place, rect: Rect, hovered: bool) {
        let scale = self.view.scale;
        let usable = scale >= USABLE;
        let looks = place.shown.looks;
        let round = 3.0 * scale;
        let hovered = hovered && usable;
        let mut color = Color32::from_gray(238);
        if usable {
            let (fill, edge) = match looks {
                Looks::Fed(_, type_) => {
                    let of = type_color(type_);
                    (PAPER.lerp_to_gamma(of, 0.16), of.gamma_multiply(0.45))
                }
                Looks::Button => (Color32::from_gray(58), Color32::from_gray(84)),
                _ => (Color32::from_gray(20), Color32::from_gray(96)),
            };
            let edge = if place.shown.missing {
                PROBLEM
            } else if hovered {
                Color32::from_gray(225)
            } else {
                edge
            };
            let edge = Stroke::new(1.0, edge);
            self.painter
                .rect(rect, round, fill, edge, StrokeKind::Inside);
        }
        if let Looks::Fed(_, type_) = looks {
            color = type_color(type_).lerp_to_gamma(Color32::WHITE, 0.45);
        }
        if place.shown.missing {
            color = Color32::from_rgb(255, 150, 135);
        }
        let Some(font) = font(FIELD_TEXT, scale, self.ppp) else {
            return;
        };
        let (at, side) = if looks == Looks::Button {
            (rect.center(), Align2::CENTER_CENTER)
        } else {
            let at = rect.left_center() + vec2(5.0 * scale, 0.0);
            (at, Align2::LEFT_CENTER)
        };
        self.painter.text(at, side, &place.shown.text, font, color);
        if usable && looks == Looks::List {
            let at = rect.right_center() - vec2(8.0 * scale, 0.0);
            let size = 3.4 * scale;
            let points = vec![
                at + vec2(-size, -size * 0.6),
                at + vec2(size, -size * 0.6),
                at + vec2(0.0, size * 0.8),
            ];
            let color = Color32::from_gray(if hovered { 235 } else { 150 });
            let shape = Shape::convex_polygon(points, color, Stroke::NONE);
            self.painter.add(shape);
        }
    }
}

/// Paints one box. `name`: its title.
#[expect(clippy::too_many_arguments, reason = "all of it is about one box")]
pub fn draw(
    painter: &Painter,
    drawn: &Drawn,
    name: &str,
    at: [i32; 2],
    view: View,
    ppp: f32,
    style: &Style,
    hovered: Option<super::fields::Field>,
) {
    let lying = Lying {
        painter,
        drawn,
        at,
        view,
        ppp,
    };
    let rect = view.rect(drawn.rect(at));
    if let Some(type_) = drawn.type_ {
        value(&lying, rect, type_, style);
    } else {
        step(&lying, rect, name, style);
    }
    lying.rows(&drawn.rows);
    lying.rows(&drawn.names);
    lying.fields(hovered);
    if let Some(error) = style.problem {
        let at = rect.right_top() + vec2(-2.0, 0.0);
        exclamation(painter, at, error, view.scale);
    }
}

/// A box that gives something: small, and in the colour of what it gives. With
/// slanted corners if it says yes or no, and with round ones if not.
fn value(lying: &Lying, rect: Rect, type_: SlotType, style: &Style) {
    let (painter, scale) = (lying.painter, lying.view.scale);
    let of = type_color(type_);
    let yes_no = type_ == SlotType::YesNo;
    let cut = if yes_no { 9.0 * scale } else { 0.0 };
    let slanted = |rect: Rect| {
        vec![
            rect.left_top() + vec2(cut, 0.0),
            rect.right_top() + vec2(-cut, 0.0),
            rect.right_top() + vec2(0.0, cut),
            rect.right_bottom() + vec2(0.0, -cut),
            rect.right_bottom() + vec2(-cut, 0.0),
            rect.left_bottom() + vec2(cut, 0.0),
            rect.left_bottom() + vec2(0.0, -cut),
            rect.left_top() + vec2(0.0, cut),
        ]
    };
    let mut fill = PAPER.lerp_to_gamma(of, 0.3);
    let mut edge = style.edge();
    if edge.width <= 1.0 {
        edge = Stroke::new(1.5, PAPER.lerp_to_gamma(of, 0.75));
    }
    if let Some(yes) = style.answer {
        let answer = if yes { YES } else { NO };
        fill = fill.lerp_to_gamma(answer, 0.14);
        if !style.chosen {
            edge = Stroke::new(2.5, answer);
        }
    }
    let glow = Stroke::new(6.0, of.gamma_multiply(0.4));
    if yes_no {
        if style.in_tree {
            painter.add(Shape::closed_line(slanted(rect.expand(2.0)), glow));
        }
        painter.add(Shape::convex_polygon(slanted(rect), fill, edge));
        if let Some(font) = font(lying.drawn.shape.title_size(), scale, lying.ppp) {
            let title = lying.drawn.title.to_lowercase();
            let at = lying.point(vec2(lying.drawn.size.x * 0.5, 14.0));
            painter.text(at, Align2::CENTER_CENTER, title, font, Color32::WHITE);
        }
        return;
    }
    let round = (13.0 * scale).min(rect.height() * 0.5);
    if style.in_tree {
        painter.rect_stroke(rect, round, glow, StrokeKind::Outside);
    }
    painter.rect(rect, round, fill, edge, StrokeKind::Inside);
}

fn step(lying: &Lying, rect: Rect, name: &str, style: &Style) {
    let (painter, scale, drawn) = (lying.painter, lying.view.scale, lying.drawn);
    let round = (6.0 * scale).clamp(1.0, 12.0);
    if style.current || style.visited {
        let width = if style.current { 9.0 } else { 5.0 };
        let glow = LIT.gamma_multiply(if style.current { 0.55 } else { 0.3 });
        painter.rect_stroke(rect, round, Stroke::new(width, glow), StrokeKind::Outside);
    }
    let own = color(drawn.group);
    let small = drawn.shape == boxes::Shape::Small;
    let fill = if style.current {
        Color32::from_rgb(66, 58, 36)
    } else if small {
        PAPER.lerp_to_gamma(own, 0.5)
    } else {
        Color32::from_gray(40)
    };
    painter.rect_filled(rect, round, fill);
    let height = drawn.shape.head();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "it is from 1 to 12"
    )]
    let corners = CornerRadius {
        nw: round as u8,
        ne: round as u8,
        sw: 0,
        se: 0,
    };
    let mut edge = style.edge();
    if small && edge.width <= 1.0 {
        edge = Stroke::new(1.5, own.lerp_to_gamma(Color32::WHITE, 0.25));
    }
    if drawn.shape == boxes::Shape::Stage && edge.width <= 1.0 {
        edge = Stroke::new(2.0, own);
    }
    if height > 0.0 {
        let head = rect.with_max_y(rect.top() + height * scale);
        painter.rect_filled(head, corners, own);
    }
    painter.rect_stroke(rect, round, edge, StrokeKind::Outside);
    if height <= 0.0 {
        return;
    }
    let title = drawn.shape.title_size();
    if let Some(font) = font(title, scale, lying.ppp) {
        let at = lying.point(vec2(PAD, height * 0.5));
        painter.text(at, Align2::LEFT_CENTER, name, font, Color32::WHITE);
    }
    if let Some(font) = font(title - 3.0, scale, lying.ppp) {
        let at = lying.point(vec2(drawn.size.x - PAD - 4.0, height * 0.5));
        let color = Color32::from_white_alpha(120);
        painter.text(at, Align2::RIGHT_CENTER, drawn.id, font, color);
    }
}

/// What was refused, in words beside the place where it was tried.
pub fn bubble(painter: &Painter, at: Pos2, words: &str, space: Rect) {
    let font = FontId::proportional(14.0);
    let words = painter.layout(words.to_owned(), font, Color32::WHITE, 330.0);
    let size = words.size() + vec2(20.0, 14.0);
    let low = space.min + vec2(8.0, 8.0);
    let high = (space.max - size - vec2(8.0, 36.0)).max(low);
    let corner = (at + vec2(14.0, 14.0)).clamp(low, high);
    let rect = Rect::from_min_size(corner, size);
    let fill = Color32::from_rgb(72, 30, 28);
    painter.rect(
        rect,
        6.0,
        fill,
        Stroke::new(1.5, PROBLEM),
        StrokeKind::Inside,
    );
    painter.galley(pos2(corner.x + 10.0, corner.y + 7.0), words, Color32::WHITE);
}
