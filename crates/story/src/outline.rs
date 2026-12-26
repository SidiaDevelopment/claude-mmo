//! A story told in order: how it begins, stage by stage, and how it ends.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::file::{During, Key, Kind, Number, SetOp, Slot, Stack, StoryFile};
use crate::{NodeId, Outcome, SlotType, Titles, Words};

/// See [`outline`]. Every part names the node it is about.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Outline {
    /// Entries while the quest can begin: how it is offered.
    pub before: Vec<Part>,
    /// Entries at any time, whether only while it is active or not. All those
    /// of a story without a quest.
    pub any_time: Vec<Part>,
    /// From the first to the last; those that nothing leads to at the end.
    pub stages: Vec<StagePart>,
    /// Entries after it is done or has failed.
    pub after: Vec<Part>,
    pub endings: Vec<Ending>,
}

/// An entry and what comes of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub node: NodeId,
    pub during: During,
    /// The key of the one spoken to; None for a kill or an item.
    pub who: Option<String>,
    /// "Speak to Berta Pike about "Is there any work for me?""
    pub text: String,
    pub when: Option<WhenLine>,
    pub deeds: Vec<Deed>,
}

/// What is attached to the condition pin of an entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhenLine {
    /// The value box.
    pub node: NodeId,
    pub text: String,
}

