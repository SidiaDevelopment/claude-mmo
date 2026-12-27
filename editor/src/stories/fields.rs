//! What can be changed right on a box on the canvas: its slots, and what else
//! is chosen in it. As plain functions: how it is drawn is in `canvas`.

use std::ops::RangeInclusive;

use story::file::{Kind, MathOp, ObjectiveKind, Op, Question, StoryFile};
use story::PieceFile;
use story::{Held, NodeId, Phase, SlotAt, SlotInfo, SlotType, VarId, MAX_PARTS};

use super::facts::Thing;
use super::graph::{self, Defaults};
use super::words::{self, Words};

/// A place on a box that a click changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Field {
    Slot(SlotAt),
    /// What an "Item", "Monster" or "Person" box holds.
    Thing,
    /// That of a "Number" box.
    Number,
    /// Which piece a box uses, or which input of its own piece it gives.
    Which,
    /// How a variable changes, two numbers are put together, or compared.
    Op,
    /// Which objective.
    Nth,
    /// What an "Is it so" box asks for.
    What,
    /// The answer to that which means yes.
    Answer,
    /// One more item that is taken, or given.
    AddTake,
    AddGive,
}

/// What a field looks like.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Looks {
    /// A list opens.
    List,
    /// A number is written there.
    Number,
    /// A line feeds it: only to be read.
    Fed(NodeId, SlotType),
    /// It adds something.
    Button,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    pub text: String,
    pub looks: Looks,
    /// Something has to be chosen here.
    pub missing: bool,
}

pub const MATH_OPS: [MathOp; 5] = [
    MathOp::Plus,
    MathOp::Minus,
    MathOp::Times,
    MathOp::Lower,
    MathOp::Higher,
];

/// Between the two numbers: "40, but at most 30".
pub fn math_op(op: MathOp) -> &'static str {
    match op {
        MathOp::Plus => "+",
        MathOp::Minus => "-",
        MathOp::Times => "x",
        MathOp::Lower => "but at most",
        MathOp::Higher => "but at least",
    }
}

fn about_math(op: MathOp) -> &'static str {
    match op {
        MathOp::Plus => "both together",
        MathOp::Minus => "the first without the second",
        MathOp::Times => "the first so many times",
        MathOp::Lower => "the lower of the two",
        MathOp::Higher => "the higher of the two",
    }
}

pub const COMPARE_OPS: [Op; 6] = [
    Op::Equal,
    Op::NotEqual,
    Op::Below,
    Op::AtMost,
    Op::Above,
    Op::AtLeast,
];

pub fn compare_op(op: Op) -> &'static str {
    match op {
        Op::Equal => "is",
        Op::NotEqual => "is not",
        Op::Below => "is below",
        Op::AtMost => "is at most",
        Op::Above => "is above",
        Op::AtLeast => "is at least",
    }
}

/// What an "Is it so" box can ask for.
pub const QUESTIONS: [(&str, &str); 4] = [
    ("quest", "How far a quest is"),
    ("stage", "Which stage a quest is in"),
    ("stage_ready", "Whether all objectives are met"),
    ("weather", "The weather"),
];

pub fn new_question(name: &str, story: Option<String>, of: Words) -> Option<Question> {
    Some(match name {
        "quest" => Question::Quest {
            story,
            value: Phase::Active,
        },
        "stage" => {
            let stages = stages(of, story.as_deref());
            let first = stages.first().map_or(NodeId(0), |(id, _)| *id);
            Question::Stage {
                story,
                value: first,
            }
        }
        "stage_ready" => Question::StageReady { story, value: true },
        "weather" => Question::Weather {
            value: words::WEATHERS[0],
        },
        _ => return None,
    })
}

/// The stages of a story, with what the quest log says.
pub fn stages(words: Words, story: Option<&str>) -> Vec<(NodeId, String)> {
    match story.filter(|key| *key != words.story.key) {
        Some(key) => {
            let story = words.facts.story(key);
            story.map_or_else(Vec::new, |story| story.stages.clone())
        }
        None => {
            let nodes = words.story.nodes.iter();
            let stages = nodes.filter_map(|node| match &node.kind {
                Kind::Stage { text, .. } => Some((node.id, words.text(text))),
                _ => None,
            });
            stages.collect()
        }
    }
}

