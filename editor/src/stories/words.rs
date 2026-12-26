//! Stories in words: what a box shows on the canvas, conditions, and the
//! problems that the checks find.

use story::file::{Kind, Objective, ObjectiveKind, Op, SetOp, Stack, StoryFile, Term};
use story::{NodeId, Outcome, Phase, Problem, VarId, Weather};

use super::facts::{label, Facts};
use super::graph::{self, offer, Pin};
use super::vars;

/// How a row of a box looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Who speaks or is spoken to.
    Name,
    Text,
    /// Something is missing.
    Empty,
    Condition,
}

/// What a box shows, before it is known where the lines break.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Content {
    pub title: String,
    pub rows: Vec<(Tone, String)>,
    /// The outputs with their names. One without a name is beside the title.
    pub pins: Vec<(Pin, String)>,
}

/// To read conditions and texts of a story.
#[derive(Clone, Copy)]
pub struct Words<'a> {
    pub story: &'a StoryFile,
    pub facts: &'a Facts,
}

pub const WEATHERS: [Weather; 7] = [
    Weather::Clear,
    Weather::Fair,
    Weather::Overcast,
    Weather::Mist,
    Weather::Rain,
    Weather::HeavyRain,
    Weather::Storm,
];

pub fn weather(weather: Weather) -> &'static str {
    match weather {
        Weather::Clear => "clear",
        Weather::Fair => "fair",
        Weather::Overcast => "overcast",
        Weather::Mist => "mist",
        Weather::Rain => "rain",
        Weather::HeavyRain => "heavy rain",
        Weather::Storm => "a storm",
    }
}

pub const PHASES: [Phase; 4] = [Phase::None, Phase::Active, Phase::Done, Phase::Failed];

pub fn phase(phase: Phase) -> &'static str {
    match phase {
        Phase::None => "not started",
        Phase::Active => "active",
        Phase::Done => "done",
        Phase::Failed => "failed",
    }
}

pub const OPS: [Op; 6] = [
    Op::Equal,
    Op::NotEqual,
    Op::Below,
    Op::AtMost,
    Op::Above,
    Op::AtLeast,
];

pub fn op(op: Op) -> &'static str {
    match op {
        Op::Equal => "is",
        Op::NotEqual => "is not",
        Op::Below => "is less than",
        Op::AtMost => "is at most",
        Op::Above => "is more than",
        Op::AtLeast => "is at least",
    }
}

pub const SET_OPS: [SetOp; 3] = [SetOp::To, SetOp::Add, SetOp::Subtract];

pub fn set_op(op: SetOp) -> &'static str {
    match op {
        SetOp::To => "becomes",
        SetOp::Add => "goes up by",
        SetOp::Subtract => "goes down by",
    }
}

pub const OBJECTIVES: [ObjectiveKind; 4] = [
    ObjectiveKind::Kill,
    ObjectiveKind::Collect,
    ObjectiveKind::Talk,
    ObjectiveKind::Reach,
];

pub fn objective_kind(kind: ObjectiveKind) -> &'static str {
    match kind {
        ObjectiveKind::Kill => "Kill",
        ObjectiveKind::Collect => "Collect",
        ObjectiveKind::Talk => "Speak to",
        ObjectiveKind::Reach => "Go to",
    }
}

pub fn outcome(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Done => "done",
        Outcome::Failed => "failed",
    }
}

/// So much of a text, on one line.
pub fn short(text: &str, most: usize) -> String {
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if words.chars().count() <= most {
        return words;
    }
    let start: String = words.chars().take(most).collect();
    format!("{}...", start.trim_end())
}