/// Something that changes the player or the quest. Which of the deeds of a
/// part happen depends on answers and branches between them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deed {
    pub node: NodeId,
    pub does: Does,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Does {
    Start,
    /// Leads to this stage.
    Stage(NodeId),
    Finish(Outcome),
    Take,
    Give,
    Shop,
    Notify,
    Set,
    Regard,
    Wait,
    /// Uses a piece.
    Piece,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StagePart {
    pub node: NodeId,
    /// What the quest log says.
    pub text: String,
    /// "Kill 8 Wolf"
    pub objectives: Vec<String>,
    /// What happens by itself as soon as all objectives are met.
    pub done: Vec<Deed>,
    /// "60 seconds". None: it can last forever.
    pub time_limit: Option<String>,
    /// What happens when its time is over.
    pub timeout: Vec<Deed>,
    /// What happens when the one who is escorted was lost.
    pub lost: Vec<Deed>,
    /// Entries that belong to this stage.
    pub parts: Vec<Part>,
    /// The stages and `finish` nodes that come next.
    pub next: Vec<NodeId>,
    /// False: nothing leads to this stage.
    pub reached: bool,
}

impl StagePart {
    /// The quest cannot go on from here, but for entries at any time.
    pub fn is_stuck(&self) -> bool {
        self.next.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ending {
    /// The `finish` node.
    pub node: NodeId,
    pub outcome: Outcome,
    /// Entries and stages that lead there.
    pub from: Vec<NodeId>,
}

/// A line of [`Outline::lines`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineLine {
    /// None: a heading.
    pub node: Option<NodeId>,
    /// 0 for headings and stages, more for what belongs to them.
    pub indent: u8,
    pub text: String,
    /// It says that something is missing.
    pub problem: bool,
}

/// Tells a story in order. It may have mistakes.
pub fn outline(story: &StoryFile, titles: &Titles) -> Outline {
    let teller = Teller {
        words: Words::new(story, titles),
    };
    let mut nodes: Vec<_> = story.nodes.iter().collect();
    nodes.sort_by_key(|node| node.id);

    let (mut stages, mut stage_places) = (Vec::new(), BTreeMap::new());
    let mut outline = Outline::default();
    let mut parts = Vec::new();
    for node in nodes {
        match &node.kind {
            Kind::Stage {
                text,
                objectives,
                done,
                time_limit,
                timeout,
                lost,
                ..
            } => {
                stage_places.insert(node.id, stages.len());
                stages.push(StagePart {
                    node: node.id,
                    text: teller.words.text(text),
                    objectives: objectives
                        .iter()
                        .map(|o| teller.words.objective(o))
                        .collect(),
                    done: teller.deeds(done.as_slice()),
                    time_limit: teller.words.amount(time_limit, "seconds"),
                    timeout: teller.deeds(timeout.as_slice()),
                    lost: teller.deeds(lost.as_slice()),
                    parts: Vec::new(),
                    next: Vec::new(),
                    reached: false,
                });
            }
            Kind::Finish { outcome } => outline.endings.push(Ending {
                node: node.id,
                outcome: *outcome,
                from: Vec::new(),
            }),
            kind => parts.extend(teller.part(node.id, kind)),
        }
    }
    for part in parts {
        let here = match part.during {
            During::Before => &mut outline.before,
            During::Always | During::Active => &mut outline.any_time,
            During::Done | During::Failed => &mut outline.after,
            During::Stage { stage, .. } => match stage_places.get(&stage) {
                Some(place) => &mut stages[*place].parts,
                // A mistake; it should be seen nevertheless.
                None => &mut outline.any_time,
            },
        };
        here.push(part);
    }

    for stage in &mut stages {
        let deeds = stage.parts.iter().flat_map(|part| &part.deeds);
        let own = stage.done.iter().chain(&stage.timeout).chain(&stage.lost);
        for deed in own.chain(deeds) {
            let goes_on = matches!(deed.does, Does::Stage(_) | Does::Finish(_));
            if goes_on && deed.node != stage.node && !stage.next.contains(&deed.node) {
                stage.next.push(deed.node);
            }
        }
    }
    let all = [&outline.before, &outline.any_time, &outline.after];
    let entries: Vec<&Part> = all.into_iter().flatten().collect();
    for ending in &mut outline.endings {
        let is_it = |deeds: &[Deed]| deeds.iter().any(|deed| deed.node == ending.node);
        let in_stages = stages.iter().flat_map(|s| &s.parts);
        let parts = entries.iter().copied().chain(in_stages);
        let parts = parts.filter(|part| is_it(&part.deeds)).map(|p| p.node);
        let stages = stages.iter();
        let stages = stages.filter(|s| is_it(&s.done) || is_it(&s.timeout) || is_it(&s.lost));
        let stages = stages.map(|s| s.node);
        ending.from = parts.chain(stages).collect();
    }

    // Where the quest begins, and from there on.
    let first = entries.iter().flat_map(|part| &part.deeds);
    let mut open: VecDeque<NodeId> = first
        .filter(|deed| matches!(deed.does, Does::Stage(_)))
        .map(|deed| deed.node)
        .collect();
    let mut order = Vec::new();
    while let Some(id) = open.pop_front() {
        let Some(place) = stage_places.get(&id) else {
            continue;
        };
        if !std::mem::replace(&mut stages[*place].reached, true) {
            order.push(id);
            open.extend(&stages[*place].next);
        }
    }
    let rank = |stage: &StagePart| order.iter().position(|id| *id == stage.node);
    stages.sort_by_key(|stage| (!stage.reached, rank(stage), stage.node));
    outline.stages = stages;
    outline
}

struct Teller<'a> {
    words: Words<'a>,
}

impl Teller<'_> {
    /// None if it is no entry.
    fn part(&self, node: NodeId, kind: &Kind) -> Option<Part> {
        let words = &self.words;
        let (during, when, who, text) = match kind {
            Kind::Talk {
                who,
                topic,
                during,
                when,
                ..
            } => {
                let name = words.thing(who, SlotType::Person);
                let text = if topic.trim().is_empty() {
                    format!("Speak to {name}")
                } else {
                    format!("Speak to {name} about \"{}\"", words.text(topic))
                };
                (during, when, self.key(who), text)
            }
            Kind::OnKill {
                monster,
                during,
                when,
                ..
            } => {
                let text = format!(
                    "Whenever a {} is killed",
                    words.thing(monster, SlotType::Monster)
                );
                (during, when, None, text)
            }
            Kind::OnPickup {
                item, during, when, ..
            } => {
                let text = format!(
                    "Whenever a {} is received",
                    words.thing(item, SlotType::Item)
                );
                (during, when, None, text)
            }
            Kind::OnEnter {
                area, during, when, ..
            } => {
                let text = format!("Whenever {} is entered", words.thing(area, SlotType::Area));
                (during, when, None, text)
            }
            Kind::OnUse {
                object,
                during,
                when,
                ..
            } => {
                let object = words.thing(object, SlotType::Object);
                (during, when, None, format!("Whenever {object} is used"))
            }
            _ => return None,
        };
        Some(Part {
            node,
            during: *during,
            who,
            text,
            when: when.map(|node| WhenLine {
                node,
                text: words.condition(Some(node)),
            }),
            deeds: self.deeds(&kind.leads_to()),
        })
    }

    /// What happens from these nodes on, until the runs end.
    fn deeds(&self, from: &[NodeId]) -> Vec<Deed> {
        let (mut deeds, mut seen) = (Vec::new(), BTreeSet::new());
        let mut open: Vec<NodeId> = from.iter().rev().copied().collect();
        while let Some(id) = open.pop() {
            let Some(node) = self.words.node(id).filter(|_| seen.insert(id)) else {
                continue;
            };
            self.tell(id, &node.kind, &mut deeds);
            if !matches!(node.kind, Kind::Stage { .. }) {
                open.extend(node.kind.leads_to().into_iter().rev());
            }
        }
        deeds
    }

    fn tell(&self, node: NodeId, kind: &Kind, deeds: &mut Vec<Deed>) {
        let words = &self.words;
        let mut tell = |does, text| deeds.push(Deed { node, does, text });
        match kind {
            Kind::Start { .. } => tell(Does::Start, "The quest begins".into()),
            Kind::Stage { .. } => {
                let stage = words.stage(None, node);
                tell(Does::Stage(node), format!("Goes on with {stage}"));
            }
            Kind::Finish { outcome } => {
                tell(Does::Finish(*outcome), Words::outcome(*outcome).into());
            }
            Kind::Shop {} => tell(Does::Shop, "Opens the shop".into()),
            Kind::Notify { text, .. } => {
                let text = format!("Shows \"{}\"", words.text(text));
                tell(Does::Notify, text);
            }
            Kind::Set { var, op, value, .. } => {
                let how = match op {
                    SetOp::To => "becomes",
                    SetOp::Add => "goes up by",
                    SetOp::Subtract => "goes down by",
                };
                let (var, value) = (words.variable(var), words.number(value));
                tell(Does::Set, format!("\"{var}\" {how} {value}"));
            }
            Kind::ChangeRegard { who, by, .. } => {
                let (who, by) = (words.thing(who, SlotType::Person), words.number(by));
                let sign = if by.starts_with('-') { "" } else { "+" };
                tell(
                    Does::Regard,
                    format!("What {who} thinks of the player: {sign}{by}"),
                );
            }
            Kind::Wait { seconds, .. } => {
                let seconds = words.number(seconds);
                tell(Does::Wait, format!("Waits {seconds} seconds"));
            }
            Kind::Piece { piece, .. } if !piece.is_empty() => {
                if let Some(text) = words.piece_box(kind) {
                    tell(Does::Piece, format!("Uses the piece {text}"));
                }
            }
            Kind::Exchange {
                take,
                take_gold,
                give,
                give_gold,
                give_xp,
                ..
            } => {
                if let Some(what) = self.goods(take, take_gold, &Slot::Written(0)) {
                    tell(Does::Take, format!("Takes {what}"));
                }
                if let Some(what) = self.goods(give, give_gold, give_xp) {
                    tell(Does::Give, format!("Gives {what}"));
                }
            }
            _ => {}
        }
    }

    /// The key of a person or an NPC.
    fn key(&self, who: &Key) -> Option<String> {
        self.words.story.key_in(who).map(str::to_owned)
    }

    /// "1 Iron Helm, gold: 40 + 10 x "helped", 200 experience"
    fn goods(&self, stacks: &[Stack], gold: &Number, xp: &Number) -> Option<String> {
        let words = &self.words;
        let items = stacks.iter().filter_map(|stack| {
            let item = words.thing(&stack.item, SlotType::Item);
            words.amount(&stack.count, &item)
        });
        let mut goods: Vec<String> = items.collect();
        goods.extend(words.amount(gold, "gold"));
        goods.extend(words.amount(xp, "experience"));
        (!goods.is_empty()).then(|| goods.join(", "))
    }
}

