//! Conditions and other parts of stories in plain English.

use std::collections::{BTreeMap, HashMap};

use crate::file::{Amount, Check, During, Kind, Node, Objective, ObjectiveKind, Op, StoryFile};
use crate::logic::MAX_LOGIC_DEPTH;
use crate::{NodeId, Outcome, Phase, Text, VarId, Weather};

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
    pub stories: HashMap<String, StoryTitle>,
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

/// Most logic boxes in one sentence. Nobody reads more, and in a hostile file
/// the same box can be reached in more ways than there is time for.
const MAX_BOXES: usize = 64;
/// So much of the text of a stage is enough to recognise it.
const STAGE_LETTERS: usize = 40;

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

    pub fn var(&self, id: VarId) -> String {
        let name = self.story.vars.iter().find(|var| var.id == id);
        match name.map(|var| var.name.trim()) {
            Some(name) if !name.is_empty() => name.to_owned(),
            _ => format!("variable {id}"),
        }
    }

    /// A text with the names of variables in the places of their values.
    pub fn text(&self, text: &str) -> String {
        let (parsed, problems) = Text::parse(text);
        if !problems.is_empty() {
            return text.to_owned();
        }
        parsed.with("{player}", |var| format!("{{{}}}", self.var(var)))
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
        let (key, count) = (&objective.target, objective.count);
        let times = match count {
            1 => String::new(),
            many => format!(" ({many} times)"),
        };
        match objective.kind {
            ObjectiveKind::Kill => format!("Kill {count} {}", self.monster(key)),
            ObjectiveKind::Collect => format!("Collect {count} {}", self.item(key)),
            ObjectiveKind::Talk => format!("Speak to {}{times}", self.who(key)),
            ObjectiveKind::Reach => format!("Go to {}{times}", self.spot(key)),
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

    // -------------------------------------------------------------- logic ---

    /// What is behind a condition pin, the whole tree of it: "carries at least
    /// 2 Sack of Flour and "killed by night" is at least 3". "always" if
    /// nothing is attached.
    pub fn condition(&self, when: Option<NodeId>) -> String {
        let Some(id) = when else {
            return "always".into();
        };
        self.tree(id, 1, &mut { MAX_BOXES }, false)
    }

    /// What one logic box says by itself, for the box on the canvas: a check
    /// in full, the others without what is attached to them.
    pub fn logic_box(&self, kind: &Kind) -> Option<String> {
        Some(match kind {
            Kind::Check { test } => self.check(test),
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
            _ => return None,
        })
    }

    /// `inner`: it is part of a longer sentence, which its own "and" or "or"
    /// must not be mixed up with.
    fn tree(&self, id: NodeId, depth: usize, left: &mut usize, inner: bool) -> String {
        if depth > MAX_LOGIC_DEPTH || *left == 0 {
            return "...".into();
        }
        *left -= 1;
        let (inputs, word, none) = match self.node(id).map(|node| &node.kind) {
            Some(Kind::Check { test }) => return self.check(test),
            Some(Kind::Not { input: None }) => return "never".into(),
            Some(Kind::Not { input: Some(input) }) => {
                return format!("not ({})", self.tree(*input, depth + 1, left, false));
            }
            Some(Kind::And { inputs }) => (inputs, " and ", "always"),
            Some(Kind::Or { inputs }) => (inputs, " or ", "never"),
            _ => return format!("(number {id} is no logic box)"),
        };
        if let [input] = inputs[..] {
            return self.tree(input, depth + 1, left, inner);
        }
        let mut parts = Vec::new();
        for input in inputs {
            if *left == 0 {
                parts.push("...".to_owned());
                break;
            }
            parts.push(self.tree(*input, depth + 1, left, true));
        }
        match parts.join(word) {
            _ if parts.is_empty() => none.into(),
            words if inner => format!("({words})"),
            words => words,
        }
    }

    fn amount(&self, amount: Amount) -> String {
        match amount {
            Amount::Number(number) => number.to_string(),
            Amount::Var { var } => format!("\"{}\"", self.var(var)),
        }
    }

    /// "is at least 3"
    fn is(&self, op: Op, value: Amount) -> String {
        let than = match op {
            Op::Equal => "is",
            Op::NotEqual => "is not",
            Op::Below => "is less than",
            Op::AtMost => "is at most",
            Op::Above => "is more than",
            Op::AtLeast => "is at least",
        };
        format!("{than} {}", self.amount(value))
    }

    /// "carries at least 3 Wolf Pelt"
    fn has(&self, verb: [&str; 2], op: Op, value: Amount, what: &str) -> String {
        let [does, does_not] = verb;
        let none = Amount::Number(0);
        if (op, value) == (Op::Equal, none) || (op, value) == (Op::Below, Amount::Number(1)) {
            return format!("{does} no {what}");
        }
        let value = self.amount(value);
        match op {
            Op::Equal => format!("{does} exactly {value} {what}"),
            Op::NotEqual => format!("{does_not} exactly {value} {what}"),
            Op::Below => format!("{does} less than {value} {what}"),
            Op::AtMost => format!("{does} at most {value} {what}"),
            Op::Above => format!("{does} more than {value} {what}"),
            Op::AtLeast => format!("{does} at least {value} {what}"),
        }
    }

    pub fn check(&self, check: &Check) -> String {
        match check {
            Check::Hour { op, value } => self.hour(*op, *value),
            Check::Weather { op, value } => {
                let not = if *op == Op::NotEqual { "not " } else { "" };
                let weather = match value {
                    Weather::Clear => "clear",
                    Weather::Fair => "fair",
                    Weather::Overcast => "overcast",
                    Weather::Mist => "mist",
                    Weather::Rain => "rain",
                    Weather::HeavyRain => "heavy rain",
                    Weather::Storm => "a storm",
                };
                format!("the weather is {not}{weather}")
            }
            Check::Level { op, value } => format!("the level {}", self.is(*op, *value)),
            Check::Gold { op, value } => self.has(["has", "does not have"], *op, *value, "gold"),
            Check::Item { item, op, value } => {
                let item = self.item(item);
                self.has(["carries", "does not carry"], *op, *value, &item)
            }
            Check::Var { var, op, value } => {
                format!("\"{}\" {}", self.var(*var), self.is(*op, *value))
            }
            Check::Quest { story, op, value } => {
                let quest = self.quest(story.as_deref());
                let is = match (value, *op != Op::NotEqual) {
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
            Check::Stage { story, op, value } => {
                let quest = self.quest(story.as_deref());
                let not = if *op == Op::NotEqual { "not " } else { "" };
                let stage = self.stage(story.as_deref(), *value);
                format!("{quest} is {not}in the stage {stage}")
            }
            Check::StageReady { story, op, value } => {
                let quest = self.quest(story.as_deref());
                let not = if (*op != Op::NotEqual) == *value {
                    ""
                } else {
                    "not "
                };
                format!("the stage of {quest} is {not}complete")
            }
            Check::Objective {
                story,
                objective,
                op,
                value,
            } => {
                let quest = self.quest(story.as_deref());
                let is = self.is(*op, *value);
                format!("the count of objective {objective} of {quest} {is}")
            }
            Check::Chance { value } => {
                format!("a chance of {} out of 100", self.amount(*value))
            }
        }
    }

    /// The clock shows minutes, but only the hour counts: "at most 8" is true
    /// until 8:59.
    fn hour(&self, op: Op, value: Amount) -> String {
        let Amount::Number(hour) = value else {
            return format!("the hour {}", self.is(op, value));
        };
        match op {
            Op::Equal => format!("it is between {hour}:00 and {hour}:59"),
            Op::NotEqual => format!("it is not between {hour}:00 and {hour}:59"),
            Op::Below => format!("it is before {hour}:00"),
            Op::AtMost => format!("it is before {}:00", hour.saturating_add(1)),
            Op::AtLeast => format!("it is {hour}:00 or later"),
            Op::Above => format!("it is {}:00 or later", hour.saturating_add(1)),
        }
    }

    pub(crate) fn outcome(outcome: Outcome) -> &'static str {
        match outcome {
            Outcome::Done => "The quest is done",
            Outcome::Failed => "The quest has failed",
        }
    }
}