impl Words<'_> {
    pub fn var(&self, id: VarId) -> String {
        match vars::name(self.story, id) {
            Some(name) if !name.trim().is_empty() => name.to_owned(),
            _ if id == VarId(0) => "(no variable)".to_owned(),
            _ => format!("variable {id}"),
        }
    }

    /// A text with the names of variables in place of their numbers.
    pub fn text(&self, text: &str) -> String {
        let mut shown = text.to_owned();
        for id in graph::vars_in(text) {
            let name = format!("{{{}}}", self.var(id));
            shown = shown.replace(&graph::var_mark(id), &name);
        }
        shown
    }

    /// `most`: so many letters of what the quest log says.
    pub fn stage(&self, story: Option<&str>, id: NodeId, most: usize) -> String {
        let of = match story {
            Some(key) if key != self.story.key => self.facts.story(key).map(|s| &s.stages),
            _ => None,
        };
        let text = match of {
            Some(stages) => {
                let stage = stages.iter().find(|(stage, _)| *stage == id);
                stage.map(|(_, text)| text.clone())
            }
            None => match graph::node(self.story, id).map(|node| &node.kind) {
                Some(Kind::Stage { text, .. }) => Some(self.text(text)),
                _ => None,
            },
        };
        match text {
            Some(text) if !text.trim().is_empty() => format!("{id}: {}", short(&text, most)),
            _ => format!("{id}"),
        }
    }

    fn quest(&self, story: Option<&str>) -> String {
        match story {
            None => "the quest".to_owned(),
            Some(key) => {
                let name = self.facts.story(key).map_or(key, |story| &story.name);
                format!("the quest \"{name}\"")
            }
        }
    }

    pub fn term(&self, term: &Term) -> String {
        match term {
            Term::Hour { op: o, value } => format!("the hour {} {value}", op(*o)),
            Term::Weather { op: o, value } => format!("the weather {} {}", op(*o), weather(*value)),
            Term::Level { op: o, value } => format!("the level {} {value}", op(*o)),
            Term::Gold { op: o, value } => format!("the gold {} {value}", op(*o)),
            Term::Item { item, op: o, value } => {
                let what = label(&self.facts.items, item);
                format!("carried {what} {} {value}", op(*o))
            }
            Term::Var { var, op: o, value } => {
                format!("\"{}\" {} {value}", self.var(*var), op(*o))
            }
            Term::Quest {
                story,
                op: o,
                value,
            } => {
                let quest = self.quest(story.as_deref());
                format!("{quest} {} {}", op(*o), phase(*value))
            }
            Term::Stage {
                story,
                op: o,
                value,
            } => {
                let stage = self.stage(story.as_deref(), *value, 16);
                let of = match story {
                    Some(_) => format!(" of {}", self.quest(story.as_deref())),
                    None => String::new(),
                };
                format!("the stage{of} {} {stage}", op(*o))
            }
            Term::StageReady {
                story,
                op: o,
                value,
            } => {
                let of = match story {
                    Some(_) => format!(" of {}", self.quest(story.as_deref())),
                    None => String::new(),
                };
                let not = if (*o != Op::NotEqual) == *value {
                    ""
                } else {
                    "not "
                };
                format!("the stage{of} is {not}fulfilled")
            }
            Term::Chance { value } => format!("{value} times out of 100"),
        }
    }

    /// Empty for one that always holds.
    pub fn condition(&self, when: &[Term]) -> String {
        let terms: Vec<String> = when.iter().map(|term| self.term(term)).collect();
        terms.join(", and ")
    }

    fn stacks(&self, stacks: &[Stack], gold: u32, xp: u32) -> Option<String> {
        let mut parts: Vec<String> = stacks
            .iter()
            .map(|stack| {
                format!(
                    "{} x {}",
                    stack.count,
                    label(&self.facts.items, &stack.item)
                )
            })
            .collect();
        if gold > 0 {
            parts.push(format!("{gold} gold"));
        }
        if xp > 0 {
            parts.push(format!("{xp} experience"));
        }
        (!parts.is_empty()).then(|| parts.join(", "))
    }

    pub fn target<'b>(&'b self, kind: ObjectiveKind, key: &'b str) -> &'b str {
        let things = match kind {
            ObjectiveKind::Kill => &self.facts.monsters,
            ObjectiveKind::Collect => &self.facts.items,
            ObjectiveKind::Talk => &self.facts.who,
            ObjectiveKind::Reach => &self.facts.spots,
        };
        label(things, key)
    }

    pub fn objective(&self, objective: &Objective) -> String {
        let what = objective_kind(objective.kind);
        let target = self.target(objective.kind, &objective.target);
        match objective.kind {
            ObjectiveKind::Talk | ObjectiveKind::Reach if objective.count == 1 => {
                format!("{what} {target}")
            }
            _ => format!("{what} {} x {target}", objective.count),
        }
    }

    pub fn speaker<'b>(&'b self, speaker: &'b str) -> &'b str {
        match speaker {
            "" => "The one spoken to",
            "player" => "The player",
            "narrator" => "The narrator",
            key => label(&self.facts.who, key),
        }
    }

    pub fn content(&self, kind: &Kind) -> Content {
        let mut content = Content {
            title: offer(kind).label.to_owned(),
            ..Content::default()
        };
        let rows = &mut content.rows;
        let written = |text: &str| {
            if text.trim().is_empty() {
                (Tone::Empty, "(no words yet)".to_owned())
            } else {
                (Tone::Text, self.text(text))
            }
        };
        let holds = |when: &[Term]| {
            let words = self.condition(when);
            (!words.is_empty()).then(|| (Tone::Condition, format!("if {words}")))
        };
        match kind {
            Kind::Talk {
                who, topic, when, ..
            } => {
                rows.push((Tone::Name, label(&self.facts.who, who).to_owned()));
                if !topic.trim().is_empty() {
                    rows.push((Tone::Text, format!("\"{}\"", self.text(topic))));
                }
                rows.extend(holds(when));
            }
            Kind::OnKill { monster, when, .. } => {
                let monster = label(&self.facts.monsters, monster);
                rows.push((Tone::Name, monster.to_owned()));
                rows.extend(holds(when));
            }
            Kind::OnPickup { item, when, .. } => {
                rows.push((Tone::Name, label(&self.facts.items, item).to_owned()));
                rows.extend(holds(when));
            }
            Kind::Say { speaker, text, .. } => {
                if !speaker.is_empty() {
                    rows.push((Tone::Name, self.speaker(speaker).to_owned()));
                }
                rows.push(written(text));
            }
            Kind::Choice { .. } | Kind::Branch { .. } | Kind::Random { .. } | Kind::Shop {} => {}
            Kind::Set { var, op, value, .. } => {
                let tone = match vars::name(self.story, *var) {
                    Some(_) => Tone::Text,
                    None => Tone::Empty,
                };
                rows.push((
                    tone,
                    format!("\"{}\" {} {value}", self.var(*var), set_op(*op)),
                ));
            }
            Kind::Exchange {
                take,
                take_gold,
                give,
                give_gold,
                give_xp,
                ..
            } => {
                let takes = self.stacks(take, *take_gold, 0);
                let gives = self.stacks(give, *give_gold, *give_xp);
                if takes.is_none() && gives.is_none() {
                    rows.push((Tone::Empty, "(nothing yet)".to_owned()));
                }
                rows.extend(takes.map(|what| (Tone::Text, format!("Takes {what}"))));
                rows.extend(gives.map(|what| (Tone::Text, format!("Gives {what}"))));
            }
            Kind::Start { .. } => {
                rows.push((Tone::Text, short(&self.story.name, 60)));
            }
            Kind::Stage {
                text, objectives, ..
            } => {
                rows.push(written(text));
                for objective in objectives {
                    rows.push((Tone::Name, self.objective(objective)));
                }
            }
            Kind::Finish { outcome: how } => {
                rows.push((Tone::Text, format!("The quest is {}", outcome(*how))));
            }
            Kind::Notify { text, .. } => rows.push(written(text)),
        }
        let pins = graph::pins(kind).into_iter();
        content.pins = pins.map(|pin| (pin, self.pin(kind, pin))).collect();
        content
    }

    /// What an output is called. Empty if there is only one, and nothing to
    /// say about it.
    pub fn pin(&self, kind: &Kind, pin: Pin) -> String {
        match (kind, pin) {
            (Kind::Choice { options }, Pin::Option(i)) => {
                let Some(option) = options.get(i) else {
                    return String::new();
                };
                let text = match self.text(&option.text) {
                    text if text.trim().is_empty() => "(no words yet)".to_owned(),
                    text => text,
                };
                if option.when.is_empty() {
                    text
                } else {
                    format!("(if) {text}")
                }
            }
            (Kind::Branch { cases, .. }, Pin::Case(i)) => {
                let when = cases.get(i).map_or(&[][..], |case| &case.when);
                match self.condition(when) {
                    words if words.is_empty() => "always".to_owned(),
                    words => format!("if {words}"),
                }
            }
            (_, Pin::Otherwise) => "otherwise".to_owned(),
            (Kind::Random { outs }, Pin::Out(i)) => {
                let sum: u32 = outs.iter().map(|out| u32::from(out.weight)).sum();
                let weight = outs.get(i).map_or(0, |out| u32::from(out.weight));
                let percent = f64::from(weight) * 100.0 / f64::from(sum.max(1));
                format!("{percent:.0} %")
            }
            (_, Pin::Ok) => "it went through".to_owned(),
            (_, Pin::Failed) => "it was not possible".to_owned(),
            (_, Pin::Done) => "when all is done".to_owned(),
            _ => String::new(),
        }
    }
}

