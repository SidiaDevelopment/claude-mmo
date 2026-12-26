//! The boxes of a story and the lines between them: to look at, and to work
//! on with the mouse.

use std::collections::{BTreeSet, HashMap, HashSet};

use engine::egui::{
    self, epaint::CubicBezierShape, pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, FontId,
    Key, Painter, PointerButton, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, Vec2,
};
use story::file::StoryFile;
use story::{NodeId, Problem};

use super::boxes::{self, corner, Boxes, Drawn, HEAD, PAD, WIDTH};
use super::graph::{self, End, Flow, Group, Pin, Slot, Wire, GRID};
use super::history::History;
use super::layout;
use super::menu::{Menu, What};
use super::plan::{self, Part, Plan};
use super::words::{self, Tone, Words};
use crate::workspace::CHOSEN;

/// Below this scale the titles of lanes are written onto their frames, as they
/// would hide boxes.
const SMALL: f32 = 0.5;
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
        Group::Conditions => (104, 66, 156),
        Group::Remembering => (104, 98, 34),
        Group::Items => (138, 84, 36),
        Group::Quest => (136, 48, 66),
    };
    Color32::from_rgb(r, g, b)
}

/// The colours of the lines, and what they mean.
const LINES: [(Color32, &str); 4] = [
    (Color32::from_rgb(112, 206, 128), "begins"),
    (Color32::from_rgb(122, 170, 236), "conversation"),
    (Color32::from_rgb(236, 116, 142), "quest"),
    (Color32::from_rgb(222, 194, 96), "without a conversation"),
];

/// The lines of conditions.
const LOGIC: Color32 = Color32::from_rgb(190, 146, 255);
const YES: Color32 = Color32::from_rgb(96, 214, 120);
const NO: Color32 = Color32::from_rgb(238, 98, 92);

fn line_color(from: &Drawn, to: &Drawn, flow: Flow) -> (Color32, bool) {
    let silent = LINES[3].0;
    if from.entry {
        (LINES[0].0, false)
    } else if (flow.silent && !flow.conversation)
        || from
            .outputs
            .first()
            .is_some_and(|(pin, _)| *pin == Pin::Done)
    {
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

    fn path(self, points: &[Pos2]) -> Vec<Pos2> {
        points.iter().map(|at| self.to_window(*at)).collect()
    }

    pub fn rect(self, rect: Rect) -> Rect {
        Rect::from_min_max(self.to_window(rect.min), self.to_window(rect.max))
    }

    /// Nearer or farther, while the point at `at` in the window stays there.
    pub fn zoomed(self, factor: f32, at: Pos2) -> Self {
        if (factor - 1.0).abs() <= 1e-4 {
            return self;
        }
        let scale = (self.scale * factor).clamp(0.1, 3.0);
        let at = at.to_vec2();
        let origin = at - (at - self.origin) * (scale / self.scale);
        Self { scale, origin }
    }
}

/// What to bring into the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Frame {
    /// When a story is opened: all of it, or as much as can still be read.
    Open,
    All,
    Chosen,
    /// Only moves the view, and only if it has to.
    Reveal,
    /// This part of the canvas.
    Part(Rect),
}

/// How one story is looked at.
#[derive(Default)]
pub struct Look {
    /// None: all of it is shown when it is opened.
    pub view: Option<View>,
    pub chosen: BTreeSet<NodeId>,
    pub line: Option<Wire>,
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
        self.line = self.line.filter(|line| graph::has_wire(story, *line));
    }
}

/// What a try-out went through.
#[derive(Default)]
pub struct Lit {
    pub visited: HashSet<NodeId>,
    pub ways: HashSet<(NodeId, NodeId)>,
    pub current: Option<NodeId>,
    /// What each logic box says for the pretended character.
    pub answers: HashMap<NodeId, bool>,
    /// The entries that are not offered now, and why.
    pub closed: HashMap<NodeId, String>,
}

enum Drag {
    View,
    /// The box that is held, and where all that move stood.
    Boxes {
        held: NodeId,
        from: Pos2,
        starts: Vec<(NodeId, [i32; 2])>,
        /// Those that begin something: they can go into another lane.
        entries: Vec<NodeId>,
        /// The lanes stay as they are meanwhile.
        lanes: Vec<Rect>,
    },
    /// A frame that chooses what is in it, and what was chosen before.
    Choice {
        from: Pos2,
        before: BTreeSet<NodeId>,
    },
    Line {
        from: End,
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
    plan: Plan,
    /// The frames of the lanes of the plan.
    lanes: Vec<Rect>,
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
            plan: Plan::default(),
            lanes: Vec::new(),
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
    Slot(NodeId, Slot),
    /// Where a logic box says yes or no.
    Gives(NodeId),
    Box(NodeId),
    Line(Wire),
    Nothing,
}

impl Under {
    /// The box that it is or belongs to.
    fn id(self) -> Option<NodeId> {
        match self {
            Self::Output(id, _) | Self::Slot(id, _) | Self::Gives(id) | Self::Box(id) => Some(id),
            Self::Line(_) | Self::Nothing => None,
        }
    }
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
        let words = around.words;
        if self.boxes.update(&painter, words, around.generation) {
            self.plan = Plan::of(words.story, &words.facts.titles);
        }
        look.keep(&history.story);
        self.lanes = match &self.drag {
            Some(Drag::Boxes { lanes, .. }) => lanes.clone(),
            _ => plan::frames(&self.plan, &history.story, |id| self.boxes.size(id)),
        };
        let mut note = None;
        let mut view = self.view(look, history);
        let before = view;

