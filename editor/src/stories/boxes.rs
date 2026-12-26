//! How big the boxes of a story are and what is written in them where. All in
//! the measure of the canvas, at a zoom of 1.

use std::collections::HashMap;

use engine::egui::{
    pos2,
    text::{LayoutJob, TextWrapping},
    vec2, Align, Color32, FontId, Painter, Pos2, Rect, TextFormat, Vec2,
};
use story::file::{Kind, Node, Question, Var};
use story::{Held, NodeId, SlotAt, SlotType};

use super::facts::is_piece;
use super::fields::{Field, Looks, Shown};
use super::graph::{has_input, offer, Group, Pin};
use super::words::{Caption, Content, Item, Tone, Words};

pub const WIDTH: f32 = 200.0;
/// A stage stands out: it is what the quest is made of.
const STAGE_WIDTH: f32 = 280.0;
/// A piece has names of its own at its slots.
const PIECE_WIDTH: f32 = 260.0;
/// The most room for what a field is called.
const CAPTIONS: f32 = 118.0;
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
/// From one field to the next one below: a step of the grid, so that a line
/// between two boxes on the grid can be straight.
const ROW: f32 = 20.0;
const FIELD: f32 = 18.0;
/// Above the first field of a box without a title.
const EDGE: f32 = 5.0;
pub const FIELD_TEXT: f32 = 12.0;
pub const CAPTION_TEXT: f32 = 11.0;
/// How big the word "always" is beside an empty condition pin.
const ALWAYS: Vec2 = vec2(38.0, 14.0);
/// How far that word is from its pin.
pub const BY_PIN: f32 = 9.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Step,
    Stage,
    /// A step without a title: what writes a variable.
    Small,
    /// A value box that gives a number or a thing.
    Pill,
    /// One that says yes or no.
    Logic,
}

impl Shape {
    fn of(kind: &Kind) -> Self {
        match (kind, kind.gives()) {
            (Kind::Stage { .. }, _) => Self::Stage,
            (Kind::Set { .. } | Kind::ChangeRegard { .. } | Kind::Wait { .. }, _) => Self::Small,
            (_, Some(SlotType::YesNo)) => Self::Logic,
            (_, Some(_)) => Self::Pill,
            _ => Self::Step,
        }
    }

    pub fn title_size(self) -> f32 {
        match self {
            Self::Stage => 16.0,
            Self::Logic => 15.0,
            _ => 13.0,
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
            _ => 0.0,
        }
    }
}

/// How big a value box is. It follows from its kind alone, so that a new one
/// can be placed before it was ever drawn. None: another box, whose size
/// depends on its texts.
pub fn small_size(kind: &Kind) -> Option<Vec2> {
    let rows = |rows: f32| 2.0 * EDGE + rows * ROW;
    Some(match kind {
        Kind::Item { .. }
        | Kind::Monster { .. }
        | Kind::Person { .. }
        | Kind::Var { .. }
        | Kind::Regard { .. }
        | Kind::PieceInput { .. }
        | Kind::Carried { .. } => vec2(200.0, rows(1.0)),
        Kind::Number { .. } | Kind::Objective { .. } => vec2(120.0, rows(1.0)),
        Kind::Gold {} | Kind::Level {} | Kind::Hour {} => vec2(80.0, rows(1.0)),
        Kind::Roll { .. } => vec2(120.0, rows(2.0)),
        Kind::Chance { .. } => vec2(160.0, rows(1.0)),
        Kind::Math { .. } | Kind::Compare { .. } => vec2(240.0, rows(2.0)),
        Kind::Is { question } => match question {
            Question::Weather { .. } => vec2(200.0, rows(1.0)),
            _ => vec2(240.0, rows(2.0)),
        },
        Kind::And { .. } | Kind::Or { .. } | Kind::Not { .. } => {
            #[expect(clippy::cast_precision_loss, reason = "there are at most 33")]
            let pins = kind.slots().len() as f32;
            // Whole steps of 40, so that its middle is on the grid like that
            // of the box it belongs to.
            let width = ((pins * 22.0 + 20.0) / 40.0).ceil().max(4.0) * 40.0;
            vec2(width, 46.0)
        }
        Kind::Set { .. } => vec2(200.0, rows(2.0)),
        Kind::ChangeRegard { .. } => vec2(200.0, rows(3.0)),
        Kind::Wait { .. } => vec2(160.0, rows(2.0)),
        _ => return None,
    })
}

