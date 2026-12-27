//! Conditions and other parts of stories in plain English.

use std::collections::{BTreeMap, HashMap};

use ids::AssetId;

use crate::file::{
    During, Key, Kind, MathOp, Node, Number, Objective, ObjectiveKind, Op, Question, Slot,
    StoryFile, Variable,
};
use crate::piece::PieceFile;
use crate::text::Shown;
use crate::values::MAX_DEPTH;
use crate::{Held, NodeId, Outcome, Phase, SlotAt, SlotInfo, SlotType, Text, VarId, Weather};

/// The names that people know, by the keys of the things. What is missing is
/// called by its key. `gamedata` fills it in; the editor keeps `stories` up to
/// date while somebody edits.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Titles {
    /// Persons and NPCs.
    pub who: HashMap<String, String>,
    pub monsters: HashMap<String, String>,
    pub items: HashMap<String, String>,
    pub spots: HashMap<String, String>,
    pub areas: HashMap<String, String>,
    pub objects: HashMap<String, String>,
    pub pieces: HashMap<AssetId, PieceTitle>,
    pub stories: HashMap<String, StoryTitle>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PieceTitle {
    pub name: String,
    pub inputs: BTreeMap<u16, String>,
}

impl PieceTitle {
    pub fn of(piece: &PieceFile) -> Self {
        let inputs = piece.inputs.iter();
        Self {
            name: piece.name.clone(),
            inputs: inputs.map(|input| (input.id, input.name.clone())).collect(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StoryTitle {
    pub name: String,
    /// What the quest log says.
    pub stages: BTreeMap<NodeId, String>,
}

impl StoryTitle {
    pub fn of(story: &StoryFile) -> Self {
        let stages = story.nodes.iter().filter_map(|node| match &node.kind {
            Kind::Stage { text, .. } => Some((node.id, text.clone())),
            _ => None,
        });
        Self {
            name: story.name.clone(),
            stages: stages.collect(),
        }
    }
}

/// Most value boxes in one sentence. Nobody reads more, and in a hostile file
/// the same box can be reached in more ways than there is time for.
const MAX_BOXES: usize = 64;
/// So much of the text of a stage is enough to recognise it.
const STAGE_LETTERS: usize = 40;

/// How firmly the parts of a phrase hold together: what is looser than its
/// place allows is put into parentheses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Binds {
    /// "... and ..."
    Clause,
    /// "the lower of ... and ..."
    Phrase,
    /// "... + ..."
    Sum,
    /// "... x ..."
    Product,
    Word,
}

/// How much more one sentence may say.
struct Left {
    boxes: usize,
}

struct Said {
    text: String,
    binds: Binds,
}

impl Said {
    fn word(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            binds: Binds::Word,
        }
    }

    fn at_least(self, binds: Binds) -> String {
        if self.binds < binds {
            format!("({})", self.text)
        } else {
            self.text
        }
    }
}

/// One story in words. It may have mistakes: what does not exist is named by
/// its key or number.
#[derive(Clone)]
pub struct Words<'a> {
    pub story: &'a StoryFile,
    pub titles: &'a Titles,
    nodes: HashMap<NodeId, &'a Node>,
}

fn title(titles: &HashMap<String, String>, key: &str) -> String {
    match titles.get(key) {
        Some(title) => title.clone(),
        None if key.is_empty() => "(nothing chosen)".into(),
        None => key.to_owned(),
    }
}

fn short(text: &str) -> String {
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if words.chars().count() <= STAGE_LETTERS {
        return words;
    }
    let start: String = words.chars().take(STAGE_LETTERS).collect();
    format!("{}...", start.trim_end())
}

impl<'a> Words<'a> {
    pub fn new(story: &'a StoryFile, titles: &'a Titles) -> Self {
        let nodes = story.nodes.iter().map(|node| (node.id, node)).collect();
        Self {
            story,
            titles,
            nodes,
        }
    }

    pub fn node(&self, id: NodeId) -> Option<&'a Node> {
        self.nodes.get(&id).copied()
    }

    // -------------------------------------------------------------- names ---

    pub fn who(&self, key: &str) -> String {
        title(&self.titles.who, key)
    }

