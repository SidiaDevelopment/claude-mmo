//! From a story file to the form that is run. The same way through finds all
//! mistakes, so that nothing can be compiled that the checks do not know.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::RangeInclusive;

use ids::StoryId;

use crate::file::{
    self, During, Key, Kind, Number, ObjectiveKind, Parsed, Question, Slot, StoryFile,
};
use crate::names::{KnownStory, Names};
use crate::stories::{Answer, Deal, Next, Node, Objective, QuestInfo, Stage, Step, Target};
use crate::text::{self, Shown};
use crate::values::{Num, Rule, Value, When, MAX_DEPTH};
use crate::{
    NodeId, Problem, Severity, SlotAt, SlotType, Speaker, Story, Text, VarId, Who, MAX_PARTS,
};

/// How many of an item or an objective there can be.
const COUNT: RangeInclusive<i64> = 1..=u16::MAX as i64;
/// How much gold or experience.
const AMOUNT: RangeInclusive<i64> = 0..=u32::MAX as i64;
const ANY: RangeInclusive<i64> = i64::MIN..=i64::MAX;

/// Everything that is wrong with a story, errors and warnings, in the order of
/// the nodes. What `parse` has already reported is not repeated.
pub fn check(story: &StoryFile, names: &Names) -> Vec<Problem> {
    build(story, &BTreeSet::new(), names).1
}

impl Parsed {
    /// What could not be read and what is wrong with the rest.
    pub fn check(&self, names: &Names) -> Vec<Problem> {
        let mut problems = self.problems.clone();
        if let Some(story) = &self.story {
            problems.extend(build(story, &self.unreadable, names).1);
        }
        sort(&mut problems);
        problems
    }
}

/// The story as it is run, and the warnings about it. Err: all problems, of
/// which at least one is an error.
pub fn compile(file: &StoryFile, names: &Names) -> Result<(Story, Vec<Problem>), Vec<Problem>> {
    let (story, problems) = build(file, &BTreeSet::new(), names);
    if problems.iter().any(Problem::is_error) {
        return Err(problems);
    }
    Ok((story, problems))
}

/// Problems of the whole story first, then by node.
fn sort(problems: &mut [Problem]) {
    problems.sort_by_key(|p| p.node);
}

fn build(file: &StoryFile, unreadable: &BTreeSet<NodeId>, names: &Names) -> (Story, Vec<Problem>) {
    let mut builder = Builder {
        file,
        unreadable,
        names,
        own: KnownStory::of(file),
        places: BTreeMap::new(),
        kinds: BTreeMap::new(),
        node: None,
        problems: Vec::new(),
    };
    let story = builder.story();
    let mut problems = builder.problems;
    sort(&mut problems);
    (story, problems)
}

struct Builder<'a> {
    file: &'a StoryFile,
    /// Nodes that are known to be there, but no more than that.
    unreadable: &'a BTreeSet<NodeId>,
    names: &'a Names,
    /// The story itself, as `names` may have it from before the last edit.
    own: KnownStory,
    /// Where each node will be in the table.
    places: BTreeMap<NodeId, u16>,
    kinds: BTreeMap<NodeId, &'a Kind>,
    /// The one that problems are about.
    node: Option<NodeId>,
    problems: Vec<Problem>,
}