/// Where a value box gives what it gives, from its corner: yes and no below,
/// for the pins at the upper edges, and all else at the right, for the slots
/// at the left.
pub fn gives_at(kind: &Kind) -> Option<Vec2> {
    let size = small_size(kind)?;
    Some(match kind.gives()? {
        SlotType::YesNo => vec2(size.x * 0.5, size.y),
        _ => vec2(size.x, EDGE + ROW * 0.5),
    })
}

/// A line of text in a box.
#[derive(Clone)]
pub struct Row {
    pub tone: Tone,
    pub text: String,
    /// Where it begins, ends or has its middle, as `side` says, in the middle
    /// of its height.
    pub at: Vec2,
    pub side: Align,
}

/// A field on a box.
#[derive(Clone)]
pub struct Place {
    pub field: Field,
    pub rect: Rect,
    /// Its text is cut to the room there is.
    pub shown: Shown,
}

/// Pins are given by their place from the corner of the box.
#[derive(Clone)]
pub struct Drawn {
    pub id: NodeId,
    pub group: Group,
    /// What a value box gives.
    pub type_: Option<SlotType>,
    pub shape: Shape,
    /// Empty if what is in the box says it all.
    pub title: String,
    pub entry: bool,
    pub size: Vec2,
    pub rows: Vec<Row>,
    /// What the outputs are called.
    pub names: Vec<Row>,
    pub fields: Vec<Place>,
    pub outputs: Vec<(Pin, Vec2)>,
    /// The pins of its slots, with what they take.
    pub slots: Vec<(SlotAt, SlotType, Vec2)>,
    input: Option<Vec2>,
    /// Where a value box gives what it gives.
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

    /// Where lines to it end. An entry has no such place, and no value box.
    pub fn input(&self, at: [i32; 2]) -> Option<Pos2> {
        self.input.map(|input| corner(at) + input)
    }

    pub fn slot(&self, at: [i32; 2], slot: SlotAt) -> Option<Pos2> {
        let (.., place) = self.slots.iter().find(|(known, ..)| *known == slot)?;
        Some(corner(at) + *place)
    }

    pub fn gives(&self, at: [i32; 2]) -> Option<Pos2> {
        self.gives.map(|gives| corner(at) + gives)
    }

    /// Where the word "always" stands beside an empty condition pin.
    pub fn always(&self, at: [i32; 2], slot: SlotAt) -> Option<Rect> {
        let pin = self.slot(at, slot)?;
        let corner = match slot {
            SlotAt::When => pin + vec2(BY_PIN, -ALWAYS.y * 0.5 - 1.0),
            SlotAt::Answer(_) => pin - vec2(BY_PIN + ALWAYS.x, ALWAYS.y * 0.5),
            _ => return None,
        };
        Some(Rect::from_min_size(corner, ALWAYS))
    }

    /// The field at a place, from the corner of the box.
    pub fn field(&self, at: Vec2) -> Option<&Place> {
        self.fields
            .iter()
            .find(|place| place.rect.contains(at.to_pos2()))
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
    x: f32,
    y: f32,
    side: Align,
}

impl Writer<'_> {
    /// Returns the middle of what was written.
    fn put(&mut self, rows: &mut Vec<Row>, tone: Tone, text: &str, most: usize) -> f32 {
        let (top, line) = (self.y, self.size + 3.0);
        for text in lines(self.painter, text, self.size, self.width, most) {
            let at = vec2(self.x, self.y + line * 0.5);
            let side = self.side;
            rows.push(Row {
                tone,
                text,
                at,
                side,
            });
            self.y += line;
        }
        let middle = (top + self.y) * 0.5;
        self.y += 3.0;
        middle
    }
}

/// How wide the captions of a box are, so that its fields begin below each
/// other.
fn caption_width(items: &[Item]) -> f32 {
    let widths = items.iter().map(|item| match item {
        Item::Field(Caption::Field(..), ..) => 94.0,
        Item::Field(Caption::Words(words), _, shown) if shown.looks != Looks::Button => {
            #[expect(clippy::cast_precision_loss, reason = "they are short")]
            let letters = words.len() as f32;
            letters * 6.0 + 7.0
        }
        _ => 0.0,
    });
    widths.fold(0.0, f32::max).min(CAPTIONS)
}

