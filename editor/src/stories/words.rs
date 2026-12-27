//! Stories in words: what a box shows on the canvas, conditions, and the
//! problems that the checks find.

use std::borrow::Cow;

use ids::AssetId;
use story::file::{During, Kind, ObjectiveKind, Question, SetOp, StoryFile};
use story::{Held, NodeId, Outcome, Phase, Problem, SlotAt, SlotType, Weather};

use super::facts::Facts;
use super::fields::{self, Field, Shown};
use super::graph::{self, offer, Pin};

/// How a row of a box looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Who speaks or is spoken to.
    Name,
    Text,
    /// Something is missing.
    Empty,
    /// When it is offered.
    Condition,
    /// What an output is called.
    Output,
    /// What a field is called.
    Caption,
}

/// What a box shows, before it is known where the lines break.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Content {
    pub title: String,
    pub items: Vec<Item>,
    /// The outputs with their names. One without a name is beside the title.
    pub pins: Vec<(Pin, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Text(Tone, String),
    /// Something that can be changed on the canvas, with what is to its left.
    Field(Caption, Field, Shown),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Caption {
    None,
    Words(Cow<'static, str>),
    Field(Field, Shown),
}

impl Item {
    /// The same as one line of text.
    pub fn line(&self) -> (Tone, String) {
        match self {
            Self::Text(tone, text) => (*tone, text.clone()),
            Self::Field(caption, _, shown) => {
                let before = match caption {
                    Caption::None => "",
                    Caption::Words(words) => words,
                    Caption::Field(_, shown) => &shown.text,
                };
                let tone = if shown.missing {
                    Tone::Empty
                } else {
                    Tone::Text
                };
                (tone, format!("{before} {}", shown.text).trim().to_owned())
            }
        }
    }

    fn is_button(&self) -> bool {
        matches!(self, Self::Field(_, _, shown) if shown.looks == fields::Looks::Button)
    }
}

impl Content {
    /// What is in the box, line by line.
    pub fn lines(&self) -> Vec<(Tone, String)> {
        let items = self.items.iter().filter(|item| !item.is_button());
        items.map(Item::line).collect()
    }
}

/// With a big letter at its beginning.
pub fn capital(words: &str) -> String {
    let mut letters = words.chars();
    let first = letters.next().map(char::to_uppercase);
    first.into_iter().flatten().chain(letters).collect()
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

pub const SET_OPS: [SetOp; 3] = [SetOp::To, SetOp::Add, SetOp::Subtract];

pub fn set_op(op: SetOp) -> &'static str {
    match op {
        SetOp::To => "becomes",
        SetOp::Add => "goes up by",
        SetOp::Subtract => "goes down by",
    }
}

pub const OBJECTIVES: [ObjectiveKind; 6] = [
    ObjectiveKind::Kill,
    ObjectiveKind::Collect,
    ObjectiveKind::Talk,
    ObjectiveKind::Reach,
    ObjectiveKind::Use,
    ObjectiveKind::Escort,
];

pub fn objective_kind(kind: ObjectiveKind) -> &'static str {
    match kind {
        ObjectiveKind::Kill => "Kill",
        ObjectiveKind::Collect => "Collect",
        ObjectiveKind::Talk => "Speak to",
        ObjectiveKind::Reach => "Go to",
        ObjectiveKind::Use => "Use",
        ObjectiveKind::Escort => "Bring along",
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
    /// A text with the names of variables, and what boxes work out, in place of
    /// their numbers.
    pub fn text(&self, text: &str) -> String {
        if text.contains('{') {
            self.plain().text(text)
        } else {
            text.to_owned()
        }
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

    /// The same in the words of the crate, which knows conditions.
    /// An objective in a few words: "Kill 8 x Wolf".
    pub fn objective(&self, objective: &story::file::Objective) -> String {
        self.plain().objective(objective)
    }

    pub fn plain(&self) -> story::Words<'_> {
        story::Words::new(self.story, &self.facts.titles)
    }

    /// In which part of the quest an entry is offered.
    pub fn during(&self, during: During) -> String {
        self.plain().during(during)
    }

    /// All that is behind a condition pin, as one sentence.
    pub fn condition(&self, when: Option<NodeId>) -> String {
        self.plain().condition(when)
    }

    /// A box in a few words.
    pub fn brief(&self, kind: &Kind) -> String {
        if let Some(words) = self.plain().value_box(kind) {
            return words;
        }
        let mut content = self.content(kind);
        if matches!(kind, Kind::ChangeRegard { .. } | Kind::Wait { .. }) {
            // Not its heading: that is what it is called already.
            content.items.remove(0);
        }
        content
            .lines()
            .into_iter()
            .next()
            .map_or_else(String::new, |(_, l)| l)
    }

    pub fn content(&self, kind: &Kind) -> Content {
        self.content_with(&self.plain(), kind)
    }

    /// The same for many boxes: the words of the crate are made only once.
    pub fn content_with(&self, plain: &story::Words, kind: &Kind) -> Content {
        let mut content = Content {
            title: offer(kind).label.to_owned(),
            ..Content::default()
        };
        let items = &mut content.items;
        let text = |text: &str| {
            if text.contains('{') {
                plain.text(text)
            } else {
                text.to_owned()
            }
        };
        let written = |words: &str| {
            if words.trim().is_empty() {
                Item::Text(Tone::Empty, "(no words yet)".to_owned())
            } else {
                Item::Text(Tone::Text, text(words))
            }
        };
        // Which part of the quest it is, the lane says that it is in.
        let ready = |during: &During| {
            let ready = matches!(during, During::Stage { ready: true, .. });
            ready.then(|| Item::Text(Tone::Condition, "when all objectives are met".to_owned()))
        };
        // Of a small box that lines come to: they arrive beside it, and not on
        // the pin of its first field.
        let heading = |words: &str| Item::Text(Tone::Name, words.to_owned());
        let shown = |field| fields::shown(*self, plain, kind, field);
        let field = |field| {
            let shown = shown(field);
            shown.map(|shown| Item::Field(Caption::None, field, shown))
        };
        let slot = |at| field(Field::Slot(at));
        let named = |caption, field| {
            let shown = shown(field);
            shown.map(|shown| Item::Field(Caption::Words(Cow::Borrowed(caption)), field, shown))
        };
        // What is done, and with which number.
        let operation = |at| {
            let field = Field::Slot(at);
            let (op, shown) = shown(Field::Op).zip(shown(field))?;
            Some(Item::Field(Caption::Field(Field::Op, op), field, shown))
        };
        match kind {
            Kind::Talk { topic, during, .. } => {
                items.extend(slot(SlotAt::Who));
                if !topic.trim().is_empty() {
                    items.push(Item::Text(Tone::Text, format!("\"{}\"", text(topic))));
                }
                items.extend(ready(during));
            }
            Kind::OnKill { during, .. } => {
                items.extend(slot(SlotAt::Monster));
                items.extend(ready(during));
            }
            Kind::OnPickup { during, .. } => {
                items.extend(slot(SlotAt::Item));
                items.extend(ready(during));
            }
            Kind::OnEnter { during, .. } => {
                items.extend(slot(SlotAt::Area));
                items.extend(ready(during));
            }
            Kind::OnUse { during, .. } => {
                items.extend(slot(SlotAt::Object));
                items.extend(ready(during));
            }
            Kind::PieceIn { .. } => {
                let words = "From a story that uses it".to_owned();
                items.push(Item::Text(Tone::Text, words));
            }
            Kind::PieceOut { name } => items.push(if name.trim().is_empty() {
                Item::Text(Tone::Empty, "(no name yet)".to_owned())
            } else {
                Item::Text(Tone::Name, name.clone())
            }),
            Kind::Piece { piece, slots, .. } => {
                if let Some(known) = self.facts.piece(*piece) {
                    content.title.clone_from(&known.name);
                    if known.name.trim().is_empty() {
                        content.title.clone_from(&known.key);
                    }
                } else {
                    items.extend(field(Field::Which));
                }
                for (i, given) in slots.iter().enumerate() {
                    let at = Field::Slot(SlotAt::Piece(i));
                    let Some(mut shown) = shown(at) else {
                        continue;
                    };
                    if given.takes == SlotType::YesNo {
                        // A pin only: what is behind it is read there.
                        let from = match given.value {
                            Held::Box(id) => id,
                            _ => NodeId(0),
                        };
                        shown.looks = fields::Looks::Fed(from, SlotType::YesNo);
                    }
                    let name = self.input_name(*piece, given.input);
                    items.push(Item::Field(Caption::Words(name.into()), at, shown));
                }
            }
            Kind::ChangeRegard { .. } => {
                items.push(heading("Regard"));
                items.extend(slot(SlotAt::Who));
                items.extend(named("changes by", Field::Slot(SlotAt::By)));
            }
            Kind::Wait { .. } => {
                items.push(heading("Wait"));
                items.extend(named("seconds", Field::Slot(SlotAt::Seconds)));
            }
            Kind::Say { text, .. } => {
                items.extend(slot(SlotAt::Speaker));
                items.push(written(text));
            }
            Kind::Choice { .. } | Kind::Random { .. } | Kind::Shop {} | Kind::Branch { .. } => {}
            Kind::Set { .. } => {
                items.extend(slot(SlotAt::Variable));
                items.extend(operation(SlotAt::Value));
            }
            Kind::Exchange { take, give, .. } => {
                items.extend(named("Takes", Field::AddTake));
                for i in 0..take.len() {
                    items.extend(named("item", Field::Slot(SlotAt::TakeItem(i))));
                    items.extend(named("how many", Field::Slot(SlotAt::TakeCount(i))));
                }
                items.extend(named("gold", Field::Slot(SlotAt::TakeGold)));
                items.extend(named("Gives", Field::AddGive));
                for i in 0..give.len() {
                    items.extend(named("item", Field::Slot(SlotAt::GiveItem(i))));
                    items.extend(named("how many", Field::Slot(SlotAt::GiveCount(i))));
                }
                items.extend(named("gold", Field::Slot(SlotAt::GiveGold)));
                items.extend(named("experience", Field::Slot(SlotAt::GiveXp)));
            }
            Kind::Start { .. } => {
                items.push(Item::Text(Tone::Text, short(&self.story.name, 60)));
            }
            Kind::Stage {
                text,
                objectives,
                time_limit,
                busy,
                ..
            } => {
                items.push(written(text));
                for (i, objective) in objectives.iter().enumerate() {
                    let what = objective_kind(objective.kind);
                    items.extend(named(what, Field::Slot(SlotAt::Target(i))));
                    let many = match objective.kind {
                        ObjectiveKind::Kill | ObjectiveKind::Collect => "how many",
                        ObjectiveKind::Escort => {
                            // Always one, and one place to bring them to.
                            items.extend(named("to", Field::Slot(SlotAt::Goal(i))));
                            continue;
                        }
                        _ => "how often",
                    };
                    items.extend(named(many, Field::Slot(SlotAt::Count(i))));
                }
                if time_limit.written() != Some(&0) {
                    let limit = Field::Slot(SlotAt::TimeLimit);
                    items.extend(named("seconds for it", limit));
                }
                if !busy.trim().is_empty() {
                    let busy = format!("While busy with another: \"{}\"", short(busy, 60));
                    items.push(Item::Text(Tone::Condition, busy));
                }
            }
            Kind::Finish { outcome: how } => {
                let words = match how {
                    Outcome::Done => "The quest is done",
                    Outcome::Failed => "The quest has failed",
                };
                items.push(Item::Text(Tone::Text, words.to_owned()));
            }
            Kind::Notify { text, .. } => items.push(written(text)),
            Kind::Item { .. } => items.extend(named("item", Field::Thing)),
            Kind::Monster { .. } => items.extend(named("monster", Field::Thing)),
            Kind::Person { .. } => items.extend(named("person", Field::Thing)),
            Kind::Number { .. } => items.extend(named("number", Field::Number)),
            Kind::Var { .. } => items.extend(named("variable", Field::Slot(SlotAt::Variable))),
            Kind::Regard { .. } => {
                items.extend(named("regard of", Field::Slot(SlotAt::Who)));
            }
            Kind::PieceInput { .. } => items.extend(named("given", Field::Which)),
            Kind::Carried { .. } => {
                items.extend(named("carried", Field::Slot(SlotAt::Item)));
            }
            Kind::Objective { .. } => items.extend(named("objective", Field::Nth)),
            Kind::Roll { .. } => {
                items.extend(named("roll from", Field::Slot(SlotAt::From)));
                items.extend(named("to", Field::Slot(SlotAt::To)));
            }
            Kind::Chance { .. } => {
                items.extend(named("chance in %", Field::Slot(SlotAt::Percent)));
            }
            Kind::Math { .. } | Kind::Compare { .. } => {
                items.extend(slot(SlotAt::A));
                items.extend(operation(SlotAt::B));
            }
            Kind::Is { question } => {
                items.extend(slot(SlotAt::Story));
                let caption = match question {
                    Question::Quest { .. } => "is",
                    Question::Stage { .. } => "is in",
                    Question::StageReady { .. } => "",
                    Question::Weather { .. } => "weather is",
                };
                items.extend(match caption {
                    "" => field(Field::Answer),
                    caption => named(caption, Field::Answer),
                });
            }
            Kind::Gold {} | Kind::Level {} | Kind::Hour {} => {
                let name = offer(kind).label.to_lowercase();
                items.push(Item::Text(Tone::Text, name));
            }
            Kind::And { .. } | Kind::Or { .. } | Kind::Not { .. } => {
                let words = plain.value_box(kind);
                items.extend(words.map(|words| Item::Text(Tone::Text, words)));
            }
        }
        let pins = graph::shown_pins(kind).into_iter();
        content.pins = pins.map(|pin| (pin, self.pin(kind, pin, &text))).collect();
        content
    }

    /// What an input of a piece is called.
    pub fn input_name(&self, piece: Option<AssetId>, id: u16) -> String {
        let known = self.facts.piece(piece).and_then(|piece| piece.input(id));
        match known {
            Some(input) if !input.name.trim().is_empty() => input.name.clone(),
            _ => format!("input {id}"),
        }
    }

    /// What an output is called. Empty if there is only one, and nothing to
    /// say about it.
    fn pin(&self, kind: &Kind, pin: Pin, text: &dyn Fn(&str) -> String) -> String {
        match (kind, pin) {
            (Kind::Choice { options }, Pin::Option(i)) => {
                let Some(option) = options.get(i) else {
                    return String::new();
                };
                let once = if option.once { "  (only once)" } else { "" };
                match text(&option.text) {
                    text if text.trim().is_empty() => format!("(no words yet){once}"),
                    text => text + once,
                }
            }
            (_, Pin::Yes) => "yes".to_owned(),
            (_, Pin::No) => "no".to_owned(),
            (Kind::Random { outs }, Pin::Out(i)) => {
                let sum: u32 = outs.iter().map(|out| u32::from(out.weight)).sum();
                let weight = outs.get(i).map_or(0, |out| u32::from(out.weight));
                let percent = f64::from(weight) * 100.0 / f64::from(sum.max(1));
                format!("{percent:.0} %")
            }
            (_, Pin::Ok) => "it went through".to_owned(),
            (_, Pin::Failed) => "it was not possible".to_owned(),
            (_, Pin::Done) => "when all is done".to_owned(),
            (_, Pin::Timeout) => "time ran out".to_owned(),
            (_, Pin::Lost) => "lost on the way".to_owned(),
            (Kind::Piece { exits, .. }, Pin::Exit(i)) => exits
                .get(i)
                .map_or_else(String::new, |exit| exit.exit.clone()),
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
            "who" => "spoken to",
            "speaker" => "speaker",
            "value" => "value",
            "take_gold" => "gold taken",
            "give_gold" => "gold given",
            "give_xp" => "experience given",
            "area" => "area",
            "object" => "object",
            "by" => "by how much",
            "seconds" => "seconds",
            "time_limit" => "time limit",
            "timeout" => "time ran out",
            "lost" => "lost on the way",
            "busy" => "what is said while they are busy",
            "once" => "only once",
            "next" => "what comes next",
            "share" => "shared with the party",
            "inputs" => "inputs",
            "last_input" => "the highest number given to an input",
            "escort" => "bring along",
            "reach" => "go to",
            "use" => "use",
            "a" => "first number",
            "b" => "second number",
            "from" => "from",
            "to" => "to",
            "percent" => "chance",
            "story" => "quest",
            "during" => "in which part of the quest",
            "always" => "always",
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
    plain_words(&words)
}

/// Replaces what only the files call like that.
pub fn plain_words(words: &str) -> String {
    let mut words = words.to_owned();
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
        let lines = |key: &str, id| -> Vec<String> {
            let lines = content(key, id).lines().into_iter();
            lines.map(|(_, line)| line).collect()
        };
        let talk = content("wolves_at_the_gate", 1);
        assert_eq!(talk.title, "Spoken to");
        assert_eq!(talk.pins, [(Pin::Next, String::new())]);
        let talk = lines("wolves_at_the_gate", 1);
        assert_eq!(talk, ["Berta Pike", "\"Is there any work for me?\""]);
        let hunt = lines("wolves_at_the_gate", 10);
        assert!(hunt[0].contains("Kill eight wolves"));
        assert_eq!(hunt[1..], ["Kill Wolf", "how many 8"]);
        let random = content("baker_greetings", 9);
        assert_eq!(random.pins[0].1, "75 %");
        let paid = content("flour_for_the_baker", 31);
        assert_eq!(paid.title, "Take it and pay");
        assert_eq!(paid.pins, [(Pin::Exit(0), "paid".to_owned())]);
        let paid = lines("flour_for_the_baker", 31);
        assert_eq!(paid[..2], ["brought Sack of Flour", "how many 2"]);
        assert_eq!(paid[4..], ["gold 40", "experience 80"]);
        let timed = content("the_men_behind_the_wolves", 61);
        let ways = timed.pins.iter().map(|(_, name)| name.as_str());
        assert!(ways.eq(["when all is done", "time ran out"]));
        let along = lines("the_men_behind_the_wolves", 67);
        assert!(along[1].starts_with("Bring along "), "{along:?}");
        assert!(along[2].starts_with("to "), "{along:?}");
        assert!(along[3].starts_with("While busy"), "{along:?}");
        let other = lines("merchant_shop", 8);
        assert_eq!(other, ["Wolves at the gate", "is active"]);
        let report = lines("wolves_at_the_gate", 21);
        assert_eq!(report[2], "when all objectives are met");
        // What a box works out, where it is needed.
        let math = lines("wolves_at_the_gate", 60);
        assert_eq!(math, ["60 + 20 x \"killed by night\"", "but at most 160"]);
        let line = lines("wolves_at_the_gate", 23);
        assert!(line[1].contains("killed by night"), "{line:?}");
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
                    content.lines().iter().all(|(tone, _)| *tone != Tone::Empty),
                    "{key} {}",
                    node.id
                );
            }
        }
    }
}