impl Outline {
    /// The entries through which the quest can begin.
    pub fn offers(&self) -> impl Iterator<Item = &Part> {
        let stages = self.stages.iter().flat_map(|stage| &stage.parts);
        let parts = self.before.iter().chain(&self.any_time).chain(&self.after);
        let starts = |part: &&Part| part.deeds.iter().any(|deed| deed.does == Does::Start);
        parts.chain(stages).filter(starts)
    }

    /// All of it as lines of text, the stages numbered.
    pub fn lines(&self) -> Vec<OutlineLine> {
        let mut lines = Lines(Vec::new());
        let is_quest = !self.stages.is_empty() || !self.endings.is_empty();
        lines.parts("Before it begins", &self.before);
        if is_quest && self.offers().next().is_none() {
            lines.missing(None, 0, "Nobody offers this quest: it can never begin");
        }
        for (i, stage) in self.stages.iter().enumerate() {
            let (node, text) = (stage.node, &stage.text);
            lines.add(node, 0, format!("{}. {text}", i + 1));
            if !stage.reached {
                lines.missing(Some(node), 1, "Nothing leads to this stage");
            }
            for objective in &stage.objectives {
                lines.add(node, 1, objective.clone());
            }
            if !stage.done.is_empty() {
                lines.add(node, 1, "As soon as all is done".into());
                lines.deeds(&stage.done, 2);
            }
            if let Some(limit) = &stage.time_limit {
                lines.add(node, 1, format!("When the time is over ({limit})"));
                lines.deeds(&stage.timeout, 2);
            }
            if !stage.lost.is_empty() {
                lines.add(node, 1, "If the one to be brought there is lost".into());
                lines.deeds(&stage.lost, 2);
            }
            for part in &stage.parts {
                lines.part(part, 1);
            }
            if stage.is_stuck() {
                lines.missing(Some(node), 1, "Nothing leads on from this stage");
            }
        }
        let any_time = if is_quest {
            "At any time"
        } else {
            "Conversations"
        };
        lines.parts(any_time, &self.any_time);
        lines.parts("Afterwards", &self.after);
        if !self.endings.is_empty() {
            lines.heading("How it can end");
        }
        for ending in &self.endings {
            lines.add(ending.node, 1, Words::outcome(ending.outcome).into());
            if ending.from.is_empty() {
                lines.missing(Some(ending.node), 1, "Nothing leads to this ending");
            }
        }
        lines.0
    }
}