fn measure(painter: &Painter, node: &Node, content: &Content, in_piece: bool) -> Drawn {
    let shape = Shape::of(&node.kind);
    let small = small_size(&node.kind);
    let width = small.map_or(
        match (&node.kind, shape) {
            (_, Shape::Stage) => STAGE_WIDTH,
            (Kind::Piece { .. }, _) => PIECE_WIDTH,
            _ => WIDTH,
        },
        |size| size.x,
    );
    let mut writer = Writer {
        painter,
        size: shape.text_size(),
        width: width - 2.0 * PAD,
        x: PAD,
        y: shape.head() + EDGE,
        side: Align::Min,
    };
    let mut rows = Vec::new();
    let joins = matches!(
        node.kind,
        Kind::And { .. } | Kind::Or { .. } | Kind::Not { .. }
    );
    let title = if small.is_none() || joins {
        content.title.clone()
    } else {
        String::new()
    };
    if joins || content.items.iter().all(|i| matches!(i, Item::Text(..))) && small.is_some() {
        writer.x = width * 0.5;
        writer.side = Align::Center;
        writer.y = if joins { 25.0 } else { 7.5 };
    }
    let caption = caption_width(&content.items);
    let mut fields: Vec<Place> = Vec::new();
    let mut slots: Vec<(SlotAt, SlotType, Vec2)> = Vec::new();
    let types: HashMap<SlotAt, SlotType> = node
        .kind
        .slots()
        .into_iter()
        // Only an input of a piece can give a place or a variable.
        .filter(|slot| in_piece || matches!(slot.holds, Held::Box(_)) || has_boxes(slot.takes))
        .map(|slot| (slot.at, slot.takes))
        .collect();
    let cut = |text: &str, width: f32| {
        let cut = lines(painter, text, FIELD_TEXT, width, 1);
        cut.into_iter().next().unwrap_or_default()
    };
    for item in &content.items {
        let (before, field, shown) = match item {
            Item::Text(tone, text) => {
                if !fields.is_empty() {
                    writer.y += 3.0;
                }
                let most = match (tone, shape) {
                    (Tone::Name | Tone::Empty, Shape::Step) => 1,
                    (Tone::Name, Shape::Stage) => 2,
                    _ => 4,
                };
                writer.put(&mut rows, *tone, text, most);
                continue;
            }
            Item::Field(before, field, shown) => (before, *field, shown),
        };
        let y = writer.y + ROW * 0.5;
        writer.y += ROW;
        let row = |from: f32, to: f32| {
            Rect::from_x_y_ranges(from..=to, y - FIELD * 0.5..=y + FIELD * 0.5)
        };
        let mut place = |field, rect: Rect, shown: &Shown| {
            // Beside the small triangle of a list.
            let more = if shown.looks == Looks::List {
                20.0
            } else {
                9.0
            };
            let shown = Shown {
                text: cut(&shown.text, rect.width() - more),
                ..shown.clone()
            };
            fields.push(Place { field, rect, shown });
        };
        let left = PAD - 1.0;
        let right = width - PAD + 1.0;
        let from = match before {
            Caption::None => left,
            Caption::Words(words) => {
                rows.push(Row {
                    tone: if shown.looks == Looks::Button {
                        Tone::Name
                    } else {
                        Tone::Caption
                    },
                    text: if caption < CAPTIONS {
                        words.to_string()
                    } else {
                        cut_caption(painter, words)
                    },
                    at: vec2(PAD, y),
                    side: Align::Min,
                });
                left + caption
            }
            Caption::Field(field, shown) => {
                place(*field, row(left, left + caption - 5.0), shown);
                left + caption
            }
        };
        let from = if shown.looks == Looks::Button {
            right - 50.0
        } else {
            from
        };
        place(field, row(from, right), shown);
        if let Field::Slot(at) = field {
            let known = types.get(&at).copied();
            slots.extend(known.map(|type_| (at, type_, vec2(0.0, y))));
        }
    }
    if !fields.is_empty() && shape == Shape::Stage {
        writer.y += 3.0;
    }
    let mut names = Vec::new();
    let mut outputs = Vec::new();
    writer.width -= 4.0;
    let straight = match shape {
        // As high as in the boxes beside it.
        Shape::Small => HEAD * 0.5,
        _ => shape.head() * 0.5,
    };
    // That of a stage that leaves at its lower edge comes last.
    let below = |pin: Pin| pin == Pin::Done;
    let pins = content.pins.iter();
    let last = pins.clone().filter(|(pin, _)| below(*pin));
    for (pin, name) in pins.filter(|(pin, _)| !below(*pin)).chain(last) {
        let y = if name.is_empty() {
            straight
        } else {
            let tone = match pin {
                Pin::Option(_) => Tone::Text,
                _ => Tone::Output,
            };
            // What an output is called stands beside it; the words of an
            // answer are read like all others.
            let at_pin = tone == Tone::Output && shape != Shape::Stage;
            let at_side = matches!(pin, Pin::Timeout | Pin::Lost);
            (writer.x, writer.side) = if at_pin || at_side {
                (width - 14.0, Align::Max)
            } else {
                (PAD, Align::Min)
            };
            writer.put(&mut names, tone, name, 2)
        };
        outputs.push((*pin, vec2(width, y)));
    }
    if let Some((_, at)) = outputs.iter_mut().find(|(pin, _)| *pin == Pin::Done) {
        // Down into the lane of the stage: there is what comes of it.
        *at = vec2(DONE, (writer.y + 4.0).ceil());
    }
    let height = small.map_or((writer.y + 4.0).ceil(), |size| size.y);

    let conditions = node.kind.slots().into_iter();
    let conditions: Vec<SlotAt> = conditions
        // Those of a piece are beside their names.
        .filter(|slot| slot.takes == SlotType::YesNo && !matches!(slot.at, SlotAt::Piece(_)))
        .map(|slot| slot.at)
        .collect();
    let many = conditions.len();
    for (index, slot) in conditions.into_iter().enumerate() {
        #[expect(clippy::cast_precision_loss, reason = "there are at most 33")]
        let part = (index as f32 + 1.0) / (many as f32 + 1.0);
        let at = match slot {
            SlotAt::When => vec2(width * 0.5, -PIN_OUT),
            SlotAt::Answer(i) => vec2(-PIN_OUT, outputs.get(i).map_or(0.0, |(_, at)| at.y)),
            _ => vec2(width * part, 0.0),
        };
        slots.push((slot, SlotType::YesNo, at));
    }
    Drawn {
        id: node.id,
        group: offer(&node.kind).group,
        type_: node.kind.gives(),
        shape,
        title,
        entry: node.kind.is_entry(),
        size: vec2(width, height),
        slots,
        rows,
        names,
        fields,
        input: has_input(&node.kind).then(|| vec2(0.0, straight)),
        gives: gives_at(&node.kind),
        outputs,
    }
}

