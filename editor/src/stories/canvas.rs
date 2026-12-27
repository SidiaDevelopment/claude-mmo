//! The boxes of a story and the lines between them: to look at, and to work
//! on with the mouse.

mod ground;

use std::collections::{BTreeSet, HashMap, HashSet};

use engine::egui::{
    self, pos2, vec2, Align2, Color32, CursorIcon, FontId, Key, Painter, PointerButton, Pos2, Rect,
    Sense, Shape, Stroke, StrokeKind, Ui, Vec2,
};
use ids::AssetId;
use story::file::{Kind, StoryFile};
use story::{Held, NodeId, Problem, SlotAt, SlotType};

use super::boxes::{self, corner, Boxes, Drawn, HEAD, WIDTH};
use super::fields::{self, Field, Looks};
use super::graph::{self, End, Flow, Group, Pin, Refused, Wire, GRID};
use super::groups::{self, Folds};
use super::history::History;
use super::layout;
use super::menu::{Menu, What};
use super::paint::{
    self, chip, curve, dotted, elided, pin, Light, Style, LIT, NO, PAPER, PROBLEM, USABLE, WARNING,
    YES,
};
pub use super::paint::{color, type_color};
use super::plan::{self, Part, Plan};
use super::route::{Side, Tip, Want};
use super::ways::{self, curved, draft, Ways};
use super::words::{self, Tone, Words};
use crate::workspace::CHOSEN;

/// Below this scale the titles of lanes are written onto their frames, as they
/// would hide boxes.
const SMALL: f32 = 0.5;
/// How near to a pin, on the monitor, the mouse has to be.
const REACH: f32 = 11.0;
/// How many seconds the words stay that say why something is not possible.
const REFUSED: f64 = 4.0;

/// The colours of the lines, and what they mean.
const LINES: [(Color32, &str); 4] = [
    (Color32::from_rgb(112, 206, 128), "begins"),
    (Color32::from_rgb(122, 170, 236), "conversation"),
    (Color32::from_rgb(236, 116, 142), "quest"),
    (Color32::from_rgb(222, 194, 96), "without a conversation"),
];

/// The types of values that have a colour, and what it says.
const VALUES: [(SlotType, &str); 5] = [
    (SlotType::Number, "number"),
    (SlotType::Item, "item"),
    (SlotType::Monster, "monster"),
    (SlotType::Person, "person"),
    (SlotType::YesNo, "yes or no"),
];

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
    /// The same, but it only moves the view, and only if it has to.
    Show(Rect),
}

/// What can be chosen besides boxes and lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Extra {
    Group(u32),
    Note(u32),
}

/// How one story is looked at.
#[derive(Default)]
pub struct Look {
    /// The chosen group or note. No boxes are chosen then.
    pub on: Option<Extra>,
    /// Folded groups that are shown open for now, as something in them is
    /// looked at. They stay folded in the file.
    pub open: BTreeSet<u32>,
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
        self.on = None;
    }

    pub fn choose_extra(&mut self, on: Extra) {
        self.choose([]);
        self.on = Some(on);
    }

    /// Opens the folded group that a box is in, so that it can be seen.
    pub fn uncover(&mut self, story: &StoryFile, id: NodeId) {
        let group = story.canvas.group_of(id);
        if let Some(group) = group.filter(|group| group.folded) {
            self.open.insert(group.id);
        }
    }

    pub fn only(&self) -> Option<NodeId> {
        let mut chosen = self.chosen.iter();
        chosen.next().copied().filter(|_| chosen.next().is_none())
    }

    /// Forgets what is no longer there.
    pub fn keep(&mut self, story: &StoryFile) {
        self.chosen.retain(|id| graph::node(story, *id).is_some());
        self.line = self.line.filter(|line| graph::has_wire(story, *line));
        self.on = self.on.filter(|on| match on {
            Extra::Group(id) => story.canvas.groups.iter().any(|group| group.id == *id),
            Extra::Note(id) => story.canvas.notes.iter().any(|note| note.id == *id),
        });
    }
}

/// What a value box gives for the pretended character.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Says {
    pub text: String,
    /// If it says yes or no.
    pub yes: Option<bool>,
}

/// What a try-out went through.
#[derive(Default)]
pub struct Lit {
    pub visited: HashSet<NodeId>,
    pub ways: HashSet<(NodeId, NodeId)>,
    pub current: Option<NodeId>,
    /// What each value box gives for the pretended character.
    pub values: HashMap<NodeId, Says>,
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
        /// So do the groups that they can go into. None: a whole group is
        /// moved.
        groups: Option<Vec<(u32, Rect)>>,
        /// The notes that move along.
        notes: Vec<(u32, [i32; 2])>,
    },
    Note {
        id: u32,
        from: Pos2,
        start: [i32; 2],
        /// Its size is changed, not its place.
        size: bool,
    },
    /// On the small map.
    Map(ground::Map),
    /// A frame that chooses what is in it, and what was chosen before.
    Choice {
        from: Pos2,
        before: BTreeSet<NodeId>,
    },
    Line {
        from: End,
        /// Where it may end.
        fits: Fits,
    },
    /// A value that is written in a slot, on its way to become a box.
    Value {
        from: (NodeId, SlotAt),
    },
}

/// Where a line that is being drawn may end.
#[derive(Default)]
struct Fits {
    boxes: HashSet<NodeId>,
    slots: HashSet<(NodeId, SlotAt)>,
}

impl Fits {
    fn of(story: &StoryFile, from: End) -> Self {
        match from {
            End::Flow(..) => {
                let steps = story.nodes.iter().filter(|n| graph::has_input(&n.kind));
                Self {
                    boxes: steps.map(|node| node.id).collect(),
                    slots: HashSet::new(),
                }
            }
            End::Slot(id, at) => Self {
                boxes: story.boxes_for(id, at).into_iter().collect(),
                slots: HashSet::new(),
            },
            End::Gives(id) => {
                let slots: HashSet<_> = story.slots_for(id).into_iter().collect();
                Self {
                    boxes: slots.iter().map(|(id, _)| *id).collect(),
                    slots,
                }
            }
        }
    }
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
    ways: Ways,
    folds: Folds,
    /// The frames of the groups that are not folded.
    frames: Vec<(u32, Rect)>,
    /// The small map is shown.
    pub map: bool,
    /// A piece whose box was clicked twice.
    pub open_piece: Option<AssetId>,
    /// The words of what is chosen want the keyboard.
    pub write: bool,
    /// Why something was not possible, where on the canvas, and since when.
    refused: Option<(String, Pos2, f64)>,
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
            ways: Ways::default(),
            folds: Folds::default(),
            frames: Vec::new(),
            map: true,
            open_piece: None,
            write: false,
            refused: None,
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
    Slot(NodeId, SlotAt),
    /// Where a value box gives what it gives.
    Gives(NodeId),
    /// Something on a box that can be changed there.
    Field(NodeId, Field),
    Box(NodeId),
    Line(Wire),
    /// The bar of a group, or all of a folded one.
    Group(u32),
    /// The triangle that folds and unfolds it.
    Fold(u32),
    Note(u32),
    /// Where the size of a note is changed.
    Corner(u32),
    Map,
    Nothing,
}

