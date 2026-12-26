//! From a story file to the form that is run. The same way through finds all
//! mistakes, so that nothing can be compiled that the checks do not know.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::RangeInclusive;

use ids::StoryId;

use crate::build_in::{expand, nesting, Expanded};
use crate::file::{
    self, During, Key, Kind, Number, ObjectiveKind, Parsed, PieceExit, PieceSlot, Question, Slot,
    StoryFile, Variable, MAX_TIME_LIMIT, MAX_WAIT,
};
use crate::names::{KnownStory, Names};
use crate::piece::{ParsedPiece, PieceFile};
use crate::stories::{
    Answer, Deal, Next, Node, Objective, QuestInfo, Stage, Step, Target, Trigger,
};
use crate::text::{self, Shown};
use crate::values::{Num, Rule, Value, When, MAX_DEPTH};
use crate::{
    Held, Inside, NodeId, Place, Problem, Severity, SlotAt, SlotType, Speaker, Story, Text, VarId,
    Who, FIRST_ONCE_VAR, MAX_NESTING, MAX_PARTS,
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

/// The same for a piece by itself. Stories that use it do not repeat it: they
/// only say that the piece has mistakes.
pub fn check_piece(piece: &PieceFile, names: &Names) -> Vec<Problem> {
    build_piece(piece, &BTreeSet::new(), names)
}

impl ParsedPiece {
    /// What could not be read and what is wrong with the rest.
    pub fn check(&self, names: &Names) -> Vec<Problem> {
        let mut problems = self.problems.clone();
        if let Some(piece) = &self.piece {
            problems.extend(build_piece(piece, &self.unreadable, names));
        }
        sort(&mut problems);
        problems
    }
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
    let above = unreadable.last().copied().unwrap_or_default();
    let expanded = expand(file, names, above);
    let mut builder = Builder::new(&expanded, unreadable, names, file.last_node, None);
    let mut story = builder.story();
    let problems = builder.finish();
    story.inside = expanded.inside;
    (story, problems)
}

fn build_piece(piece: &PieceFile, unreadable: &BTreeSet<NodeId>, names: &Names) -> Vec<Problem> {
    let above = unreadable.last().copied().unwrap_or_default();
    let file = piece.as_story();
    let deep = nesting(piece, names);
    let expanded = if matches!(deep, Ok(depth) if depth <= MAX_NESTING) {
        expand(&file, names, above)
    } else {
        Expanded {
            story: file,
            inside: BTreeMap::new(),
            passes: BTreeMap::new(),
            problems: Vec::new(),
        }
    };
    let last_node = piece.last_node;
    let mut builder = Builder::new(&expanded, unreadable, names, last_node, Some(piece));
    match deep {
        Err(way) => builder.error(format!(
            "pieces cannot be in each other in a circle: {}",
            way.join(" uses ")
        )),
        Ok(depth) if depth > MAX_NESTING => builder.error(format!(
            "pieces can be in each other {MAX_NESTING} deep, and here they are {depth} deep"
        )),
        Ok(_) => {}
    }
    builder.story();
    builder.finish()
}

struct Builder<'a> {
    /// With the pieces built in.
    file: &'a StoryFile,
    /// Which piece it is, if it is no story.
    piece: Option<&'a PieceFile>,
    expanded: &'a Expanded,
    /// That of the file itself.
    last_node: NodeId,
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
    /// Errors in what was built in: at which box of the file, and what.
    inner: Vec<(NodeId, String)>,
}

impl<'a> Builder<'a> {
    fn new(
        expanded: &'a Expanded,
        unreadable: &'a BTreeSet<NodeId>,
        names: &'a Names,
        last_node: NodeId,
        piece: Option<&'a PieceFile>,
    ) -> Self {
        Self {
            file: &expanded.story,
            piece,
            expanded,
            last_node,
            unreadable,
            names,
            own: KnownStory::of(&expanded.story),
            places: BTreeMap::new(),
            kinds: BTreeMap::new(),
            node: None,
            problems: Vec::new(),
            inner: Vec::new(),
        }
    }

    /// All problems. What is wrong within a piece only because of how it is
    /// used is said at the box that uses it, unless that has a mistake itself.
    fn finish(mut self) -> Vec<Problem> {
        for (node, reason) in std::mem::take(&mut self.inner) {
            let is_wrong = |p: &Problem| p.node == Some(node) && p.is_error();
            if !self.problems.iter().any(is_wrong) {
                self.node = Some(node);
                self.error(reason);
            }
        }
        sort(&mut self.problems);
        self.problems
    }