fn thing(key: impl ToString, label: impl Into<String>, about: impl Into<String>) -> Thing {
    Thing {
        key: key.to_string(),
        label: label.into(),
        about: about.into(),
    }
}

/// Who can say a line besides the persons.
pub const SPEAKERS: [(&str, &str, &str); 3] = [
    ("", "The one spoken to", "whoever the player speaks with"),
    ("player", "The player", ""),
    ("narrator", "The narrator", "nobody who is there"),
];

/// What can be put into a slot of this type.
pub fn things(words: Words, slot: &SlotInfo) -> Vec<Thing> {
    let facts = words.facts;
    match slot.takes {
        SlotType::Item => facts.items.clone(),
        SlotType::Monster => facts.monsters.clone(),
        SlotType::Place => facts.places.clone(),
        SlotType::Area => facts.areas.clone(),
        SlotType::Object => facts.objects.clone(),
        SlotType::Variable => {
            let vars = words.story.vars.iter();
            vars.map(|var| thing(var.id, &var.name, "")).collect()
        }
        SlotType::Person => {
            let mut all = Vec::new();
            if slot.at == SlotAt::Speaker {
                all.extend(SPEAKERS.map(|(key, label, about)| thing(key, label, about)));
            }
            all.extend(facts.who.iter().cloned());
            all
        }
        SlotType::Story => {
            let mut all = vec![thing("", "this quest", "the story that is open")];
            let others = facts.stories.iter().filter(|s| s.key != words.story.key);
            all.extend(others.map(|story| {
                let about = if story.quest { "quest" } else { "no quest" };
                thing(&story.key, &story.name, about)
            }));
            all
        }
        SlotType::Number | SlotType::YesNo => Vec::new(),
    }
}

/// What the list of a field offers. Empty: it has no list.
pub fn choices(words: Words, kind: &Kind, field: Field) -> Vec<Thing> {
    let facts = words.facts;
    match (field, kind) {
        (Field::Slot(SlotAt::Target(i)), Kind::Stage { objectives, .. })
            if objectives
                .get(i)
                .is_some_and(|goal| goal.kind == ObjectiveKind::Escort) =>
        {
            facts.persons.clone()
        }
        (Field::Slot(at), kind) => kind
            .slot(at)
            .map_or_else(Vec::new, |slot| things(words, &slot)),
        (Field::Which, Kind::Piece { .. }) => {
            let pieces = facts.pieces.iter();
            pieces.map(|p| thing(p.id, &p.name, &p.key)).collect()
        }
        (Field::Which, Kind::PieceInput { .. }) => {
            let inputs = facts.piece_of(words.story).map(|piece| &piece.inputs);
            let inputs = inputs.into_iter().flatten();
            inputs
                .map(|input| thing(input.id, &input.name, type_name(input.takes)))
                .collect()
        }
        (Field::Thing, Kind::Item { .. }) => facts.items.clone(),
        (Field::Thing, Kind::Monster { .. }) => facts.monsters.clone(),
        (Field::Thing, Kind::Person { .. }) => facts.who.clone(),
        (Field::Op, Kind::Set { .. }) => numbered(words::SET_OPS.map(|op| (words::set_op(op), ""))),
        (Field::Op, Kind::Math { .. }) => {
            numbered(MATH_OPS.map(|op| (math_op(op), about_math(op))))
        }
        (Field::Op, Kind::Compare { .. }) => numbered(COMPARE_OPS.map(|op| (compare_op(op), ""))),
        (Field::What, Kind::Is { .. }) => {
            let all = QUESTIONS.iter();
            all.map(|(key, label)| thing(key, *label, "")).collect()
        }
        (Field::Answer, Kind::Is { question }) => match question {
            Question::Quest { .. } => numbered(words::PHASES.map(|p| (words::phase(p), ""))),
            Question::Stage { story, .. } => {
                let stages = stages(words, story.as_deref()).into_iter();
                let named = stages.map(|(id, text)| {
                    let text = words::short(&text, 60);
                    thing(id, text, format!("box {id}"))
                });
                named.collect()
            }
            Question::StageReady { .. } => numbered(READY.map(|text| (text, ""))),
            Question::Weather { .. } => {
                numbered(words::WEATHERS.map(|weather| (words::weather(weather), "")))
            }
        },
        _ => Vec::new(),
    }
}