impl Under {
    /// The box that it is or belongs to.
    fn id(self) -> Option<NodeId> {
        match self {
            Self::Output(id, _)
            | Self::Slot(id, _)
            | Self::Gives(id)
            | Self::Field(id, _)
            | Self::Box(id) => Some(id),
            Self::Line(_)
            | Self::Group(_)
            | Self::Fold(_)
            | Self::Note(_)
            | Self::Corner(_)
            | Self::Map
            | Self::Nothing => None,
        }
    }
}

#[cfg(test)]
impl Canvas {
    pub fn folds(&self) -> &Folds {
        &self.folds
    }

    pub fn map_rect(&self, story: &StoryFile, view: View) -> Option<Rect> {
        self.small_map(story, view).map(|map| map.rect)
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
        let here = Words {
            story: &history.story,
            ..words
        };
        self.folds = Folds::of(here, &self.boxes, &look.open);
        self.frames = match &self.drag {
            Some(Drag::Boxes {
                groups: Some(groups),
                ..
            }) => groups.clone(),
            _ => {
                let groups = history.story.canvas.groups.iter();
                let open = groups.filter(|group| !group.folded || look.open.contains(&group.id));
                open.filter_map(|group| {
                    let frame = groups::frame(&history.story, &self.boxes, group)?;
                    Some((group.id, frame))
                })
                .collect()
            }
        };
        let moving = match &self.drag {
            Some(Drag::Boxes { starts, .. }) => Some(starts.iter().map(|(id, _)| *id).collect()),
            _ => None,
        };
        let mut titles = self.titles(&history.story);
        titles.extend(self.frames.iter().map(|(_, frame)| {
            Rect::from_min_size(frame.min, vec2(frame.width().min(260.0), groups::TITLE))
        }));
        titles.extend(history.story.canvas.notes.iter().map(ground::note_rect));
        self.ways.update(
            &history.story,
            &self.boxes,
            &titles,
            moving.as_ref(),
            &self.folds,
        );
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

        if response.drag_started() {
            // Keys are for the canvas again, as after a click.
            ui.memory_mut(|m| m.stop_text_input());
        }
        if response.drag_started_by(PointerButton::Primary) {
            let from = ui.input(|i| i.pointer.press_origin()).or(pointer);
            let drag = from.map(|from| {
                let on = if space_held {
                    None
                } else {
                    Some(self.under(&history.story, view, from))
                };
                let at = view.to_canvas(from);
                let line = |from: End| Drag::Line {
                    from,
                    fits: Fits::of(&history.story, from),
                };
                match on {
                    Some(Under::Output(id, pin)) => line(End::Flow(id, pin)),
                    Some(Under::Slot(id, slot)) => line(End::Slot(id, slot)),
                    Some(Under::Gives(id)) => line(End::Gives(id)),
                    Some(Under::Field(id, Field::Slot(at)))
                        if fields::written(&history.story, id, Field::Slot(at)) > 0 =>
                    {
                        Drag::Value { from: (id, at) }
                    }
                    Some(Under::Map) => match self.small_map(&history.story, view) {
                        Some(map) => Drag::Map(map),
                        None => Drag::View,
                    },
                    Some(Under::Group(id) | Under::Fold(id)) => {
                        look.choose_extra(Extra::Group(id));
                        self.whole_group(&history.story, id, at)
                            .unwrap_or(Drag::View)
                    }
                    Some(on @ (Under::Note(id) | Under::Corner(id))) if !(shift || ctrl) => {
                        look.choose_extra(Extra::Note(id));
                        let size = matches!(on, Under::Corner(_));
                        let mut notes = history.story.canvas.notes.iter();
                        match notes.find(|note| note.id == id) {
                            Some(note) => Drag::Note {
                                id,
                                from: at,
                                start: if size { note.size } else { note.at },
                                size,
                            },
                            None => Drag::View,
                        }
                    }
                    Some(Under::Box(id) | Under::Field(id, _)) => {
                        look.on = None;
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
                            groups: Some(self.frames.clone()),
                            notes: Vec::new(),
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
        let mut taken = None;
        let mut into = None;
        let mut into_group = None;
        if let (Some(drag), Some(now)) = (&self.drag, pointer) {
            let at = view.to_canvas(now);
            match drag {
                Drag::View => {
                    view.origin += response.drag_delta();
                    ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
                }
                Drag::Map(map) => {
                    let to = map.behind(now);
                    view.origin = self.space.center().to_vec2() - to.to_vec2() * view.scale;
                }
                Drag::Note {
                    id,
                    from,
                    start,
                    size,
                } => {
                    let mut notes = history.story.canvas.notes.iter_mut();
                    if let Some(note) = notes.find(|note| note.id == *id) {
                        move_note(note, *start, at - *from, *size, self.snap && !alt);
                    }
                    if *size {
                        ui.ctx().set_cursor_icon(CursorIcon::ResizeNwSe);
                    }
                }
                Drag::Boxes {
                    held,
                    from,
                    starts,
                    entries,
                    groups,
                    notes,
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
                    for (id, start) in notes {
                        let mut all = history.story.canvas.notes.iter_mut();
                        if let Some(note) = all.find(|note| note.id == *id) {
                            note.at = [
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
                    } else if let (Some(frames), true) = (groups, by != [0, 0]) {
                        let of = |story: &StoryFile, id| story.canvas.group_of(id).map(|g| g.id);
                        let own = of(&history.story, *held);
                        let to = groups::at(frames, at, own);
                        if to != own {
                            into_group = to;
                        }
                        if response.drag_stopped() {
                            for (id, _) in starts {
                                let to = groups::at(frames, at, of(&history.story, *id));
                                groups::put(&mut history.story, *id, to);
                            }
                        }
                    }
                }
                Drag::Choice { from, before } => {
                    let frame = Rect::from_two_pos(*from, at);
                    let nodes = history.story.nodes.iter();
                    let boxes = nodes.filter(|n| !self.folds.hides(n.id)).filter(|node| {
                        let drawn = self.boxes.get(node.id);
                        drawn.is_some_and(|drawn| drawn.rect(node.at).intersects(frame))
                    });
                    let inside = boxes.map(|node| node.id);
                    look.choose(inside.chain(before.iter().copied()));
                }
                Drag::Line { from, .. } => {
                    if response.drag_stopped() {
                        dropped = Some((*from, now));
                    }
                }
                Drag::Value { from } => {
                    ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
                    if response.drag_stopped() {
                        taken = Some((*from, now));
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
        if let Some((from, now)) = taken {
            note = self.drop_value(history, look, view, from, now);
        }
        if let Some(words) = &note {
            if dropped.is_some() || taken.is_some() {
                let at = pointer.map_or(self.space.center(), |now| view.to_canvas(now));
                let since = ui.input(|i| i.time);
                self.refused = Some((words.clone(), at, since));
            }
        }

        if response.double_clicked() {
            match hovered {
                Under::Group(id) if self.folds.blocks.iter().any(|b| b.group == id) => {
                    fold(&mut history.story, look, id);
                }
                Under::Group(_) | Under::Note(_) => self.write = true,
                on => {
                    let node = on.id().and_then(|id| graph::node(&history.story, id));
                    let kind = node.map(|node| &node.kind);
                    if let (Some(Kind::Piece { piece, .. }), Under::Box(_)) = (kind, on) {
                        self.open_piece = *piece;
                    }
                }
            }
        }
        if response.clicked() {
            match hovered {
                Under::Map => {
                    let map = self.small_map(&history.story, view);
                    if let Some((map, at)) = map.zip(response.interact_pointer_pos()) {
                        let to = map.behind(at);
                        view.origin = self.space.center().to_vec2() - to.to_vec2() * view.scale;
                    }
                }
                Under::Fold(id) => fold(&mut history.story, look, id),
                Under::Group(id) => look.choose_extra(Extra::Group(id)),
                Under::Note(id) | Under::Corner(id) => look.choose_extra(Extra::Note(id)),
                Under::Output(id, pin) if alt => {
                    graph::disconnect(&mut history.story, Wire::Flow(id, pin));
                }
                Under::Slot(id, slot) if alt => {
                    graph::disconnect(&mut history.story, Wire::Value(id, slot));
                }
                Under::Field(id, field) if !(ctrl || shift) => {
                    look.choose([id]);
                    self.use_field(&mut history.story, look, around, view, id, field);
                }
                Under::Line(line) => {
                    look.choose([]);
                    look.line = Some(line);
                }
                Under::Slot(id, slot)
                    if graph::has_wire(&history.story, Wire::Value(id, slot))
                        && !(ctrl || shift) =>
                {
                    look.choose([]);
                    look.line = Some(Wire::Value(id, slot));
                }
                on => match on.id() {
                    Some(id) if ctrl || shift => {
                        look.line = None;
                        look.on = None;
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
                Under::Line(line) => Some(line),
                _ => None,
            };
            // Slots have a menu of their own; an empty condition has none.
            let slot = match on {
                Under::Slot(id, at) | Under::Field(id, Field::Slot(at)) => {
                    let node = graph::node(&history.story, id);
                    let slot = node.and_then(|node| node.kind.slot(at));
                    slot.filter(|slot| slot.holds != Held::Empty)
                        .map(|_| (id, at))
                }
                _ => None,
            };
            let line = line.filter(|line| graph::has_wire(&history.story, *line));
            let what = match (line, on.id()) {
                _ if let Some((id, at)) = slot => {
                    look.choose([id]);
                    What::Slot { id, at }
                }
                (Some(line), _) => {
                    look.choose([]);
                    look.line = Some(line);
                    What::Line(line)
                }
                (None, Some(id)) => {
                    if !look.chosen.contains(&id) {
                        look.choose([id]);
                    }
                    What::Boxes { only: look.only() }
                }
                (None, None) => match on {
                    Under::Group(id) | Under::Fold(id) => {
                        look.choose_extra(Extra::Group(id));
                        What::Group(id)
                    }
                    Under::Note(id) | Under::Corner(id) => {
                        look.choose_extra(Extra::Note(id));
                        What::Note(id)
                    }
                    _ => What::Add { from: None },
                },
            };
            self.menu = Some(Menu::new(what, at, view.to_canvas(at)));
        }

        // ------------------------------------------------------- drawing ---
        look.view = Some(view);
        if view != before {
            look.framed = None;
            // They stand at a field.
            let menu = self.menu.take();
            self.menu = menu.filter(|menu| !menu.what.is_at_field());
        }
        let scene = Scene {
            story: &history.story,
            look,
            around,
            view,
            hovered,
            into,
            into_group,
        };
        self.draw(ui, &painter, &scene);
        if let Some((words, at, since)) = &self.refused {
            let left = since + REFUSED - ui.input(|i| i.time);
            if left > 0.0 {
                paint::bubble(&painter, view.to_window(*at), words, self.space);
                let left = std::time::Duration::from_secs_f64(left);
                ui.ctx().request_repaint_after(left);
            } else {
                self.refused = None;
            }
        }
        if self.drag.is_none() && self.menu.is_none() {
            self.hint(&response, &history.story, around, hovered);
            match hovered {
                Under::Output(..) | Under::Slot(..) | Under::Gives(_) => {
                    ui.ctx().set_cursor_icon(CursorIcon::Crosshair)
                }
                Under::Corner(_) => ui.ctx().set_cursor_icon(CursorIcon::ResizeNwSe),
                Under::Line(..) | Under::Field(..) | Under::Fold(_) => {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                _ if space_held && response.hovered() => {
                    ui.ctx().set_cursor_icon(CursorIcon::Grab);
                }
                _ => {}
            }
        }
        note
    }

    /// A drag that moves all of a group, with the notes in it.
    fn whole_group(&self, story: &StoryFile, id: u32, from: Pos2) -> Option<Drag> {
        let group = story.canvas.groups.iter().find(|group| group.id == id)?;
        let frame = groups::frame(story, &self.boxes, group)?;
        let nodes = story.nodes.iter();
        let nodes = nodes.filter(|node| group.nodes.contains(&node.id));
        let starts: Vec<_> = nodes.map(|node| (node.id, node.at)).collect();
        let notes = story.canvas.notes.iter();
        let notes = notes.filter(|note| frame.contains(ground::note_rect(note).center()));
        Some(Drag::Boxes {
            held: starts.first()?.0,
            from,
            starts,
            entries: Vec::new(),
            lanes: self.lanes.clone(),
            groups: None,
            notes: notes.map(|note| (note.id, note.at)).collect(),
        })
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

    #[cfg(test)]
    pub fn way(&self, wire: Wire) -> Option<&[Pos2]> {
        self.ways.get(wire)
    }

    /// What the bubble says, if something was not possible.
    #[cfg(test)]
    pub fn why_not(&self) -> Option<&str> {
        self.refused.as_ref().map(|(words, ..)| words.as_str())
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
        let nodes = story.nodes.iter().rev();
        let to = nodes.filter(|n| !self.folds.hides(n.id)).find(|node| {
            let drawn = self.boxes.get(node.id);
            drawn.is_some_and(|drawn| drawn.rect(node.at).expand(12.0).contains(at))
        });
        let Some(to) = to.map(|node| node.id) else {
            self.menu = Some(Menu::new(What::Add { from: Some(from) }, now, at));
            return None;
        };
        let node = graph::node(story, to)?;
        match from {
            End::Flow(id, pin) => {
                if to == id {
                    // Let go where it began, unless it was led to the input.
                    let input = self.boxes.get(to)?.input(node.at)?;
                    if view.to_window(input).distance(now) > 2.0 * REACH {
                        return None;
                    }
                }
                if let Err(refused) = graph::connect(story, (id, pin), to) {
                    return said(refused);
                }
                look.choose([]);
                look.line = Some(Wire::Flow(id, pin));
                None
            }
            End::Slot(id, _) | End::Gives(id) if id == to => None,
            End::Slot(id, slot) => self.attach(story, look, (id, slot), to, (now, at)),
            End::Gives(value) => {
                let slot = self.slot_near(story, to, value, at)?;
                match slot {
                    Ok(slot) => self.attach(story, look, (to, slot), value, (now, at)),
                    Err(words) => Some(words),
                }
            }
        }
    }

    /// The slot of a box that a line from a value box is meant for: the one it
    /// was let go on, or the nearest one that it fits. Else why there is none.
    fn slot_near(
        &self,
        story: &StoryFile,
        to: NodeId,
        value: NodeId,
        at: Pos2,
    ) -> Option<Result<SlotAt, String>> {
        let node = graph::node(story, to)?;
        let drawn = self.boxes.get(to)?;
        let inside = at - corner(node.at);
        let on = drawn.field(inside).and_then(|place| match place.field {
            Field::Slot(at) => Some(at),
            _ => None,
        });
        let by = |place: Vec2| (place - inside).length();
        let pins = drawn.slots.iter().filter(|(.., place)| by(*place) <= 12.0);
        let pin = pins.min_by(|a, b| by(a.2).total_cmp(&by(b.2)));
        if let Some(slot) = pin.map(|(slot, ..)| *slot).or(on) {
            return Some(match story.can_plug(to, slot, value) {
                Ok(()) => Ok(slot),
                Err(unfit) => Err(unfit.to_string()),
            });
        }
        let gives = graph::node(story, value)?.kind.gives()?;
        let slots = drawn.slots.iter().filter(|(_, takes, _)| *takes == gives);
        let mut slots: Vec<_> = slots.collect();
        slots.sort_by(|a, b| by(a.2).total_cmp(&by(b.2)));
        let fits = slots
            .iter()
            .find(|(slot, ..)| story.can_plug(to, *slot, value).is_ok());
        if let Some((slot, ..)) = fits {
            return Some(Ok(*slot));
        }
        let first = slots.first().map(|(slot, ..)| *slot);
        let why = first.and_then(|slot| story.can_plug(to, slot, value).err());
        Some(Err(why.map_or_else(
            || format!("This box has no slot for {gives}."),
            |why| why.to_string(),
        )))
    }

    /// Attaches a value box to a slot, or asks what is to become of the
    /// condition that is there. `at`: in the window and on the canvas.
    fn attach(
        &mut self,
        story: &mut StoryFile,
        look: &mut Look,
        pin: (NodeId, SlotAt),
        logic: NodeId,
        at: (Pos2, Pos2),
    ) -> Option<String> {
        let now = graph::node(story, pin.0).and_then(|node| graph::fed(&node.kind, pin.1));
        if now == Some(logic) {
            return None;
        }
        if graph::is_taken(story, pin) && story.can_plug(pin.0, pin.1, logic).is_ok() {
            self.menu = Some(Menu::new(What::Join { pin, logic }, at.0, at.1));
            return None;
        }
        if let Err(refused) = graph::attach(story, pin, logic) {
            return said(refused);
        }
        look.choose([]);
        let node = graph::node(story, pin.0)?;
        let slot = if graph::fed(&node.kind, pin.1) == Some(logic) {
            Some(pin.1)
        } else {
            // An "and" always takes it at its last pin.
            let mut lines = graph::attached(&node.kind);
            lines.find(|(_, id)| *id == logic).map(|(slot, _)| slot)
        };
        look.line = slot.map(|slot| Wire::Value(pin.0, slot));
        None
    }

    /// A written value was dragged off its slot: it becomes a box where it was
    /// let go.
    fn drop_value(
        &mut self,
        history: &mut History,
        look: &mut Look,
        view: View,
        (id, slot): (NodeId, SlotAt),
        now: Pos2,
    ) -> Option<String> {
        let at = view.to_canvas(now);
        let story = &mut history.story;
        let on = story.nodes.iter().find(|node| {
            let drawn = self.boxes.get(node.id);
            drawn.is_some_and(|drawn| drawn.rect(node.at).contains(at))
        });
        if let Some(on) = on {
            // Back where it was: nothing was meant.
            let words = "Let it go beside the boxes, and it becomes a box of its own.";
            return (on.id != id).then(|| words.to_owned());
        }
        let kind = graph::boxed(story, id, slot)?;
        let place = place(at, Some(End::Slot(id, slot)), &kind);
        if story.same_written(id, slot).len() > 1 {
            let what = What::Same {
                id,
                at: slot,
                place,
            };
            self.menu = Some(Menu::new(what, now, at));
            return None;
        }
        match graph::turn(story, (id, slot), false, place) {
            Ok(new) => {
                look.choose([new]);
                None
            }
            Err(refused) => said(refused),
        }
    }

    /// A field was clicked.
    fn use_field(
        &mut self,
        story: &mut StoryFile,
        look: &mut Look,
        around: &Around,
        view: View,
        id: NodeId,
        field: Field,
    ) {
        let place = self.boxes.get(id).and_then(|drawn| {
            let place = drawn.fields.iter().find(|place| place.field == field)?;
            Some((place.rect, place.shown.looks))
        });
        let (Some((rect, looks)), Some(node)) = (place, graph::node_mut(story, id)) else {
            return;
        };
        let rect = view.rect(rect.translate(corner(node.at).to_vec2()));
        match (looks, field) {
            (Looks::Fed(..), Field::Slot(at)) => {
                look.choose([]);
                look.line = Some(Wire::Value(id, at));
            }
            (Looks::Button, _) => {
                let defaults = around.words.facts.defaults();
                graph_add(&mut node.kind, field, &defaults);
            }
            _ => {
                self.menu = Menu::at_field(id, field, looks, rect, view.scale, &node.kind);
            }
        }
    }

    /// Where the menu of a field stands: for what is asked by the command line.
    pub fn open_field(&mut self, story: &StoryFile, view: View, id: NodeId, field: Field) {
        let node = graph::node(story, id);
        let drawn = self.boxes.get(id);
        if let Some((node, drawn)) = node.zip(drawn) {
            if let Some(place) = drawn.fields.iter().find(|place| place.field == field) {
                let rect = view.rect(place.rect.translate(corner(node.at).to_vec2()));
                let looks = place.shown.looks;
                self.menu = Menu::at_field(id, field, looks, rect, view.scale, &node.kind);
            }
        }
    }

    /// Where the lanes are named: lines rather go around that.
    fn titles(&self, story: &StoryFile) -> Vec<Rect> {
        let lanes = self.plan.lanes.iter().zip(&self.lanes);
        let titles = lanes.map(|(lane, frame)| {
            let by = 12.0 + title_after(story, lane, *frame);
            #[expect(clippy::cast_precision_loss, reason = "they are short")]
            let wide = lane.title.len() as f32 * 8.4;
            let wide = wide.min(frame.width() - by - 12.0).max(1.0);
            // So that no line runs along the frame.
            Rect::from_min_max(
                frame.min + vec2(by, -8.0),
                frame.min + vec2(by + wide, 33.0),
            )
        });
        titles.collect()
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
        let nodes = story.nodes.iter();
        let nodes = nodes.filter(|node| wanted(&node.id) && !self.folds.hides(node.id));
        let rects =
            nodes.map(|node| Rect::from_min_size(corner(node.at), self.boxes.size(node.id)));
        let lanes = self.lanes.iter().copied();
        let blocks = self.folds.blocks.iter().map(|block| block.rect);
        let frames = self.frames.iter().map(|(_, frame)| *frame);
        let notes = story.canvas.notes.iter().map(ground::note_rect);
        let lanes = lanes.chain(blocks).chain(frames).chain(notes);
        let lanes = lanes.filter(|_| all);
        let part = match frame {
            Frame::Part(part) | Frame::Show(part) => Some(part),
            _ => rects.chain(lanes).reduce(Rect::union),
        };
        let Some(bounds) = part else {
            return view;
        };
        if frame == Frame::Reveal {
            let shown = view.rect(bounds);
            // The small map must not lie over it either.
            let map = self.small_map(story, view);
            let is_free = map.is_none_or(|map| !map.rect.intersects(shown));
            let is_inside = self.space.shrink(20.0).contains_rect(shown);
            if is_inside && is_free && view.scale >= 0.55 {
                return view;
            }
            view.scale = view.scale.max(0.9);
        } else if let Frame::Show(_) = frame {
            let shown = view.rect(bounds);
            let seen = shown.intersect(self.space.shrink(10.0));
            if seen.is_positive() && seen.area() > 0.6 * shown.area() {
                return view;
            }
            let room = self.space.shrink(40.0).size().max(vec2(64.0, 64.0));
            let fit = (room.x / bounds.width()).min(room.y / bounds.height());
            view.scale = view.scale.min(fit).max(0.1);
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
        let map = self.small_map(story, view);
        if map.is_some_and(|map| map.rect.contains(at)) {
            return Under::Map;
        }
        let point = view.to_canvas(at);
        if let Some(on) = self.under_block(point) {
            return on;
        }
        let reach = REACH / view.scale;
        let nodes = story.nodes.iter().rev();
        for node in nodes.filter(|node| !self.folds.hides(node.id)) {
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
            let slots = slots.map(|(slot, _, at)| (Under::Slot(node.id, *slot), place + *at));
            let gives = drawn.gives(node.at).map(|at| (Under::Gives(node.id), at));
            let pins = outputs.chain(slots).chain(gives);
            let pins = pins.map(|(pin, at)| (pin, at.distance(point)));
            let field = drawn.field(point - place);
            // Not half of the box when it is small on the monitor, and not
            // what is beside it.
            let reach = reach.min(if field.is_some() { 7.0 } else { 16.0 });
            let near = pins.filter(|(_, by)| *by <= reach);
            if let Some((pin, _)) = near.min_by(|a, b| a.1.total_cmp(&b.1)) {
                return pin;
            }
            if let Some(field) = field.filter(|_| view.scale >= USABLE) {
                return Under::Field(node.id, field.field);
            }
            if rect.contains(point) {
                return Under::Box(node.id);
            }
        }
        if let Some(on) = self.under_title(point) {
            return on;
        }
        if let Some(line) = self.ways.near(point, 6.0 / view.scale) {
            return Under::Line(line);
        }
        self.under_note(story, point).unwrap_or(Under::Nothing)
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
        self.draw_groups(painter, scene);
        self.draw_notes(painter, story, look, view);
        let visible = Rect::from_min_max(
            view.to_canvas(self.space.min),
            view.to_canvas(self.space.max),
        );
        let ats: HashMap<NodeId, [i32; 2]> = story.nodes.iter().map(|n| (n.id, n.at)).collect();
        self.draw_quest_line(painter, view, &ats);
        let flows = graph::flows(story);

        for node in &story.nodes {
            for (pin, to) in graph::outputs(&node.kind) {
                let (Some(from), Some(end)) = (self.boxes.get(node.id), self.boxes.get(to)) else {
                    continue;
                };
                let line = Wire::Flow(node.id, pin);
                let Some(points) = self.ways.get(line) else {
                    continue;
                };
                if !is_visible(points, visible) {
                    continue;
                }
                let flow = flows.get(&node.id).copied().unwrap_or_default();
                let (mut color, dashed) = line_color(from, end, flow);
                let mut width = 2.0;
                let went = around.lit.is_some_and(|l| l.ways.contains(&(node.id, to)));
                if went {
                    (color, width) = (LIT, 4.0);
                }
                if look.line == Some(line) {
                    (color, width) = (CHOSEN, 3.5);
                } else if hovered == Under::Line(line) {
                    width = 3.5;
                }
                curve(painter, view.path(points), color, width, dashed && !went);
            }
        }
        let tree = self.lit_tree(story, look, hovered);
        for node in &story.nodes {
            for (slot, value) in graph::attached(&node.kind) {
                let line = Wire::Value(node.id, slot);
                let type_ = self.boxes.get(value).and_then(|drawn| drawn.type_);
                let (Some(points), Some(type_)) = (self.ways.get(line), type_) else {
                    continue;
                };
                if !is_visible(points, visible) {
                    continue;
                }
                let says = around.lit.and_then(|lit| lit.values.get(&value));
                let mut color = value_color(type_, says);
                let mut width = 1.7;
                let whole = tree.pin == Some((node.id, slot)) || tree.boxes.contains(&node.id);
                if whole && tree.boxes.contains(&value) {
                    width = 3.0;
                    color = color.lerp_to_gamma(Color32::WHITE, 0.35);
                }
                if look.line == Some(line) {
                    (color, width) = (CHOSEN, 3.0);
                } else if hovered == Under::Line(line) {
                    width = 3.0;
                }
                dotted(painter, &view.path(points), color, width);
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
        self.draw_group_names(painter, scene);
        self.draw_blocks(painter, scene, ppp);
        for (drawn, node) in self.boxes.all.iter().zip(&story.nodes) {
            let rect = drawn.rect(node.at);
            if self.folds.hides(node.id) || !rect.expand(60.0).intersects(visible) {
                continue;
            }
            let style = Style {
                chosen: look.chosen.contains(&drawn.id),
                hovered: hovered == Under::Box(drawn.id),
                problem: marks.get(&drawn.id).copied(),
                visited: around.lit.is_some_and(|l| l.visited.contains(&drawn.id)),
                current: around.lit.is_some_and(|l| l.current == Some(drawn.id)),
                in_tree: tree.boxes.contains(&drawn.id),
                answer: around
                    .lit
                    .and_then(|lit| lit.values.get(&drawn.id))
                    .and_then(|says| says.yes),
            };
            let closed = around.lit.is_some_and(|l| l.closed.contains_key(&drawn.id));
            // Those that are not offered now step back.
            let mut painter = painter.clone();
            let fits = match &self.drag {
                Some(Drag::Line { from, fits }) => {
                    let (End::Flow(id, _) | End::Slot(id, _) | End::Gives(id)) = from;
                    *id == drawn.id || fits.boxes.contains(&drawn.id)
                }
                _ => true,
            };
            if closed && !style.chosen || !fits {
                painter.set_opacity(0.4);
            }
            let painter = &painter;
            let number = self.plan.number(drawn.id);
            let title = number.map(|number| format!("{} {number}", drawn.title));
            let title = title.as_ref().unwrap_or(&drawn.title);
            let field = match hovered {
                Under::Field(id, field) if id == drawn.id => Some(field),
                _ => None,
            };
            paint::draw(painter, drawn, title, node.at, view, ppp, &style, field);
            for (output, at) in &drawn.outputs {
                let at = view.to_window(corner(node.at) + *at);
                let leads = graph::target(&node.kind, *output).is_some();
                let hot = hovered == Under::Output(drawn.id, *output);
                pin(painter, at, view.scale, leads, hot);
            }
            if let Some(at) = drawn.input(node.at) {
                let wanted = matches!(
                    &self.drag,
                    Some(Drag::Line { from: End::Flow(id, _), .. }) if *id != drawn.id
                );
                pin(painter, view.to_window(at), view.scale, true, wanted);
            }
            self.draw_slots(painter, scene, drawn, node, &tree, ppp);
        }
        if view.scale < SMALL {
            self.draw_lane_titles(painter, scene);
        }
        self.draw_values(painter, scene, &ats, visible);
        self.draw_new_line(painter, scene, &ats);
        self.legend(painter);
        self.draw_map(painter, scene);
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
            (Under::Slot(id, slot) | Under::Line(Wire::Value(id, slot)), _)
            | (_, Some(Wire::Value(id, slot))) => Some((id, slot)),
            _ => None,
        };
        let root = match (hovered, line) {
            (Under::Gives(id), _) => Some(id),
            (_, Some((id, slot))) => {
                graph::node(story, id).and_then(|node| graph::fed(&node.kind, slot))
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
            let small = view.scale < SMALL;
            let after = if small {
                0.0
            } else {
                title_after(scene.story, lane, *frame)
            };
            let first = frame.left() + 12.0;
            let begins = pos2(first + after, frame.top() + if small { 0.0 } else { 22.0 });
            let most = (frame.width() - 160.0).clamp(0.0, 160.0);
            let by = (self.ways.beside(begins, most) - first) * view.scale;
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
            let rect = |id: &NodeId| match self.folds.block_of(*id) {
                Some(block) => Some(block.rect),
                None => Some(self.boxes.get(*id)?.rect(*ats.get(id)?)),
            };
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

    /// The pins for values of a box.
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
        // While a line is drawn, only those light up at which it may end.
        let drawing = match &self.drag {
            Some(Drag::Line { from, fits }) => Some((*from, fits)),
            _ => None,
        };
        let values = scene.around.lit.map(|lit| &lit.values);
        let always = paint::font(11.0, view.scale, ppp);
        for (slot, type_, at) in &drawn.slots {
            let at = view.to_window(corner(node.at) + *at);
            let fed = graph::fed(&node.kind, *slot);
            let light = match drawing {
                Some((End::Slot(id, from), _)) if (id, from) == (node.id, *slot) => Light::Hot,
                Some((_, fits)) if fits.slots.contains(&(node.id, *slot)) => Light::Fits,
                Some(_) => Light::Dim,
                None if scene.hovered == Under::Slot(node.id, *slot)
                    || tree.pin == Some((node.id, *slot)) && fed.is_some() =>
                {
                    Light::Hot
                }
                None => Light::Normal,
            };
            let yes_no = *type_ == SlotType::YesNo;
            let color = match (fed, values) {
                (Some(fed), Some(values)) => value_color(*type_, values.get(&fed)),
                // Without a condition it is always possible.
                (None, Some(_)) if yes_no && !matches!(slot, SlotAt::Input(_)) => YES,
                _ => type_color(*type_),
            };
            paint::mark(painter, at, view.scale, *type_, color, fed.is_some(), light);
            let (Some(font), None) = (always.clone(), fed) else {
                continue;
            };
            let gray = Color32::from_rgb(158, 140, 190);
            let by = boxes::BY_PIN * view.scale;
            let (at, side) = match slot {
                SlotAt::When => (at + vec2(by, -1.0), Align2::LEFT_CENTER),
                SlotAt::Answer(_) => (at - vec2(by, 0.0), Align2::RIGHT_CENTER),
                _ => continue,
            };
            painter.text(at, side, "always", font, gray);
        }
        if let (Some(at), Some(type_)) = (drawn.gives(node.at), drawn.type_) {
            let says = values.and_then(|values| values.get(&node.id));
            let light = match drawing {
                Some((End::Gives(id), _)) if id == node.id => Light::Hot,
                Some((End::Slot(..), fits)) if fits.boxes.contains(&node.id) => Light::Fits,
                Some(_) => Light::Dim,
                None if scene.hovered == Under::Gives(node.id) => Light::Hot,
                None => Light::Normal,
            };
            let at = view.to_window(at);
            let color = value_color(type_, says);
            let used = tree.used.contains(&node.id);
            paint::mark(painter, at, view.scale, type_, color, used, light);
        }
    }

    /// What every value is for the pretended character: on its box, and on the
    /// lines that are long enough to have room for it.
    fn draw_values(
        &self,
        painter: &Painter,
        scene: &Scene,
        ats: &HashMap<NodeId, [i32; 2]>,
        visible: Rect,
    ) {
        let view = scene.view;
        let Some(lit) = scene.around.lit.filter(|_| view.scale >= 0.3) else {
            return;
        };
        let shown = || {
            let all = self.boxes.all.iter();
            all.filter(|drawn| !self.folds.hides(drawn.id))
        };
        for node in &scene.story.nodes {
            for (slot, value) in graph::attached(&node.kind) {
                let type_ = self.boxes.get(value).and_then(|drawn| drawn.type_);
                let way = self.ways.get(Wire::Value(node.id, slot));
                let (Some(says), Some(type_), Some(way)) = (lit.values.get(&value), type_, way)
                else {
                    continue;
                };
                if !is_visible(way, visible) {
                    continue;
                }
                let color = value_color(type_, Some(says));
                let (length, middle) = ways::middle(way);
                let wide = paint::chip_width(painter, &says.text, view.scale);
                // Not on a box: it would cover its words.
                let there = vec2(wide, 18.0 * view.scale) / view.scale;
                let there = Rect::from_center_size(middle, there);
                let covers = shown().any(|drawn| {
                    let at = ats.get(&drawn.id);
                    at.is_some_and(|at| drawn.rect(*at).intersects(there))
                });
                if length * view.scale > wide + 20.0 && !covers {
                    chip(
                        painter,
                        view.to_window(middle),
                        &says.text,
                        color,
                        view.scale,
                    );
                    continue;
                }
                if self.folds.hides(node.id) {
                    continue;
                }
                // At the end of the field that it feeds.
                let Some(drawn) = self.boxes.get(node.id) else {
                    continue;
                };
                let mut fields = drawn.fields.iter();
                if let Some(place) = fields.find(|place| {
                    // Not again what stands there.
                    place.field == Field::Slot(slot) && place.shown.text != says.text
                }) {
                    let right = corner(node.at) + place.rect.right_center().to_vec2();
                    let at = view.to_window(right) - vec2(wide * 0.5 - 4.0, 0.0);
                    chip(painter, at, &says.text, color, view.scale);
                }
            }
        }
        for drawn in shown() {
            let (Some(at), Some(says), Some(type_)) =
                (ats.get(&drawn.id), lit.values.get(&drawn.id), drawn.type_)
            else {
                continue;
            };
            // What it holds stands on it.
            let node = graph::node(scene.story, drawn.id);
            if node.is_some_and(|node| node.kind.is_constant()) {
                continue;
            }
            let rect = drawn.rect(*at);
            if rect.expand(60.0).intersects(visible) {
                let color = value_color(type_, Some(says));
                let wide = paint::chip_width(painter, &says.text, view.scale);
                let at = view.to_window(rect.left_bottom()) + vec2(wide * 0.5 + 8.0, 1.0);
                chip(painter, at, &says.text, color, view.scale);
            }
        }
    }

    /// The line that is being drawn, or that waits for a new box.
    fn draw_new_line(&self, painter: &Painter, scene: &Scene, ats: &HashMap<NodeId, [i32; 2]>) {
        let view = scene.view;
        let (from, to, waits) = match (&self.drag, self.pointer, &self.menu) {
            (Some(Drag::Line { from, .. }), Some(at), _) => (*from, at, false),
            (Some(Drag::Value { from: (id, slot) }), Some(at), _) => {
                let node = graph::node(scene.story, *id);
                let place = self.boxes.get(*id).zip(node).and_then(|(drawn, node)| {
                    let mut fields = drawn.fields.iter();
                    let place = fields.find(|place| place.field == Field::Slot(*slot))?;
                    Some((place, node.kind.slot(*slot)?.takes, node.at))
                });
                if let Some((place, type_, box_at)) = place {
                    let color = type_color(type_);
                    let from = place.rect.left_center() + corner(box_at).to_vec2();
                    let line = [view.to_window(at), view.to_window(from)];
                    dotted(painter, &line, color, 2.0);
                    chip(painter, line[0], &place.shown.text, color, view.scale);
                }
                return;
            }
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
                        Some(loose(start, Side::Below, end, ways::comes_from(pin.1)))
                    });
                    if let Some(points) = line {
                        dotted(painter, &view.path(&points), CHOSEN, 3.0);
                    }
                    return;
                }
                _ => return,
            },
            _ => return,
        };
        let place = |id: NodeId| Some((self.boxes.get(id)?, *ats.get(&id)?));
        let mut color = CHOSEN;
        let points = match from {
            End::Flow(id, pin) => {
                let start = place(id).and_then(|(drawn, at)| drawn.output(at, pin));
                let side = match pin {
                    Pin::Done => Side::Below,
                    _ => Side::Right,
                };
                start.map(|start| loose(start, side, to, Side::Left))
            }
            End::Slot(id, slot) => place(id).and_then(|(drawn, at)| {
                let known = drawn.slots.iter().find(|(known, ..)| *known == slot);
                let yes_no = known.is_some_and(|(_, type_, _)| *type_ == SlotType::YesNo);
                color = known.map_or(CHOSEN, |(_, type_, _)| type_color(*type_));
                let side = if yes_no { Side::Below } else { Side::Right };
                let end = drawn.slot(at, slot)?;
                Some(loose(to, side, end, ways::comes_from(slot)))
            }),
            End::Gives(id) => place(id).and_then(|(drawn, at)| {
                color = drawn.type_.map_or(CHOSEN, type_color);
                let side = ways::gives_to(drawn);
                let into = match side {
                    Side::Below => Side::Above,
                    _ => Side::Left,
                };
                Some(loose(drawn.gives(at)?, side, to, into))
            }),
        };
        let Some(points) = points.map(|points| view.path(&points)) else {
            return;
        };
        if matches!(from, End::Flow(..)) {
            curve(painter, points, color, 2.5, waits);
        } else {
            dotted(painter, &points, color, 2.5);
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
        painter.rect_filled(strip, 0.0, PAPER);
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
        let mut words = Rect::from_min_size(at, Vec2::ZERO);
        for (type_, what) in VALUES {
            let end = at + vec2(20.0, 0.0);
            let color = type_color(type_);
            dotted(painter, &[at, end], color, 1.8);
            paint::mark(painter, end, 1.0, type_, color, true, Light::Normal);
            words = painter.text(
                end + vec2(10.0, 0.0),
                Align2::LEFT_CENTER,
                what,
                FontId::proportional(12.0),
                Color32::from_gray(165),
            );
            at.x = words.right() + 16.0;
        }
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
        let says = |id: NodeId| around.lit.and_then(|lit| lit.values.get(&id));
        let now = |ui: &mut Ui, says: &Says| {
            let words = format!("For the pretended character: {}", says.text);
            match says.yes {
                Some(yes) => ui.colored_label(if yes { YES } else { NO }, words),
                None => ui.strong(words),
            };
        };
        let (id, slot) = match on {
            Under::Slot(id, slot) | Under::Line(Wire::Value(id, slot)) => (id, Some(slot)),
            Under::Field(id, Field::Slot(slot)) => (id, Some(slot)),
            Under::Box(id) | Under::Gives(id) => (id, None),
            _ => return,
        };
        let Some(node) = graph::node(story, id) else {
            return;
        };
        if let Some(info) = slot.and_then(|slot| node.kind.slot(slot)) {
            let fed = graph::fed(&node.kind, info.at);
            let words = around.words.plain().slot(&info);
            let boxed = !story.same_written(id, info.at).is_empty();
            let on_pin = !matches!(on, Under::Field(..));
            response.clone().on_hover_ui_at_pointer(|ui| {
                ui.set_max_width(420.0);
                match (info.takes, fed) {
                    (SlotType::YesNo, None) => {
                        ui.label(match info.at {
                            SlotAt::Input(_) => "Free: attach one more condition here.",
                            _ => "Always. Drag from here to ask for something.",
                        });
                    }
                    (SlotType::YesNo, Some(_)) => {
                        if !matches!(info.at, SlotAt::Input(_)) {
                            ui.strong("Only if");
                        }
                        ui.label(words);
                    }
                    (takes, fed) => {
                        let name = fields::slot_name(&node.kind, info.at);
                        ui.strong(words::capital(&name));
                        ui.label(words);
                        let has_boxes = boxes::has_boxes(takes);
                        if fed.is_some() {
                            ui.weak("A box gives it. Right click for what can be done.");
                        } else if on_pin {
                            ui.weak(format!("Drag from here to a box that gives {takes}."));
                        } else if boxed {
                            ui.weak("Click to change it. Drag it off to make a box of it.");
                        } else if has_boxes {
                            ui.weak("Click to choose.");
                        }
                        if info.constant && has_boxes {
                            ui.weak(
                                "It has to be known when the story is loaded: only a box in \
                                 which it is chosen or written fits.",
                            );
                        }
                    }
                }
                if let Some(says) = fed.and_then(says) {
                    now(ui, says);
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
            if let Some(says) = says(id) {
                now(ui, says);
            }
            if let Some(why) = around.lit.and_then(|lit| lit.closed.get(&id)) {
                ui.colored_label(NO, format!("Not offered now: {why}"));
            }
            if node.kind.is_value() {
                ui.label(around.words.brief(&node.kind));
            } else {
                if let Some(during) = graph::during(&node.kind).filter(|_| self.plan.quest) {
                    ui.weak(around.words.during(during));
                }
                for (tone, text) in &content.lines() {
                    match tone {
                        Tone::Condition => ui.weak(text),
                        _ => ui.label(text),
                    };
                }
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

/// Where a group or a note is. A folded group is where its boxes are, too.
pub fn place_of(story: &StoryFile, on: Extra) -> Option<Rect> {
    match on {
        Extra::Note(id) => {
            let mut notes = story.canvas.notes.iter();
            notes.find(|note| note.id == id).map(ground::note_rect)
        }
        Extra::Group(id) => {
            let group = story.canvas.groups.iter().find(|group| group.id == id)?;
            let nodes = story.nodes.iter();
            let nodes = nodes.filter(|node| group.nodes.contains(&node.id));
            let rects = nodes.map(|node| Rect::from_min_size(corner(node.at), vec2(WIDTH, 100.0)));
            rects.reduce(Rect::union)
        }
    }
}

/// Folds a group, or unfolds it.
pub fn fold(story: &mut StoryFile, look: &mut Look, id: u32) {
    let mut groups = story.canvas.groups.iter_mut();
    if let Some(group) = groups.find(|group| group.id == id) {
        // One that was only looked into folds again without a change.
        if !(group.folded && look.open.remove(&id)) {
            group.folded = !group.folded;
        }
        look.choose_extra(Extra::Group(id));
    }
}

/// Moves a note or changes its size. `start`: its place or its size before.
fn move_note(note: &mut story::Note, start: [i32; 2], by: Vec2, size: bool, snap: bool) {
    #[expect(clippy::cast_possible_truncation, reason = "a cast stops at the ends")]
    let to = [
        start[0].saturating_add(by.x.round() as i32),
        start[1].saturating_add(by.y.round() as i32),
    ];
    let to = if snap { graph::on_grid(to) } else { to };
    if size {
        let [wide, high] = ground::LEAST_NOTE;
        note.size = [to[0].max(wide), to[1].max(high)];
    } else {
        note.at = to;
    }
}

/// Words for whoever tried it, if there are any.
fn said(refused: Refused) -> Option<String> {
    Some(refused.words()).filter(|words| !words.is_empty())
}

/// One more item to take or give.
fn graph_add(kind: &mut Kind, field: Field, defaults: &graph::Defaults) {
    fields::add_item(kind, field, defaults);
}

/// The colour of a value: in a try-out green for yes and red for no.
fn value_color(type_: SlotType, says: Option<&Says>) -> Color32 {
    match says.and_then(|says| says.yes) {
        Some(true) => YES,
        Some(false) => NO,
        None => type_color(type_),
    }
}

fn is_visible(points: &[Pos2], visible: Rect) -> bool {
    Rect::from_points(points).expand(10.0).intersects(visible)
}

/// A line that hangs in the air at one end.
fn loose(from: Pos2, side: Side, to: Pos2, into: Side) -> Vec<Pos2> {
    let tip = |at, side| Tip {
        at,
        side,
        straight: 0.0,
    };
    draft(&Want {
        from: tip(from, side),
        to: tip(to, into),
        apart: 0.0,
        ends: (NodeId(0), None),
    })
}

/// How far in the title of a lane begins: to the right of the line that comes
/// down from the stage.
fn title_after(story: &StoryFile, lane: &plan::Lane, frame: Rect) -> f32 {
    let Part::Stage(id) = lane.part else {
        return 0.0;
    };
    let stage = story.node(id).filter(|_| !lane.follows.is_empty());
    stage.map_or(0.0, |stage| {
        let line = corner(stage.at).x + boxes::DONE;
        (line + 6.0 - frame.left()).clamp(0.0, (frame.width() - 160.0).max(0.0))
    })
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
    /// The group that they would go into.
    into_group: Option<u32>,
}

/// Conditions that are shown together.
struct Tree {
    pin: Option<(NodeId, SlotAt)>,
    boxes: BTreeSet<NodeId>,
    /// All value boxes of the story that something needs.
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

/// Where a copy of boxes goes: so that the middle of them is at `to`.
pub fn paste_by(clip: Rect, to: Pos2) -> [i32; 2] {
    let by = to - clip.center();
    #[expect(clippy::cast_possible_truncation, reason = "a cast stops at the ends")]
    let by = [by.x.round() as i32, by.y.round() as i32];
    graph::on_grid(by)
}

/// The place on the grid for a new box, so that the line ends at `at` that was
/// drawn there.
pub fn place(at: Pos2, from: Option<End>, kind: &Kind) -> [i32; 2] {
    let by = match from {
        // Where it gives what is wanted.
        Some(End::Slot(..)) => boxes::gives_at(kind).unwrap_or_default(),
        // In the middle of the title.
        Some(End::Flow(..)) => vec2(0.0, HEAD * 0.5),
        Some(End::Gives(_)) => match boxes::small_size(kind) {
            Some(size) if matches!(kind.gives(), Some(SlotType::YesNo)) => vec2(size.x * 0.5, 0.0),
            Some(_) => vec2(0.0, 15.0),
            None => vec2(WIDTH * 0.25, 0.0),
        },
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