impl Builder<'_> {
    fn report(&mut self, severity: Severity, reason: String) {
        self.problems.push(Problem {
            severity,
            story: self.file.key.clone(),
            node: self.node,
            reason,
        });
    }

    fn error(&mut self, reason: impl Into<String>) {
        self.report(Severity::Error, reason.into());
    }

    fn warn(&mut self, reason: impl Into<String>) {
        self.report(Severity::Warning, reason.into());
    }

    fn story(&mut self) -> Story {
        self.head();
        let mut files: Vec<&file::Node> = self.file.nodes.iter().collect();
        files.sort_by_key(|n| n.id);
        for node in &files {
            let place = u16::try_from(self.places.len()).unwrap_or(u16::MAX);
            self.places.entry(node.id).or_insert(place);
            self.kinds.entry(node.id).or_insert(&node.kind);
        }
        let quest = self.file.quest.as_ref().map(|quest| QuestInfo {
            summary: self.in_the_log(&quest.summary),
            repeatable: quest.repeatable,
            line: quest.line.clone(),
            order: quest.order,
            requires: self.requires(&quest.requires),
            level: quest.level,
        });

        let mut nodes: Vec<Node> = Vec::new();
        for node in files {
            self.node = Some(node.id);
            let step = self.step(&node.kind);
            if nodes.last().is_some_and(|last| last.id == node.id) {
                self.error("another node has the same id");
                continue;
            }
            if node.id.0 == 0 {
                self.error("0 is not a valid node id");
            } else if node.id > self.file.last_node {
                self.error(format!(
                    "the id is above `last_node`, which is {}",
                    self.file.last_node
                ));
            }
            nodes.push(Node { id: node.id, step });
        }
        self.graph(&nodes);
        self.node = None;
        Story {
            id: self.file.id,
            key: self.file.key.clone(),
            name: self.file.name.clone(),
            quest,
            nodes,
        }
    }

    fn head(&mut self) {
        let StoryFile { id, key, .. } = self.file;
        if id.0 == 0 {
            self.error("0 is not a valid story id");
        }
        if self.names.retired.contains(id) {
            self.error(format!(
                "id {id} was that of a deleted story and cannot be used again"
            ));
        }
        let others = self.names.stories.iter();
        let same = others.filter(|(other, known)| *other != key && known.id == *id);
        if let Some(other) = same.map(|(other, _)| other).min() {
            self.error(format!("the story {other:?} has the same id {id}"));
        }
        let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_';
        if key.is_empty() || !key.chars().all(allowed) {
            self.error(format!(
                "the key {key:?} must be lowercase letters, digits or _"
            ));
        }
        if self.file.name.trim().is_empty() {
            self.error("has no name");
        }
        let mut vars = BTreeSet::new();
        for var in &self.file.vars {
            if var.id.0 == 0 {
                self.error(format!("variable {:?}: 0 is not a valid id", var.name));
            } else if !vars.insert(var.id) {
                self.error(format!("two variables have the id {}", var.id));
            }
            if var.id > self.file.last_var {
                self.error(format!(
                    "variable {}: the id is above `last_var`, which is {}",
                    var.id, self.file.last_var
                ));
            }
        }
        let has = |wanted: fn(&Kind) -> bool| self.file.nodes.iter().any(|n| wanted(&n.kind));
        let starts = has(|kind| matches!(kind, Kind::Start { .. }));
        let finishes = has(|kind| matches!(kind, Kind::Finish { .. }));
        if self.file.quest.is_some() && self.unreadable.is_empty() {
            if !starts {
                self.warn("no `start` node: the quest can never become active");
            } else if !finishes {
                self.warn("no `finish` node: the quest never ends");
            }
        }
    }

    /// The quests that must be done before this one.
    fn requires(&mut self, keys: &[String]) -> Vec<StoryId> {
        if keys.len() > MAX_PARTS {
            self.error(format!(
                "requires {} quests; there can be at most {MAX_PARTS}",
                keys.len()
            ));
        }
        let mut ids = Vec::new();
        for (i, key) in keys.iter().enumerate() {
            if *key == self.file.key {
                self.error("the quest requires itself, so it can never begin");
                continue;
            }
            if keys[..i].contains(key) {
                self.error(format!("requires the quest {key:?} twice"));
                continue;
            }
            match self.names.stories.get(key) {
                None => self.error(format!(
                    "requires the quest {key:?}, but there is no such story"
                )),
                Some(known) if !known.quest => {
                    self.error(format!("requires {key:?}, but that story has no quest"));
                }
                Some(known) => ids.push(known.id),
            }
        }
        let requires = |key: &str| self.names.stories.get(key).map(|s| s.requires.as_slice());
        if let Some(way) = circle(&self.file.key, keys, requires) {
            self.error(format!(
                "the quest can never begin, because in the end it requires itself: {}",
                way.join(" requires ")
            ));
        }
        ids
    }

    // --------------------------------------------------------- one node ---

    fn step(&mut self, kind: &Kind) -> Step {
        let of_quest = matches!(
            kind,
            Kind::OnKill { .. }
                | Kind::OnPickup { .. }
                | Kind::Start { .. }
                | Kind::Stage { .. }
                | Kind::Finish { .. }
                | Kind::Objective { .. }
        );
        if of_quest && self.file.quest.is_none() {
            self.error(format!(
                "a `{}` needs a quest, and this story has none",
                kind.name()
            ));
        }
        match kind {
            Kind::Talk {
                who,
                topic,
                during,
                when,
                next,
            } => Step::Talk {
                who: self.person(who, SlotAt::Who),
                topic: self.text(topic),
                during: self.during(*during),
                when: self.when(*when, SlotAt::When),
                next: self.output(*next),
            },
            Kind::OnKill {
                monster,
                during,
                when,
                next,
            } => Step::OnKill {
                monster: self.monster(monster, SlotAt::Monster),
                during: self.during(*during),
                when: self.when(*when, SlotAt::When),
                next: self.output(*next),
            },
            Kind::OnPickup {
                item,
                during,
                when,
                next,
            } => Step::OnPickup {
                item: self.item(item, SlotAt::Item),
                during: self.during(*during),
                when: self.when(*when, SlotAt::When),
                next: self.output(*next),
            },
            Kind::Say {
                speaker,
                text,
                next,
            } => Step::Say {
                speaker: match speaker.written().map(String::as_str) {
                    Some("") => None,
                    Some("player") => Some(Speaker::Player),
                    Some("narrator") => Some(Speaker::Narrator),
                    _ => self.person(speaker, SlotAt::Speaker).map(Speaker::Who),
                },
                text: self.shown(text),
                next: self.output(*next),
            },
            Kind::Choice { options } => {
                self.parts(options.len(), "option");
                let options = options.iter().enumerate().map(|(i, option)| Answer {
                    text: self.shown(&option.text),
                    when: self.when(option.when, SlotAt::Answer(i)),
                    to: self.output(option.to),
                });
                Step::Choice(options.collect())
            }
            Kind::Branch { when, yes, no } => Step::Branch {
                when: self.when(*when, SlotAt::When),
                yes: self.output(*yes),
                no: self.output(*no),
            },
            Kind::Random { outs } => {
                self.parts(outs.len(), "output");
                if outs.iter().any(|out| out.weight == 0) {
                    self.error("a weight must be at least 1");
                }
                let outs = outs.iter().map(|out| (out.weight, self.output(out.to)));
                Step::Random(outs.collect())
            }
            Kind::Set {
                var,
                op,
                value,
                next,
            } => {
                self.var(*var);
                Step::Set {
                    var: *var,
                    op: *op,
                    value: self.number(value, SlotAt::Value, ANY),
                    next: self.output(*next),
                }
            }
            Kind::Exchange {
                take,
                take_gold,
                give,
                give_gold,
                give_xp,
                ok,
                failed,
            } => {
                let exchange = Deal {
                    take: self.stacks(take, "take", SlotAt::TakeItem, SlotAt::TakeCount),
                    take_gold: self.number(take_gold, SlotAt::TakeGold, AMOUNT),
                    give: self.stacks(give, "give", SlotAt::GiveItem, SlotAt::GiveCount),
                    give_gold: self.number(give_gold, SlotAt::GiveGold, AMOUNT),
                    give_xp: self.number(give_xp, SlotAt::GiveXp, AMOUNT),
                };
                // By the file: a mistake in a slot is not said twice.
                let amounts = [take_gold, give_gold, give_xp].into_iter();
                let mut nothing = amounts.map(|slot| match slot.plugged() {
                    None => slot.written() == Some(&0),
                    Some(id) => matches!(self.kinds.get(&id), Some(Kind::Number { value: 0 })),
                });
                if nothing.all(|is| is) && take.is_empty() && give.is_empty() {
                    self.warn("an `exchange` that takes and gives nothing");
                }
                Step::Exchange {
                    exchange,
                    ok: self.output(*ok),
                    failed: self.output(*failed),
                }
            }
            Kind::Shop {} => Step::Shop,
            Kind::Start { next } => Step::Start(self.output(*next)),
            Kind::Stage {
                text,
                objectives,
                done,
            } => {
                if objectives.len() > MAX_PARTS {
                    self.parts(objectives.len(), "objective");
                }
                if objectives.is_empty() && done.is_some() {
                    self.warn("`done` is never used: a stage without objectives waits for another node to move the quest on");
                }
                let objectives = objectives.iter().enumerate();
                let objectives = objectives.map(|(i, o)| self.objective(i, o)).collect();
                Step::Stage {
                    stage: Stage {
                        text: self.in_the_log(text),
                        objectives,
                    },
                    done: self.output(*done),
                }
            }
            Kind::Finish { outcome } => Step::Finish(*outcome),
            Kind::Notify { text, next } => Step::Notify {
                text: self.shown(text),
                next: self.output(*next),
            },
            kind => Step::Value(self.rule(kind)),
        }
    }

    fn objective(&mut self, i: usize, objective: &file::Objective) -> Objective {
        let (slot, at) = (&objective.target, SlotAt::Target(i));
        let target = match objective.kind {
            ObjectiveKind::Kill => Target::Kill(self.monster(slot, at)),
            ObjectiveKind::Collect => Target::Collect(self.item(slot, at)),
            ObjectiveKind::Talk => {
                let who = self.person(slot, at);
                Target::Talk(who.unwrap_or(Who::Person(ids::PersonId(0))))
            }
            ObjectiveKind::Reach => {
                let spot = self.thing(slot, SlotType::Spot, at, |names, key| {
                    found(names.spots.get(key), "spot", key)
                });
                Target::Reach(spot.unwrap_or(ids::SpotId(0)))
            }
        };
        let at = SlotAt::Count(i);
        let count = match self.number(&objective.count, at, COUNT) {
            Num::Written(count) => count,
            Num::Box(_) => {
                // Err only for one that is written.
                let id = objective.count.plugged().unwrap_or_default();
                let kind = self.kind(id);
                self.error(format!(
                    "{at} has to be known when the story is loaded, because the server counts \
                     up to it: it can be written, or come from a `number` box, but node {id} \
                     (`{kind}`) is worked out while the story runs"
                ));
                1
            }
        };
        Objective {
            target,
            count: u16::try_from(count).unwrap_or(1),
        }
    }

    fn stacks(
        &mut self,
        stacks: &[file::Stack],
        what: &str,
        item: fn(usize) -> SlotAt,
        count: fn(usize) -> SlotAt,
    ) -> Vec<(ids::ItemId, Num)> {
        if stacks.len() > MAX_PARTS {
            self.parts(stacks.len(), "item");
        }
        let mut seen = BTreeSet::new();
        let stacks = stacks.iter().enumerate().map(|(i, stack)| {
            let key = match &stack.item {
                Slot::Written(key) => Some(key.as_str()),
                Slot::From(id) => self.kinds.get(id).and_then(|kind| kind.key()),
            };
            if key.is_some_and(|key| !seen.insert(key)) {
                let key = key.unwrap_or_default();
                self.error(format!("`{what}`: {key:?} is listed twice"));
            }
            let id = self.item(&stack.item, item(i));
            (id, self.number(&stack.count, count(i), COUNT))
        });
        stacks.collect()
    }

    /// There must be some, but not too many.
    fn parts(&mut self, count: usize, what: &str) {
        if count == 0 {
            self.error(format!("needs at least one {what}"));
        } else if count > MAX_PARTS {
            self.error(format!(
                "has {count} {what}s; there can be at most {MAX_PARTS}"
            ));
        }
    }

    // ------------------------------------------------------ what it names ---

    fn known<T>(&mut self, found: Result<T, String>) -> Option<T> {
        found.map_err(|reason| self.error(reason)).ok()
    }

    /// The thing in a slot. What is wrong with the key in a box is reported
    /// there and not here.
    fn thing<T>(
        &mut self,
        slot: &Key,
        takes: SlotType,
        at: SlotAt,
        find: impl Fn(&Names, &str) -> Result<T, String>,
    ) -> Option<T> {
        match slot {
            Slot::Written(key) if key.is_empty() => {
                self.error(format!("{at}: nothing is chosen"));
                None
            }
            Slot::Written(key) => self.known(find(self.names, key)),
            Slot::From(id) => {
                self.line(*id, takes, &at.to_string())?;
                find(self.names, self.kinds.get(id)?.key()?).ok()
            }
        }
    }

    // An id of 0 stands for an unknown thing; the error keeps it out of the
    // game.

    fn monster(&mut self, slot: &Key, at: SlotAt) -> ids::MonsterId {
        let find = |names: &Names, key: &str| found(names.monsters.get(key), "monster", key);
        let id = self.thing(slot, SlotType::Monster, at, find);
        id.unwrap_or(ids::MonsterId(0))
    }

    fn item(&mut self, slot: &Key, at: SlotAt) -> ids::ItemId {
        let find = |names: &Names, key: &str| found(names.items.get(key), "item", key);
        let id = self.thing(slot, SlotType::Item, at, find);
        id.unwrap_or(ids::ItemId(0))
    }

    fn person(&mut self, slot: &Key, at: SlotAt) -> Option<Who> {
        self.thing(slot, SlotType::Person, at, Names::who)
    }

    /// A line into something that takes this type: the place of the box.
    fn line(&mut self, id: NodeId, takes: SlotType, into: &str) -> Option<u16> {
        let Some(kind) = self.kinds.get(&id) else {
            if !self.unreadable.contains(&id) {
                self.error(format!("{into} is fed by node {id}, which does not exist"));
            }
            return None;
        };
        let name = kind.name();
        let but = match kind.gives() {
            Some(gives) if gives == takes => return self.places.get(&id).copied(),
            Some(gives) => format!("gives {gives}"),
            None => "gives nothing".to_owned(),
        };
        self.error(format!(
            "{into} takes {takes}, but node {id} (`{name}`) {but}"
        ));
        None
    }

    /// A number within a range, as far as it is known.
    fn number(&mut self, slot: &Number, at: SlotAt, range: RangeInclusive<i64>) -> Num {
        let instead = Num::Written(*range.start().max(&0));
        let number = match slot {
            Slot::Written(number) => *number,
            Slot::From(id) => {
                let Some(place) = self.line(*id, SlotType::Number, &at.to_string()) else {
                    return instead;
                };
                match self.kinds.get(id) {
                    Some(Kind::Number { value }) => *value,
                    _ => return Num::Box(place),
                }
            }
        };
        if !range.contains(&number) {
            let (least, most) = range.into_inner();
            self.error(format!("{at} must be {least} to {most}, not {number}"));
            return instead;
        }
        Num::Written(number)
    }

    fn var(&mut self, id: VarId) {
        if !self.file.vars.iter().any(|v| v.id == id) {
            self.error(format!("the story has no variable {id}"));
        }
    }

    fn text(&mut self, text: &str) -> Text {
        let (mut text, problems) = Text::parse(text);
        problems.into_iter().for_each(|p| self.error(p));
        for shown in text.shows() {
            match shown {
                Shown::Var(var) => self.var(var),
                Shown::Box(id) => {
                    self.line(id, SlotType::Number, "a text");
                }
            }
        }
        text.settle(|shown| match shown {
            Shown::Box(id) => match self.kinds.get(&id) {
                Some(Kind::Number { value }) => Some(*value),
                _ => None,
            },
            Shown::Var(_) => None,
        });
        text
    }

    /// One that the client reads from its own files, without the character.
    fn in_the_log(&mut self, text: &str) -> Text {
        // The summary may be missing.
        let text = if self.node.is_some() {
            self.shown(text)
        } else {
            self.text(text)
        };
        if text.shows().next().is_some() {
            self.warn(
                "the quest log shows a \"?\" in the place of a number that changes: the game of \
                 the player does not know it",
            );
        }
        text
    }

    /// One that the player is meant to read.
    fn shown(&mut self, text: &str) -> Text {
        if text.trim().is_empty() {
            self.warn("a text is empty");
        }
        self.text(text)
    }

    fn output(&mut self, to: Option<NodeId>) -> Next {
        let to = to?;
        let Some(kind) = self.kinds.get(&to) else {
            if !self.unreadable.contains(&to) {
                self.error(format!("leads to node {to}, which does not exist"));
            }
            return None;
        };
        let name = kind.name();
        if kind.is_entry() {
            self.error(format!(
                "leads to node {to}, but a `{name}` is where a run begins and has no input"
            ));
            return None;
        }
        if let Some(gives) = kind.gives() {
            self.error(format!(
                "leads to node {to}, but a `{name}` is no step: it only gives {gives}"
            ));
            return None;
        }
        self.places.get(&to).copied()
    }

    // ------------------------------------------------------- conditions ---

    fn during(&mut self, during: During) -> During {
        if self.file.quest.is_none() {
            // Of the others it has been said that they need a quest at all.
            let talks = self.node.and_then(|id| self.kinds.get(&id));
            if during != During::Always && matches!(talks, Some(Kind::Talk { .. })) {
                self.error("`during` can only be `always` in a story without a quest");
            }
            return during;
        }
        let During::Stage { stage, ready } = during else {
            return during;
        };
        match self.kinds.get(&stage) {
            Some(Kind::Stage { objectives, .. }) => {
                if ready && objectives.is_empty() {
                    self.warn(format!(
                        "belongs to the stage {stage} when it is ready, but that has no \
                         objectives and is never ready"
                    ));
                }
            }
            None if self.unreadable.contains(&stage) => {}
            _ => self.error(format!(
                "belongs to the stage {stage}, but node {stage} is no `stage`"
            )),
        }
        during
    }

    /// What is attached to a condition pin or an input.
    fn when(&mut self, id: Option<NodeId>, at: SlotAt) -> When {
        self.line(id?, SlotType::YesNo, &at.to_string())
    }

    fn inputs(&mut self, inputs: &[NodeId], without: &str) -> Vec<u16> {
        if inputs.is_empty() {
            self.warn(format!("nothing is attached: it always says {without}"));
        } else {
            self.parts(inputs.len(), "input");
        }
        let inputs = inputs.iter().enumerate();
        let inputs = inputs.filter_map(|(i, id)| self.when(Some(*id), SlotAt::Input(i)));
        inputs.collect()
    }

    /// Only of value boxes.
    fn rule(&mut self, kind: &Kind) -> Rule {
        match kind {
            Kind::Item { item } => {
                let id = self.item(&Slot::Written(item.clone()), SlotAt::Item);
                Rule::Gives(Value::Item(id))
            }
            Kind::Monster { monster } => {
                let id = self.monster(&Slot::Written(monster.clone()), SlotAt::Monster);
                Rule::Gives(Value::Monster(id))
            }
            Kind::Person { person } => {
                let who = self.person(&Slot::Written(person.clone()), SlotAt::Who);
                let nobody = Who::Person(ids::PersonId(0));
                Rule::Gives(Value::Person(who.unwrap_or(nobody)))
            }
            Kind::Number { value } => Rule::Gives(Value::Number(*value)),
            Kind::Var { var } => {
                self.var(*var);
                Rule::Var(*var)
            }
            Kind::Carried { item } => Rule::Carried(self.item(item, SlotAt::Item)),
            Kind::Gold {} => Rule::Gold,
            Kind::Level {} => Rule::Level,
            Kind::Hour {} => Rule::Hour,
            Kind::Objective { n } => {
                let objectives = self.file.nodes.iter().map(|node| match &node.kind {
                    Kind::Stage { objectives, .. } => objectives.len(),
                    _ => 0,
                });
                let most = objectives.max().unwrap_or(0);
                if *n == 0 {
                    self.error("the first objective is 1, there is no objective 0");
                } else if self.file.quest.is_some()
                    // An unreadable node may be the stage that has it.
                    && self.unreadable.is_empty()
                    && usize::from(*n) > most
                {
                    self.error(format!(
                        "asks for objective {n}, but no `stage` has so many"
                    ));
                }
                Rule::Objective(usize::from(n.saturating_sub(1)))
            }
            Kind::Roll { from, to } => {
                let from = self.number(from, SlotAt::From, ANY);
                let to = self.number(to, SlotAt::To, ANY);
                if let (Num::Written(from), Num::Written(to)) = (from, to) {
                    if from > to {
                        self.error(format!("`from` must not be above `to`: {from} to {to}"));
                    }
                }
                Rule::Roll(from, to)
            }
            Kind::Math { a, op, b } => {
                let a = self.number(a, SlotAt::A, ANY);
                Rule::Math(a, *op, self.number(b, SlotAt::B, ANY))
            }
            Kind::Compare { a, op, b } => {
                // As far as it is known, an hour is compared with one.
                let range = |other: &Number| match other.plugged() {
                    Some(id) if matches!(self.kinds.get(&id), Some(Kind::Hour {})) => 0..=24,
                    _ => ANY,
                };
                let (of_a, of_b) = (range(b), range(a));
                let a = self.number(a, SlotAt::A, of_a);
                Rule::Compare(a, *op, self.number(b, SlotAt::B, of_b))
            }
            Kind::Is { question } => self.question(question),
            Kind::Chance { percent } => {
                Rule::Chance(self.number(percent, SlotAt::Percent, 0..=100))
            }
            Kind::And { inputs } => Rule::And(self.inputs(inputs, "yes")),
            Kind::Or { inputs } => Rule::Or(self.inputs(inputs, "no")),
            Kind::Not { input } => {
                if input.is_none() {
                    self.error("a `not` needs something to be the opposite of");
                }
                Rule::Not(self.when(*input, SlotAt::Input(0)))
            }
            _ => Rule::Not(None),
        }
    }

    fn question(&mut self, question: &Question) -> Rule {
        match question {
            Question::Weather { value } => Rule::Weather(*value),
            Question::Quest { story, value } => Rule::Quest {
                story: self.quest(story.as_deref()).0,
                phase: *value,
            },
            Question::Stage { story, value } => {
                let (id, known) = self.quest(story.as_deref());
                let is_unreadable = story.is_none() && self.unreadable.contains(value);
                if !is_unreadable && known.is_some_and(|known| !known.stages.contains(value)) {
                    let of = story
                        .as_ref()
                        .map_or_else(String::new, |key| format!("of the story {key:?} "));
                    self.error(format!(
                        "asks for the stage {value}, but node {value} {of}is no `stage`"
                    ));
                }
                Rule::Stage {
                    story: id,
                    node: *value,
                }
            }
            Question::StageReady { story, value } => Rule::StageReady {
                story: self.quest(story.as_deref()).0,
                ready: *value,
            },
        }
    }

    /// The story with the quest that an `is` is about, if it has one.
    fn quest(&mut self, key: Option<&str>) -> (StoryId, Option<KnownStory>) {
        let key = key.unwrap_or(&self.file.key);
        let known = if key == self.file.key {
            Some(&self.own)
        } else {
            self.names.stories.get(key)
        };
        match known.cloned() {
            None => {
                self.error(format!("there is no story {key:?}"));
                (StoryId(0), None)
            }
            Some(known) if !known.quest => {
                self.error(format!(
                    "asks for the quest of the story {key:?}, which has none"
                ));
                (known.id, None)
            }
            Some(known) => (known.id, Some(known)),
        }
    }

    // -------------------------------------------------- the whole graph ---

    fn graph(&mut self, nodes: &[Node]) {
        let places = |wanted: fn(&Step) -> bool| -> Vec<usize> {
            let places = nodes.iter().enumerate();
            let places = places.filter(|(_, n)| wanted(&n.step));
            places.map(|(place, _)| place).collect()
        };

        // Runs without a conversation. A stage is where such a run begins as
        // well as where any run ends.
        let mut refused = BTreeSet::new();
        for root in places(|step| {
            matches!(
                step,
                Step::OnKill { .. } | Step::OnPickup { .. } | Step::Stage { .. }
            )
        }) {
            for place in reached(nodes, &nodes[root].step.outputs(), false) {
                let node = &nodes[place];
                let talks = matches!(node.step, Step::Say { .. } | Step::Choice(_) | Step::Shop);
                if talks && refused.insert(place) {
                    self.node = Some(node.id);
                    let (kind, from) = (self.kind(node.id), nodes[root].id);
                    let root = self.kind(from);
                    self.error(format!(
                        "a `{kind}` needs a conversation, but the way from node {from} (`{root}`) leads here without one"
                    ));
                }
            }
        }

        // Shops of somebody who has none.
        let mut refused = BTreeSet::new();
        for root in places(|step| matches!(step, Step::Talk { .. })) {
            let Step::Talk { who: Some(who), .. } = nodes[root].step else {
                continue;
            };
            if self.names.has_shop(who) {
                continue;
            }
            for place in reached(nodes, &nodes[root].step.outputs(), false) {
                if matches!(nodes[place].step, Step::Shop) && refused.insert(place) {
                    self.node = Some(nodes[place].id);
                    let from = nodes[root].id;
                    self.error(format!(
                        "the one spoken to in node {from} leads here, but is no npc that sells something"
                    ));
                }
            }
        }

        let goes_on = |place: usize| {
            let step = &nodes[place].step;
            if waits(step) {
                Vec::new()
            } else {
                step.outputs()
            }
        };
        for place in circles(nodes.len(), goes_on) {
            self.node = Some(nodes[place].id);
            self.error("a loop leads back here without ever waiting for the player");
        }
        self.boxes(nodes);

        // What an unreadable node leads to is not known.
        if self.unreadable.is_empty() {
            let entries = places(Step::is_entry);
            let outputs = entries.iter().flat_map(|e| nodes[*e].step.outputs());
            let reached = reached(nodes, &outputs.collect::<Vec<_>>(), true);
            for (place, node) in nodes.iter().enumerate() {
                let is_step = !matches!(node.step, Step::Value(_)) && !node.step.is_entry();
                if is_step && !reached.contains(&place) {
                    self.node = Some(node.id);
                    self.warn("no entry leads here: this node is never used");
                }
            }
        }
    }

    /// How the value boxes hang together.
    fn boxes(&mut self, nodes: &[Node]) {
        // The boxes that each one uses: a list for each place.
        let uses: Vec<Vec<u16>> = nodes
            .iter()
            .map(|node| {
                let uses = self.kinds.get(&node.id).map(|kind| kind.uses());
                let uses = uses.unwrap_or_default().into_iter();
                uses.filter_map(|id| self.places.get(&id).copied())
                    .collect()
            })
            .collect();
        let is_value = |place: usize| matches!(nodes[place].step, Step::Value(_));
        let behind = |place: usize| -> Vec<u16> {
            if is_value(place) {
                uses[place].clone()
            } else {
                Vec::new()
            }
        };
        let circles = circles(nodes.len(), behind);
        for place in &circles {
            self.node = Some(nodes[*place].id);
            self.error("boxes feed each other in a circle that leads back here");
        }

        // How many boxes are behind each other, up to one more than allowed:
        // after so many rounds it is known for sure, also in a circle.
        let mut depths = vec![0; nodes.len()];
        for _ in 0..=MAX_DEPTH {
            for place in (0..nodes.len()).filter(|place| is_value(*place)) {
                let behind = uses[place].iter();
                let behind = behind.filter_map(|i| depths.get(usize::from(*i)));
                depths[place] = behind.max().map_or(1, |most: &usize| most + 1);
            }
        }
        if circles.is_empty() {
            // Only the last of a row, not every box that is too far behind.
            let values = (0..nodes.len()).filter(|place| is_value(*place));
            let inner: BTreeSet<u16> = values.flat_map(|place| uses[place].clone()).collect();
            for ((place, node), depth) in (0..=u16::MAX).zip(nodes).zip(depths) {
                if depth == MAX_DEPTH + 1 && !inner.contains(&place) {
                    self.node = Some(node.id);
                    self.error(format!(
                        "more than {MAX_DEPTH} boxes feed each other in a row"
                    ));
                }
            }
        }

        // The run that begins with a topic rolls anew.
        for (place, node) in nodes.iter().enumerate() {
            let Some(Kind::Talk { topic, .. }) = self.kinds.get(&node.id) else {
                continue;
            };
            let shown = text::boxes(topic).into_iter();
            let shown = shown.filter_map(|id| self.places.get(&id).copied());
            let mut open: Vec<u16> = shown.collect();
            let mut seen = BTreeSet::new();
            while let Some(next) = open.pop().map(usize::from) {
                if !seen.insert(next) {
                    continue;
                }
                if matches!(nodes[next].step, Step::Value(Rule::Roll(..))) {
                    self.node = Some(nodes[place].id);
                    self.warn(
                        "the topic shows a `roll`, which is rolled again when the conversation \
                         begins",
                    );
                    break;
                }
                open.extend(behind(next));
            }
        }

        // What an unreadable node uses is not known.
        if self.unreadable.is_empty() {
            let mut used: BTreeSet<u16> = uses.iter().flatten().copied().collect();
            let summary = self.file.quest.iter().map(|quest| quest.summary.as_str());
            let summary = summary.flat_map(text::boxes);
            used.extend(summary.filter_map(|id| self.places.get(&id).copied()));
            for (place, node) in (0..=u16::MAX).zip(nodes) {
                if is_value(usize::from(place)) && !used.contains(&place) {
                    self.node = Some(node.id);
                    self.warn("this box feeds nothing");
                }
            }
        }
    }

    fn kind(&self, node: NodeId) -> &'static str {
        self.kinds.get(&node).map_or("node", |kind| kind.name())
    }
}

