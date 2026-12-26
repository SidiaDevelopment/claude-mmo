//! How big the boxes of a story are and what is written in them where. All in
//! the measure of the canvas, at a zoom of 1.

use std::collections::HashMap;

use engine::egui::{
    pos2,
    text::{LayoutJob, TextWrapping},
    vec2, Color32, FontId, Painter, Pos2, Rect, TextFormat, Vec2,
};
use story::file::{Kind, Node, Var};
use story::NodeId;

use super::graph::{has_input, is_plain, offer, slots, Group, Pin, Slot};
use super::words::{Tone, Words};

pub const WIDTH: f32 = 200.0;
/// A stage stands out: it is what the quest is made of.
const STAGE_WIDTH: f32 = 280.0;
const CHECK_WIDTH: f32 = 160.0;
/// How far the output at the lower edge of a stage is from its left.
pub const DONE: f32 = 40.0;
/// The bar with the title. Its middle is where lines arrive.
pub const HEAD: f32 = 24.0;
const STAGE_HEAD: f32 = 30.0;
/// Room at the left and right of the texts.
pub const PAD: f32 = 10.0;
/// How far a condition pin is outside of the edge of its box, so that it is
/// never on a word or on a pin for flow lines.
pub const PIN_OUT: f32 = 7.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Step,
    Stage,
    Logic,
}

impl Shape {
    fn of(kind: &Kind) -> Self {
        match kind {
            Kind::Stage { .. } => Self::Stage,
            kind if kind.is_value() => Self::Logic,
            _ => Self::Step,
        }
    }

    pub fn title_size(self) -> f32 {
        match self {
            Self::Step => 13.0,
            Self::Stage => 16.0,
            Self::Logic => 15.0,
        }
    }

    pub fn text_size(self) -> f32 {
        match self {
            Self::Stage => 14.0,
            _ => 12.0,
        }
    }

    pub fn head(self) -> f32 {
        match self {
            Self::Step => HEAD,
            Self::Stage => STAGE_HEAD,
            Self::Logic => 0.0,
        }
    }
}

/// A line of text in a box, with the middle of its height.
#[derive(Clone)]
pub struct Row {
    pub tone: Tone,
    pub text: String,
    pub y: f32,
}

/// Pins are given by their place from the corner of the box.
#[derive(Clone)]
pub struct Drawn {
    pub id: NodeId,
    pub group: Group,
    pub shape: Shape,
    /// Empty for a check: its sentence says it all.
    pub title: String,
    pub entry: bool,
    pub size: Vec2,
    pub rows: Vec<Row>,
    /// What the outputs are called.
    pub names: Vec<Row>,
    pub outputs: Vec<(Pin, Vec2)>,
    /// The condition pins.
    pub slots: Vec<(Slot, Vec2)>,
    input: Option<Vec2>,
    /// Where a logic box says yes or no.
    gives: Option<Vec2>,
}

impl Drawn {
    pub fn rect(&self, at: [i32; 2]) -> Rect {
        Rect::from_min_size(corner(at), self.size)
    }

    /// Where the line of an output begins.
    pub fn output(&self, at: [i32; 2], pin: Pin) -> Option<Pos2> {
        let (_, output) = self.outputs.iter().find(|(output, _)| *output == pin)?;
        Some(corner(at) + *output)
    }

    /// Where lines to it end. An entry has no such place, and no logic box.
    pub fn input(&self, at: [i32; 2]) -> Option<Pos2> {
        self.input.map(|input| corner(at) + input)
    }

    pub fn slot(&self, at: [i32; 2], slot: Slot) -> Option<Pos2> {
        let (_, place) = self.slots.iter().find(|(known, _)| *known == slot)?;
        Some(corner(at) + *place)
    }

    pub fn gives(&self, at: [i32; 2]) -> Option<Pos2> {
        self.gives.map(|gives| corner(at) + gives)
    }
}

#[expect(clippy::cast_precision_loss, reason = "a canvas is not that big")]
pub fn corner(at: [i32; 2]) -> Pos2 {
    pos2(at[0] as f32, at[1] as f32)
}

/// A text broken into lines that are not wider than a box.
fn lines(painter: &Painter, text: &str, size: f32, width: f32, most: usize) -> Vec<String> {
    let format = TextFormat::simple(FontId::proportional(size), Color32::WHITE);
    let mut job = LayoutJob::single_section(text.to_owned(), format);
    job.wrap = TextWrapping {
        max_width: width,
        max_rows: most,
        break_anywhere: most == 1,
        ..TextWrapping::default()
    };
    let galley = painter.layout_job(job);
    galley.rows.iter().map(|row| row.text()).collect()
}

/// Puts texts below each other.
struct Writer<'a> {
    painter: &'a Painter,
    size: f32,
    width: f32,
    y: f32,
}

impl Writer<'_> {
    /// Returns the middle of what was written.
    fn put(&mut self, rows: &mut Vec<Row>, tone: Tone, text: &str, most: usize) -> f32 {
        let (top, line) = (self.y, self.size + 3.0);
        for text in lines(self.painter, text, self.size, self.width, most) {
            let y = self.y + line * 0.5;
            rows.push(Row { tone, text, y });
            self.y += line;
        }
        let middle = (top + self.y) * 0.5;
        self.y += 3.0;
        middle
    }
}