    pub fn monster(&self, key: &str) -> String {
        title(&self.titles.monsters, key)
    }

    pub fn item(&self, key: &str) -> String {
        title(&self.titles.items, key)
    }

    pub fn spot(&self, key: &str) -> String {
        title(&self.titles.spots, key)
    }

    pub fn area(&self, key: &str) -> String {
        title(&self.titles.areas, key)
    }

    pub fn object(&self, key: &str) -> String {
        title(&self.titles.objects, key)
    }

    /// A spot or an area.
    pub fn place(&self, key: &str) -> String {
        match self.titles.areas.get(key) {
            Some(area) => area.clone(),
            None => self.spot(key),
        }
    }

    /// `label`: what the box says that it is called, for one that is missing.
    fn piece(&self, id: Option<AssetId>, label: &str) -> String {
        match id.and_then(|id| self.titles.pieces.get(&id)) {
            Some(piece) => piece.name.clone(),
            None => title(&HashMap::new(), label),
        }
    }

    /// What a `piece` box does, with what it gets: "Pay (gold: 40, thing: Wolf
    /// Pelt)". None for other boxes.
    pub fn piece_box(&self, kind: &Kind) -> Option<String> {
        let Kind::Piece {
            piece, name, slots, ..
        } = kind
        else {
            return None;
        };
        let title = piece.and_then(|id| self.titles.pieces.get(&id));
        let names = title.map(|piece| &piece.inputs);
        let gets = kind.slots().into_iter().zip(slots).map(|(slot, input)| {
            let name = names.and_then(|names| names.get(&input.input));
            let name = name.map_or_else(|| format!("input {}", input.input), Clone::clone);
            format!("{name}: {}", self.slot(&slot))
        });
        let gets: Vec<String> = gets.collect();
        let name = self.piece(*piece, name);
        Some(if gets.is_empty() {
            name
        } else {
            format!("{name} ({})", gets.join(", "))
        })
    }

    pub fn var(&self, id: VarId) -> String {
        let name = self.story.vars.iter().find(|var| var.id == id);
        match name.map(|var| var.name.trim()) {
            Some(name) if !name.is_empty() => name.to_owned(),
            _ => format!("variable {id}"),
        }
    }

    /// What a slot holds that takes this type of thing: its name, also if it
    /// comes from a box.
    pub fn thing(&self, slot: &Key, takes: SlotType) -> String {
        match slot {
            Slot::Written(key) => self.named(key, takes),
            Slot::From(id) => {
                let kind = self.node(*id).map(|node| &node.kind);
                let fits = kind.filter(|kind| kind.gives() == Some(takes));
                if let Some(Kind::PieceInput { input, .. }) = fits {
                    return self.input(*input);
                }
                match fits.and_then(|kind| kind.key()) {
                    Some(key) => self.named(key, takes),
                    None => wrong(*id, takes),
                }
            }
        }
    }

    fn named(&self, key: &str, what: SlotType) -> String {
        let of = |titles| title(titles, key);
        match what {
            SlotType::Item => of(&self.titles.items),
            SlotType::Monster => of(&self.titles.monsters),
            SlotType::Person => of(&self.titles.who),
            SlotType::Place => self.place(key),
            SlotType::Area => self.area(key),
            SlotType::Object => self.object(key),
            SlotType::Story => self.quest(Some(key)),
            SlotType::Number | SlotType::YesNo | SlotType::Variable => key.to_owned(),
        }
    }

    /// The input of the piece that these boxes are in.
    fn input(&self, id: u16) -> String {
        let piece = self.story.piece;
        let piece = piece.and_then(|id| self.titles.pieces.get(&id));
        match piece.and_then(|piece| piece.inputs.get(&id)) {
            Some(name) => format!("[{name}]"),
            None => format!("[input {id}]"),
        }
    }

    /// The variable in a slot, by its name.
    pub fn variable(&self, slot: &Variable) -> String {
        match slot {
            Slot::Written(VarId(0)) => "(nothing chosen)".into(),
            Slot::Written(id) => self.var(*id),
            Slot::From(id) => match self.node(*id).map(|node| &node.kind) {
                Some(Kind::PieceInput { input, .. }) => self.input(*input),
                _ => wrong(*id, SlotType::Variable),
            },
        }
    }