/// What the checks say, in the words of the editor: the crate names kinds and
/// fields as they are in the file.
pub fn problem(problem: &Problem) -> String {
    let mut words = String::new();
    for (i, part) in problem.reason.split('`').enumerate() {
        if i % 2 == 0 {
            words.push_str(part);
            continue;
        }
        let kind = graph::OFFERS.iter().find(|offer| offer.name == part);
        let field = match part {
            "last_node" => "the highest number given",
            "last_var" => "the highest number given to a variable",
            "take" => "taken",
            "give" => "given",
            "done" => "when all is done",
            "hour" => "the hour",
            "chance" => "the chance",
            "weather" => "the weather",
            "stage_ready" => "stage fulfilled",
            "quest" => "the state of a quest",
            other => other,
        };
        words.push('"');
        words.push_str(kind.map_or(field, |offer| offer.label));
        words.push('"');
    }
    for (from, to) in [
        (" node:", " box:"),
        ("node ", "box "),
        ("nodes", "boxes"),
        (
            "no entry leads here",
            "nothing that begins a run leads here",
        ),
        (
            "a loop leads back here",
            "the way leads back here in a circle",
        ),
        ("this node", "this box"),
        ("another node", "another box"),
        (" npc", " NPC"),
        ("option", "answer"),
        (" case", " way"),
        ("one output", "one way"),
        (
            "there are {player} and {var:<id>}",
            "the buttons after \"insert\" below a text write what does",
        ),
    ] {
        words = words.replace(from, to);
    }
    let mut letters = words.chars();
    let first = letters.next().map(|c| c.to_uppercase().to_string());
    first.unwrap_or_default() + letters.as_str()
}

