//! The boxes of a story and the lines between them: to look at, and to work
//! on with the mouse.

use std::collections::{BTreeSet, HashMap, HashSet};

use engine::egui::{
    self, epaint::CubicBezierShape, vec2, Align2, Color32, CornerRadius, CursorIcon, FontId, Key,
    Painter, PointerButton, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, Vec2,
};
use story::file::StoryFile;
use story::{NodeId, Problem};

use super::boxes::{corner, Boxes, Drawn, HEAD, PAD, TEXT_SIZE, TITLE_SIZE, WIDTH};
use super::graph::{self, Flow, Group, Pin, Refused, GRID};
use super::history::History;
use super::menu::{Menu, What};
use super::words::{self, Tone, Words};
use crate::workspace::CHOSEN;

/// How near to a pin, on the monitor, the mouse has to be.
const REACH: f32 = 11.0;
const PROBLEM: Color32 = Color32::from_rgb(255, 92, 80);
const WARNING: Color32 = Color32::from_rgb(255, 190, 70);
const LIT: Color32 = Color32::from_rgb(255, 232, 150);
const PAPER: Color32 = Color32::from_rgb(24, 24, 27);

pub fn color(group: Group) -> Color32 {
    let (r, g, b) = match group {
        Group::Begins => (48, 112, 62),
        Group::Conversation => (48, 84, 138),
        Group::Deciding => (30, 108, 112),
        Group::Remembering => (102, 72, 138),
        Group::Items => (138, 84, 36),
        Group::Quest => (136, 48, 66),
    };
    Color32::from_rgb(r, g, b)
}

/// The colours of the lines, and what they mean.
pub const LINES: [(Color32, &str); 4] = [
    (Color32::from_rgb(112, 206, 128), "begins"),
    (Color32::from_rgb(122, 170, 236), "conversation"),
    (Color32::from_rgb(236, 116, 142), "quest"),
    (Color32::from_rgb(222, 194, 96), "without a conversation"),
];

fn line_color(from: &Drawn, to: &Drawn, flow: Flow) -> (Color32, bool) {
    let silent = LINES[3].0;
    if from.entry {
        (LINES[0].0, false)
    } else if (flow.silent && !flow.conversation) || from.outputs[0].pin == Pin::Done {
        (silent, true)
    } else if from.group == Group::Quest || to.group == Group::Quest {
        (LINES[2].0, false)
    } else {
        (LINES[1].0, false)
    }
}

/// How the canvas lies in the window: a point of it is at
/// `origin + point * scale`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub scale: f32,
    pub origin: Vec2,
}

impl View {
    pub fn to_window(self, at: Pos2) -> Pos2 {
        (self.origin + at.to_vec2() * self.scale).to_pos2()
    }

    pub fn to_canvas(self, at: Pos2) -> Pos2 {
        ((at.to_vec2() - self.origin) / self.scale).to_pos2()
    }

    fn rect(self, rect: Rect) -> Rect {
        Rect::from_min_max(self.to_window(rect.min), self.to_window(rect.max))
    }
}

/// What to bring into the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Frame {
    /// When a story is opened: all of it, or as much as can still be read.
    Open,
    All,
    Chosen,
    /// Only moves the view, and only if it has to.
    Reveal,
}

/// How one story is looked at.
#[derive(Default)]
pub struct Look {
    /// None: all of it is shown when it is opened.
    pub view: Option<View>,
    pub chosen: BTreeSet<NodeId>,
    /// A chosen line, by the output it begins at.
    pub line: Option<(NodeId, Pin)>,
    pub frame: Option<Frame>,
    /// What was last brought into view, into which part of the window, and
    /// how often the story had changed then. It is done again when the window
    /// gets another size, until somebody moves the view or changes the story.
    framed: Option<(Frame, Rect, u64)>,
}

impl Look {
    pub fn choose(&mut self, ids: impl IntoIterator<Item = NodeId>) {
        self.chosen = ids.into_iter().collect();
        self.line = None;
    }

    pub fn only(&self) -> Option<NodeId> {
        let mut chosen = self.chosen.iter();
        chosen.next().copied().filter(|_| chosen.next().is_none())
    }