    /// The number that a slot holds at any time. None: it changes.
    pub fn known_number(&self, slot: &Number) -> Option<i64> {
        match slot {
            Slot::Written(number) => Some(*number),
            Slot::From(id) => match self.node(*id)?.kind {
                Kind::Number { value } => Some(value),
                _ => None,
            },
        }
    }

    /// A text with the names of variables, and what boxes work out, in the
    /// places of their values.
    pub fn text(&self, text: &str) -> String {
        let (parsed, problems) = Text::parse(text);
        if !problems.is_empty() {
            return text.to_owned();
        }
        parsed.fill("{player}", |shown| match shown {
            Shown::Var(var) => format!("{{{}}}", self.var(var)),
            Shown::Box(id) => format!("{{{}}}", self.value(id)),
        })
    }

    /// The beginning of what the quest log says in a stage. `story`: the key
    /// of another one.
    pub fn stage(&self, story: Option<&str>, id: NodeId) -> String {
        let text = match story.filter(|key| *key != self.story.key) {
            Some(key) => {
                let story = self.titles.stories.get(key);
                story.and_then(|story| story.stages.get(&id)).cloned()
            }
            None => match self.node(id).map(|node| &node.kind) {
                Some(Kind::Stage { text, .. }) => Some(self.text(text)),
                _ => None,
            },
        };
        match text {
            Some(text) if !text.trim().is_empty() => format!("\"{}\"", short(&text)),
            _ => format!("number {id}"),
        }
    }

    fn quest(&self, story: Option<&str>) -> String {
        match story.filter(|key| *key != self.story.key) {
            None => "this quest".into(),
            Some(key) => {
                let story = self.titles.stories.get(key);
                format!("\"{}\"", story.map_or(key, |story| &story.name))
            }
        }
    }

    /// "Kill 8 Wolf", "Speak to Ivo Lantern"
    pub fn objective(&self, objective: &Objective) -> String {
        let count = self.number(&objective.count);
        let times = match count.as_str() {
            "1" => String::new(),
            many => format!(" ({many} times)"),
        };
        let target = |takes| self.thing(&objective.target, takes);
        match objective.kind {
            ObjectiveKind::Kill => format!("Kill {count} {}", target(SlotType::Monster)),
            ObjectiveKind::Collect => format!("Collect {count} {}", target(SlotType::Item)),
            ObjectiveKind::Talk => format!("Speak to {}{times}", target(SlotType::Person)),
            ObjectiveKind::Reach => format!("Go to {}{times}", target(SlotType::Place)),
            ObjectiveKind::Use => format!("Use {}{times}", target(SlotType::Object)),
            ObjectiveKind::Escort => {
                let to = self.thing(&objective.to, SlotType::Place);
                format!("Bring {} to {to}", target(SlotType::Person))
            }
        }
    }

    /// "before it begins", "in the stage "..." when all is done there"
    pub fn during(&self, during: During) -> String {
        match during {
            During::Always => "at any time".into(),
            During::Before => {
                let quest = self.story.quest.as_ref();
                let again = if quest.is_some_and(|quest| quest.repeatable) {
                    ", also to do it again"
                } else {
                    ""
                };
                format!("before it begins{again}")
            }
            During::Active => "at any time while it is active".into(),
            During::Stage { stage, ready } => {
                let more = if ready {
                    ", when all is done there"
                } else {
                    ""
                };
                format!("in the stage {}{more}", self.stage(None, stage))
            }
            During::Done => "after it is done".into(),
            During::Failed => "after it has failed".into(),
        }
    }

    // ------------------------------------------------------------- values ---

    /// What is behind a condition pin, the whole tree of it: "carries at least
    /// 2 Sack of Flour and "killed by night" is at least 3". "always" if
    /// nothing is attached.
    pub fn condition(&self, when: Option<NodeId>) -> String {
        when.map_or_else(|| "always".into(), |id| self.value(id))
    }

