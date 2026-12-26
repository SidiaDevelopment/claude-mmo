//! All quests at once: each storyline a row with its quests as cards, and
//! arrows from a quest to those that can only begin after it. Stories that are
//! only talk stand below, by person.

use std::collections::HashMap;

use engine::egui::{
    self, pos2, vec2, Align2, Color32, CursorIcon, FontId, Painter, PointerButton, Pos2, Rect,
    Sense, Shape, Stroke, StrokeKind, Ui, Vec2,
};
use story::{Arrow, Overview, QuestCard};

use super::canvas::{color, View};
use super::graph::Group;
use crate::workspace::CHOSEN;

const CARD: f32 = 270.0;
/// Between two cards: room for an arrow.
const BESIDE: f32 = 64.0;
const ROW_HEAD: f32 = 46.0;
const ROW_PAD: f32 = 24.0;
const PAPER: Color32 = Color32::from_rgb(24, 24, 27);
const ARROW: Color32 = Color32::from_rgb(232, 204, 116);
const PROBLEM: Color32 = Color32::from_rgb(255, 92, 80);
const WARNING: Color32 = Color32::from_rgb(255, 190, 70);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowOf {
    Line(String),
    /// Quests without a storyline.
    Single,
    /// Those that are only talk.
    Talk,
}

/// What a card says, one line each: its size, colour and text.
type Text = (f32, Color32, String);

pub struct Card {
    pub key: String,
    pub rect: Rect,
    title: String,
    texts: Vec<Text>,
}

pub struct Row {
    pub of: RowOf,
    pub rect: Rect,
    pub cards: Vec<Card>,
}

/// Where everything is, in the measure of the canvas.
#[derive(Default)]
pub struct Table {
    pub rows: Vec<Row>,
}

/// How many letters of a size fit side by side, about.
fn wrap(text: &str, size: f32, width: f32, most: usize) -> Vec<String> {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "it is small"
    )]
    let letters = (width / (size * 0.5)) as usize;
    let mut lines = vec![String::new()];
    for word in text.split_whitespace() {
        let last = lines.len() - 1;
        let long = lines[last].chars().count() + word.chars().count() + 1 > letters;
        if long && !lines[last].is_empty() {
            if lines.len() == most {
                lines[last].push_str("...");
                break;
            }
            lines.push(String::new());
        }
        let last = lines.len() - 1;
        if !lines[last].is_empty() {
            lines[last].push(' ');
        }
        lines[last].push_str(word);
    }
    lines
}

fn texts(card: &QuestCard) -> Vec<Text> {
    let gray = Color32::from_gray(165);
    let white = Color32::from_gray(225);
    let mut texts: Vec<Text> = Vec::new();
    let mut add = |size: f32, color, text: &str, most| {
        let lines = wrap(text, size, CARD - 24.0, most);
        texts.extend(lines.into_iter().map(|line| (size, color, line)));
    };
    let givers: Vec<&str> = card.givers.iter().map(|(_, name)| name.as_str()).collect();
    if givers.is_empty() {
        add(13.0, PROBLEM, "Nobody offers it", 1);
    } else {
        let gold = Color32::from_rgb(255, 226, 150);
        add(13.0, gold, &format!("Offered by {}", givers.join(", ")), 2);
    }
    let mut about = match card.level {
        0 => "No recommended level".to_owned(),
        level => format!("Recommended level {level}"),
    };
    if card.repeatable {
        about.push_str(", again and again");
    }
    add(12.0, gray, &about, 1);
    for (number, stage) in (1..).zip(&card.stages) {
        add(13.0, white, &format!("{number}. {}", stage.text), 2);
    }
    if card.stages.is_empty() {
        add(13.0, gray, "No stages yet", 1);
    }
    for (i, reward) in card.rewards.iter().enumerate() {
        let or = if i == 0 { "Gives" } else { "or" };
        let green = Color32::from_rgb(140, 214, 150);
        add(12.0, green, &format!("{or} {}", reward.text), 4);
    }
    texts
}

fn height(texts: &[Text]) -> f32 {
    34.0 + texts.iter().map(|(size, ..)| size + 5.0).sum::<f32>() + 8.0
}

