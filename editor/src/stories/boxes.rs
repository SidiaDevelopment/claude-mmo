//! How big the boxes of a story are and what is written in them where. All in
//! the measure of the canvas, at a zoom of 1.

use std::collections::HashMap;

use engine::egui::{
    pos2,
    text::{LayoutJob, TextWrapping},
    vec2, Color32, FontId, Painter, Pos2, Rect, TextFormat, Vec2,
};
use story::file::Node;
use story::NodeId;

use super::graph::{is_entry, offer, Group, Pin};
use super::words::{Tone, Words};

pub const WIDTH: f32 = 200.0;
/// The bar with the title. Its middle is where lines arrive.
pub const HEAD: f32 = 24.0;
pub const TITLE_SIZE: f32 = 13.0;
pub const TEXT_SIZE: f32 = 12.0;
/// Room at the left and right of the texts.
pub const PAD: f32 = 10.0;
const LINE: f32 = 15.0;

/// A line of text in a box, with the middle of its height.
pub struct Row {
    pub tone: Tone,
    pub text: String,
    pub y: f32,
}

pub struct Output {
    pub pin: Pin,
    pub y: f32,
}

/// A box, apart from where it stands.
pub struct Drawn {
    pub id: NodeId,
    pub group: Group,
    pub title: String,
    pub entry: bool,
    pub height: f32,
    pub rows: Vec<Row>,
    /// What the outputs are called.
    pub names: Vec<Row>,
    pub outputs: Vec<Output>,
}

impl Drawn {
    pub fn rect(&self, at: [i32; 2]) -> Rect {
        Rect::from_min_size(corner(at), vec2(WIDTH, self.height))
    }

    /// Where the line of an output begins.
    pub fn output(&self, at: [i32; 2], pin: Pin) -> Option<Pos2> {
        let output = self.outputs.iter().find(|output| output.pin == pin)?;
        Some(corner(at) + vec2(WIDTH, output.y))
    }

    /// Where lines to it end. An entry has no such place.
    pub fn input(&self, at: [i32; 2]) -> Option<Pos2> {
        (!self.entry).then(|| corner(at) + vec2(0.0, HEAD * 0.5))
    }
}

#[expect(clippy::cast_precision_loss, reason = "a canvas is not that big")]
pub fn corner(at: [i32; 2]) -> Pos2 {
    pos2(at[0] as f32, at[1] as f32)
}

/// A text broken into lines that are not wider than a box.
fn lines(painter: &Painter, text: &str, width: f32, most: usize) -> Vec<String> {
    let format = TextFormat::simple(FontId::proportional(TEXT_SIZE), Color32::WHITE);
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

pub fn measure(painter: &Painter, node: &Node, words: Words) -> Drawn {
    let content = words.content(&node.kind);
    let mut y = HEAD + 5.0;
    let mut rows = Vec::new();
    let mut put = |rows: &mut Vec<Row>, tone, text: &str, width, most| -> f32 {
        let top = y;
        for text in lines(painter, text, width, most) {
            rows.push(Row {
                tone,
                text,
                y: y + LINE * 0.5,
            });
            y += LINE;
        }
        let middle = (top + y) * 0.5;
        y += 3.0;
        middle
    };
    for (tone, text) in &content.rows {
        let most = match tone {
            Tone::Name | Tone::Empty => 1,
            Tone::Text | Tone::Condition => 3,
        };
        put(&mut rows, *tone, text, WIDTH - 2.0 * PAD, most);
    }
    let mut names = Vec::new();
    let mut outputs = Vec::new();
    for (pin, name) in &content.pins {
        let y = if name.is_empty() {
            HEAD * 0.5
        } else {
            let tone = match pin {
                Pin::Option(_) => Tone::Text,
                _ => Tone::Condition,
            };
            put(&mut names, tone, name, WIDTH - 2.0 * PAD - 4.0, 2)
        };
        outputs.push(Output { pin: *pin, y });
    }
    let offer = offer(&node.kind);
    Drawn {
        id: node.id,
        group: offer.group,
        title: content.title,
        entry: is_entry(&node.kind),
        height: (y + 4.0).ceil(),
        rows,
        names,
        outputs,
    }
}

/// All boxes of a story, in the order of its file: later ones are in front.
#[derive(Default)]
pub struct Boxes {
    pub all: Vec<Drawn>,
    index: HashMap<NodeId, usize>,
    /// What they were measured for.
    of: Option<(String, u64, u64)>,
}

impl Boxes {
    pub fn update(&mut self, painter: &Painter, words: Words, revision: u64, generation: u64) {
        let of = Some((words.story.key.clone(), revision, generation));
        if self.of == of && self.all.len() == words.story.nodes.len() {
            return;
        }
        self.of = of;
        let nodes = words.story.nodes.iter();
        self.all = nodes.map(|node| measure(painter, node, words)).collect();
        let ids = self.all.iter().enumerate();
        self.index = ids.map(|(i, drawn)| (drawn.id, i)).collect();
    }

    pub fn get(&self, id: NodeId) -> Option<&Drawn> {
        self.all.get(*self.index.get(&id)?)
    }

    pub fn size(&self, id: NodeId) -> Vec2 {
        vec2(WIDTH, self.get(id).map_or(100.0, |drawn| drawn.height))
    }
}