fn found<T: Copy>(id: Option<&T>, what: &str, key: &str) -> Result<T, String> {
    id.copied()
        .ok_or_else(|| format!("there is no {what} {key:?}"))
}

/// The way from a quest over what it requires back to itself, if there is
/// one: its key at both ends. `own`: what the quest itself requires.
pub(crate) fn circle<'a>(
    key: &str,
    own: &'a [String],
    requires: impl Fn(&str) -> Option<&'a [String]>,
) -> Option<Vec<String>> {
    // From which quest each was reached first.
    let mut from: BTreeMap<&str, Option<&str>> = BTreeMap::new();
    let mut open: Vec<(&str, Option<&str>)> = own.iter().map(|k| (k.as_str(), None)).collect();
    while let Some((next, before)) = open.pop() {
        // That a quest requires itself directly is another mistake.
        if next == key {
            let Some(mut before) = before else {
                continue;
            };
            let mut way = vec![key.to_owned(), before.to_owned()];
            while let Some(Some(earlier)) = from.get(before) {
                way.push((*earlier).to_owned());
                before = earlier;
            }
            way.push(key.to_owned());
            way.reverse();
            return Some(way);
        }
        if from.contains_key(next) {
            continue;
        }
        from.insert(next, before);
        let more = requires(next).unwrap_or_default();
        open.extend(more.iter().map(|k| (k.as_str(), Some(next))));
    }
    None
}