impl Table {
    /// `empty`: lines that somebody has made and that have no quest yet.
    pub fn of(all: &Overview, empty: &[String]) -> Self {
        let mut table = Self::default();
        let mut y = 0.0;
        let quests = |cards: &[QuestCard]| -> Vec<Card> {
            let cards = cards.iter().map(|card| Card {
                key: card.key.clone(),
                rect: Rect::NOTHING,
                title: card.name.clone(),
                texts: texts(card),
            });
            cards.collect()
        };
        let named = all.lines.iter().map(|line| &line.name);
        let named: Vec<&String> = named.collect();
        for line in &all.lines {
            let of = RowOf::Line(line.name.clone());
            table.put(&mut y, of, quests(&line.quests), BESIDE);
        }
        for name in empty.iter().filter(|name| !named.contains(name)) {
            table.put(&mut y, RowOf::Line(name.clone()), Vec::new(), BESIDE);
        }
        table.put(&mut y, RowOf::Single, quests(&all.single), BESIDE);
        let talk = all.talk.iter().flat_map(|talker| {
            talker.stories.iter().map(|(key, name)| Card {
                key: key.clone(),
                rect: Rect::NOTHING,
                title: talker.name.clone(),
                texts: vec![(13.0, Color32::from_gray(225), name.clone())],
            })
        });
        table.put(&mut y, RowOf::Talk, talk.collect(), 24.0);
        let right = table.rows.iter().map(|row| row.rect.right());
        let right = right.fold(1000.0, f32::max);
        for row in &mut table.rows {
            row.rect.max.x = right;
        }
        table
    }

    fn put(&mut self, y: &mut f32, of: RowOf, mut cards: Vec<Card>, beside: f32) {
        let tall = cards.iter().map(|card| height(&card.texts));
        let least = if of == RowOf::Talk { 0.0 } else { 90.0 };
        let tall = tall.fold(least, f32::max);
        let mut x = ROW_PAD;
        for card in &mut cards {
            card.rect = Rect::from_min_size(pos2(x, *y + ROW_HEAD), vec2(CARD, tall));
            x += CARD + beside;
        }
        let size = vec2(x - beside + ROW_PAD, ROW_HEAD + tall + ROW_PAD);
        let rect = Rect::from_min_size(pos2(0.0, *y), size);
        *y = rect.bottom() + 30.0;
        self.rows.push(Row { of, rect, cards });
    }

    pub fn card(&self, key: &str) -> Option<&Card> {
        let mut cards = self.rows.iter().flat_map(|row| &row.cards);
        cards.find(|card| card.key == key)
    }

    /// A quest, not one of those that are only talk.
    fn quest_at(&self, at: Pos2) -> Option<&Card> {
        let rows = self.rows.iter().filter(|row| row.of != RowOf::Talk);
        let mut cards = rows.flat_map(|row| &row.cards);
        cards.find(|card| card.rect.expand(8.0).contains(at))
    }

    /// The row at a point, and the place among its cards, without the one that
    /// is held.
    fn place_at(&self, at: Pos2, held: &str) -> Option<(&Row, usize)> {
        let row = self.rows.iter().find(|row| row.rect.contains(at))?;
        let before = row.cards.iter().filter(|card| card.key != held);
        let place = before.filter(|card| card.rect.center().x < at.x).count();
        Some((row, place))
    }

    fn bounds(&self) -> Rect {
        let rects = self.rows.iter().map(|row| row.rect);
        rects.reduce(Rect::union).unwrap_or(Rect::ZERO)
    }

    /// Straight to the next card, around below the cards between.
    fn arrow(&self, arrow: &Arrow) -> Option<Vec<Pos2>> {
        let (from, to) = (self.card(&arrow.from)?.rect, self.card(&arrow.to)?.rect);
        let (start, end) = (from.right_center(), to.left_center());
        let near = end.x - start.x;
        if near > 0.0 && near <= BESIDE + 1.0 {
            return Some(vec![start, end]);
        }
        let out = start + vec2(20.0, 0.0);
        let into = end - vec2(20.0, 0.0);
        // Rows are apart by a gap in which nothing is.
        let y = if from.top() == to.top() {
            from.bottom() + 12.0
        } else if to.top() > from.top() {
            to.top() - ROW_HEAD - 15.0
        } else {
            from.top() - ROW_HEAD - 15.0
        };
        Some(vec![start, out, pos2(out.x, y), pos2(into.x, y), into, end])
    }
}