/// The first is the answer yes.
const READY: [&str; 2] = ["has met all objectives", "has not met all objectives"];

/// Things that have no key are called by their place.
fn numbered<const N: usize>(all: [(&str, &str); N]) -> Vec<Thing> {
    let all = all.into_iter().enumerate();
    all.map(|(i, (label, about))| thing(i, label, about))
        .collect()
}

/// Puts what was chosen from the list into the box.
pub fn choose(words: Words, kind: &mut Kind, field: Field, key: &str) {
    let place = key.parse::<usize>().unwrap_or(usize::MAX);
    match (field, kind) {
        (Field::Slot(at), kind) => {
            let takes = kind.slot(at).map(|slot| slot.takes);
            let held = match takes {
                Some(SlotType::Story) if key.is_empty() => Held::Empty,
                Some(SlotType::Variable) => match key.parse() {
                    Ok(id) => Held::Var(VarId(id)),
                    Err(_) => return,
                },
                _ => Held::Key(key.to_owned()),
            };
            kind.put(at, held);
            if let Kind::Is { question } = kind {
                // Its stages are others.
                if let Question::Stage { story, .. } = question {
                    if let Some(new) = new_question("stage", story.clone(), words) {
                        *question = new;
                    }
                }
            }
        }
        (
            Field::Thing,
            Kind::Item { item: held }
            | Kind::Monster { monster: held }
            | Kind::Person { person: held },
        ) => key.clone_into(held),
        (Field::Which, kind @ Kind::Piece { .. }) => {
            if let Some(piece) = words.facts.piece(key.parse().ok()) {
                *kind = other_piece(kind, piece);
            }
        }
        (Field::Which, Kind::PieceInput { input, gives }) => {
            let piece = words.facts.piece_of(words.story);
            let known = key.parse().ok();
            let known = known.and_then(|id| piece?.input(id));
            if let Some(known) = known {
                (*input, *gives) = (known.id, known.takes);
            }
        }
        (Field::Op, Kind::Set { op, .. }) => {
            *op = words::SET_OPS.get(place).copied().unwrap_or(*op);
        }
        (Field::Op, Kind::Math { op, .. }) => *op = MATH_OPS.get(place).copied().unwrap_or(*op),
        (Field::Op, Kind::Compare { op, .. }) => {
            *op = COMPARE_OPS.get(place).copied().unwrap_or(*op);
        }
        (Field::What, Kind::Is { question }) => {
            let story = question.story().map(str::to_owned);
            if question.name() != key {
                if let Some(new) = new_question(key, story, words) {
                    *question = new;
                }
            }
        }
        (Field::Answer, Kind::Is { question }) => match question {
            Question::Quest { value, .. } => {
                *value = words::PHASES.get(place).copied().unwrap_or(*value);
            }
            Question::Stage { value, .. } => *value = key.parse().map_or(*value, NodeId),
            Question::StageReady { value, .. } => *value = place == 0,
            Question::Weather { value } => {
                *value = words::WEATHERS.get(place).copied().unwrap_or(*value);
            }
        },
        _ => {}
    }
}

/// The key of what is chosen now, as in the list.
pub fn chosen(kind: &Kind, field: Field) -> Option<String> {
    let place = |place: Option<usize>| place.map(|place| place.to_string());
    match (field, kind) {
        (Field::Slot(at), kind) => match kind.slot(at)?.holds {
            Held::Key(key) => Some(key),
            Held::Empty => Some(String::new()),
            Held::Var(id) => Some(id.to_string()),
            _ => None,
        },
        (Field::Thing, kind) => kind.key().map(str::to_owned),
        (Field::Which, Kind::Piece { piece, .. }) => {
            Some(piece.map_or_else(String::new, |id| id.to_string()))
        }
        (Field::Which, Kind::PieceInput { input, .. }) => Some(input.to_string()),
        (Field::Op, Kind::Set { op, .. }) => {
            place(words::SET_OPS.iter().position(|other| other == op))
        }
        (Field::Op, Kind::Math { op, .. }) => place(MATH_OPS.iter().position(|o| o == op)),
        (Field::Op, Kind::Compare { op, .. }) => place(COMPARE_OPS.iter().position(|o| o == op)),
        (Field::What, Kind::Is { question }) => Some(question.name().to_owned()),
        (Field::Answer, Kind::Is { question }) => match question {
            Question::Quest { value, .. } => {
                place(words::PHASES.iter().position(|other| other == value))
            }
            Question::Stage { value, .. } => Some(value.to_string()),
            Question::StageReady { value, .. } => place(Some(usize::from(!value))),
            Question::Weather { value } => {
                place(words::WEATHERS.iter().position(|other| other == value))
            }
        },
        _ => None,
    }
}