/// The places that the ways from `starts` lead through, those included.
/// `through_stages`: also what comes after the stage where a run ends.
fn reached(nodes: &[Node], starts: &[u16], through_stages: bool) -> BTreeSet<usize> {
    let mut reached = BTreeSet::new();
    let mut open: Vec<u16> = starts.to_vec();
    while let Some(place) = open.pop() {
        let place = usize::from(place);
        if reached.insert(place) {
            let step = &nodes[place].step;
            if through_stages || !matches!(step, Step::Stage { .. }) {
                open.extend(step.outputs());
            }
        }
    }
    reached
}

/// Whether time passes or the player does something before a run goes on after
/// this node. Collecting does not count: the character may have it all already
/// whenever the stage begins.
fn waits(step: &Step) -> bool {
    match step {
        Step::Say { .. } | Step::Choice(_) => true,
        Step::Stage { stage, .. } => {
            let mut objectives = stage.objectives.iter();
            stage.objectives.is_empty()
                || objectives.any(|o| !matches!(o.target, Target::Collect(_)))
        }
        _ => false,
    }
}

/// One place of every circle, among `count` places that lead to others.
fn circles(count: usize, outputs: impl Fn(usize) -> Vec<u16>) -> BTreeSet<usize> {
    #[derive(Clone, Copy, PartialEq)]
    enum State {
        New,
        /// On the way that is being followed.
        Open,
        Closed,
    }
    let mut states = vec![State::New; count];
    let mut found = BTreeSet::new();
    for start in 0..count {
        if states[start] != State::New {
            continue;
        }
        states[start] = State::Open;
        let mut way = vec![(start, outputs(start))];
        while let Some((place, open)) = way.last_mut() {
            let Some(next) = open.pop() else {
                states[*place] = State::Closed;
                way.pop();
                continue;
            };
            let next = usize::from(next);
            match states[next] {
                State::New => {
                    states[next] = State::Open;
                    way.push((next, outputs(next)));
                }
                State::Open => {
                    found.insert(next);
                }
                State::Closed => {}
            }
        }
    }
    found
}