/// What was asked for with the mouse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    Choose(String),
    /// Show the boxes of this story.
    Open(String),
    /// Into the line with this name, or out of all if it is empty.
    Put {
        key: String,
        line: String,
        place: usize,
    },
    /// `to` can begin only after `from` is done.
    Require(Arrow),
    Rename(String),
    Say(&'static str),
}

enum Drag {
    View,
    Card(String),
    /// From the right edge of a card: to the quest that comes after it. Or
    /// from the left one: to the quest that has to be done before.
    Arrow {
        from: String,
        after: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
enum Under {
    Edge { key: String, after: bool },
    Card(String),
    Arrow(Arrow),
    Name(String),
    Nothing,
}

/// The view of all storylines.
#[derive(Default)]
pub struct Storylines {
    pub view: Option<View>,
    /// How big the window was when everything was last brought into view.
    framed: Option<Vec2>,
    drag: Option<Drag>,
    /// A chosen arrow.
    pub arrow: Option<Arrow>,
    /// Lines without a quest yet: they are nowhere in a file.
    pub new_lines: Vec<String>,
    pub table: Table,
}

/// What is said about a story besides what is in its quest.
pub struct Mark {
    /// Some(true): it has errors. Some(false): only warnings.
    pub problem: Option<bool>,
    pub unsaved: bool,
    pub summary: String,
}

impl Storylines {
    pub fn show(
        &mut self,
        ui: &mut Ui,
        all: &Overview,
        marks: &HashMap<String, Mark>,
        open: &str,
    ) -> Option<Ask> {
        let space = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(space, Sense::click_and_drag());
        let painter = ui.painter().with_clip_rect(space);
        self.new_lines
            .retain(|name| all.lines.iter().all(|line| line.name != *name));
        self.table = Table::of(all, &self.new_lines);
        self.arrow = self.arrow.take().filter(|arrow| all.arrows.contains(arrow));

        // ------------------------------------------------------ the view ---
        if self.view.is_none() || self.framed.is_some_and(|size| size != space.size()) {
            self.frame(space);
        }
        let mut view = self.view.unwrap_or(View {
            scale: 1.0,
            origin: space.min.to_vec2(),
        });
        let before = view;
        if let Some(at) = response.hover_pos() {
            let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
            view = view.zoomed(pinch * (scroll * 0.004).exp(), at);
        }
        if response.dragged_by(PointerButton::Middle) || matches!(self.drag, Some(Drag::View)) {
            view.origin += response.drag_delta();
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        }
        if view != before {
            self.framed = None;
        }
        self.view = Some(view);

        // ----------------------------------------------------- the mouse ---
        let pointer = response.hover_pos().or(response.interact_pointer_pos());
        let hovered = match response.hover_pos() {
            Some(at) if self.drag.is_none() => self.under(all, view, at),
            _ => Under::Nothing,
        };
        let mut ask = None;
        if response.drag_started_by(PointerButton::Primary) {
            let from = ui.input(|i| i.pointer.press_origin()).or(pointer);
            self.drag = from.map(|from| match self.under(all, view, from) {
                Under::Edge { key, after } => Drag::Arrow { from: key, after },
                Under::Card(key) => {
                    let card = self.table.quest_at(view.to_canvas(from));
                    if card.is_some_and(|card| card.key == key) {
                        Drag::Card(key)
                    } else {
                        Drag::View
                    }
                }
                _ => Drag::View,
            });
        }
        if let (true, Some(at)) = (response.drag_stopped(), pointer) {
            let at = view.to_canvas(at);
            ask = match self.drag.take() {
                Some(Drag::Card(key)) => self.drop_card(key, at),
                Some(Drag::Arrow { from, after }) => {
                    let to = self.table.quest_at(at).map(|card| card.key.clone());
                    to.filter(|to| *to != from).map(|to| {
                        let (from, to) = if after { (from, to) } else { (to, from) };
                        self.arrow = None;
                        Ask::Require(Arrow { from, to })
                    })
                }
                _ => None,
            };
        } else if !response.dragged() && !response.drag_started() {
            self.drag = None;
        }
        if response.double_clicked() {
            ask = match &hovered {
                Under::Card(key) | Under::Edge { key, .. } => Some(Ask::Open(key.clone())),
                Under::Name(name) => Some(Ask::Rename(name.clone())),
                _ => None,
            };
        } else if response.clicked() {
            self.arrow = None;
            match &hovered {
                Under::Card(key) | Under::Edge { key, .. } => {
                    ask = Some(Ask::Choose(key.clone()));
                }
                Under::Arrow(arrow) => self.arrow = Some(arrow.clone()),
                Under::Name(_) | Under::Nothing => {}
            }
        }
        if response.secondary_clicked() {
            if let Under::Name(name) = &hovered {
                ask = Some(Ask::Rename(name.clone()));
            }
        }

        self.draw(&painter, space, view, all, marks, (open, &hovered, pointer));
        self.hint(&response, marks, &hovered);
        match hovered {
            Under::Edge { .. } => ui.ctx().set_cursor_icon(CursorIcon::Crosshair),
            Under::Arrow(_) | Under::Name(_) => {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            _ => {}
        }
        ask
    }

    /// Brings everything into view.
    pub fn frame(&mut self, space: Rect) {
        let bounds = self.table.bounds();
        let room = space.shrink(30.0).size().max(vec2(64.0, 64.0));
        let fit = (room.x / bounds.width()).min(room.y / bounds.height());
        let scale = fit.clamp(0.3, 1.5);
        let origin = space.min.to_vec2() + vec2(30.0, 30.0) - bounds.min.to_vec2() * scale;
        self.view = Some(View { scale, origin });
        self.framed = Some(space.size());
    }

    fn drop_card(&self, key: String, at: Pos2) -> Option<Ask> {
        let (row, place) = self.table.place_at(at, &key)?;
        let line = match &row.of {
            RowOf::Line(name) => name.clone(),
            RowOf::Single => String::new(),
            RowOf::Talk => return Some(Ask::Say("Only stories without a quest stand there.")),
        };
        Some(Ask::Put { key, line, place })
    }

    fn under(&self, all: &Overview, view: View, at: Pos2) -> Under {
        let point = view.to_canvas(at);
        let reach = 11.0 / view.scale;
        for row in &self.table.rows {
            for card in &row.cards {
                let key = card.key.clone();
                let edges = [
                    (card.rect.right_center(), true),
                    (card.rect.left_center(), false),
                ];
                for (edge, after) in edges {
                    if row.of != RowOf::Talk && edge.distance(point) <= reach {
                        return Under::Edge { key, after };
                    }
                }
                if card.rect.contains(point) {
                    return Under::Card(key);
                }
            }
        }
        for arrow in &all.arrows {
            let way = self.table.arrow(arrow).unwrap_or_default();
            let near = way.windows(2).any(|part| {
                let rect = Rect::from_two_pos(part[0], part[1]);
                rect.expand(7.0 / view.scale).contains(point)
            });
            if near {
                return Under::Arrow(arrow.clone());
            }
        }
        for row in &self.table.rows {
            if let RowOf::Line(name) = &row.of {
                let head = Rect::from_min_size(row.rect.min, vec2(420.0, ROW_HEAD));
                if head.contains(point) {
                    return Under::Name(name.clone());
                }
            }
        }
        Under::Nothing
    }

    fn draw(
        &self,
        painter: &Painter,
        space: Rect,
        view: View,
        all: &Overview,
        marks: &HashMap<String, Mark>,
        (open, hovered, pointer): (&str, &Under, Option<Pos2>),
    ) {
        painter.rect_filled(space, 0.0, PAPER);
        let scale = view.scale;
        let font = |size: f32| FontId::proportional(((size * scale) * 4.0).floor().max(16.0) / 4.0);
        let held = match &self.drag {
            Some(Drag::Card(key)) => Some(key.as_str()),
            _ => None,
        };
        let point = pointer.map(|at| view.to_canvas(at));
        let into = held.and_then(|held| self.table.place_at(point?, held));
        for row in &self.table.rows {
            let rect = view.rect(row.rect);
            let is_into = into.is_some_and(|(row_into, _)| row_into.of == row.of);
            let (name, tint, about) = match &row.of {
                RowOf::Line(name) => (name.as_str(), ARROW, "double click to rename"),
                RowOf::Single => ("Quests without a storyline", Color32::from_gray(180), ""),
                RowOf::Talk => ("Only talk, by person", Color32::from_rgb(126, 180, 240), ""),
            };
            let edge = if is_into && row.of != RowOf::Talk {
                Stroke::new(2.5, CHOSEN)
            } else {
                Stroke::new(1.5, tint.gamma_multiply(0.45))
            };
            let fill = tint.gamma_multiply(0.05);
            painter.rect(rect, 10.0 * scale, fill, edge, StrokeKind::Inside);
            let at = view.to_window(row.rect.min + vec2(ROW_PAD, ROW_HEAD * 0.5));
            let name = painter.text(at, Align2::LEFT_CENTER, name, font(20.0), tint);
            if matches!(hovered, Under::Name(on) if row.of == RowOf::Line(on.clone())) {
                let at = name.right_center() + vec2(12.0, 0.0);
                let gray = Color32::from_gray(140);
                painter.text(at, Align2::LEFT_CENTER, about, font(12.0), gray);
            }
            if row.cards.is_empty() {
                let empty = if row.of == RowOf::Talk {
                    "None"
                } else {
                    "Drag a quest here"
                };
                let gray = Color32::from_gray(125);
                let at = rect.center() + vec2(0.0, ROW_HEAD * 0.25 * scale);
                painter.text(at, Align2::CENTER_CENTER, empty, font(14.0), gray);
            }
        }

        for arrow in &all.arrows {
            let Some(way) = self.table.arrow(arrow) else {
                continue;
            };
            let chosen = self.arrow.as_ref() == Some(arrow);
            let hot = *hovered == Under::Arrow(arrow.clone());
            let color = if chosen { CHOSEN } else { ARROW };
            let width = if chosen || hot { 5.0 } else { 3.0 };
            self.draw_arrow(painter, view, &way, Stroke::new(width, color));
        }
        for row in &self.table.rows {
            for card in &row.cards {
                let rect = view.rect(card.rect);
                let mut painter = painter.clone();
                if held == Some(card.key.as_str()) {
                    painter.set_opacity(0.35);
                }
                let is_talk = row.of == RowOf::Talk;
                let style = (card.key == open, *hovered == Under::Card(card.key.clone()));
                draw_card(
                    &painter,
                    card,
                    rect,
                    scale,
                    marks.get(&card.key),
                    style,
                    is_talk,
                );
                if is_talk {
                    continue;
                }
                for (at, after) in [(rect.right_center(), true), (rect.left_center(), false)] {
                    let key = card.key.clone();
                    let hot = *hovered == Under::Edge { key, after };
                    let size = (5.5 * scale).max(3.0) * if hot { 1.7 } else { 1.0 };
                    let color = if hot { CHOSEN } else { ARROW };
                    painter.circle(at, size, PAPER, Stroke::new(2.0, color));
                }
            }
        }

        match (&self.drag, point) {
            (Some(Drag::Card(key)), Some(at)) => {
                if let Some((row, place)) = into.filter(|(row, _)| row.of != RowOf::Talk) {
                    // Where it would stand.
                    let mut others = row.cards.iter().filter(|card| card.key != *key);
                    let x = match (others.clone().nth(place), others.next_back()) {
                        (Some(next), _) => next.rect.left() - BESIDE * 0.5,
                        (None, Some(last)) => last.rect.right() + BESIDE * 0.5,
                        (None, None) => row.rect.left() + ROW_PAD,
                    };
                    let top = view.to_window(pos2(x, row.rect.top() + ROW_HEAD));
                    let bottom = view.to_window(pos2(x, row.rect.bottom() - ROW_PAD));
                    painter.line_segment([top, bottom], Stroke::new(5.0, CHOSEN));
                }
                if let Some(card) = self.table.card(key) {
                    let rect = view.rect(Rect::from_min_size(
                        at - vec2(CARD * 0.5, 17.0),
                        vec2(CARD, 34.0),
                    ));
                    painter.rect_filled(rect, 6.0 * scale, color(Group::Quest));
                    let at = rect.center();
                    let white = Color32::WHITE;
                    painter.text(at, Align2::CENTER_CENTER, &card.title, font(15.0), white);
                }
            }
            (Some(Drag::Arrow { from, after }), Some(at)) => {
                if let Some(card) = self.table.card(from) {
                    let way = if *after {
                        vec![card.rect.right_center(), at]
                    } else {
                        vec![at, card.rect.left_center()]
                    };
                    self.draw_arrow(painter, view, &way, Stroke::new(3.0, CHOSEN));
                }
            }
            _ => {}
        }
        let words = "Double click: open     Drag a card: its place in a storyline     Drag from \
                     the circle at its edge to another card: that one only after this one     \
                     Arrow + Del: not required any more";
        let strip = Rect::from_min_max(space.left_bottom() - vec2(0.0, 28.0), space.right_bottom());
        painter.rect_filled(strip, 0.0, PAPER.gamma_multiply(0.92));
        painter.text(
            strip.left_center() + vec2(14.0, 0.0),
            Align2::LEFT_CENTER,
            words,
            FontId::proportional(12.0),
            Color32::from_gray(165),
        );
    }

    fn draw_arrow(&self, painter: &Painter, view: View, way: &[Pos2], stroke: Stroke) {
        let way: Vec<Pos2> = way.iter().map(|at| view.to_window(*at)).collect();
        let [.., before, end] = way[..] else {
            return;
        };
        let along = (end - before).normalized();
        let size = (13.0 * view.scale).max(7.0);
        // Not below the circle at the edge of the card.
        let tip = end - along * (6.0 * view.scale);
        let mut line = way.clone();
        if let Some(last) = line.last_mut() {
            *last = tip - along * size * 0.8;
        }
        painter.add(Shape::line(line, stroke));
        let side = along.rot90() * size * 0.55;
        let back = tip - along * size;
        let head = vec![tip, back + side, back - side];
        painter.add(Shape::convex_polygon(head, stroke.color, Stroke::NONE));
    }

    fn hint(&self, response: &egui::Response, marks: &HashMap<String, Mark>, on: &Under) {
        let name = |key: &str| {
            let card = self.table.card(key);
            card.map_or_else(|| key.to_owned(), |card| card.title.clone())
        };
        let words = match on {
            Under::Card(key) => match marks.get(key) {
                Some(mark) if !mark.summary.trim().is_empty() => mark.summary.clone(),
                _ => return,
            },
            Under::Edge { after: true, .. } => {
                "Drag to the quest that can only begin after this one".to_owned()
            }
            Under::Edge { .. } => {
                "Drag to the quest that has to be done before this one".to_owned()
            }
            Under::Arrow(arrow) => format!(
                "\"{}\" can only begin after \"{}\" is done. Click, then Del, takes that away.",
                name(&arrow.to),
                name(&arrow.from)
            ),
            Under::Name(_) | Under::Nothing => return,
        };
        response.clone().on_hover_ui_at_pointer(|ui| {
            ui.set_max_width(380.0);
            ui.label(words);
        });
    }
}

fn draw_card(
    painter: &Painter,
    card: &Card,
    rect: Rect,
    scale: f32,
    mark: Option<&Mark>,
    (chosen, hovered): (bool, bool),
    is_talk: bool,
) {
    let round = 6.0 * scale;
    let font = |size: f32| FontId::proportional(((size * scale) * 4.0).floor().max(16.0) / 4.0);
    painter.rect_filled(rect, round, Color32::from_gray(40));
    let head = rect.with_max_y(rect.top() + 28.0 * scale);
    let group = if is_talk {
        Group::Conversation
    } else {
        Group::Quest
    };
    painter.rect_filled(head, round, color(group));
    let edge = match mark.and_then(|mark| mark.problem) {
        _ if chosen => Stroke::new(2.5, CHOSEN),
        Some(true) => Stroke::new(2.5, PROBLEM),
        Some(false) => Stroke::new(1.5, WARNING),
        None if hovered => Stroke::new(1.5, Color32::from_gray(190)),
        None => Stroke::new(1.0, Color32::from_gray(78)),
    };
    painter.rect_stroke(rect, round, edge, StrokeKind::Outside);
    let left = 12.0 * scale;
    let mut title = card.title.clone();
    if mark.is_some_and(|mark| mark.unsaved) {
        title.push_str(" *");
    }
    let at = head.left_center() + vec2(left, 0.0);
    painter.text(at, Align2::LEFT_CENTER, title, font(15.0), Color32::WHITE);
    let mut y = rect.top() + 34.0 * scale;
    for (size, color, text) in &card.texts {
        let at = pos2(rect.left() + left, y);
        painter.text(at, Align2::LEFT_TOP, text, font(*size), *color);
        y += (size + 5.0) * scale;
    }
    if let Some(error) = mark.and_then(|mark| mark.problem) {
        let size = (10.0 * scale).max(6.0);
        let color = if error { PROBLEM } else { WARNING };
        let at = rect.right_top() + vec2(-2.0, 0.0);
        painter.circle_filled(at, size, color);
        let font = FontId::proportional(size * 1.5);
        painter.text(at, Align2::CENTER_CENTER, "!", font, Color32::BLACK);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stories::testing::{example, facts, EXAMPLES};

    fn overview() -> Overview {
        let files = EXAMPLES.map(example);
        story::overview(&files, &facts().titles)
    }

    #[test]
    fn each_storyline_is_a_row_with_its_quests_in_order() {
        let table = Table::of(&overview(), &["A new one".to_owned()]);
        let rows: Vec<&RowOf> = table.rows.iter().map(|row| &row.of).collect();
        let line = |name: &str| RowOf::Line(name.to_owned());
        let expected = [
            &line("Trouble at the gate"),
            &line("A new one"),
            &RowOf::Single,
            &RowOf::Talk,
        ];
        assert_eq!(rows, expected);
        let keys: Vec<&str> = table.rows[0].cards.iter().map(|c| c.key.as_str()).collect();
        assert_eq!(
            keys,
            [
                "flour_for_the_baker",
                "wolves_at_the_gate",
                "the_scarred_pelt",
                "the_men_behind_the_wolves"
            ]
        );
        for (i, row) in table.rows.iter().enumerate() {
            for other in &table.rows[i + 1..] {
                assert!(!row.rect.intersects(other.rect));
            }
            for card in &row.cards {
                assert!(row.rect.contains_rect(card.rect));
                assert!(height(&card.texts) <= card.rect.height());
            }
        }
    }

    #[test]
    fn a_card_is_put_between_others() {
        let table = Table::of(&overview(), &[]);
        let row = &table.rows[0];
        let at = |i: usize| row.cards[i].rect.center();
        // The first one, held over the right half of the third.
        let place = table.place_at(at(2) + vec2(30.0, 0.0), "flour_for_the_baker");
        assert_eq!(place.unwrap().1, 2);
        let place = table.place_at(at(1) - vec2(30.0, 0.0), "flour_for_the_baker");
        assert_eq!(place.unwrap().1, 0);
        assert!(table.place_at(pos2(-50.0, 0.0), "x").is_none());
    }

    #[test]
    fn arrows_go_around_cards_and_not_through_them() {
        let table = Table::of(&overview(), &[]);
        let arrow = |from: &str, to: &str| {
            let (from, to) = (from.to_owned(), to.to_owned());
            table.arrow(&Arrow { from, to }).unwrap()
        };
        assert_eq!(arrow("flour_for_the_baker", "wolves_at_the_gate").len(), 2);
        for way in [
            arrow("flour_for_the_baker", "the_men_behind_the_wolves"),
            arrow("the_men_behind_the_wolves", "flour_for_the_baker"),
        ] {
            for part in way.windows(2) {
                let part = Rect::from_two_pos(part[0], part[1]);
                for card in table.rows.iter().flat_map(|row| &row.cards) {
                    assert!(!card.rect.shrink(1.0).intersects(part), "{}", card.key);
                }
            }
        }
    }
}
