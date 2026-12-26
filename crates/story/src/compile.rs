//! From a story file to the form that is run. The same way through finds all
//! mistakes, so that nothing can be compiled that the checks do not know.

use std::collections::{BTreeMap, BTreeSet};

use ids::StoryId;

use crate::condition::{Condition, Term};
use crate::file::{self, Kind, ObjectiveKind, Op, Parsed, StoryFile};
use crate::names::{KnownStory, Names};
use crate::stories::{Answer, Exchange, Next, Node, Objective, QuestInfo, Stage, Step, Target};
use crate::{NodeId, Problem, Severity, Speaker, Story, Text, VarId, MAX_PARTS};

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
        let quest = self.file.quest.as_ref().map(|quest| QuestInfo {
            summary: self.text(&quest.summary),
            repeatable: quest.repeatable,
        });

        let mut files: Vec<&file::Node> = self.file.nodes.iter().collect();
        files.sort_by_key(|n| n.id);
        for node in &files {
            let place = u16::try_from(self.places.len()).unwrap_or(u16::MAX);
            self.places.entry(node.id).or_insert(place);
            self.kinds.entry(node.id).or_insert(&node.kind);
        }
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

    // --------------------------------------------------------- one node ---

    fn step(&mut self, kind: &Kind) -> Step {
        let of_quest = matches!(
            kind,
            Kind::OnKill { .. }
                | Kind::OnPickup { .. }
                | Kind::Start { .. }
                | Kind::Stage { .. }
                | Kind::Finish { .. }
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
                when,
                next,
            } => Step::Talk {
                who: self.known(self.names.who(who)),
                topic: self.text(topic),
                when: self.condition(when),
                next: self.output(*next),
            },
            Kind::OnKill {
                monster,
                when,
                next,
            } => Step::OnKill {
                monster: self.monster(monster),
                when: self.condition(when),
                next: self.output(*next),
            },
            Kind::OnPickup { item, when, next } => Step::OnPickup {
                item: self.item(item),
                when: self.condition(when),
                next: self.output(*next),
            },
            Kind::Say {
                speaker,
                text,
                next,
            } => Step::Say {
                speaker: match speaker.as_str() {
                    "" => None,
                    "player" => Some(Speaker::Player),
                    "narrator" => Some(Speaker::Narrator),
                    key => self.known(self.names.who(key)).map(Speaker::Who),
                },
                text: self.shown(text),
                next: self.output(*next),
            },
            Kind::Choice { options } => {
                self.parts(options.len(), "option");
                let options = options.iter().map(|option| Answer {
                    text: self.shown(&option.text),
                    when: self.condition(&option.when),
                    to: self.output(option.to),
                });
                Step::Choice(options.collect())
            }
            Kind::Branch { cases, otherwise } => {
                self.parts(cases.len(), "case");
                let cases = cases
                    .iter()
                    .map(|case| (self.condition(&case.when), self.output(case.to)));
                Step::Branch {
                    cases: cases.collect(),
                    otherwise: self.output(*otherwise),
                }
            }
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
                    value: *value,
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
                let exchange = Exchange {
                    take: self.stacks(take, "take"),
                    take_gold: *take_gold,
                    give: self.stacks(give, "give"),
                    give_gold: *give_gold,
                    give_xp: *give_xp,
                };
                if exchange == Exchange::default() {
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
                let objectives = objectives.iter().map(|o| self.objective(o)).collect();
                Step::Stage {
                    stage: Stage {
                        text: self.shown(text),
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
        }
    }

    fn objective(&mut self, objective: &file::Objective) -> Objective {
        if objective.count == 0 {
            self.error("the count of an objective must be at least 1");
        }
        let key = &objective.target;
        let target = match objective.kind {
            ObjectiveKind::Kill => Target::Kill(self.monster(key)),
            ObjectiveKind::Collect => Target::Collect(self.item(key)),
            ObjectiveKind::Talk => {
                let who = self.known(self.names.who(key));
                Target::Talk(who.unwrap_or(crate::Who::Person(ids::PersonId(0))))
            }
            ObjectiveKind::Reach => {
                let spot = self.names.spots.get(key).copied();
                Target::Reach(self.key(spot, "spot", key).unwrap_or(ids::SpotId(0)))
            }
        };
        Objective {
            target,
            count: objective.count,
        }
    }

    fn stacks(&mut self, stacks: &[file::Stack], what: &str) -> Vec<(ids::ItemId, u16)> {
        if stacks.len() > MAX_PARTS {
            self.parts(stacks.len(), "item");
        }
        let mut seen = BTreeSet::new();
        let stacks = stacks.iter().map(|stack| {
            if stack.count == 0 {
                self.error(format!("`{what}`: the count must be at least 1"));
            }
            if !seen.insert(&stack.item) {
                self.error(format!("`{what}`: {:?} is listed twice", stack.item));
            }
            (self.item(&stack.item), stack.count)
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

    fn key<T>(&mut self, found: Option<T>, kind: &str, key: &str) -> Option<T> {
        self.known(found.ok_or_else(|| format!("there is no {kind} {key:?}")))
    }

    // An id of 0 stands for an unknown thing; the error keeps it out of the
    // game.

    fn monster(&mut self, key: &str) -> ids::MonsterId {
        let id = self.names.monsters.get(key).copied();
        self.key(id, "monster", key).unwrap_or(ids::MonsterId(0))
    }

    fn item(&mut self, key: &str) -> ids::ItemId {
        let id = self.names.items.get(key).copied();
        self.key(id, "item", key).unwrap_or(ids::ItemId(0))
    }

    fn var(&mut self, id: VarId) {
        if !self.file.vars.iter().any(|v| v.id == id) {
            self.error(format!("the story has no variable {id}"));
        }
    }

    fn text(&mut self, text: &str) -> Text {
        let (text, problems) = Text::parse(text);
        problems.into_iter().for_each(|p| self.error(p));
        text.vars().for_each(|var| self.var(var));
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
        if is_entry(kind) {
            let kind = kind.name();
            self.error(format!(
                "leads to node {to}, but a `{kind}` is where a run begins and has no input"
            ));
            return None;
        }
        self.places.get(&to).copied()
    }

    // ------------------------------------------------------- conditions ---

    fn condition(&mut self, terms: &[file::Term]) -> Condition {
        terms.iter().map(|term| self.term(term)).collect()
    }

    fn term(&mut self, term: &file::Term) -> Term {
        match term {
            file::Term::Hour { op, value } => {
                self.within("hour", *value, 24);
                Term::Hour(*op, *value)
            }
            file::Term::Weather { op, value } => Term::Weather {
                is: self.is("weather", *op),
                weather: *value,
            },
            file::Term::Level { op, value } => Term::Level(*op, *value),
            file::Term::Gold { op, value } => Term::Gold(*op, *value),
            file::Term::Item { item, op, value } => Term::Item(self.item(item), *op, *value),
            file::Term::Var { var, op, value } => {
                self.var(*var);
                Term::Var(*var, *op, *value)
            }
            file::Term::Quest { story, op, value } => Term::Quest {
                story: self.quest(story.as_deref()).0,
                is: self.is("quest", *op),
                phase: *value,
            },
            file::Term::Stage { story, op, value } => {
                let (id, stages) = self.quest(story.as_deref());
                let is_unreadable = story.is_none() && self.unreadable.contains(value);
                if !is_unreadable && stages.is_some_and(|stages| !stages.contains(value)) {
                    let of = match story {
                        Some(key) => format!("of the story {key:?} "),
                        None => String::new(),
                    };
                    self.error(format!(
                        "a condition asks for the stage {value}, but node {value} {of}is no `stage`"
                    ));
                }
                Term::Stage {
                    story: id,
                    is: self.is("stage", *op),
                    node: *value,
                }
            }
            file::Term::StageReady { story, op, value } => Term::StageReady {
                story: self.quest(story.as_deref()).0,
                ready: self.is("stage_ready", *op) == *value,
            },
            file::Term::Chance { value } => {
                self.within("chance", *value, 100);
                Term::Chance(u32::try_from(*value).unwrap_or(0))
            }
        }
    }

    fn within(&mut self, what: &str, value: i64, most: i64) {
        if !(0..=most).contains(&value) {
            self.error(format!("`{what}` must be 0 to {most}, not {value}"));
        }
    }

    /// For what is not a number: false for `!=`.
    fn is(&mut self, what: &str, op: Op) -> bool {
        if !matches!(op, Op::Equal | Op::NotEqual) {
            self.error(format!("`{what}` can only be compared with = and !="));
        }
        op != Op::NotEqual
    }

    /// The story with the quest that a condition is about, and its stages.
    fn quest(&mut self, key: Option<&str>) -> (StoryId, Option<Vec<NodeId>>) {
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
                    "a condition asks for the quest of the story {key:?}, which has none"
                ));
                (known.id, None)
            }
            Some(known) => (known.id, Some(known.stages)),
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

        for place in loops(nodes) {
            self.node = Some(nodes[place].id);
            self.error("a loop leads back here without ever waiting for the player");
        }

        // What an unreadable node leads to is not known.
        if self.unreadable.is_empty() {
            let entries = places(Step::is_entry);
            let outputs = entries.iter().flat_map(|e| nodes[*e].step.outputs());
            let reached = reached(nodes, &outputs.collect::<Vec<_>>(), true);
            for (place, node) in nodes.iter().enumerate() {
                if !node.step.is_entry() && !reached.contains(&place) {
                    self.node = Some(node.id);
                    self.warn("no entry leads here: this node is never used");
                }
            }
        }
    }

    fn kind(&self, node: NodeId) -> &'static str {
        self.kinds.get(&node).map_or("node", |kind| kind.name())
    }
}

fn is_entry(kind: &Kind) -> bool {
    matches!(
        kind,
        Kind::Talk { .. } | Kind::OnKill { .. } | Kind::OnPickup { .. }
    )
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

/// One node of every loop in which nothing waits.
fn loops(nodes: &[Node]) -> BTreeSet<usize> {
    #[derive(Clone, Copy, PartialEq)]
    enum State {
        New,
        /// On the way that is being followed.
        Open,
        Closed,
    }
    let outputs = |place: usize| -> Vec<u16> {
        let step = &nodes[place].step;
        if waits(step) {
            Vec::new()
        } else {
            step.outputs()
        }
    };
    let mut states = vec![State::New; nodes.len()];
    let mut found = BTreeSet::new();
    for start in 0..nodes.len() {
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