pub const ANY: RangeInclusive<i64> = -2_147_483_648..=2_147_483_647;

/// What may be written into a number of this box.
pub fn range(field: Field) -> RangeInclusive<i64> {
    match field {
        Field::Nth => 1..=i64::try_from(MAX_PARTS).unwrap_or(1),
        Field::Slot(at) => match at {
            SlotAt::TakeCount(_) | SlotAt::GiveCount(_) | SlotAt::Count(_) => 1..=65_535,
            SlotAt::TakeGold | SlotAt::GiveGold | SlotAt::GiveXp => 0..=1_000_000_000,
            SlotAt::Percent => 0..=100,
            SlotAt::Seconds => 1..=story::file::MAX_WAIT,
            SlotAt::TimeLimit => 0..=story::file::MAX_TIME_LIMIT,
            SlotAt::By => -200..=200,
            _ => ANY,
        },
        _ => ANY,
    }
}

/// The number that is written in a field.
pub fn number(kind: &Kind, field: Field) -> Option<i64> {
    match (field, kind) {
        (Field::Slot(at), kind) => match kind.slot(at)?.holds {
            Held::Number(number) => Some(number),
            _ => None,
        },
        (Field::Number, Kind::Number { value }) => Some(*value),
        (Field::Nth, Kind::Objective { n }) => Some((*n).into()),
        _ => None,
    }
}

pub fn set_number(kind: &mut Kind, field: Field, number: i64) {
    let range = range(field);
    let number = number.clamp(*range.start(), *range.end());
    match (field, kind) {
        (Field::Slot(at), kind) => {
            kind.put(at, Held::Number(number));
        }
        (Field::Number, Kind::Number { value }) => *value = number,
        (Field::Nth, Kind::Objective { n }) => *n = number.try_into().unwrap_or(*n),
        _ => {}
    }
}

/// One more item to take or to give. Returns the slot to choose it in.
pub fn add_item(kind: &mut Kind, field: Field, defaults: &Defaults) -> Option<Field> {
    let Kind::Exchange { take, give, .. } = kind else {
        return None;
    };
    let (list, at): (_, fn(usize) -> SlotAt) = match field {
        Field::AddTake => (take, SlotAt::TakeItem),
        Field::AddGive => (give, SlotAt::GiveItem),
        _ => return None,
    };
    if list.len() >= MAX_PARTS {
        return None;
    }
    list.push(graph::new_stack(&defaults.item));
    Some(Field::Slot(at(list.len() - 1)))
}

fn is_known(words: Words, slot: &SlotInfo, key: &str) -> bool {
    let titles = &words.facts.titles;
    let special = || SPEAKERS.iter().any(|(special, ..)| *special == key);
    match slot.takes {
        SlotType::Item => titles.items.contains_key(key),
        SlotType::Monster => titles.monsters.contains_key(key),
        SlotType::Place => titles.spots.contains_key(key) || titles.areas.contains_key(key),
        SlotType::Area => titles.areas.contains_key(key),
        SlotType::Object => titles.objects.contains_key(key),
        SlotType::Person => titles.who.contains_key(key) || slot.at == SlotAt::Speaker && special(),
        SlotType::Story => key == words.story.key || titles.stories.contains_key(key),
        SlotType::Number | SlotType::YesNo | SlotType::Variable => true,
    }
}