struct Lines(Vec<OutlineLine>);

impl Lines {
    fn put(&mut self, node: Option<NodeId>, indent: u8, text: String, problem: bool) {
        self.0.push(OutlineLine {
            node,
            indent,
            text,
            problem,
        });
    }

    fn heading(&mut self, text: &str) {
        self.put(None, 0, text.into(), false);
    }

    fn add(&mut self, node: NodeId, indent: u8, text: String) {
        self.put(Some(node), indent, text, false);
    }

    fn missing(&mut self, node: Option<NodeId>, indent: u8, text: &str) {
        self.put(node, indent, text.into(), true);
    }

    fn parts(&mut self, heading: &str, parts: &[Part]) {
        if !parts.is_empty() {
            self.heading(heading);
        }
        for part in parts {
            self.part(part, 1);
        }
    }

    fn part(&mut self, part: &Part, indent: u8) {
        let ready = matches!(part.during, During::Stage { ready: true, .. });
        let ready = if ready { "When all is done: " } else { "" };
        self.add(part.node, indent, format!("{ready}{}", part.text));
        if let Some(when) = &part.when {
            self.add(when.node, indent + 1, format!("only if {}", when.text));
        }
        self.deeds(&part.deeds, indent + 1);
    }

    fn deeds(&mut self, deeds: &[Deed], indent: u8) {
        for deed in deeds {
            self.add(deed.node, indent, deed.text.clone());
        }
    }
}