/// Whether a box in a story can give this.
pub fn has_boxes(takes: SlotType) -> bool {
    !matches!(
        takes,
        SlotType::Place | SlotType::Area | SlotType::Object | SlotType::Variable | SlotType::Story
    )
}

fn cut_caption(painter: &Painter, words: &str) -> String {
    let cut = lines(painter, words, CAPTION_TEXT, CAPTIONS - 6.0, 1);
    cut.into_iter().next().unwrap_or_default()
}

/// What the words in the boxes depend on, but for the boxes themselves.
#[derive(PartialEq)]
struct Of {
    /// A piece and a story can have the same key.
    story: (story::StoryId, String),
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
    /// What was in each when they were last looked at. While boxes are moved
    /// nothing is measured.
    kinds: Vec<Kind>,
    /// What each was measured for: also what the boxes that feed it say.
    contents: Vec<Content>,
    /// Grows whenever a box is another one than before.
    pub version: u64,
}

impl Boxes {
    /// True if any box is another one now than before, apart from its place.
    pub fn update(&mut self, painter: &Painter, words: Words, generation: u64) -> bool {
        let story = words.story;
        let of = Some(Of {
            story: (story.id, story.key.clone()),
            name: story.name.clone(),
            vars: story.vars.clone(),
            generation,
        });
        let keep = self.of == of;
        self.of = of;
        let known = |i: usize, node: &Node| self.all.get(i).is_some_and(|d| d.id == node.id);
        let nodes = story.nodes.iter().enumerate();
        if keep
            && self.all.len() == story.nodes.len()
            && nodes
                .clone()
                .all(|(i, node)| known(i, node) && self.kinds.get(i) == Some(&node.kind))
        {
            return false;
        }
        let plain = words.plain();
        let contents: Vec<Content> = story
            .nodes
            .iter()
            .map(|node| words.content_with(&plain, &node.kind))
            .collect();
        let measured = nodes.map(|(i, node)| {
            let same = known(i, node)
                && self.contents.get(i) == Some(&contents[i])
                && self
                    .kinds
                    .get(i)
                    .is_some_and(|kind| kind.slots() == node.kind.slots());
            if same {
                self.all[i].clone()
            } else {
                measure(painter, node, &contents[i], is_piece(story))
            }
        });
        self.all = measured.collect();
        self.contents = contents;
        self.kinds = story.nodes.iter().map(|node| node.kind.clone()).collect();
        let ids = self.all.iter().enumerate();
        self.index = ids.map(|(i, drawn)| (drawn.id, i)).collect();
        self.version += 1;
        true
    }

    pub fn get(&self, id: NodeId) -> Option<&Drawn> {
        self.all.get(*self.index.get(&id)?)
    }

    pub fn size(&self, id: NodeId) -> Vec2 {
        self.get(id).map_or(vec2(WIDTH, 100.0), |drawn| drawn.size)
    }
}