    /// Forgets what is no longer there.
    pub fn keep(&mut self, story: &StoryFile) {
        self.chosen.retain(|id| graph::node(story, *id).is_some());
        let line = self.line.take();
        self.line = line.filter(|(from, pin)| {
            let node = graph::node(story, *from);
            node.is_some_and(|node| graph::target(&node.kind, *pin).is_some())
        });
    }
}

/// What a try-out went through.
#[derive(Default)]
pub struct Lit {
    pub visited: HashSet<NodeId>,
    pub ways: HashSet<(NodeId, NodeId)>,
    pub current: Option<NodeId>,
}

enum Drag {
    View,
    /// The box that is held, and where all that move stood.
    Boxes {
        held: NodeId,
        from: Pos2,
        starts: Vec<(NodeId, [i32; 2])>,
    },
    /// A frame that chooses what is in it, and what was chosen before.
    Choice {
        from: Pos2,
        before: BTreeSet<NodeId>,
    },
    Line {
        from: (NodeId, Pin),
    },
}

/// The canvas, whichever story is on it.
pub struct Canvas {
    pub boxes: Boxes,
    drag: Option<Drag>,
    pub menu: Option<Menu>,
    /// Boxes are pulled onto the grid.
    pub snap: bool,
    /// Where the mouse is on the canvas.
    pub pointer: Option<Pos2>,
    /// The part of the window it is in.
    pub space: Rect,
}

impl Default for Canvas {
    fn default() -> Self {
        Self {
            boxes: Boxes::default(),
            drag: None,
            menu: None,
            snap: true,
            pointer: None,
            space: Rect::NOTHING,
        }
    }
}

/// What the canvas shows besides the story.
pub struct Around<'a> {
    pub words: Words<'a>,
    pub generation: u64,
    pub problems: &'a [Problem],
    pub lit: Option<&'a Lit>,
}

/// What the mouse is on.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Under {
    Output(NodeId, Pin),
    Box(NodeId),
    Line(NodeId, Pin),
    Nothing,
}