        // ------------------------------------------------------ the view ---
        if let Some(at) = response.hover_pos() {
            let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
            view = view.zoomed(pinch * (scroll * 0.004).exp(), at);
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
                    Some(Under::Output(id, pin)) => Drag::Line {
                        from: End::Flow(id, pin),
                    },
                    Some(Under::Slot(id, slot)) => Drag::Line {
                        from: End::Slot(id, slot),
                    },
                    Some(Under::Gives(id)) => Drag::Line {
                        from: End::Gives(id),
                    },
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
                        let entries = moving.clone().filter(|node| node.kind.is_entry());
                        Drag::Boxes {
                            held: id,
                            from: at,
                            starts: moving.map(|node| (node.id, node.at)).collect(),
                            entries: entries.map(|node| node.id).collect(),
                            lanes: self.lanes.clone(),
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
        let mut into = None;
        if let (Some(drag), Some(now)) = (&self.drag, pointer) {
            let at = view.to_canvas(now);
            match drag {
                Drag::View => {
                    view.origin += response.drag_delta();
                    ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
                }
                Drag::Boxes {
                    held,
                    from,
                    starts,
                    entries,
                    ..
                } => {
                    let by = move_by(*held, starts, at - *from, self.snap && !alt);
                    for (id, start) in starts {
                        if let Some(node) = graph::node_mut(&mut history.story, *id) {
                            node.at = [
                                start[0].saturating_add(by[0]),
                                start[1].saturating_add(by[1]),
                            ];
                        }
                    }
                    into = self.other_lane(&history.story, entries, at);
                    if let (Some(part), true) = (into, response.drag_stopped()) {
                        // Where they were: what comes after them goes along.
                        for (id, start) in starts {
                            if let Some(node) = graph::node_mut(&mut history.story, *id) {
                                node.at = *start;
                            }
                        }
                        let boxes = &self.boxes;
                        let size = |id| boxes.size(id);
                        layout::move_into(&mut history.story, &self.plan, entries, part, size);
                        look.frame = Some(Frame::Reveal);
                        note = self.plan.lane(part).map(|lane| {
                            format!("Moved into \"{}\". Ctrl+Z takes it back.", lane.title)
                        });
                        into = None;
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
                Under::Output(id, pin) if alt => {
                    graph::disconnect(&mut history.story, Wire::Flow(id, pin));
                }
                Under::Slot(id, slot) if alt => {
                    graph::disconnect(&mut history.story, Wire::Logic(id, slot));
                }
                Under::Line(line) => {
                    look.choose([]);
                    look.line = Some(line);
                }
                Under::Slot(id, slot)
                    if graph::has_wire(&history.story, Wire::Logic(id, slot))
                        && !(ctrl || shift) =>
                {
                    look.choose([]);
                    look.line = Some(Wire::Logic(id, slot));
                }
                on => match on.id() {
                    Some(id) if ctrl || shift => {
                        look.line = None;
                        if !look.chosen.remove(&id) {
                            look.chosen.insert(id);
                        }
                    }
                    Some(id) => look.choose([id]),
                    None if !(ctrl || shift) => look.choose([]),
                    None => {}
                },
            }
        }
        if let (true, Some(at)) = (response.secondary_clicked(), pointer) {
            let on = self.under(&history.story, view, at);
            let line = match on {
                Under::Output(id, pin) => Some(Wire::Flow(id, pin)),
                Under::Slot(id, slot) => Some(Wire::Logic(id, slot)),
                Under::Line(line) => Some(line),
                _ => None,
            };
            let line = line.filter(|line| graph::has_wire(&history.story, *line));
            let what = match (line, on.id()) {
                (Some(line), _) => {
                    look.choose([]);
                    look.line = Some(line);
                    What::Line(line)
                }
                (None, Some(id)) => {
                    if !look.chosen.contains(&id) {
                        look.choose([id]);
                    }
                    What::Boxes
                }
                (None, None) => What::Add { from: None },
            };
            self.menu = Some(Menu::new(what, at, view.to_canvas(at)));
        }

        // ------------------------------------------------------- drawing ---
        look.view = Some(view);
        if view != before {
            look.framed = None;
        }
        let scene = Scene {
            story: &history.story,
            look,
            around,
            view,
            hovered,
            into,
        };
        self.draw(ui, &painter, &scene);
        if self.drag.is_none() && self.menu.is_none() {
            self.hint(&response, &history.story, around, hovered);
            match hovered {
                Under::Output(..) | Under::Slot(..) | Under::Gives(_) => {
                    ui.ctx().set_cursor_icon(CursorIcon::Crosshair)
                }
                Under::Line(..) => ui.ctx().set_cursor_icon(CursorIcon::PointingHand),
                _ if space_held && response.hovered() => {
                    ui.ctx().set_cursor_icon(CursorIcon::Grab);
                }
                _ => {}
            }
        }
        note
    }

    /// The lane at a point of the canvas, if entries that are dropped there
    /// would belong to another part of the quest than now.
    fn other_lane(&self, story: &StoryFile, entries: &[NodeId], at: Pos2) -> Option<Part> {
        let part = self.lane_at(at)?;
        part.during()?;
        let mut parts = entries.iter().filter_map(|id| {
            let during = graph::during(&graph::node(story, *id)?.kind)?;
            Some(Part::of(during, story))
        });
        parts.any(|of| of != part).then_some(part)
    }

    pub fn lane_at(&self, at: Pos2) -> Option<Part> {
        if !self.plan.quest {
            return None;
        }
        let mut lanes = self.plan.lanes.iter().zip(&self.lanes);
        let lane = lanes.find(|(_, frame)| frame.contains(at));
        lane.map(|(lane, _)| lane.part)
    }

    /// A line was let go somewhere.
    fn drop_line(
        &mut self,
        history: &mut History,
        look: &mut Look,
        view: View,
        from: End,
        now: Pos2,
    ) -> Option<String> {
        let at = view.to_canvas(now);
        let story = &mut history.story;
        let to = story.nodes.iter().rev().find(|node| {
            let drawn = self.boxes.get(node.id);
            drawn.is_some_and(|drawn| drawn.rect(node.at).expand(12.0).contains(at))
        });
        let Some(to) = to.map(|node| node.id) else {
            self.menu = Some(Menu::new(What::Add { from: Some(from) }, now, at));
            return None;
        };
        let node = graph::node(story, to)?;
        let line = match from {
            End::Flow(id, pin) => {
                if to == id {
                    // Let go where it began, unless it was led to the input.
                    let input = self.boxes.get(to)?.input(node.at)?;
                    if view.to_window(input).distance(now) > 2.0 * REACH {
                        return None;
                    }
                }
                graph::connect(story, (id, pin), to).map(|()| Wire::Flow(id, pin))
            }
            End::Slot(id, _) | End::Gives(id) if id == to => return None,
            End::Slot(id, slot) => {
                return self.attach(story, look, (id, slot), to, (now, at));
            }
            End::Gives(logic) => {
                // The pin that is nearest: of the answers of a choice, or the
                // free one.
                let drawn = self.boxes.get(to)?;
                let slots = drawn.slots.iter().filter(|(slot, _)| match slot {
                    Slot::Input(_) => graph::asked(&node.kind, *slot).is_none(),
                    _ => true,
                });
                let by = |at: Vec2| (corner(node.at) + at).distance(view.to_canvas(now));
                let slot = slots.min_by(|a, b| by(a.1).total_cmp(&by(b.1)));
                // A "not" that has something already.
                let slot = slot.or(drawn.slots.first()).map(|(slot, _)| *slot);
                let Some(slot) = slot else {
                    return Some(if node.kind.is_value() {
                        "A check asks nothing else. Join two of them with an \"and\" or an \"or\"."
                            .to_owned()
                    } else {
                        "This box has no condition. A \"Condition\" box before it can ask one."
                            .to_owned()
                    });
                };
                return self.attach(story, look, (to, slot), logic, (now, at));
            }
        };
        match line {
            Ok(line) => {
                look.choose([]);
                look.line = Some(line);
                None
            }
            Err(refused) => Some(refused.words().to_owned()),
        }
    }

    /// Attaches a logic box to a condition pin, or asks what is to become of
    /// the one that is there. `at`: in the window and on the canvas.
    fn attach(
        &mut self,
        story: &mut StoryFile,
        look: &mut Look,
        pin: (NodeId, Slot),
        logic: NodeId,
        at: (Pos2, Pos2),
    ) -> Option<String> {
        let now = graph::node(story, pin.0).and_then(|node| graph::asked(&node.kind, pin.1));
        if now == Some(logic) {
            return None;
        }
        if graph::is_taken(story, pin) && graph::node(story, logic)?.kind.is_value() {
            self.menu = Some(Menu::new(What::Join { pin, logic }, at.0, at.1));
            return None;
        }
        match graph::attach(story, pin, logic) {
            Ok(()) => {
                look.choose([]);
                // An "and" always takes it at its last pin.
                let node = graph::node(story, pin.0)?;
                let mut lines = graph::attached(&node.kind);
                let slot = lines.find(|(_, id)| *id == logic).map(|(slot, _)| slot);
                look.line = slot.map(|slot| Wire::Logic(pin.0, slot));
                None
            }
            Err(refused) => Some(refused.words().to_owned()),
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
        let lanes = self.lanes.iter().copied().filter(|_| all);
        let part = match frame {
            Frame::Part(part) => Some(part),
            _ => rects.chain(lanes).reduce(Rect::union),
        };
        let Some(bounds) = part else {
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
            let most = if matches!(frame, Frame::Part(_)) {
                3.0
            } else {
                1.0
            };
            view.scale = fit.clamp(least, most);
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
            if !rect.expand(reach + boxes::PIN_OUT).contains(point) {
                continue;
            }
            let place = corner(node.at);
            let outputs = drawn.outputs.iter();
            let outputs = outputs.map(|(pin, at)| (Under::Output(node.id, *pin), place + *at));
            let slots = drawn.slots.iter();
            let slots = slots.map(|(slot, at)| (Under::Slot(node.id, *slot), place + *at));
            let gives = drawn.gives(node.at).map(|at| (Under::Gives(node.id), at));
            let pins = outputs.chain(slots).chain(gives);
            let pins = pins.map(|(pin, at)| (pin, at.distance(point)));
            // Not half of the box when it is small on the monitor.
            let near = pins.filter(|(_, by)| *by <= reach.min(16.0));
            if let Some((pin, _)) = near.min_by(|a, b| a.1.total_cmp(&b.1)) {
                return pin;
            }
            if rect.contains(point) {
                return Under::Box(node.id);
            }
        }
        let near = |points: Vec<Pos2>| {
            Rect::from_points(&points).expand(reach).contains(point)
                && points
                    .windows(2)
                    .any(|part| distance_to(point, part[0], part[1]) <= 6.0 / view.scale)
        };
        for node in story.nodes.iter().rev() {
            for (slot, logic) in graph::attached(&node.kind) {
                if self
                    .logic_curve(story, node.id, slot, logic)
                    .is_some_and(near)
                {
                    return Under::Line(Wire::Logic(node.id, slot));
                }
            }
        }
        for node in story.nodes.iter().rev() {
            for (pin, to) in graph::outputs(&node.kind) {
                if self.curve(story, node.id, pin, to).is_some_and(near) {
                    return Under::Line(Wire::Flow(node.id, pin));
                }
            }
        }
        Under::Nothing
    }

    /// The way of a line.
    fn curve(&self, story: &StoryFile, from: NodeId, pin: Pin, to: NodeId) -> Option<Vec<Pos2>> {
        let from_at = graph::node(story, from)?.at;
        let to_at = graph::node(story, to)?.at;
        self.way(
            (self.boxes.get(from)?, from_at),
            pin,
            (self.boxes.get(to)?, to_at),
        )
    }

    /// The way of a line, on which it hides behind as few boxes as possible.
    fn way(
        &self,
        (from, from_at): (&Drawn, [i32; 2]),
        pin: Pin,
        (to, to_at): (&Drawn, [i32; 2]),
    ) -> Option<Vec<Pos2>> {
        let (start, stop) = (from.output(from_at, pin)?, to.input(to_at)?);
        let (source, target) = (from.rect(from_at), to.rect(to_at));
        if pin == Pin::Done {
            if stop.y > start.y && stop.x > start.x {
                return Some(rounded(&[start, pos2(start.x, stop.y), stop]));
            }
            return Some(curved(lead(pin, start, stop)));
        }
        let in_row = |id: NodeId| self.plan.row.contains(&id);
        if in_row(to.id) && !in_row(from.id) {
            // Up out of the lane, and above it to the row of the stages.
            let lane = self.lanes.iter().find(|lane| lane.contains(start));
            if let Some(lane) = lane.filter(|lane| lane.top() > target.bottom()) {
                let (above, to) = (lane.top() - 20.0, stop.x - 30.0);
                if (4.0..=30.0).contains(&(to - start.x)) {
                    let up = [pos2(to, start.y), pos2(to, stop.y)];
                    return Some(rounded(&[start, up[0], up[1], stop]));
                }
                let out = start.x + 14.0;
                return Some(rounded(&[
                    start,
                    pos2(out, start.y),
                    pos2(out, above),
                    pos2(to, above),
                    pos2(to, stop.y),
                    stop,
                ]));
            }
        }
        let steep = (stop.y - start.y).abs() > 70.0;
        if steep && stop.x > start.x + 24.0 {
            // Up or down in the gap beside the box, not behind what is above
            // the next one.
            let x = start.x + 16.0;
            return Some(rounded(&[start, pos2(x, start.y), pos2(x, stop.y), stop]));
        }
        if stop.x >= start.x {
            return Some(curved(bend(start, stop)));
        }
        // Back to the left: between the rows, or below both boxes.
        let (out, across) = if target.top() > source.bottom() + 20.0 {
            (26.0, target.top() - 18.0)
        } else if target.bottom() + 20.0 < source.top() {
            (14.0, target.bottom() + 18.0)
        } else {
            (14.0, source.bottom().max(target.bottom()) + 18.0)
        };
        // Beside the pins of answers.
        let answers = to
            .slots
            .iter()
            .any(|(slot, _)| matches!(slot, Slot::Answer(_)));
        let into = if answers && across > stop.y {
            50.0
        } else {
            20.0
        };
        Some(rounded(&[
            start,
            pos2(start.x + out, start.y),
            pos2(start.x + out, across),
            pos2(stop.x - into, across),
            pos2(stop.x - into, stop.y),
            stop,
        ]))
    }

    /// The same for a line from a logic box to a condition pin.
    fn logic_curve(
        &self,
        story: &StoryFile,
        to: NodeId,
        slot: Slot,
        logic: NodeId,
    ) -> Option<Vec<Pos2>> {
        let start = self.boxes.get(logic)?;
        let end = self.boxes.get(to)?;
        let start = start.gives(graph::node(story, logic)?.at)?;
        let at = graph::node(story, to)?.at;
        Some(logic_way(start, (end, at), slot, end.slot(at, slot)?))
    }

    fn draw(&self, ui: &Ui, painter: &Painter, scene: &Scene) {
        let &Scene {
            story,
            look,
            around,
            view,
            hovered,
            ..
        } = scene;
        painter.rect_filled(self.space, 0.0, PAPER);
        self.grid(painter, view);
        self.draw_lanes(painter, scene);
        let visible = Rect::from_min_max(
            view.to_canvas(self.space.min),
            view.to_canvas(self.space.max),
        );
        let ats: HashMap<NodeId, [i32; 2]> = story.nodes.iter().map(|n| (n.id, n.at)).collect();
        self.draw_quest_line(painter, view, &ats);
        let flows = graph::flows(story);

        for node in &story.nodes {
            for (pin, to) in graph::outputs(&node.kind) {
                let (Some(from), Some(end), Some(to_at)) =
                    (self.boxes.get(node.id), self.boxes.get(to), ats.get(&to))
                else {
                    continue;
                };
                let Some(points) = self.way((from, node.at), pin, (end, *to_at)) else {
                    continue;
                };
                if !Rect::from_points(&points).expand(10.0).intersects(visible) {
                    continue;
                }
                let flow = flows.get(&node.id).copied().unwrap_or_default();
                let (mut color, dashed) = line_color(from, end, flow);
                let mut width = 2.0;
                let line = Wire::Flow(node.id, pin);
                let went = around.lit.is_some_and(|l| l.ways.contains(&(node.id, to)));
                if went {
                    (color, width) = (LIT, 4.0);
                }
                if look.line == Some(line) {
                    (color, width) = (CHOSEN, 3.5);
                } else if hovered == Under::Line(line) {
                    width = 3.5;
                }
                curve(painter, view.path(&points), color, width, dashed && !went);
            }
        }
        let tree = self.lit_tree(story, look, hovered);
        for node in &story.nodes {
            for (slot, logic) in graph::attached(&node.kind) {
                let (Some(from), Some(to), Some(at)) = (
                    self.boxes.get(logic),
                    self.boxes.get(node.id),
                    ats.get(&logic),
                ) else {
                    continue;
                };
                let (Some(start), Some(end)) = (from.gives(*at), to.slot(node.at, slot)) else {
                    continue;
                };
                let points = logic_way(start, (to, node.at), slot, end);
                if !Rect::from_points(&points).expand(10.0).intersects(visible) {
                    continue;
                }
                let line = Wire::Logic(node.id, slot);
                let answer = around.lit.and_then(|lit| lit.answers.get(&logic));
                let mut color = answer.map_or(LOGIC, |yes| if *yes { YES } else { NO });
                let mut width = 1.6;
                let whole = tree.pin == Some((node.id, slot)) || tree.boxes.contains(&node.id);
                if whole && tree.boxes.contains(&logic) {
                    width = 3.0;
                    color = color.lerp_to_gamma(Color32::WHITE, 0.35);
                }
                if look.line == Some(line) {
                    (color, width) = (CHOSEN, 3.0);
                }
                dotted(painter, &view.path(&points), color, width);
            }
        }

        if view.scale >= SMALL {
            self.draw_lane_titles(painter, scene);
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
            if !rect.expand(60.0).intersects(visible) {
                continue;
            }
            let style = Style {
                chosen: look.chosen.contains(&drawn.id),
                hovered: hovered == Under::Box(drawn.id),
                problem: marks.get(&drawn.id).copied(),
                visited: around.lit.is_some_and(|l| l.visited.contains(&drawn.id)),
                current: around.lit.is_some_and(|l| l.current == Some(drawn.id)),
                in_tree: tree.boxes.contains(&drawn.id),
                answer: around.lit.and_then(|l| l.answers.get(&drawn.id)).copied(),
            };
            let closed = around.lit.is_some_and(|l| l.closed.contains_key(&drawn.id));
            // Those that are not offered now step back.
            let mut painter = painter.clone();
            if closed && !style.chosen {
                painter.set_opacity(0.4);
            }
            let painter = &painter;
            if drawn.shape == boxes::Shape::Logic {
                draw_logic(painter, drawn, node.at, view, ppp, style);
            } else {
                let number = self.plan.number(drawn.id);
                let title = number.map(|number| format!("{} {number}", drawn.title));
                let title = title.as_ref().unwrap_or(&drawn.title);
                draw_box(painter, drawn, title, node.at, view, ppp, style);
            }
            for (output, at) in &drawn.outputs {
                let at = view.to_window(corner(node.at) + *at);
                let leads = graph::target(&node.kind, *output).is_some();
                let hot = hovered == Under::Output(drawn.id, *output);
                pin(painter, at, view.scale, leads, hot);
            }
            if let Some(at) = drawn.input(node.at) {
                pin(painter, view.to_window(at), view.scale, true, false);
            }
            self.draw_slots(painter, scene, drawn, node, &tree, ppp);
        }
        if view.scale < SMALL {
            self.draw_lane_titles(painter, scene);
        }
        self.draw_new_line(painter, scene, &ats);
        self.legend(painter);
        if story.nodes.is_empty() {
            painter.text(
                self.space.center() - vec2(0.0, 150.0),
                Align2::CENTER_CENTER,
                "This story is empty.\nRight click here to add its first box, for example \"Spoken to\".",
                FontId::proportional(15.0),
                Color32::from_gray(170),
            );
        }
    }

    /// The conditions behind what the mouse is on, or behind what is chosen.
    fn lit_tree(&self, story: &StoryFile, look: &Look, hovered: Under) -> Tree {
        let line = match (hovered, look.line) {
            (Under::Slot(id, slot) | Under::Line(Wire::Logic(id, slot)), _)
            | (_, Some(Wire::Logic(id, slot))) => Some((id, slot)),
            _ => None,
        };
        let root = match (hovered, line) {
            (Under::Gives(id), _) => Some(id),
            (_, Some((id, slot))) => {
                graph::node(story, id).and_then(|node| graph::asked(&node.kind, slot))
            }
            _ => hovered.id().or(look.only()),
        };
        Tree {
            pin: line,
            boxes: root.map_or_else(BTreeSet::new, |id| graph::behind(story, id)),
            used: story.nodes.iter().flat_map(|n| n.kind.uses()).collect(),
        }
    }

    fn draw_lanes(&self, painter: &Painter, scene: &Scene) {
        let view = scene.view;
        for (lane, frame) in self.plan.lanes.iter().zip(&self.lanes) {
            let color = lane_color(lane.part);
            let into = scene.into == Some(lane.part);
            let rect = view.rect(*frame);
            if !rect.intersects(self.space) {
                continue;
            }
            let fill = color.gamma_multiply(if into { 0.22 } else { 0.07 });
            let edge = if into {
                Stroke::new(3.0, CHOSEN)
            } else {
                Stroke::new(1.5, color.gamma_multiply(0.55))
            };
            let round = 10.0 * view.scale;
            painter.rect(rect, round, fill, edge, StrokeKind::Inside);
            if lane.members.is_empty() && view.scale > 0.45 && !scene.story.nodes.is_empty() {
                painter.text(
                    rect.center() + vec2(0.0, 12.0 * view.scale),
                    Align2::CENTER_CENTER,
                    "Nothing yet",
                    FontId::proportional((13.0 * view.scale).max(9.0)),
                    Color32::from_gray(115),
                );
            }
        }
    }

    fn draw_lane_titles(&self, painter: &Painter, scene: &Scene) {
        let view = scene.view;
        for (lane, frame) in self.plan.lanes.iter().zip(&self.lanes) {
            let color = lane_color(lane.part);
            let rect = view.rect(*frame);
            if !rect.intersects(self.space) {
                continue;
            }
            let size = (17.0 * view.scale).clamp(11.0, 24.0);
            let font = FontId::proportional((size * 2.0).floor() / 2.0);
            let pad = (12.0 * view.scale).max(6.0);
            // The line from the stage comes down at the left.
            let by = if lane.follows.is_empty() || view.scale < SMALL {
                0.0
            } else {
                58.0 * view.scale
            };
            let room = (rect.width() - 2.0 * pad - by).max(20.0);
            let title = elided(painter, &lane.title, font, color, room);
            // Of a wide lane, beside what of it is in the window.
            let first = rect.left() + pad + by;
            let last = (rect.right() - title.size().x - pad).max(first);
            let x = (self.space.left() + 12.0).clamp(first, last);
            let mut at = pos2(x, rect.top() + 22.0 * view.scale - title.size().y * 0.5);
            if view.scale < SMALL {
                at.y = rect.top() - title.size().y * 0.5;
            }
            // Above lines that go through.
            let back = Rect::from_min_size(at, title.size()).expand2(vec2(4.0, -1.0));
            let fill = PAPER.lerp_to_gamma(color, if view.scale < SMALL { 0.0 } else { 0.07 });
            painter.rect_filled(back, 2.0, fill);
            painter.galley(at, title, color);
        }
    }

    /// From the start over the stages to the end.
    fn draw_quest_line(&self, painter: &Painter, view: View, ats: &HashMap<NodeId, [i32; 2]>) {
        let color = color(Group::Quest).lerp_to_gamma(PAPER, 0.25);
        let width = (14.0 * view.scale).max(4.0);
        for (from, to) in &self.plan.line {
            let rect = |id: &NodeId| Some(self.boxes.get(*id)?.rect(*ats.get(id)?));
            let (Some(from), Some(to)) = (rect(from), rect(to)) else {
                continue;
            };
            // The same for all, so that it is straight.
            let end = |rect: Rect| rect.top() + 36.0;
            let start = pos2(from.right(), end(from));
            let stop = pos2(to.left(), end(to));
            let points = curved(bend(start, stop));
            curve(painter, view.path(&points), color, width, false);
        }
    }

    /// The condition pins of a box.
    fn draw_slots(
        &self,
        painter: &Painter,
        scene: &Scene,
        drawn: &Drawn,
        node: &story::file::Node,
        tree: &Tree,
        ppp: f32,
    ) {
        let view = scene.view;
        let wanted =
            matches!(self.drag, Some(Drag::Line { from: End::Gives(id) }) if id != node.id);
        let mark = |at: Pos2, fill: Option<Color32>, color: Color32, big: bool| {
            let size = (6.0 * view.scale).clamp(2.5, 11.0) * if big { 1.5 } else { 1.0 };
            let points = vec![
                at - vec2(0.0, size),
                at + vec2(size, 0.0),
                at + vec2(0.0, size),
                at - vec2(size, 0.0),
            ];
            let fill = fill.unwrap_or(PAPER);
            painter.add(Shape::convex_polygon(points, fill, Stroke::new(1.5, color)));
        };
        let size = ((11.0 * view.scale) * 4.0).floor() / 4.0;
        let always = (size * ppp >= 5.0).then(|| FontId::proportional(size));
        for (slot, at) in &drawn.slots {
            let at = view.to_window(corner(node.at) + *at);
            let asked = graph::asked(&node.kind, *slot);
            let hot = scene.hovered == Under::Slot(node.id, *slot)
                || tree.pin == Some((node.id, *slot)) && asked.is_some();
            let answers = scene.around.lit.map(|lit| &lit.answers);
            let color = match (asked, answers) {
                (Some(asked), Some(answers)) => match answers.get(&asked) {
                    Some(true) => YES,
                    Some(false) => NO,
                    None => LOGIC,
                },
                (None, Some(_)) if !matches!(slot, Slot::Input(_)) => YES,
                _ => LOGIC,
            };
            mark(at, asked.is_some().then_some(color), color, hot || wanted);
            if asked.is_some() {
                continue;
            }
            let Some(font) = always.clone() else {
                continue;
            };
            let gray = Color32::from_rgb(158, 140, 190);
            let by = 9.0 * view.scale;
            match slot {
                Slot::When => {
                    painter.text(
                        at + vec2(by, -1.0),
                        Align2::LEFT_CENTER,
                        "always",
                        font,
                        gray,
                    );
                }
                Slot::Answer(_) => {
                    painter.text(
                        at - vec2(by, 0.0),
                        Align2::RIGHT_CENTER,
                        "always",
                        font,
                        gray,
                    );
                }
                Slot::Input(_) => {}
            }
        }
        if let Some(at) = drawn.gives(node.at) {
            let at = view.to_window(at);
            let answer = scene.around.lit.and_then(|lit| lit.answers.get(&node.id));
            let color = answer.map_or(LOGIC, |yes| if *yes { YES } else { NO });
            let is_used = tree.used.contains(&node.id);
            let hot = scene.hovered == Under::Gives(node.id);
            mark(at, is_used.then_some(color), color, hot);
        }
    }

    /// The line that is being drawn, or that waits for a new box.
    fn draw_new_line(&self, painter: &Painter, scene: &Scene, ats: &HashMap<NodeId, [i32; 2]>) {
        let view = scene.view;
        let (from, to, waits) = match (&self.drag, self.pointer, &self.menu) {
            (Some(Drag::Line { from }), Some(at), _) => (*from, at, false),
            (Some(Drag::Choice { from, .. }), Some(at), _) => {
                let frame = view.rect(Rect::from_two_pos(*from, at));
                let fill = CHOSEN.gamma_multiply(0.08);
                let edge = Stroke::new(1.0, CHOSEN);
                painter.rect(frame, 0.0, fill, edge, StrokeKind::Inside);
                return;
            }
            (_, _, Some(menu)) => match menu.what {
                What::Add { from: Some(from) } => (from, menu.canvas, true),
                What::Join { pin, logic } => {
                    let line = ats.get(&pin.0).and_then(|at| {
                        let end = self.boxes.get(pin.0)?.slot(*at, pin.1)?;
                        let start = self.boxes.get(logic)?.gives(*ats.get(&logic)?)?;
                        Some(hang(start, end, pin.1))
                    });
                    if let Some(points) = line {
                        dotted(painter, &view.path(&curved(points)), CHOSEN, 3.0);
                    }
                    return;
                }
                _ => return,
            },
            _ => return,
        };
        let place = |id: NodeId| Some((self.boxes.get(id)?, *ats.get(&id)?));
        let points = match from {
            End::Flow(id, pin) => {
                let start = place(id).and_then(|(drawn, at)| drawn.output(at, pin));
                start.map(|start| lead(pin, start, to))
            }
            End::Slot(id, slot) => {
                let end = place(id).and_then(|(drawn, at)| drawn.slot(at, slot));
                end.map(|end| hang(to, end, slot))
            }
            End::Gives(id) => {
                let start = place(id).and_then(|(drawn, at)| drawn.gives(at));
                start.map(|start| hang(start, to, Slot::When))
            }
        };
        let Some(points) = points.map(|points| view.path(&curved(points))) else {
            return;
        };
        if matches!(from, End::Flow(..)) {
            curve(painter, points, CHOSEN, 2.5, waits);
        } else {
            dotted(painter, &points, CHOSEN, 2.5);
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
        let end = at + vec2(22.0, 0.0);
        dotted(painter, &[at, end], LOGIC, 1.8);
        let words = painter.text(
            end + vec2(6.0, 0.0),
            Align2::LEFT_CENTER,
            "condition: yes or no",
            FontId::proportional(12.0),
            Color32::from_gray(165),
        );
        if !self.plan.line.is_empty() {
            at.x = words.right() + 18.0;
            let end = at + vec2(22.0, 0.0);
            painter.line_segment([at, end], Stroke::new(8.0, color(Group::Quest)));
            painter.text(
                end + vec2(6.0, 0.0),
                Align2::LEFT_CENTER,
                "the way of the quest",
                FontId::proportional(12.0),
                Color32::from_gray(165),
            );
        }
    }

    /// All words of a box and its problems, or the whole condition of a pin,
    /// while the mouse is on it.
    fn hint(&self, response: &egui::Response, story: &StoryFile, around: &Around, on: Under) {
        let says = |yes: bool| {
            if yes {
                (YES, "For the pretended character: yes")
            } else {
                (NO, "For the pretended character: no")
            }
        };
        let answer = |id: NodeId| around.lit.and_then(|lit| lit.answers.get(&id)).copied();
        let (id, slot) = match on {
            Under::Slot(id, slot) | Under::Line(Wire::Logic(id, slot)) => (id, Some(slot)),
            Under::Box(id) | Under::Gives(id) => (id, None),
            Under::Output(..) | Under::Line(_) | Under::Nothing => return,
        };
        let Some(node) = graph::node(story, id) else {
            return;
        };
        if let Some(slot) = slot {
            let asked = graph::asked(&node.kind, slot);
            let words = around.words.condition(asked);
            response.clone().on_hover_ui_at_pointer(|ui| {
                ui.set_max_width(420.0);
                match (slot, asked) {
                    (Slot::Input(_), None) => {
                        ui.label("Free: attach one more condition here.");
                    }
                    (_, None) => {
                        ui.label("Always. Drag from here to ask for something.");
                    }
                    (Slot::Input(_), Some(_)) => {
                        ui.label(words);
                    }
                    (_, Some(_)) => {
                        ui.strong("Only if");
                        ui.label(words);
                    }
                }
                if let Some(yes) = asked.and_then(answer) {
                    let (color, words) = says(yes);
                    ui.colored_label(color, words);
                }
            });
            return;
        }
        let content = around.words.content(&node.kind);
        let problems = around.problems.iter().filter(|p| p.node == Some(id));
        let problems: Vec<&Problem> = problems.collect();
        response.clone().on_hover_ui_at_pointer(|ui| {
            ui.set_max_width(380.0);
            ui.strong(format!("{}  (box {id})", content.title));
            if let Some(yes) = answer(id) {
                let (color, words) = says(yes);
                ui.colored_label(color, words);
            }
            if let Some(why) = around.lit.and_then(|lit| lit.closed.get(&id)) {
                ui.colored_label(NO, format!("Not offered now: {why}"));
            }
            if matches!(
                node.kind,
                story::file::Kind::And { .. }
                    | story::file::Kind::Or { .. }
                    | story::file::Kind::Not { .. }
            ) {
                ui.label(around.words.condition(Some(id)));
            }
            if let Some(during) = graph::during(&node.kind).filter(|_| self.plan.quest) {
                ui.weak(around.words.during(during));
            }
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

/// What is drawn, and how it is looked at.
struct Scene<'a> {
    story: &'a StoryFile,
    look: &'a Look,
    around: &'a Around<'a>,
    view: View,
    hovered: Under,
    /// The lane that the boxes that are held would go into.
    into: Option<Part>,
}

/// Conditions that are shown together.
struct Tree {
    pin: Option<(NodeId, Slot)>,
    boxes: BTreeSet<NodeId>,
    /// All logic boxes of the story that something asks.
    used: HashSet<NodeId>,
}

pub fn lane_color(part: Part) -> Color32 {
    let (r, g, b) = match part {
        Part::Before => (128, 214, 144),
        Part::Stage(_) => (240, 132, 156),
        Part::Done => (232, 204, 116),
        Part::Failed => (206, 138, 116),
        Part::Active => (126, 180, 240),
        Part::Always => (176, 178, 190),
        Part::Lost => (255, 92, 80),
    };
    Color32::from_rgb(r, g, b)
}

/// One line of text, cut where the room ends.
fn elided(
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

/// The way of a line from an output to an input.
fn lead(pin: Pin, from: Pos2, to: Pos2) -> [Pos2; 4] {
    if pin != Pin::Done {
        return bend(from, to);
    }
    // That of a stage is at its lower edge.
    let by = to - from;
    let down = vec2(0.0, (by.y.abs() * 0.7).clamp(20.0, 140.0));
    let side = vec2((by.x.abs() * 0.5).clamp(14.0, 140.0), 0.0);
    [from, from + down, to - side, to]
}

/// A line from below a logic box to a condition pin: from above to the pin of
/// a box, from the left to that of an answer.
fn hang(from: Pos2, to: Pos2, slot: Slot) -> [Pos2; 4] {
    let by = to - from;
    let pull = if by.y >= 0.0 {
        (by.y * 0.5).clamp(10.0, 120.0)
    } else {
        (by.y.abs() * 0.4 + 40.0).min(200.0)
    };
    let down = vec2(0.0, pull);
    if let Slot::Answer(_) = slot {
        let side = vec2((by.x.abs() * 0.5).clamp(16.0, 80.0), 0.0);
        return [from, from + down.max(vec2(0.0, by.y * 0.7)), to - side, to];
    }
    [from, from + down, to - down, to]
}

/// The same between two boxes: from far away beside what is above the box, not
/// behind it.
fn logic_way(from: Pos2, (of, at): (&Drawn, [i32; 2]), slot: Slot, to: Pos2) -> Vec<Pos2> {
    let by = to - from;
    let answer = matches!(slot, Slot::Answer(_));
    if by.x.abs() < 130.0 || by.y < 100.0 || answer {
        return curved(hang(from, to, slot));
    }
    let rect = of.rect(at);
    let beside = if by.x > 0.0 {
        rect.left() - 20.0
    } else {
        rect.right() + 20.0
    };
    let (below, above) = (from.y + 14.0, to.y - 16.0);
    rounded(&[
        from,
        pos2(from.x, below),
        pos2(beside, below),
        pos2(beside, above),
        pos2(to.x, above),
        to,
    ])
}

/// Points along a curve.
fn curved(points: [Pos2; 4]) -> Vec<Pos2> {
    let curve = CubicBezierShape::from_points_stroke(points, false, PAPER, Stroke::NONE);
    (0..=32_u8)
        .map(|step| curve.sample(f32::from(step) / 32.0))
        .collect()
}

/// Straight lines with round corners.
fn rounded(points: &[Pos2]) -> Vec<Pos2> {
    let mut path: Vec<Pos2> = points.first().copied().into_iter().collect();
    for corner in points.windows(3) {
        let [before, at, after] = [corner[0], corner[1], corner[2]];
        let (back, on) = (before - at, after - at);
        let radius = 14.0_f32.min(back.length() * 0.5).min(on.length() * 0.5);
        let (start, end) = (
            at + back.normalized() * radius,
            at + on.normalized() * radius,
        );
        path.extend((0..=6_u8).map(|step| {
            let t = f32::from(step) / 6.0;
            start.lerp(at, t).lerp(at.lerp(end, t), t)
        }));
    }
    path.extend(points.last());
    path
}

fn dotted(painter: &Painter, path: &[Pos2], color: Color32, width: f32) {
    let stroke = Stroke::new(width, color);
    painter.extend(Shape::dashed_line(path, stroke, 4.0, 3.0));
}

fn curve(painter: &Painter, path: Vec<Pos2>, color: Color32, width: f32, dashed: bool) {
    let stroke = Stroke::new(width, color);
    if dashed {
        painter.extend(Shape::dashed_line(&path, stroke, 7.0, 5.0));
    } else {
        painter.add(Shape::line(path, stroke));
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
    /// A logic box behind the pin that is looked at.
    in_tree: bool,
    /// What a logic box says in a try-out.
    answer: Option<bool>,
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
    }
}

/// The mark of a box that has a problem.
fn exclamation(painter: &Painter, at: Pos2, error: bool, scale: f32) {
    let color = if error { PROBLEM } else { WARNING };
    let size = (9.0 * scale).clamp(5.0, 16.0);
    painter.circle_filled(at, size, color);
    let font = FontId::proportional(size * 1.5);
    painter.text(at, Align2::CENTER_CENTER, "!", font, Color32::BLACK);
}

/// The size of letters: in steps, so that zooming does not fill the memory
/// with letters of every size; rounded down, so that the words stay in the
/// box. None: too small to be read.
fn font(size: f32, scale: f32, ppp: f32) -> Option<FontId> {
    let size = (size * scale * 4.0).floor() / 4.0;
    (size * ppp >= 5.0).then(|| FontId::proportional(size))
}

/// Small, with slanted corners: it is no step.
fn draw_logic(painter: &Painter, drawn: &Drawn, at: [i32; 2], view: View, ppp: f32, style: Style) {
    let rect = view.rect(drawn.rect(at));
    let scale = view.scale;
    let cut = 9.0 * scale;
    let shape = |rect: Rect, cut: f32| {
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
    let violet = color(Group::Conditions);
    let mut fill = violet.lerp_to_gamma(PAPER, if drawn.title.is_empty() { 0.62 } else { 0.3 });
    let mut edge = style.edge();
    if edge.width <= 1.0 {
        edge = Stroke::new(1.5, violet.lerp_to_gamma(LOGIC, 0.35));
    }
    if let Some(yes) = style.answer {
        let answer = if yes { YES } else { NO };
        fill = fill.lerp_to_gamma(answer, 0.14);
        if !style.chosen {
            edge = Stroke::new(2.5, answer);
        }
    }
    if style.in_tree {
        let glow = Stroke::new(6.0, LOGIC.gamma_multiply(0.4));
        painter.add(Shape::closed_line(shape(rect.expand(2.0), cut), glow));
    }
    painter.add(Shape::convex_polygon(shape(rect, cut), fill, edge));
    let point = |x: f32, y: f32| view.to_window(corner(at) + vec2(x, y));
    let middle = drawn.size.x * 0.5;
    if let (false, Some(font)) = (
        drawn.title.is_empty(),
        font(drawn.shape.title_size(), scale, ppp),
    ) {
        let title = drawn.title.to_lowercase();
        let at = point(middle, 15.0);
        painter.text(at, Align2::CENTER_CENTER, title, font, Color32::WHITE);
    }
    if let Some(font) = font(drawn.shape.text_size(), scale, ppp) {
        for row in &drawn.rows {
            let at = point(middle, row.y);
            let color = tone_color(row.tone);
            painter.text(at, Align2::CENTER_CENTER, &row.text, font.clone(), color);
        }
    }
    if let Some(yes) = style.answer {
        let (text, color) = if yes { ("yes", YES) } else { ("no", NO) };
        let size = (12.0 * scale).clamp(8.0, 20.0);
        let font = FontId::proportional((size * 4.0).floor() / 4.0);
        let words = painter.layout_no_wrap(text.to_owned(), font, Color32::BLACK);
        let at = rect.right_bottom() - vec2(2.0 * scale, 0.0);
        let badge = Rect::from_center_size(at, words.size() + vec2(8.0, 2.0) * scale.max(0.6));
        painter.rect_filled(badge, badge.height() * 0.5, color);
        let corner = badge.center() - words.size() * 0.5;
        painter.galley(corner, words, Color32::BLACK);
    }
    if let Some(error) = style.problem {
        exclamation(painter, rect.right_top() + vec2(-2.0, 0.0), error, scale);
    }
}

fn draw_box(
    painter: &Painter,
    drawn: &Drawn,
    name: &str,
    at: [i32; 2],
    view: View,
    ppp: f32,
    style: Style,
) {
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
    let height = drawn.shape.head();
    let head = rect.with_max_y(rect.top() + height * scale);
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
    let mut edge = style.edge();
    if drawn.shape == boxes::Shape::Stage && edge.width <= 1.0 {
        edge = Stroke::new(2.0, color(drawn.group));
    }
    painter.rect_stroke(rect, round, edge, StrokeKind::Outside);

    let point = |x: f32, y: f32| view.to_window(corner(at) + vec2(x, y));
    let title = drawn.shape.title_size();
    if let Some(font) = font(title, scale, ppp) {
        let at = point(PAD, height * 0.5);
        painter.text(at, Align2::LEFT_CENTER, name, font, Color32::WHITE);
    }
    if let Some(font) = font(title - 3.0, scale, ppp) {
        let at = point(drawn.size.x - PAD - 4.0, height * 0.5);
        let color = Color32::from_white_alpha(120);
        painter.text(at, Align2::RIGHT_CENTER, drawn.id, font, color);
    }
    if let Some(font) = font(drawn.shape.text_size(), scale, ppp) {
        for row in &drawn.rows {
            let at = point(PAD, row.y);
            let color = tone_color(row.tone);
            painter.text(at, Align2::LEFT_CENTER, &row.text, font.clone(), color);
        }
        // What an output is called stands beside it; the words of an answer
        // are read like all others.
        for row in &drawn.names {
            let color = tone_color(row.tone);
            let (at, side) = match row.tone {
                Tone::Output if drawn.shape != boxes::Shape::Stage => {
                    (point(drawn.size.x - 14.0, row.y), Align2::RIGHT_CENTER)
                }
                _ => (point(PAD, row.y), Align2::LEFT_CENTER),
            };
            painter.text(at, side, &row.text, font.clone(), color);
        }
    }
    if let Some(error) = style.problem {
        exclamation(painter, rect.right_top() + vec2(-2.0, 0.0), error, scale);
    }
}

/// Where a copy of boxes goes: so that the middle of them is at `to`.
pub fn paste_by(clip: Rect, to: Pos2) -> [i32; 2] {
    let by = to - clip.center();
    #[expect(clippy::cast_possible_truncation, reason = "a cast stops at the ends")]
    let by = [by.x.round() as i32, by.y.round() as i32];
    graph::on_grid(by)
}

/// The place on the grid for a new box, so that the line ends at `at` that was
/// drawn there.
pub fn place(at: Pos2, from: Option<End>) -> [i32; 2] {
    let by = match from {
        // In the middle of the title.
        Some(End::Flow(..)) => vec2(0.0, HEAD * 0.5),
        // Below a check, and above any other box.
        Some(End::Slot(..)) => vec2(80.0, 40.0),
        Some(End::Gives(_)) => vec2(WIDTH * 0.5, 0.0),
        None => Vec2::ZERO,
    };
    let at = at - by;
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