/// What a field says now. `plain`: the words of the crate, which are made once
/// for many boxes. None: the box has no such field.
pub fn shown(words: Words, plain: &story::Words, kind: &Kind, field: Field) -> Option<Shown> {
    let list = |text: String, missing: bool| Shown {
        text,
        looks: Looks::List,
        missing,
    };
    if let Field::Slot(at) = field {
        let slot = kind.slot(at)?;
        let (looks, missing) = match &slot.holds {
            Held::Box(id) => (Looks::Fed(*id, slot.takes), false),
            Held::Number(_) => (Looks::Number, false),
            Held::Key(key) => (Looks::List, !is_known(words, &slot, key)),
            Held::Empty => (Looks::List, false),
            Held::Var(id) => {
                let known = super::vars::name(words.story, *id).is_some();
                (Looks::List, !known)
            }
        };
        let mut text = plain.slot(&slot);
        if let (true, Held::Key(key)) = (missing, &slot.holds) {
            text = unknown(key);
        }
        if missing && slot.takes == SlotType::Variable {
            text = unknown("");
        }
        if matches!(slot.takes, SlotType::Story | SlotType::Variable) && !missing {
            // Not in quotation marks, as it would be in a sentence.
            text = text.trim_matches('"').to_owned();
        }
        if at == SlotAt::Speaker {
            let special = SPEAKERS
                .iter()
                .find(|(key, ..)| slot.holds == Held::Key((*key).into()));
            if let Some((_, label, _)) = special {
                (*label).clone_into(&mut text);
            }
        }
        return Some(Shown {
            text,
            looks,
            missing,
        });
    }
    let titles = &words.facts.titles;
    let named = |titles: &std::collections::HashMap<String, String>, key: &str| {
        let title = titles.get(key).cloned();
        let missing = title.is_none();
        list(title.unwrap_or_else(|| unknown(key)), missing)
    };
    Some(match (field, kind) {
        (Field::Thing, Kind::Item { item }) => named(&titles.items, item),
        (Field::Thing, Kind::Monster { monster }) => named(&titles.monsters, monster),
        (Field::Thing, Kind::Person { person }) => named(&titles.who, person),
        (Field::Number, Kind::Number { value }) => Shown {
            text: value.to_string(),
            looks: Looks::Number,
            missing: false,
        },
        (Field::Nth, Kind::Objective { n }) => Shown {
            text: n.to_string(),
            looks: Looks::Number,
            missing: false,
        },
        (Field::AddTake | Field::AddGive, _) => Shown {
            text: "+ item".to_owned(),
            looks: Looks::Button,
            missing: false,
        },
        (field, kind) => {
            let now = chosen(kind, field)?;
            let all = choices(words, kind, field);
            match all.into_iter().find(|thing| thing.key == now) {
                Some(thing) => list(thing.label, false),
                None if field == Field::Answer => list("a stage that is gone".to_owned(), true),
                None if matches!(kind, Kind::PieceInput { .. }) => {
                    list("choose an input".to_owned(), true)
                }
                None => list(
                    match kind {
                        Kind::Piece { name, .. } => unknown(name),
                        _ => unknown(&now),
                    },
                    true,
                ),
            }
        }
    })
}

/// A box of a piece that is to use another one: what fits stays.
fn other_piece(kind: &Kind, piece: &PieceFile) -> Kind {
    let mut kind = kind.clone();
    if let Kind::Piece { piece: used, .. } = &mut kind {
        *used = Some(piece.id);
    }
    piece.renew(&kind).unwrap_or(kind)
}

/// What an input of a piece can be, for lists.
pub fn type_name(takes: SlotType) -> &'static str {
    match takes {
        SlotType::Number => "a number",
        SlotType::Item => "an item",
        SlotType::Monster => "a monster",
        SlotType::Person => "a person",
        SlotType::Place => "a spot or an area",
        SlotType::Area => "an area",
        SlotType::Object => "an object",
        SlotType::Variable => "a variable",
        SlotType::Story => "a quest",
        SlotType::YesNo => "yes or no",
    }
}

fn unknown(key: &str) -> String {
    if key.is_empty() {
        "choose one".to_owned()
    } else {
        format!("{key}: unknown")
    }
}