    fn report(&mut self, severity: Severity, reason: String) {
        if let Some(Inside { at, path }) =
            self.node.and_then(|node| self.expanded.inside.get(&node))
        {
            // The piece has said its warnings by itself.
            if severity == Severity::Error {
                let (piece, node) = path.last().cloned().unwrap_or_default();
                let reason =
                    format!("as it is used here, the piece {piece:?}, node {node}: {reason}");
                self.inner.push((*at, reason));
            }
            return;
        }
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
        match self.piece {
            None => self.head(),
            Some(piece) => self.piece_head(piece),
        }
        self.canvas();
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
            share: quest.share,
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
            } else if node.id > self.last_node && !self.expanded.inside.contains_key(&node.id) {
                self.error(format!(
                    "the id is above `last_node`, which is {}",
                    self.last_node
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
            inside: BTreeMap::new(),
        }
    }

    fn canvas(&mut self) {
        let is_there = |id| {
            let mut nodes = self.file.nodes.iter();
            self.unreadable.contains(&id)
                || !self.expanded.inside.contains_key(&id) && nodes.any(|node| node.id == id)
        };
        for (node, reason) in self.file.canvas.problems(is_there) {
            self.node = node;
            self.warn(reason);
        }
        self.node = None;
    }

    fn key_and_name(&mut self) {
        let key = &self.file.key;
        let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_';
        if key.is_empty() || !key.chars().all(allowed) {
            self.error(format!(
                "the key {key:?} must be lowercase letters, digits or _"
            ));
        }
        if self.file.name.trim().is_empty() {
            self.error("has no name");
        }
    }

    fn piece_head(&mut self, piece: &PieceFile) {
        let PieceFile { id, key, .. } = piece;
        if id.0 == 0 {
            self.error("0 is not a valid piece id");
        }
        if self.names.retired_pieces.contains(id) {
            self.error(format!(
                "id {id} was that of a deleted piece and cannot be used again"
            ));
        }
        let others = self.names.pieces.iter();
        let same = others.filter(|(other, known)| *other != key && known.id == *id);
        if let Some(other) = same.map(|(other, _)| other).min() {
            self.error(format!("the piece {other:?} has the same id {id}"));
        }
        self.key_and_name();
        let mut ids = BTreeSet::new();
        for input in &piece.inputs {
            let (id, takes, name) = (input.id, input.takes, input.name.trim());
            if id == 0 || id > piece.last_input {
                let last = piece.last_input;
                self.error(format!(
                    "input {name:?}: the id {id} is not 1 to `last_input` {last}"
                ));
            }
            if !ids.insert(id) {
                self.error(format!("two inputs have the id {id}"));
            }
            if name.is_empty() {
                self.error(format!("the input {id} has no name"));
            }
            if takes == SlotType::Story {
                self.error(format!("input {name:?}: a piece cannot get {takes}"));
            }
            match &input.default {
                Held::Box(_) => {
                    self.error(format!("input {name:?}: a line cannot be the default"));
                }
                // No story is known whose variable it could be.
                Held::Var(var) if var.0 != 0 => {
                    self.error(format!("input {name:?}: a variable cannot be the default"));
                }
                Held::Key(key) if !key.is_empty() => {
                    if let Err(reason) = is_known(self.names, takes, key) {
                        self.error(format!("input {name:?}: {reason}"));
                    }
                }
                _ => {}
            }
        }
        let entrances = piece.nodes.iter();
        let entrances = entrances.filter(|n| matches!(n.kind, Kind::PieceIn { .. }));
        let entrances = entrances.count();
        if entrances != 1 && self.unreadable.is_empty() {
            self.error(format!(
                "a piece needs exactly one `piece_in`, and this one has {entrances}"
            ));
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
        self.key_and_name();
        let mut vars = BTreeSet::new();
        for var in &self.file.vars {
            if var.id.0 == 0 {
                self.error(format!("variable {:?}: 0 is not a valid id", var.name));
            } else if var.id >= FIRST_ONCE_VAR {
                self.error(format!(
                    "variable {}: ids from {FIRST_ONCE_VAR} on are for answers that can be chosen \
                     only once",
                    var.id
                ));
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
                | Kind::OnEnter { .. }
                | Kind::OnUse { .. }
                | Kind::Start { .. }
                | Kind::Stage { .. }
                | Kind::Finish { .. }
                | Kind::Objective { .. }
        );
        let of_piece = matches!(
            kind,
            Kind::PieceIn { .. } | Kind::PieceOut { .. } | Kind::PieceInput { .. }
        );
        if self.piece.is_some() {
            let is_objective = matches!(kind, Kind::Objective { .. });
            if (of_quest && !is_objective) || matches!(kind, Kind::Talk { .. }) {
                self.error(format!("a `{}` cannot be in a piece", kind.name()));
            }
        } else if of_piece {
            if !self.is_inside() {
                self.error(format!("a `{}` can only be in a piece", kind.name()));
            }
        } else if of_quest && self.file.quest.is_none() {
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
            } => Step::On {
                trigger: Trigger::Kill(self.monster(monster, SlotAt::Monster)),
                during: self.during(*during),
                when: self.when(*when, SlotAt::When),
                next: self.output(*next),
            },
            Kind::OnPickup {
                item,
                during,
                when,
                next,
            } => Step::On {
                trigger: Trigger::Pickup(self.item(item, SlotAt::Item)),
                during: self.during(*during),
                when: self.when(*when, SlotAt::When),
                next: self.output(*next),
            },
            Kind::OnEnter {
                area,
                during,
                when,
                next,
            } => {
                let area = self.thing(area, SlotType::Area, SlotAt::Area, |names, key| {
                    found(names.areas.get(key), "area", key)
                });
                Step::On {
                    trigger: Trigger::Enter(area.unwrap_or(ids::AreaId(0))),
                    during: self.during(*during),
                    when: self.when(*when, SlotAt::When),
                    next: self.output(*next),
                }
            }
            Kind::OnUse {
                object,
                during,
                when,
                next,
            } => Step::On {
                trigger: Trigger::Use(self.object(object, SlotAt::Object)),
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
                if options.iter().any(|option| option.once) {
                    self.once();
                }
                if !options.is_empty() && options.iter().all(|option| option.once) {
                    self.warn("every answer can be chosen only once: after that the conversation just ends here");
                }
                let options = options.iter().enumerate().map(|(i, option)| Answer {
                    once: option.once,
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
            } => Step::Set {
                var: self.variable(var),
                op: *op,
                value: self.number(value, SlotAt::Value, ANY),
                next: self.output(*next),
            },
            Kind::ChangeRegard { who, by, next } => Step::ChangeRegard {
                who: self.person(who, SlotAt::Who),
                by: self.number(by, SlotAt::By, ANY),
                next: self.output(*next),
            },
            Kind::Wait { seconds, next } => Step::Wait {
                seconds: self.number(seconds, SlotAt::Seconds, 1..=MAX_WAIT),
                next: self.output(*next),
            },
            Kind::Piece {
                piece,
                slots,
                exits,
            } => self.piece(piece, slots, exits),
            Kind::PieceIn { next } => Step::In(self.output(*next)),
            Kind::PieceOut { name } => {
                if name.trim().is_empty() {
                    self.error("a way out needs a name");
                }
                self.pass().unwrap_or(Step::Pass(None))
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
                time_limit,
                timeout,
                lost,
                busy,
            } => {
                if objectives.len() > MAX_PARTS {
                    self.parts(objectives.len(), "objective");
                }
                if objectives.is_empty() && done.is_some() {
                    self.warn("`done` is never used: a stage without objectives waits for another node to move the quest on");
                }
                let objectives = objectives.iter().enumerate();
                let objectives = objectives.map(|(i, o)| self.objective(i, o)).collect();
                let limit = self.constant(time_limit, SlotAt::TimeLimit, 0..=MAX_TIME_LIMIT);
                let limit = u32::try_from(limit).ok().filter(|limit| *limit > 0);
                match (limit, timeout) {
                    (Some(_), None) => self.warn(
                        "nothing happens when the time is over, because `timeout` leads nowhere",
                    ),
                    (None, Some(_)) if *time_limit == Number::default() => {
                        self.warn("`timeout` is never used: the stage has no `time_limit`");
                    }
                    _ => {}
                }
                let stage = Stage {
                    text: self.shown(text),
                    objectives,
                    time_limit: limit,
                    busy: self.text(busy),
                };
                self.escort(&stage, lost.is_some());
                Step::Stage {
                    stage,
                    done: self.output(*done),
                    timeout: self.output(*timeout),
                    lost: self.output(*lost),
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
            ObjectiveKind::Reach => Target::Reach(self.place(slot, at)),
            ObjectiveKind::Use => Target::Use(self.object(slot, at)),
            ObjectiveKind::Escort => {
                let who = match self.person(slot, at) {
                    Some(Who::Person(id)) => id,
                    Some(Who::Npc(_)) => {
                        self.error(format!("{at}: an npc never leaves its place"));
                        ids::PersonId(0)
                    }
                    None => ids::PersonId(0),
                };
                let to = self.place(&objective.to, SlotAt::Goal(i));
                Target::Escort { who, to }
            }
        };
        let is_escort = objective.kind == ObjectiveKind::Escort;
        if !is_escort && objective.to != Key::default() {
            self.error(format!("objective {}: only an escort has a `to`", i + 1));
        }
        let count = self.constant(&objective.count, SlotAt::Count(i), COUNT);
        if is_escort && count != 1 {
            self.error(format!("{}: an escort is done once", SlotAt::Count(i)));
        }
        Objective {
            target,
            count: u16::try_from(count).unwrap_or(1),
        }
    }

    /// What a stage says about an escort, as a whole.
    fn escort(&mut self, stage: &Stage, has_lost: bool) {
        let escorts = stage.objectives.iter();
        let escorts = escorts.filter(|o| matches!(o.target, Target::Escort { .. }));
        match escorts.count() {
            0 => {
                if has_lost {
                    self.warn("`lost` is never used: nobody is escorted in this stage");
                }
                if !stage.busy.is_empty() {
                    self.warn("`busy` is never said: nobody is escorted in this stage");
                }
            }
            1 => {
                if stage.busy.is_empty() {
                    self.warn("`busy` is empty: the player is not told when the one to be escorted is with somebody else");
                }
            }
            many => self.error(format!("a stage can have one escort, not {many}")),
        }
    }

    /// A `piece`: whether what it gets and where it leads fits the piece.
    fn piece(&mut self, key: &str, slots: &[PieceSlot], exits: &[PieceExit]) -> Step {
        for (node, reason) in &self.expanded.problems {
            if Some(*node) == self.node {
                self.error(reason.clone());
            }
        }
        for exit in exits {
            self.output(exit.to);
        }
        if let Some(piece) = self.names.pieces.get(key).cloned() {
            let mut seen = BTreeSet::new();
            for (i, slot) in slots.iter().enumerate() {
                let at = SlotAt::Piece(i);
                let Some(input) = piece.input(slot.input) else {
                    self.error(format!("{at}: the piece has no input {}", slot.input));
                    continue;
                };
                if !seen.insert(slot.input) {
                    self.error(format!("the input {:?} is there twice", input.name));
                }
                if input.takes != slot.takes || !slot.value.fits(slot.takes) {
                    let takes = input.takes;
                    self.error(format!("{at}: {:?} takes {takes} now", input.name));
                    continue;
                }
                match &slot.value {
                    Held::Box(id) => {
                        self.line(*id, slot.takes, &at.to_string());
                    }
                    Held::Var(var) if var.0 != 0 => self.var(*var),
                    // An empty one is a mistake only where the piece needs it.
                    Held::Key(key) if !key.is_empty() => {
                        if let Err(reason) = is_known(self.names, slot.takes, key) {
                            self.error(format!("{at}: {reason}"));
                        }
                    }
                    _ => {}
                }
            }
            for input in piece
                .inputs
                .iter()
                .filter(|input| !seen.contains(&input.id))
            {
                self.warn(format!(
                    "the piece has got the input {:?} since",
                    input.name
                ));
            }
            let there = piece.exits();
            let mut seen = BTreeSet::new();
            for exit in exits {
                if !there.contains(&exit.exit.as_str()) {
                    self.error(format!("the piece has no way out {:?}", exit.exit));
                } else if !seen.insert(exit.exit.as_str()) {
                    self.error(format!("the way out {:?} is there twice", exit.exit));
                }
            }
            for name in there.iter().filter(|name| !seen.contains(*name)) {
                self.warn(format!("the piece has got the way out {name:?} since"));
            }
        }
        // If it could not be built in, any way may be the one.
        self.pass().unwrap_or_else(|| {
            let places = exits
                .iter()
                .filter_map(|exit| self.places.get(&exit.to?).copied());
            Step::Random(places.map(|place| (1, Some(place))).collect())
        })
    }

    /// The step of a box that was built in and does nothing itself.
    fn pass(&mut self) -> Option<Step> {
        let to = *self.expanded.passes.get(&self.node?)?;
        Some(Step::Pass(self.output(to)))
    }

    fn is_inside(&self) -> bool {
        let node = self.node;
        node.is_some_and(|node| self.expanded.inside.contains_key(&node))
    }

    /// The box has answers that are gone once they were chosen.
    fn once(&mut self) {
        if self.piece.is_some() {
            self.error(
                "an answer in a piece cannot be gone once it was chosen: it is stored for the box, \
                 and the boxes of a piece are in several stories",
            );
        } else if self.node.is_some_and(|node| node.0 >= FIRST_ONCE_VAR.0) {
            self.error(format!(
                "only a box with a number below {FIRST_ONCE_VAR} can have answers that are gone \
                 once they were chosen"
            ));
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

    fn object(&mut self, slot: &Key, at: SlotAt) -> ids::ObjectId {
        let find = |names: &Names, key: &str| found(names.objects.get(key), "object", key);
        let id = self.thing(slot, SlotType::Object, at, find);
        id.unwrap_or(ids::ObjectId(0))
    }

    fn place(&mut self, slot: &Key, at: SlotAt) -> Place {
        let place = self.thing(slot, SlotType::Place, at, Names::place);
        place.unwrap_or(Place::Spot(ids::SpotId(0)))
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

    /// A number that is known when the story is loaded.
    fn constant(&mut self, slot: &Number, at: SlotAt, range: RangeInclusive<i64>) -> i64 {
        let instead = *range.start();
        match self.number(slot, at, range) {
            Num::Written(number) => number,
            Num::Box(_) => {
                let id = slot.plugged().unwrap_or_default();
                let kind = self.kind(id);
                self.error(format!(
                    "{at} has to be known when the story is loaded, because the server counts \
                     up to it: it can be written, or come from a `number` box, but node {id} \
                     (`{kind}`) is worked out while the story runs"
                ));
                instead
            }
        }
    }

    /// The variable in a slot. 0 stands for one that is wrong.
    fn variable(&mut self, slot: &Variable) -> VarId {
        match slot {
            Slot::Written(VarId(0)) => {
                self.error(format!("{}: nothing is chosen", SlotAt::Variable));
                VarId(0)
            }
            Slot::Written(id) => {
                self.var(*id);
                *id
            }
            Slot::From(id) => {
                self.line(*id, SlotType::Variable, &SlotAt::Variable.to_string());
                VarId(0)
            }
        }
    }

    fn var(&mut self, id: VarId) {
        if self.piece.is_some() {
            self.error(format!(
                "a piece has no variables: instead of {id} it needs an input that takes a variable"
            ));
        } else if !self.file.vars.iter().any(|v| v.id == id) {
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

    /// The summary, which the client reads from its own files, without the
    /// character. It may be missing.
    fn in_the_log(&mut self, text: &str) -> Text {
        let text = self.text(text);
        if text.shows().next().is_some() {
            self.warn(
                "the summary shows a \"?\" in the place of a number that changes: only stages can \
                 show one",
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
        if self.file.quest.is_none() || self.piece.is_some() {
            // Of the others it has been said that they need a quest at all.
            let talks = self.node.and_then(|id| self.kinds.get(&id));
            if during != During::Always
                && self.piece.is_none()
                && matches!(talks, Some(Kind::Talk { .. }))
            {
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
            Kind::Var { var } => Rule::Var(self.variable(var)),
            Kind::Regard { who } => Rule::Regard(self.person(who, SlotAt::Who)),
            Kind::PieceInput { input, gives } => {
                if let Some(piece) = self.piece {
                    let takes = piece.input(*input).map(|input| input.takes);
                    match takes {
                        None => self.error(format!("the piece has no input {input}")),
                        Some(takes) if takes != *gives => {
                            self.error(format!("the input {input} takes {takes} now, not {gives}"));
                        }
                        Some(_) => {}
                    }
                }
                Rule::Gives(Value::Unknown)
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
        if let (Some(_), Question::Stage { story: None, .. }) = (self.piece, question) {
            self.error("a piece cannot ask for a stage of the story that it is used in");
        }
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
        if key.is_none() && self.piece.is_some() {
            // That of the story that it will be used in.
            return (StoryId(0), None);
        }
        let key = key.unwrap_or(&self.file.key);
        let known = if key == self.file.key && self.piece.is_none() {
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
        let is_shared = self.file.quest.as_ref().is_some_and(|quest| quest.share);
        let is_silent = |step: &Step| match step {
            Step::On { .. } | Step::Stage { .. } => true,
            // Whoever joins begins there.
            Step::Start(_) => is_shared,
            _ => false,
        };
        let steps = nodes.iter().enumerate();
        let silent = steps.filter(|(_, node)| is_silent(&node.step));
        let silent: Vec<usize> = silent.map(|(place, _)| place).collect();
        for root in silent {
            for place in reached(nodes, &nodes[root].step.outputs(), false) {
                let node = &nodes[place];
                let talks = matches!(node.step, Step::Say { .. } | Step::Choice(_) | Step::Shop);
                if talks && refused.insert(place) {
                    self.node = Some(node.id);
                    let (kind, from) = (self.kind(node.id), nodes[root].id);
                    let start = self.kind(from);
                    let more = if matches!(nodes[root].step, Step::Start(_)) {
                        " for those of the party who join"
                    } else {
                        ""
                    };
                    self.error(format!(
                        "a `{kind}` needs a conversation, but the way from node {from} (`{start}`) leads here without one{more}"
                    ));
                }
            }
        }

        // The other way round: nobody waits for a run that keeps silent.
        let mut refused = BTreeSet::new();
        for root in places(|step| matches!(step, Step::Talk { .. })) {
            for place in reached(nodes, &nodes[root].step.outputs(), false) {
                if matches!(nodes[place].step, Step::Wait { .. }) && refused.insert(place) {
                    self.node = Some(nodes[place].id);
                    let from = nodes[root].id;
                    self.error(format!(
                        "a `wait` is only for runs without a conversation, but the one from node {from} leads here"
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
            match &nodes[place].step {
                step if waits(step) => Vec::new(),
                // The other two take their time.
                Step::Stage { done, .. } => done.iter().copied().collect(),
                step => step.outputs(),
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

        // The run that begins with a topic rolls anew, and the quest log is
        // worked out again and again.
        for (place, node) in nodes.iter().enumerate() {
            let (text, warning) = match self.kinds.get(&node.id) {
                Some(Kind::Talk { topic, .. }) => (
                    topic,
                    "the topic shows a `roll`, which is rolled again when the conversation begins",
                ),
                Some(Kind::Stage { text, .. }) => (
                    text,
                    "the quest log shows a `roll`, which is rolled again whenever something changes",
                ),
                _ => continue,
            };
            let shown = text::boxes(text).into_iter();
            let shown = shown.filter_map(|id| self.places.get(&id).copied());
            let mut open: Vec<u16> = shown.collect();
            let mut seen = BTreeSet::new();
            while let Some(next) = open.pop().map(usize::from) {
                if !seen.insert(next) {
                    continue;
                }
                if matches!(nodes[next].step, Step::Value(Rule::Roll(..))) {
                    self.node = Some(nodes[place].id);
                    self.warn(warning);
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

/// Err: there is no such thing. For types that have a key.
fn is_known(names: &Names, takes: SlotType, key: &str) -> Result<(), String> {
    fn is_in<T>(
        things: &std::collections::HashMap<String, T>,
        what: &str,
        key: &str,
    ) -> Result<(), String> {
        let missing = || format!("there is no {what} {key:?}");
        things.contains_key(key).then_some(()).ok_or_else(missing)
    }
    match takes {
        SlotType::Item => is_in(&names.items, "item", key),
        SlotType::Monster => is_in(&names.monsters, "monster", key),
        SlotType::Person if matches!(key, "player" | "narrator") => Ok(()),
        SlotType::Person => names.who(key).map(drop),
        SlotType::Place => names.place(key).map(drop),
        SlotType::Area => is_in(&names.areas, "area", key),
        SlotType::Object => is_in(&names.objects, "object", key),
        SlotType::Story => is_in(&names.stories, "story", key),
        SlotType::Number | SlotType::YesNo | SlotType::Variable => Ok(()),
    }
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