impl Canvas {
    /// `story` has to be the one in `around`: a copy of it, as it is changed
    /// while it is drawn. Returns what there is to say about it.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        history: &mut History,
        look: &mut Look,
        around: &Around,
    ) -> Option<String> {
        let space = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(space, Sense::click_and_drag());
        self.space = space;
        let painter = ui.painter().with_clip_rect(space);
        self.boxes
            .update(&painter, around.words, history.revision, around.generation);
        look.keep(&history.story);
        let mut note = None;
        let mut view = self.view(look, history);
        let before = view;

        // ------------------------------------------------------ the view ---
        if let Some(at) = response.hover_pos() {
            let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
            let factor = pinch * (scroll * 0.004).exp();
            if (factor - 1.0).abs() > 1e-4 {
                let scale = (view.scale * factor).clamp(0.1, 3.0);
                let at = at.to_vec2();
                view.origin = at - (at - view.origin) * (scale / view.scale);
                view.scale = scale;
            }
        }
        let space_held =
            ui.input(|i| i.key_down(Key::Space)) && !ui.ctx().egui_wants_keyboard_input();
        if response.dragged_by(PointerButton::Middle) {
            view.origin += response.drag_delta();
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        }

        // ----------------------------------------------------- the mouse ---
        let pointer = response.hover_pos().or(response.interact_pointer_pos());
        self.pointer = response.hover_pos().map(|at| view.to_canvas(at));
        let hovered = match response.hover_pos() {
            Some(at) if self.drag.is_none() => self.under(&history.story, view, at),
            _ => Under::Nothing,
        };
        let (shift, ctrl, alt) =
            ui.input(|i| (i.modifiers.shift, i.modifiers.command, i.modifiers.alt));

        if response.drag_started_by(PointerButton::Primary) {
            let from = ui.input(|i| i.pointer.press_origin()).or(pointer);
            let drag = from.map(|from| {
                let on = if space_held {
                    None
                } else {
                    Some(self.under(&history.story, view, from))
                };
                let at = view.to_canvas(from);
                match on {
                    Some(Under::Output(id, pin)) => Drag::Line { from: (id, pin) },
                    Some(Under::Box(id)) => {
                        if !look.chosen.contains(&id) {
                            if !(ctrl || shift) {
                                look.chosen.clear();
                            }
                            look.chosen.insert(id);
                            look.line = None;
                        }
                        let nodes = history.story.nodes.iter();
                        let moving = nodes.filter(|node| look.chosen.contains(&node.id));
                        Drag::Boxes {
                            held: id,
                            from: at,
                            starts: moving.map(|node| (node.id, node.at)).collect(),
                        }
                    }
                    Some(_) if shift || ctrl => Drag::Choice {
                        from: at,
                        before: if ctrl {
                            look.chosen.clone()
                        } else {
                            BTreeSet::new()
                        },
                    },
                    _ => Drag::View,
                }
            });
            self.drag = drag;
        }
        let mut dropped = None;
        if let (Some(drag), Some(now)) = (&self.drag, pointer) {
            let at = view.to_canvas(now);
            match drag {
                Drag::View => {
                    view.origin += response.drag_delta();
                    ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
                }
                Drag::Boxes { held, from, starts } => {
                    let by = move_by(*held, starts, at - *from, self.snap && !alt);
                    for (id, start) in starts {
                        if let Some(node) = graph::node_mut(&mut history.story, *id) {
                            node.at = [
                                start[0].saturating_add(by[0]),
                                start[1].saturating_add(by[1]),
                            ];
                        }
                    }
                }
                Drag::Choice { from, before } => {
                    let frame = Rect::from_two_pos(*from, at);
                    let boxes = history.story.nodes.iter().filter(|node| {
                        let drawn = self.boxes.get(node.id);
                        drawn.is_some_and(|drawn| drawn.rect(node.at).intersects(frame))
                    });
                    let inside = boxes.map(|node| node.id);
                    look.choose(inside.chain(before.iter().copied()));
                }
                Drag::Line { from } => {
                    if response.drag_stopped() {
                        dropped = Some((*from, now));
                    }
                }
            }
        }
        if response.drag_stopped() || !response.dragged() && !response.drag_started() {
            self.drag = None;
        }
        if let Some((from, now)) = dropped {
            note = self.drop_line(history, look, view, from, now);
        }

        if response.clicked() {
            match hovered {
                Under::Box(id) | Under::Output(id, _) if ctrl || shift => {
                    look.line = None;
                    if !look.chosen.remove(&id) {
                        look.chosen.insert(id);
                    }
                }
                Under::Output(id, pin) if alt => {
                    graph::disconnect(&mut history.story, id, pin);
                }
                Under::Box(id) | Under::Output(id, _) => look.choose([id]),
                Under::Line(id, pin) => {
                    look.choose([]);
                    look.line = Some((id, pin));
                }
                Under::Nothing if !(ctrl || shift) => look.choose([]),
                Under::Nothing => {}
            }
        }
        if let (true, Some(at)) = (response.secondary_clicked(), pointer) {
            let what = match self.under(&history.story, view, at) {
                Under::Output(id, pin) | Under::Line(id, pin) => {
                    let node = graph::node(&history.story, id);
                    let leads = node.and_then(|node| graph::target(&node.kind, pin));
                    if leads.is_some() {
                        look.choose([]);
                        look.line = Some((id, pin));
                        What::Line(id, pin)
                    } else {
                        look.choose([id]);
                        What::Boxes
                    }
                }
                Under::Box(id) => {
                    if !look.chosen.contains(&id) {
                        look.choose([id]);
                    }
                    What::Boxes
                }
                Under::Nothing => What::Add { from: None },
            };
            self.menu = Some(Menu::new(what, at, view.to_canvas(at)));
        }

        // ------------------------------------------------------- drawing ---
        look.view = Some(view);
        if view != before {
            look.framed = None;
        }
        self.draw(ui, &painter, history, look, around, view, hovered);
        if self.drag.is_none() && self.menu.is_none() {
            if let Under::Box(id) = hovered {
                self.hint(&response, &history.story, around, id);
            }
            match hovered {
                Under::Output(..) => ui.ctx().set_cursor_icon(CursorIcon::Crosshair),
                Under::Line(..) => ui.ctx().set_cursor_icon(CursorIcon::PointingHand),
                _ if space_held && response.hovered() => {
                    ui.ctx().set_cursor_icon(CursorIcon::Grab);
                }
                _ => {}
            }
        }
        note
    }

    /// The line from an output was let go somewhere.
    fn drop_line(
        &mut self,
        history: &mut History,
        look: &mut Look,
        view: View,
        from: (NodeId, Pin),
        now: Pos2,
    ) -> Option<String> {
        let at = view.to_canvas(now);
        let story = &mut history.story;
        let to = story.nodes.iter().rev().find(|node| {
            let drawn = self.boxes.get(node.id);
            drawn.is_some_and(|drawn| drawn.rect(node.at).expand(8.0).contains(at))
        });
        let Some(to) = to.map(|node| node.id) else {
            self.menu = Some(Menu::new(What::Add { from: Some(from) }, now, at));
            return None;
        };
        if to == from.0 {
            // Let go where it began, unless it was led to the input.
            let node = graph::node(story, to)?;
            let input = self.boxes.get(to)?.input(node.at)?;
            if view.to_window(input).distance(now) > 2.0 * REACH {
                return None;
            }
        }
        match graph::connect(story, from, to) {
            Ok(()) => {
                look.choose([]);
                look.line = Some(from);
                None
            }
            Err(Refused::Entry) => {
                Some("Nothing can lead to a box where something begins.".to_owned())
            }
            Err(Refused::Missing) => None,
        }
    }

    /// The view of this frame, with what was asked to be brought into it.
    fn view(&self, look: &mut Look, history: &History) -> View {
        let story = &history.story;
        let again = look
            .framed
            .filter(|(_, space, revision)| *space != self.space && *revision == history.revision);
        let frame = look.frame.take().or(again.map(|(frame, ..)| frame));
        let frame = frame.or(look.view.is_none().then_some(Frame::Open));
        let mut view = look.view.unwrap_or(View {
            scale: 1.0,
            origin: self.space.min.to_vec2() + vec2(60.0, 60.0),
        });
        let Some(frame) = frame else {
            return view;
        };
        look.framed = Some((frame, self.space, history.revision));
        let all = matches!(frame, Frame::All | Frame::Open);
        let wanted = |id: &NodeId| all || look.chosen.contains(id);
        let nodes = story.nodes.iter().filter(|node| wanted(&node.id));
        let rects =
            nodes.map(|node| Rect::from_min_size(corner(node.at), self.boxes.size(node.id)));
        let Some(bounds) = rects.reduce(Rect::union) else {
            return view;
        };
        if frame == Frame::Reveal {
            let shown = view.rect(bounds);
            if self.space.shrink(20.0).contains_rect(shown) && view.scale >= 0.55 {
                return view;
            }
            view.scale = view.scale.max(0.9);
        } else {
            let room = self.space.shrink(40.0).size().max(vec2(64.0, 64.0));
            let fit = (room.x / bounds.width()).min(room.y / bounds.height());
            let least = if frame == Frame::Open { 0.6 } else { 0.1 };
            view.scale = fit.clamp(least, 1.0);
        }
        view.origin = self.space.center().to_vec2() - bounds.center().to_vec2() * view.scale;
        if frame == Frame::Open {
            // The beginning, if there is no room for all of it.
            let shown = view.rect(bounds);
            let first = self.space.min + vec2(40.0, 40.0);
            view.origin += (first - shown.min).max(Vec2::ZERO);
        }
        view
    }

    fn under(&self, story: &StoryFile, view: View, at: Pos2) -> Under {
        let point = view.to_canvas(at);
        let reach = REACH / view.scale;
        for node in story.nodes.iter().rev() {
            let Some(drawn) = self.boxes.get(node.id) else {
                continue;
            };
            let rect = drawn.rect(node.at);
            if !rect.expand(reach).contains(point) {
                continue;
            }
            let pins = drawn.outputs.iter().map(|output| {
                let at = corner(node.at) + vec2(WIDTH, output.y);
                (output.pin, at.distance(point))
            });
            // Not half of the box when it is small on the monitor.
            let near = pins.filter(|(_, by)| *by <= reach.min(30.0));
            if let Some((pin, _)) = near.min_by(|a, b| a.1.total_cmp(&b.1)) {
                return Under::Output(node.id, pin);
            }
            if rect.contains(point) {
                return Under::Box(node.id);
            }
        }
        for node in story.nodes.iter().rev() {
            for (pin, to) in graph::outputs(&node.kind) {
                let Some([a, b, c, d]) = self.curve(story, node.id, pin, to) else {
                    continue;
                };
                let bounds = Rect::from_points(&[a, b, c, d]).expand(reach);
                if !bounds.contains(point) {
                    continue;
                }
                let curve =
                    CubicBezierShape::from_points_stroke([a, b, c, d], false, PAPER, Stroke::NONE);
                let mut last = a;
                for step in 1..=24_u8 {
                    let next = curve.sample(f32::from(step) / 24.0);
                    if distance_to(point, last, next) <= 6.0 / view.scale {
                        return Under::Line(node.id, pin);
                    }
                    last = next;
                }
            }
        }
        Under::Nothing
    }

    /// The four points of the curve of a line.
    fn curve(&self, story: &StoryFile, from: NodeId, pin: Pin, to: NodeId) -> Option<[Pos2; 4]> {
        let start = self.boxes.get(from)?;
        let end = self.boxes.get(to)?;
        let start = start.output(graph::node(story, from)?.at, pin)?;
        let end = end.input(graph::node(story, to)?.at)?;
        Some(bend(start, end))
    }

    #[expect(clippy::too_many_arguments, reason = "it is one drawing")]
    fn draw(
        &self,
        ui: &Ui,
        painter: &Painter,
        history: &History,
        look: &Look,
        around: &Around,
        view: View,
        hovered: Under,
    ) {
        let story = &history.story;
        painter.rect_filled(self.space, 0.0, PAPER);
        self.grid(painter, view);
        let visible = Rect::from_min_max(
            view.to_canvas(self.space.min),
            view.to_canvas(self.space.max),
        );
        let ats: HashMap<NodeId, [i32; 2]> = story.nodes.iter().map(|n| (n.id, n.at)).collect();
        let flows = graph::flows(story);

        for node in &story.nodes {
            for (pin, to) in graph::outputs(&node.kind) {
                let (Some(from), Some(end), Some(to_at)) =
                    (self.boxes.get(node.id), self.boxes.get(to), ats.get(&to))
                else {
                    continue;
                };
                let (Some(start), Some(stop)) = (from.output(node.at, pin), end.input(*to_at))
                else {
                    continue;
                };
                let points = bend(start, stop);
                if !Rect::from_points(&points).expand(10.0).intersects(visible) {
                    continue;
                }
                let flow = flows.get(&node.id).copied().unwrap_or_default();
                let (mut color, dashed) = line_color(from, end, flow);
                let mut width = 2.0;
                let at = Some((node.id, pin));
                let went = around.lit.is_some_and(|l| l.ways.contains(&(node.id, to)));
                if went {
                    (color, width) = (LIT, 4.0);
                }
                if look.line == at {
                    (color, width) = (CHOSEN, 3.5);
                } else if hovered == Under::Line(node.id, pin) {
                    width = 3.5;
                }
                curve(painter, points.map(|p| view.to_window(p)), color, width, {
                    dashed && !went
                });
            }
        }

        let ppp = ui.ctx().pixels_per_point();
        let mut marks: HashMap<NodeId, bool> = HashMap::new();
        for problem in around.problems {
            if let Some(id) = problem.node {
                *marks.entry(id).or_default() |= problem.is_error();
            }
        }
        for (drawn, node) in self.boxes.all.iter().zip(&story.nodes) {
            let rect = drawn.rect(node.at);
            if !rect.expand(12.0).intersects(visible) {
                continue;
            }
            let style = Style {
                chosen: look.chosen.contains(&drawn.id),
                hovered: hovered == Under::Box(drawn.id),
                problem: marks.get(&drawn.id).copied(),
                visited: around.lit.is_some_and(|l| l.visited.contains(&drawn.id)),
                current: around.lit.is_some_and(|l| l.current == Some(drawn.id)),
            };
            draw_box(painter, drawn, node.at, view, ppp, style);
            for output in &drawn.outputs {
                let at = view.to_window(corner(node.at) + vec2(WIDTH, output.y));
                let leads = graph::target(&node.kind, output.pin).is_some();
                let hot = hovered == Under::Output(drawn.id, output.pin);
                pin(painter, at, view.scale, leads, hot);
            }
            if let Some(at) = drawn.input(node.at) {
                pin(painter, view.to_window(at), view.scale, true, false);
            }
        }

        match (&self.drag, self.pointer) {
            (Some(Drag::Line { from }), Some(at)) => {
                let start = ats
                    .get(&from.0)
                    .and_then(|start| self.boxes.get(from.0)?.output(*start, from.1));
                if let Some(start) = start {
                    let points = bend(start, at).map(|p| view.to_window(p));
                    curve(painter, points, CHOSEN, 2.5, false);
                }
            }
            (Some(Drag::Choice { from, .. }), Some(at)) => {
                let frame = view.rect(Rect::from_two_pos(*from, at));
                painter.rect(
                    frame,
                    0.0,
                    CHOSEN.gamma_multiply(0.08),
                    Stroke::new(1.0, CHOSEN),
                    StrokeKind::Inside,
                );
            }
            _ => {}
        }
        // Where a new box will be, while its kind is being chosen.
        if let Some(Menu {
            what: What::Add { from: Some(from) },
            canvas,
            ..
        }) = &self.menu
        {
            let start = ats
                .get(&from.0)
                .and_then(|start| self.boxes.get(from.0)?.output(*start, from.1));
            if let Some(start) = start {
                let points = bend(start, *canvas).map(|p| view.to_window(p));
                curve(painter, points, CHOSEN, 2.5, true);
            }
        }
        self.legend(painter);
        if story.nodes.is_empty() {
            painter.text(
                self.space.center(),
                Align2::CENTER_CENTER,
                "This story is empty.\nRight click here to add its first box, for example \"Spoken to\".",
                FontId::proportional(15.0),
                Color32::from_gray(170),
            );
        }
    }

    fn grid(&self, painter: &Painter, view: View) {
        #[expect(clippy::cast_precision_loss, reason = "it is small")]
        let fine = GRID as f32 * view.scale;
        for (step, shade) in [(fine, 29), (fine * 6.0, 36)] {
            if step < 11.0 {
                continue;
            }
            let line = Stroke::new(1.0, Color32::from_gray(shade));
            let mut x = self.space.left() + (view.origin.x - self.space.left()).rem_euclid(step);
            while x < self.space.right() {
                painter.vline(x, self.space.y_range(), line);
                x += step;
            }
            let mut y = self.space.top() + (view.origin.y - self.space.top()).rem_euclid(step);
            while y < self.space.bottom() {
                painter.hline(self.space.x_range(), y, line);
                y += step;
            }
        }
    }

    /// What the colours of the lines mean, in the corner.
    fn legend(&self, painter: &Painter) {
        let strip = Rect::from_min_max(
            self.space.left_bottom() - vec2(0.0, 28.0),
            self.space.right_bottom(),
        );
        painter.rect_filled(strip, 0.0, PAPER.gamma_multiply(0.92));
        let mut at = self.space.left_bottom() + vec2(14.0, -14.0);
        for (i, (color, what)) in LINES.iter().enumerate() {
            let end = at + vec2(22.0, 0.0);
            if i == 3 {
                painter.extend(Shape::dashed_line(
                    &[at, end],
                    Stroke::new(2.5, *color),
                    6.0,
                    4.0,
                ));
            } else {
                painter.line_segment([at, end], Stroke::new(2.5, *color));
            }
            let words = painter.text(
                end + vec2(6.0, 0.0),
                Align2::LEFT_CENTER,
                *what,
                FontId::proportional(12.0),
                Color32::from_gray(165),
            );
            at.x = words.right() + 18.0;
        }
    }

    /// All words of a box and its problems, while the mouse is on it.
    fn hint(&self, response: &egui::Response, story: &StoryFile, around: &Around, id: NodeId) {
        let Some(node) = graph::node(story, id) else {
            return;
        };
        let content = around.words.content(&node.kind);
        let problems = around.problems.iter().filter(|p| p.node == Some(id));
        let problems: Vec<&Problem> = problems.collect();
        response.clone().on_hover_ui_at_pointer(|ui| {
            ui.set_max_width(380.0);
            ui.strong(format!("{}  (box {id})", content.title));
            for (tone, text) in &content.rows {
                match tone {
                    Tone::Condition => ui.weak(text),
                    _ => ui.label(text),
                };
            }
            for (_, name) in content.pins.iter().filter(|(_, name)| !name.is_empty()) {
                ui.label(format!("- {name}"));
            }
            for problem in problems {
                let color = if problem.is_error() { PROBLEM } else { WARNING };
                ui.colored_label(color, words::problem(problem));
            }
        });
    }
}