    /// What a value box gives, with everything that feeds it: "40 + 10 x
    /// "helped"", "Wolf Pelt", "the level is at least 2".
    pub fn value(&self, id: NodeId) -> String {
        self.say(id, None, 1, &mut full()).text
    }

    /// What one value box says by itself, for the box on the canvas: "and",
    /// "or" and "not" without what is attached to them, the others in full.
    /// None for a box that gives nothing.
    pub fn value_box(&self, kind: &Kind) -> Option<String> {
        kind.gives()?;
        Some(match kind {
            Kind::And { inputs } => match inputs.len() {
                0 => "always".into(),
                1 => "it is so".into(),
                2 => "both are so".into(),
                many => format!("all {many} are so"),
            },
            Kind::Or { inputs } => match inputs.len() {
                0 => "never".into(),
                1 => "it is so".into(),
                many => format!("at least one of {many} is so"),
            },
            Kind::Not { .. } => "it is not so".into(),
            kind => self.say_kind(kind, 1, &mut full()).text,
        })
    }

    /// What is in a slot, written or from a box: "2", "Wolf Pelt", "a roll
    /// from 1 to 6", "always".
    pub fn slot(&self, slot: &SlotInfo) -> String {
        match &slot.holds {
            Held::Empty if slot.takes == SlotType::Story => self.quest(None),
            Held::Empty => "always".into(),
            Held::Number(number) => number.to_string(),
            Held::Var(var) => format!("\"{}\"", self.variable(&Slot::Written(*var))),
            Held::Key(key) => match (slot.at, key.as_str()) {
                (SlotAt::Speaker, "") => "the one spoken to".into(),
                (SlotAt::Speaker, "player") => "the player".into(),
                (SlotAt::Speaker, "narrator") => "the narrator".into(),
                _ => self.named(key, slot.takes),
            },
            Held::Box(id) => self.say(*id, Some(slot.takes), 1, &mut full()).text,
        }
    }

    /// What is in a slot for a number: "2", ""killed by night" + 1".
    pub fn number(&self, slot: &Number) -> String {
        self.say_number(slot, 1, &mut full()).text
    }

    /// An amount of something: "40 gold", "gold: 40 + 10 x "helped"". None if
    /// it is always 0.
    pub fn amount(&self, slot: &Number, what: &str) -> Option<String> {
        match self.known_number(slot) {
            Some(0) => None,
            Some(number) => Some(format!("{number} {what}")),
            None => Some(format!("{what}: {}", self.number(slot))),
        }
    }

    /// `takes`: what it has to give, if that is known.
    fn say(&self, id: NodeId, takes: Option<SlotType>, depth: usize, left: &mut Left) -> Said {
        if depth > MAX_DEPTH || left.boxes == 0 {
            return Said::word("...");
        }
        left.boxes -= 1;
        let kind = self.node(id).map(|node| &node.kind);
        let gives = kind.and_then(Kind::gives);
        match kind {
            Some(kind) if gives.is_some() && (takes.is_none() || takes == gives) => {
                self.say_kind(kind, depth, left)
            }
            _ => Said::word(wrong(id, takes.unwrap_or(SlotType::YesNo))),
        }
    }

    fn say_number(&self, slot: &Number, depth: usize, left: &mut Left) -> Said {
        match slot {
            Slot::Written(number) => Said::word(number.to_string()),
            Slot::From(id) => self.say(*id, Some(SlotType::Number), depth, left),
        }
    }