fn measure(painter: &Painter, node: &Node, words: Words) -> Drawn {
    let content = words.content(&node.kind);
    let shape = Shape::of(&node.kind);
    let slots = slots(&node.kind);
    let width = match (&node.kind, shape) {
        (kind, _) if is_plain(kind) => CHECK_WIDTH,
        // Whole steps of 40, so that its middle is on the grid like that of
        // the box it belongs to.
        #[expect(clippy::cast_precision_loss, reason = "there are at most 32")]
        (_, Shape::Logic) => ((slots.len() as f32 * 22.0 + 20.0) / 40.0).ceil().max(3.0) * 40.0,
        (_, Shape::Stage) => STAGE_WIDTH,
        _ => WIDTH,
    };
    let mut writer = Writer {
        painter,
        size: shape.text_size(),
        width: width - 2.0 * PAD,
        y: shape.head() + 5.0,
    };
    let mut rows = Vec::new();
    let title = match &node.kind {
        kind if is_plain(kind) => String::new(),
        _ => content.title,
    };
    if shape == Shape::Logic {
        // Beside the slanted corners.
        writer.width -= 8.0;
        writer.y = if title.is_empty() { 7.0 } else { 25.0 };
    }
    for (tone, text) in &content.rows {
        let most = match (tone, shape) {
            (Tone::Name | Tone::Empty, Shape::Step) => 1,
            (Tone::Name, Shape::Stage) => 2,
            _ => 4,
        };
        writer.put(&mut rows, *tone, text, most);
    }
    let mut names = Vec::new();
    let mut outputs = Vec::new();
    writer.width -= 4.0;
    for (pin, name) in &content.pins {
        let y = if name.is_empty() {
            shape.head() * 0.5
        } else {
            let tone = match pin {
                Pin::Option(_) => Tone::Text,
                _ => Tone::Output,
            };
            writer.put(&mut names, tone, name, 2)
        };
        outputs.push((*pin, vec2(width, y)));
        if *pin == Pin::Done {
            // Down into the lane of the stage: there is what comes of it.
            outputs.pop();
            outputs.push((*pin, vec2(DONE, (writer.y + 4.0).ceil())));
        }
    }
    let height = (writer.y + 4.0).ceil();
    let many = slots.len();
    let place = |(index, slot): (usize, Slot)| {
        #[expect(clippy::cast_precision_loss, reason = "there are at most 33")]
        let part = (index as f32 + 1.0) / (many as f32 + 1.0);
        let at = match slot {
            Slot::When => vec2(width * 0.5, -PIN_OUT),
            Slot::Answer(i) => vec2(-PIN_OUT, outputs.get(i).map_or(0.0, |(_, at)| at.y)),
            Slot::Input(_) => vec2(width * part, 0.0),
        };
        (slot, at)
    };
    Drawn {
        id: node.id,
        group: offer(&node.kind).group,
        shape,
        title,
        entry: node.kind.is_entry(),
        size: vec2(width, height),
        slots: slots.into_iter().enumerate().map(place).collect(),
        rows,
        names,
        input: has_input(&node.kind).then(|| vec2(0.0, shape.head() * 0.5)),
        gives: (shape == Shape::Logic).then(|| vec2(width * 0.5, height)),
        outputs,
    }
}

/// What the words in the boxes depend on, but for the boxes themselves.
#[derive(PartialEq)]
struct Of {
    story: String,
    name: String,
    vars: Vec<Var>,
    generation: u64,
}

/// All boxes of a story, in the order of its file: later ones are in front.
#[derive(Default)]
pub struct Boxes {
    pub all: Vec<Drawn>,
    index: HashMap<NodeId, usize>,
    of: Option<Of>,
    /// What each was measured for. While boxes are moved nothing is measured.
    kinds: Vec<Kind>,
}

impl Boxes {
    /// True if any box is another one now than before, apart from its place.
    pub fn update(&mut self, painter: &Painter, words: Words, generation: u64) -> bool {
        let story = words.story;
        let of = Some(Of {
            story: story.key.clone(),
            name: story.name.clone(),
            vars: story.vars.clone(),
            generation,
        });
        let keep = self.of == of;
        self.of = of;
        let same = |i: usize, node: &Node| {
            let known = self.all.get(i).is_some_and(|drawn| drawn.id == node.id);
            known && self.kinds.get(i) == Some(&node.kind)
        };
        let nodes = story.nodes.iter().enumerate();
        if keep
            && self.all.len() == story.nodes.len()
            && nodes.clone().all(|(i, node)| same(i, node))
        {
            return false;
        }
        let measured = nodes.map(|(i, node)| {
            if keep && same(i, node) {
                self.all[i].clone()
            } else {
                measure(painter, node, words)
            }
        });
        self.all = measured.collect();
        self.kinds = story.nodes.iter().map(|node| node.kind.clone()).collect();
        let ids = self.all.iter().enumerate();
        self.index = ids.map(|(i, drawn)| (drawn.id, i)).collect();
        true
    }

    pub fn get(&self, id: NodeId) -> Option<&Drawn> {
        self.all.get(*self.index.get(&id)?)
    }

    pub fn size(&self, id: NodeId) -> Vec2 {
        self.get(id).map_or(vec2(WIDTH, 100.0), |drawn| drawn.size)
    }
}