/// How far all boxes move, so that the one that is held stands on the grid.
fn move_by(held: NodeId, starts: &[(NodeId, [i32; 2])], by: Vec2, snap: bool) -> [i32; 2] {
    #[expect(clippy::cast_possible_truncation, reason = "a cast stops at the ends")]
    let by = [by.x.round() as i32, by.y.round() as i32];
    let start = starts.iter().find(|(id, _)| *id == held);
    let (true, Some((_, start))) = (snap, start) else {
        return by;
    };
    let to = [
        start[0].saturating_add(by[0]),
        start[1].saturating_add(by[1]),
    ];
    if by == [0, 0] {
        return by;
    }
    let to = graph::on_grid(to);
    [to[0] - start[0], to[1] - start[1]]
}

fn distance_to(point: Pos2, a: Pos2, b: Pos2) -> f32 {
    let (way, to) = (b - a, point - a);
    let along = to.dot(way) / way.length_sq().max(1e-6);
    (to - way * along.clamp(0.0, 1.0)).length()
}

fn bend(from: Pos2, to: Pos2) -> [Pos2; 4] {
    let by = to - from;
    if by.x >= 0.0 {
        let pull = vec2((by.x * 0.5).clamp(18.0, 140.0), 0.0);
        return [from, from + pull, to - pull, to];
    }
    // Back to the left: around below both boxes, not hidden behind them.
    let pull = (by.x.abs() * 0.4 + 40.0).min(220.0);
    let drop = (by.y.abs() * 0.5 + 100.0) / 0.75;
    [from, from + vec2(pull, drop), to + vec2(-pull, drop), to]
}