    fn say_kind(&self, kind: &Kind, depth: usize, left: &mut Left) -> Said {
        let behind = depth + 1;
        Said::word(match kind {
            Kind::Item { item } => self.item(item),
            Kind::Monster { monster } => self.monster(monster),
            Kind::Person { person } => self.who(person),
            Kind::Number { value } => value.to_string(),
            Kind::Var { var } => format!("\"{}\"", self.variable(var)),
            Kind::Regard { who } => {
                format!(
                    "what {} thinks of the player",
                    self.thing(who, SlotType::Person)
                )
            }
            Kind::PieceInput { input, .. } => self.input(*input),
            Kind::Carried { item } => {
                let item = self.thing(item, SlotType::Item);
                format!("the number of {item} carried")
            }
            Kind::Gold {} => "the gold".into(),
            Kind::Level {} => "the level".into(),
            Kind::Hour {} => "the hour".into(),
            Kind::Objective { n } => format!("the count of objective {n}"),
            Kind::Roll { from, to } => {
                let from = self.say_number(from, behind, left).at_least(Binds::Sum);
                let to = self.say_number(to, behind, left).at_least(Binds::Sum);
                return Said {
                    text: format!("a roll from {from} to {to}"),
                    binds: Binds::Phrase,
                };
            }
            Kind::Math { a, op, b } => {
                let a = self.say_number(a, behind, left);
                let b = self.say_number(b, behind, left);
                return math(a, *op, b);
            }
            Kind::Compare { a, op, b } => self.compare(a, *op, b, behind, left),
            Kind::Is { question } => self.question(question, true),
            Kind::Chance { percent } => {
                let percent = self.say_number(percent, behind, left);
                format!("a chance of {} out of 100", percent.at_least(Binds::Sum))
            }
            Kind::Not { input: None } => "never".into(),
            Kind::Not { input: Some(input) } => {
                let kind = self.node(*input).map(|node| &node.kind);
                if let Some(Kind::Is { question }) = kind {
                    return Said::word(self.question(question, false));
                }
                let input = self.say(*input, Some(SlotType::YesNo), behind, left);
                format!("not ({})", input.text)
            }
            Kind::And { inputs } => return self.joined(inputs, " and ", "always", behind, left),
            Kind::Or { inputs } => return self.joined(inputs, " or ", "never", behind, left),
            kind => format!("(a `{}` gives nothing)", kind.name()),
        })
    }

    fn joined(
        &self,
        inputs: &[NodeId],
        word: &str,
        none: &str,
        depth: usize,
        left: &mut Left,
    ) -> Said {
        let takes = Some(SlotType::YesNo);
        if let [input] = inputs {
            return self.say(*input, takes, depth, left);
        }
        let mut parts = Vec::new();
        for input in inputs {
            if left.boxes == 0 {
                parts.push("...".to_owned());
                break;
            }
            let part = self.say(*input, takes, depth, left);
            parts.push(part.at_least(Binds::Phrase));
        }
        if parts.is_empty() {
            return Said::word(none);
        }
        Said {
            text: parts.join(word),
            binds: Binds::Clause,
        }
    }

    fn compare(&self, a: &Number, op: Op, b: &Number, depth: usize, left: &mut Left) -> String {
        // "2 is at most the level" is said the other way round.
        let (a, op, b) = match (self.known_number(a), self.known_number(b)) {
            (Some(_), None) => (b, turned(op), a),
            _ => (a, op, b),
        };
        let number = self.known_number(b);
        let than = self.say_number(b, depth, left).at_least(Binds::Sum);
        let kind = a.plugged().and_then(|id| self.node(id));
        match kind.map(|node| &node.kind) {
            Some(Kind::Carried { item }) => {
                let item = self.thing(item, SlotType::Item);
                has(["carries", "does not carry"], op, number, &than, &item)
            }
            Some(Kind::Gold {}) => has(["has", "does not have"], op, number, &than, "gold"),
            Some(Kind::Hour {}) if number.is_some() => hour(op, number.unwrap_or(0)),
            _ => {
                let a = self.say_number(a, depth, left).at_least(Binds::Sum);
                format!("{a} {} {than}", is(op))
            }
        }
    }