/// How many slots of the story hold what is written in this one, if it can be
/// a box.
pub fn written(story: &StoryFile, node: NodeId, field: Field) -> usize {
    match field {
        Field::Slot(at) => story.same_written(node, at).len(),
        _ => 0,
    }
}

/// What a slot is called, for lists and sentences.
pub fn slot_name(kind: &Kind, at: SlotAt) -> String {
    let nth = |what: &str, i: usize| format!("{what} {}", i + 1);
    match (at, kind) {
        (SlotAt::When, _) => "only if".into(),
        (SlotAt::Answer(i), _) => nth("answer", i),
        (SlotAt::Input(i), _) => nth("condition", i),
        (SlotAt::Who, Kind::Regard { .. } | Kind::ChangeRegard { .. }) => "person".into(),
        (SlotAt::Who, _) => "spoken to".into(),
        (SlotAt::Area, _) => "area".into(),
        (SlotAt::Object, _) => "object".into(),
        (SlotAt::Variable, _) => "variable".into(),
        (SlotAt::By, _) => "by how much".into(),
        (SlotAt::Seconds, _) => "seconds".into(),
        (SlotAt::Goal(i), _) => nth("where to, objective", i),
        (SlotAt::TimeLimit, _) => "time limit".into(),
        (SlotAt::Piece(i), _) => nth("input", i),
        (SlotAt::Monster, _) => "monster".into(),
        (SlotAt::Item, _) => "item".into(),
        (SlotAt::Speaker, _) => "speaker".into(),
        (SlotAt::Value, _) => "value".into(),
        (SlotAt::TakeItem(i), _) => nth("item taken", i),
        (SlotAt::TakeCount(i), _) => nth("how many taken", i),
        (SlotAt::TakeGold, _) => "gold taken".into(),
        (SlotAt::GiveItem(i), _) => nth("item given", i),
        (SlotAt::GiveCount(i), _) => nth("how many given", i),
        (SlotAt::GiveGold, _) => "gold given".into(),
        (SlotAt::GiveXp, _) => "experience given".into(),
        (SlotAt::Target(i), _) => nth("objective", i),
        (SlotAt::Count(i), _) => nth("how many of objective", i),
        (SlotAt::A, _) => "first number".into(),
        (SlotAt::B, _) => "second number".into(),
        (SlotAt::From, _) => "from".into(),
        (SlotAt::To, _) => "to".into(),
        (SlotAt::Percent, _) => "chance".into(),
        (SlotAt::Story, _) => "quest".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stories::testing::{empty, example, facts};

    #[test]
    fn whatever_is_in_a_list_can_be_chosen() {
        let (story, facts) = (example("wolves_at_the_gate"), facts());
        let words = Words {
            story: &story,
            facts: &facts,
        };
        let fields = [
            Field::Thing,
            Field::Which,
            Field::Op,
            Field::What,
            Field::Answer,
        ];
        let mut seen = 0;
        for name in Kind::NAMES {
            let kind = graph::new_kind(name, &story, &Defaults::default()).unwrap();
            let slots = kind.slots().into_iter().map(|slot| Field::Slot(slot.at));
            for field in fields.into_iter().chain(slots) {
                for thing in choices(words, &kind, field) {
                    let mut kind = kind.clone();
                    choose(words, &mut kind, field, &thing.key);
                    assert_eq!(chosen(&kind, field), Some(thing.key), "{name} {field:?}");
                    let shown = shown(words, &words.plain(), &kind, field).unwrap();
                    assert!(!shown.missing, "{name} {field:?}");
                    seen += 1;
                }
            }
        }
        assert!(seen > 100);
    }

    #[test]
    fn numbers_stay_in_what_is_possible() {
        let mut kind = graph::new_kind("exchange", &empty(), &Defaults::default()).unwrap();
        let gold = Field::Slot(SlotAt::GiveGold);
        set_number(&mut kind, gold, -5);
        assert_eq!(number(&kind, gold), Some(0));
        let slot = add_item(&mut kind, Field::AddGive, &Defaults::default());
        assert_eq!(slot, Some(Field::Slot(SlotAt::GiveItem(0))));
        let count = Field::Slot(SlotAt::GiveCount(0));
        set_number(&mut kind, count, 70_000);
        assert_eq!(number(&kind, count), Some(65_535));
    }
}