fn curve(painter: &Painter, points: [Pos2; 4], color: Color32, width: f32, dashed: bool) {
    let stroke = Stroke::new(width, color);
    let shape = CubicBezierShape::from_points_stroke(points, false, Color32::TRANSPARENT, stroke);
    if dashed {
        let path: Vec<Pos2> = (0..=32_u8)
            .map(|step| shape.sample(f32::from(step) / 32.0))
            .collect();
        painter.extend(Shape::dashed_line(&path, stroke, 7.0, 5.0));
    } else {
        painter.add(shape);
    }
}

fn pin(painter: &Painter, at: Pos2, scale: f32, full: bool, hot: bool) {
    let size = (5.0 * scale).clamp(2.0, 9.0) * if hot { 1.6 } else { 1.0 };
    let color = if hot { CHOSEN } else { Color32::from_gray(205) };
    let fill = if full || hot { color } else { PAPER };
    painter.circle(at, size, fill, Stroke::new(1.5, color));
}

struct Style {
    chosen: bool,
    hovered: bool,
    /// Some(true): an error.
    problem: Option<bool>,
    visited: bool,
    current: bool,
}

fn draw_box(painter: &Painter, drawn: &Drawn, at: [i32; 2], view: View, ppp: f32, style: Style) {
    let rect = view.rect(drawn.rect(at));
    let scale = view.scale;
    let round = (6.0 * scale).clamp(1.0, 12.0);
    if style.current || style.visited {
        let width = if style.current { 9.0 } else { 5.0 };
        let glow = LIT.gamma_multiply(if style.current { 0.55 } else { 0.3 });
        painter.rect_stroke(rect, round, Stroke::new(width, glow), StrokeKind::Outside);
    }
    let fill = if style.current {
        Color32::from_rgb(66, 58, 36)
    } else {
        Color32::from_gray(40)
    };
    painter.rect_filled(rect, round, fill);
    let head = rect.with_max_y(rect.top() + HEAD * scale);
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
    painter.rect_filled(head, corners, color(drawn.group));
    let edge = match (style.chosen, style.problem) {
        (true, _) => Stroke::new(2.5, CHOSEN),
        (_, Some(true)) => Stroke::new(2.5, PROBLEM),
        (_, Some(false)) => Stroke::new(1.5, WARNING),
        _ if style.hovered => Stroke::new(1.5, Color32::from_gray(190)),
        _ => Stroke::new(1.0, Color32::from_gray(78)),
    };
    painter.rect_stroke(rect, round, edge, StrokeKind::Outside);

    // Sizes in steps, so that zooming does not fill the memory with letters
    // of every size; rounded down, so that the words stay in the box.
    let font = |size: f32| {
        let size = (size * scale * 4.0).floor() / 4.0;
        (size * ppp >= 5.0).then(|| FontId::proportional(size))
    };
    let point = |x: f32, y: f32| view.to_window(corner(at) + vec2(x, y));
    if let Some(font) = font(TITLE_SIZE) {
        painter.text(
            point(PAD, HEAD * 0.5),
            Align2::LEFT_CENTER,
            &drawn.title,
            font,
            Color32::WHITE,
        );
    }
    if let Some(font) = font(TITLE_SIZE - 3.0) {
        painter.text(
            point(WIDTH - PAD - 4.0, HEAD * 0.5),
            Align2::RIGHT_CENTER,
            drawn.id,
            font,
            Color32::from_white_alpha(120),
        );
    }
    if let Some(font) = font(TEXT_SIZE) {
        for row in drawn.rows.iter().chain(&drawn.names) {
            let color = match row.tone {
                Tone::Name => Color32::from_rgb(255, 226, 150),
                Tone::Text => Color32::from_gray(225),
                Tone::Empty => Color32::from_rgb(240, 150, 130),
                Tone::Condition => Color32::from_rgb(150, 205, 210),
            };
            painter.text(
                point(PAD, row.y),
                Align2::LEFT_CENTER,
                &row.text,
                font.clone(),
                color,
            );
        }
    }
    if let Some(error) = style.problem {
        let color = if error { PROBLEM } else { WARNING };
        let size = (9.0 * scale).clamp(5.0, 16.0);
        let at = rect.right_top() + vec2(-2.0, 0.0);
        painter.circle_filled(at, size, color);
        painter.text(
            at,
            Align2::CENTER_CENTER,
            "!",
            FontId::proportional(size * 1.5),
            Color32::BLACK,
        );
    }
}