    /// `yes`: false for the opposite.
    fn question(&self, question: &Question, yes: bool) -> String {
        let quest = self.quest(question.story());
        let not = |yes| if yes { "" } else { "not " };
        match question {
            Question::Weather { value } => {
                let weather = match value {
                    Weather::Clear => "clear",
                    Weather::Fair => "fair",
                    Weather::Overcast => "overcast",
                    Weather::Mist => "mist",
                    Weather::Rain => "rain",
                    Weather::HeavyRain => "heavy rain",
                    Weather::Storm => "a storm",
                };
                format!("the weather is {}{weather}", not(yes))
            }
            Question::Quest { value, .. } => {
                let is = match (value, yes) {
                    (Phase::None, true) => "was never begun",
                    (Phase::None, false) => "was begun once",
                    (Phase::Active, true) => "is active",
                    (Phase::Active, false) => "is not active",
                    (Phase::Done, true) => "is done",
                    (Phase::Done, false) => "is not done",
                    (Phase::Failed, true) => "has failed",
                    (Phase::Failed, false) => "has not failed",
                };
                format!("{quest} {is}")
            }
            Question::Stage { story, value } => {
                let stage = self.stage(story.as_deref(), *value);
                format!("{quest} is {}in the stage {stage}", not(yes))
            }
            Question::StageReady { value, .. } => {
                format!("the stage of {quest} is {}complete", not(*value == yes))
            }
        }
    }

    pub(crate) fn outcome(outcome: Outcome) -> &'static str {
        match outcome {
            Outcome::Done => "The quest is done",
            Outcome::Failed => "The quest has failed",
        }
    }
}

fn full() -> Left {
    Left { boxes: MAX_BOXES }
}

fn wrong(id: NodeId, takes: SlotType) -> String {
    match takes {
        SlotType::YesNo => format!("(number {id} is no condition)"),
        takes => format!("(number {id} is not {takes})"),
    }
}

fn math(a: Said, op: MathOp, b: Said) -> Said {
    use Binds::{Phrase, Product, Sum};
    let (text, binds) = match op {
        MathOp::Plus => (format!("{} + {}", a.at_least(Sum), b.at_least(Sum)), Sum),
        MathOp::Minus => (
            format!("{} - {}", a.at_least(Sum), b.at_least(Product)),
            Sum,
        ),
        MathOp::Times => {
            let (a, b) = (a.at_least(Product), b.at_least(Product));
            (format!("{a} x {b}"), Product)
        }
        MathOp::Lower | MathOp::Higher => {
            let which = if op == MathOp::Lower {
                "lower"
            } else {
                "higher"
            };
            let (a, b) = (a.at_least(Sum), b.at_least(Sum));
            (format!("the {which} of {a} and {b}"), Phrase)
        }
    };
    Said { text, binds }
}

/// The same with the two sides exchanged.
fn turned(op: Op) -> Op {
    match op {
        Op::Below => Op::Above,
        Op::AtMost => Op::AtLeast,
        Op::Above => Op::Below,
        Op::AtLeast => Op::AtMost,
        Op::Equal | Op::NotEqual => op,
    }
}

fn is(op: Op) -> &'static str {
    match op {
        Op::Equal => "is",
        Op::NotEqual => "is not",
        Op::Below => "is less than",
        Op::AtMost => "is at most",
        Op::Above => "is more than",
        Op::AtLeast => "is at least",
    }
}

/// "carries at least 3 Wolf Pelt". `number`: `value`, if it is known.
fn has(verb: [&str; 2], op: Op, number: Option<i64>, value: &str, what: &str) -> String {
    let [does, does_not] = verb;
    match (op, number) {
        (Op::Equal, Some(0)) | (Op::Below, Some(1)) => format!("{does} no {what}"),
        (Op::Equal, _) => format!("{does} exactly {value} {what}"),
        (Op::NotEqual, _) => format!("{does_not} exactly {value} {what}"),
        (Op::Below, _) => format!("{does} less than {value} {what}"),
        (Op::AtMost, _) => format!("{does} at most {value} {what}"),
        (Op::Above, _) => format!("{does} more than {value} {what}"),
        (Op::AtLeast, _) => format!("{does} at least {value} {what}"),
    }
}

/// The clock shows minutes, but only the hour counts: "at most 8" is true
/// until 8:59.
fn hour(op: Op, hour: i64) -> String {
    let next = hour.saturating_add(1);
    match op {
        Op::Equal => format!("it is between {hour}:00 and {hour}:59"),
        Op::NotEqual => format!("it is not between {hour}:00 and {hour}:59"),
        Op::Below => format!("it is before {hour}:00"),
        Op::AtMost => format!("it is before {next}:00"),
        Op::AtLeast => format!("it is {hour}:00 or later"),
        Op::Above => format!("it is {next}:00 or later"),
    }
}