#[cfg(test)]
mod tests {
    use story::Severity;

    use super::*;
    use crate::stories::testing::{example, facts, EXAMPLES};

    fn content(key: &str, id: u16) -> Content {
        let (story, facts) = (example(key), facts());
        let words = Words {
            story: &story,
            facts: &facts,
        };
        words.content(&graph::node(&story, NodeId(id)).unwrap().kind)
    }

    #[test]
    fn boxes_say_what_is_in_them() {
        let talk = content("wolves_at_the_gate", 1);
        assert_eq!(talk.title, "Spoken to");
        assert_eq!(
            talk.rows,
            [
                (Tone::Name, "Berta Pike".to_owned()),
                (Tone::Text, "\"Is there any work for me?\"".to_owned()),
                (
                    Tone::Condition,
                    "if the quest is not active, and the quest is not done".to_owned()
                ),
            ]
        );
        assert_eq!(talk.pins, [(Pin::Next, String::new())]);
        let hunt = content("wolves_at_the_gate", 10);
        assert!(hunt.rows[0].1.contains("{killed by night} so far"));
        assert_eq!(hunt.rows[1].1, "Kill 8 x Wolf");
        let random = content("baker_greetings", 9);
        assert_eq!(random.pins[0].1, "75 %");
        let reward = content("flour_for_the_baker", 19);
        assert_eq!(reward.rows[0].1, "Takes 2 x Sack of Flour");
        assert!(reward.rows[1].1.ends_with("40 gold, 80 experience"));
        let other = content("merchant_shop", 2);
        assert_eq!(
            other.pins[0].1,
            "if the quest \"Wolves at the gate\" is active"
        );
    }

    #[test]
    fn problems_have_no_names_of_the_file_in_them() {
        let say = |reason: &str| {
            problem(&Problem {
                severity: Severity::Error,
                story: "a".into(),
                node: None,
                reason: reason.into(),
            })
        };
        assert_eq!(
            say("a `say` needs a conversation, but the way from node 4 (`on_kill`) leads here without one"),
            "A \"Line\" needs a conversation, but the way from box 4 (\"Monster killed\") leads here without one"
        );
        assert_eq!(
            say("no `finish` node: the quest never ends"),
            "No \"End the quest\" box: the quest never ends"
        );
    }

    #[test]
    fn every_box_of_the_examples_has_words() {
        let facts = facts();
        for key in EXAMPLES {
            let story = example(key);
            let words = Words {
                story: &story,
                facts: &facts,
            };
            for node in &story.nodes {
                let content = words.content(&node.kind);
                assert!(
                    content.rows.iter().all(|(tone, _)| *tone != Tone::Empty),
                    "{key} {}",
                    node.id
                );
            }
        }
    }
}