/// Where a copy of boxes goes: so that the middle of them is at `to`.
pub fn paste_by(clip: Rect, to: Pos2) -> [i32; 2] {
    let by = to - clip.center();
    #[expect(clippy::cast_possible_truncation, reason = "a cast stops at the ends")]
    let by = [by.x.round() as i32, by.y.round() as i32];
    graph::on_grid(by)
}

/// The place on the grid for a box with its corner at `at`.
pub fn place(at: Pos2, input: bool) -> [i32; 2] {
    // A line ends in the middle of the title.
    let at = if input {
        at - vec2(0.0, HEAD * 0.5)
    } else {
        at
    };
    #[expect(clippy::cast_possible_truncation, reason = "a cast stops at the ends")]
    let at = [at.x.round() as i32, at.y.round() as i32];
    graph::on_grid(at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_held_box_lands_on_the_grid_and_the_others_keep_their_distance() {
        let starts = [(NodeId(1), [0, 0]), (NodeId(2), [7, 3])];
        assert_eq!(
            move_by(NodeId(1), &starts, vec2(33.0, -11.0), true),
            [40, -20]
        );
        assert_eq!(
            move_by(NodeId(2), &starts, vec2(33.0, -11.0), true),
            [33, -3]
        );
        assert_eq!(
            move_by(NodeId(2), &starts, vec2(33.0, -11.0), false),
            [33, -11]
        );
        assert_eq!(move_by(NodeId(2), &starts, vec2(0.0, 0.0), true), [0, 0]);
    }
}
