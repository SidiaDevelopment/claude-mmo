//! The compiled form, and which entries begin when.

use std::collections::{BTreeMap, HashMap};

use ids::{ItemId, MonsterId, SpotId, StoryId};

use crate::file::{During, SetOp};
use crate::values::{Num, Rule, Sight, When, WhyNot};
use crate::{Dice, NodeId, Outcome, Run, Speaker, Text, Value, VarId, View, Who};

/// Where an output leads: a place in [`Story::nodes`].
pub(crate) type Next = Option<u16>;

/// A story that has passed the checks, with ids in place of keys.
#[derive(Debug, Clone)]
pub struct Story {
    pub id: StoryId,
    /// For logs.
    pub key: String,
    pub name: String,
    pub quest: Option<QuestInfo>,
    /// Ascending by id.
    pub(crate) nodes: Vec<Node>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestInfo {
    pub summary: Text,
    pub repeatable: bool,
    /// The storyline that it belongs to. "" is none.
    pub line: String,
    /// Its place in that line.
    pub order: u32,
    /// Quests that must be done before this one can begin.
    pub requires: Vec<StoryId>,
    /// The level it is meant for, only to be shown. 0: not said.
    pub level: u32,
}

#[derive(Debug, Clone)]
pub(crate) struct Node {
    pub id: NodeId,
    pub step: Step,
}

#[derive(Debug, Clone)]
pub(crate) enum Step {
    Talk {
        /// None only while a story with a wrong key is checked.
        who: Option<Who>,
        topic: Text,
        during: During,
        when: When,
        next: Next,
    },
    OnKill {
        monster: MonsterId,
        during: During,
        when: When,
        next: Next,
    },
    OnPickup {
        item: ItemId,
        during: During,
        when: When,
        next: Next,
    },
    Say {
        /// None: the one spoken to.
        speaker: Option<Speaker>,
        text: Text,
        next: Next,
    },
    Choice(Vec<Answer>),
    Branch {
        when: When,
        yes: Next,
        no: Next,
    },
    Random(Vec<(u16, Next)>),
    Set {
        var: VarId,
        op: SetOp,
        value: Num,
        next: Next,
    },
    Exchange {
        exchange: Deal,
        ok: Next,
        failed: Next,
    },
    Shop,
    Start(Next),
    Stage {
        stage: Stage,
        done: Next,
    },
    Finish(Outcome),
    Notify {
        text: Text,
        next: Next,
    },
    /// A value box, not part of any run.
    Value(Rule),
}

#[derive(Debug, Clone)]
pub(crate) struct Answer {
    pub text: Text,
    pub when: When,
    pub to: Next,
}

/// An exchange whose amounts are not worked out yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Deal {
    pub take: Vec<(ItemId, Num)>,
    pub take_gold: Num,
    pub give: Vec<(ItemId, Num)>,
    pub give_gold: Num,
    pub give_xp: Num,
}

/// What a character gives and gets, all or nothing.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Exchange {
    pub take: Vec<(ItemId, u16)>,
    pub take_gold: u32,
    pub give: Vec<(ItemId, u16)>,
    pub give_gold: u32,
    pub give_xp: u32,
}

/// What the quest log shows while a quest is in a stage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stage {
    pub text: Text,
    pub objectives: Vec<Objective>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Objective {
    pub target: Target,
    pub count: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Target {
    Kill(MonsterId),
    /// Counts what the character carries now, not what was ever picked up.
    Collect(ItemId),
    Talk(Who),
    Reach(SpotId),
}

impl Step {
    /// Has no input.
    pub fn is_entry(&self) -> bool {
        matches!(
            self,
            Self::Talk { .. } | Self::OnKill { .. } | Self::OnPickup { .. }
        )
    }

    /// Where a run goes on from here, the `done` of a stage included.
    pub fn outputs(&self) -> Vec<u16> {
        let outputs = match self {
            Self::Talk { next, .. }
            | Self::OnKill { next, .. }
            | Self::OnPickup { next, .. }
            | Self::Say { next, .. }
            | Self::Set { next, .. }
            | Self::Start(next)
            | Self::Stage { done: next, .. }
            | Self::Notify { next, .. } => vec![*next],
            Self::Choice(answers) => answers.iter().map(|a| a.to).collect(),
            Self::Branch { yes, no, .. } => vec![*yes, *no],
            Self::Random(outs) => outs.iter().map(|(_, to)| *to).collect(),
            Self::Exchange { ok, failed, .. } => vec![*ok, *failed],
            Self::Shop | Self::Finish(_) | Self::Value(_) => Vec::new(),
        };
        outputs.into_iter().flatten().collect()
    }
}

impl Story {
    pub(crate) fn node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(usize::from(self.place(id)?))
    }

    pub(crate) fn place(&self, id: NodeId) -> Option<u16> {
        let place = self.nodes.binary_search_by_key(&id, |n| n.id).ok()?;
        u16::try_from(place).ok()
    }

    /// None if there is no such node, or it is no stage. The database can hold
    /// such an id after a story was changed.
    pub fn stage(&self, id: NodeId) -> Option<&Stage> {
        match &self.node(id)?.step {
            Step::Stage { stage, .. } => Some(stage),
            _ => None,
        }
    }

    /// Ascending by id.
    pub fn stages(&self) -> impl Iterator<Item = (NodeId, &Stage)> {
        self.nodes.iter().filter_map(|node| match &node.step {
            Step::Stage { stage, .. } => Some((node.id, stage)),
            _ => None,
        })
    }

    /// What every value box gives now, also those that nothing would ask: for
    /// the editor. `run`: the one that is going on, for what it has rolled
    /// already. Everything else is rolled once, for all that ask it.
    pub fn values(
        &self,
        view: &dyn View,
        run: Option<&Run>,
        dice: &mut Dice,
    ) -> BTreeMap<NodeId, Value> {
        let mut sight = Sight::new(view, self);
        if let Some(run) = run.filter(|run| run.story == self.id) {
            sight.rolls.clone_from(&run.rolls);
        }
        sight.values(dice)
    }

    /// Why an entry is not offered now. None: it is, or it is no entry.
    pub fn why_not(&self, entry: NodeId, view: &dyn View, dice: &mut Dice) -> Option<WhyNot> {
        let (Step::Talk { during, when, .. }
        | Step::OnKill { during, when, .. }
        | Step::OnPickup { during, when, .. }) = &self.node(entry)?.step
        else {
            return None;
        };
        let mut sight = Sight::new(view, self);
        let why = sight.not_during(*during);
        why.or_else(|| (!sight.holds(*when, dice)).then_some(WhyNot::Condition))
    }

    pub fn node_ids(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.nodes.iter().map(|n| n.id)
    }
}

/// A node where a run can begin: an entry, or a stage whose objectives are met.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Entry {
    pub story: StoryId,
    pub node: NodeId,
}

/// What happens when a character speaks to somebody.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Talk {
    /// They have nothing to say.
    Nothing,
    /// This begins at once.
    Begin(Entry),
    /// The player first chooses one of these. At least two.
    Choose(Vec<Topic>),
}

/// How the player chooses the entry without a topic, next to others with one.
pub const OTHER_TOPIC: &str = "Something else.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Topic {
    pub entry: Entry,
    /// Filled in, ready to be shown.
    pub text: String,
}

/// All stories, found by id, by key and by what makes them begin.
#[derive(Debug, Clone, Default)]
pub struct Stories {
    /// Ascending by id.
    stories: Vec<Story>,
    index: HashMap<StoryId, usize>,
    // The lists are in the order of story and node id.
    talk: HashMap<Who, Vec<Entry>>,
    kill: HashMap<MonsterId, Vec<Entry>>,
    pickup: HashMap<ItemId, Vec<Entry>>,
    /// Stages with an objective for this target, each once.
    objectives: HashMap<Target, Vec<Entry>>,
}

impl FromIterator<Story> for Stories {
    /// Of stories with the same id the first one stays; the loader refuses
    /// such data before it gets here.
    fn from_iter<I: IntoIterator<Item = Story>>(stories: I) -> Self {
        let mut stories: Vec<Story> = stories.into_iter().collect();
        stories.sort_by_key(|s| s.id);
        stories.dedup_by_key(|s| s.id);
        let mut all = Self::default();
        for (place, story) in stories.iter().enumerate() {
            all.index.insert(story.id, place);
            for node in &story.nodes {
                let entry = Entry {
                    story: story.id,
                    node: node.id,
                };
                match &node.step {
                    Step::Talk { who: Some(who), .. } => {
                        all.talk.entry(*who).or_default().push(entry);
                    }
                    Step::OnKill { monster, .. } => {
                        all.kill.entry(*monster).or_default().push(entry);
                    }
                    Step::OnPickup { item, .. } => {
                        all.pickup.entry(*item).or_default().push(entry);
                    }
                    Step::Stage { stage, .. } => {
                        for objective in &stage.objectives {
                            let stages = all.objectives.entry(objective.target).or_default();
                            if stages.last() != Some(&entry) {
                                stages.push(entry);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        all.stories = stories;
        all
    }
}

impl Stories {
    pub fn get(&self, id: StoryId) -> Option<&Story> {
        self.stories.get(*self.index.get(&id)?)
    }

    /// For what people write. Looks at every story.
    pub fn by_key(&self, key: &str) -> Option<&Story> {
        self.stories.iter().find(|s| s.key == key)
    }

    /// Ascending by id.
    pub fn iter(&self) -> std::slice::Iter<'_, Story> {
        self.stories.iter()
    }

    pub fn len(&self) -> usize {
        self.stories.len()
    }

    pub fn is_empty(&self) -> bool {
        self.stories.is_empty()
    }

    /// Whether any story has something to do with talking to them, now or at
    /// another time.
    pub fn can_talk(&self, who: Who) -> bool {
        self.talk.contains_key(&who)
    }

    /// Which `talk` entries apply when the character speaks to somebody.
    /// Of those without a topic only the one with the lowest story and node id
    /// counts. A single entry begins at once; among several the player
    /// chooses, and the one without a topic is [`OTHER_TOPIC`].
    pub fn talk(&self, who: Who, view: &dyn View, dice: &mut Dice) -> Talk {
        let (mut topics, mut default) = (Vec::new(), None);
        for &entry in self.talk.get(&who).into_iter().flatten() {
            let Some((
                story,
                Step::Talk {
                    topic,
                    during,
                    when,
                    ..
                },
            )) = self.step(entry)
            else {
                continue;
            };
            let mut sight = Sight::new(view, story);
            if (topic.is_empty() && default.is_some())
                || !sight.is_during(*during)
                || !sight.holds(*when, dice)
            {
                continue;
            }
            if topic.is_empty() {
                default = Some(entry);
            } else {
                let text = sight.fill(topic, dice);
                topics.push(Topic { entry, text });
            }
        }
        if let Some(entry) = default {
            let text = OTHER_TOPIC.to_owned();
            topics.push(Topic { entry, text });
        }
        match topics.as_slice() {
            [] => Talk::Nothing,
            [topic] => Talk::Begin(topic.entry),
            _ => Talk::Choose(topics),
        }
    }

    /// The `on_kill` entries that begin, one run each, when the character (or
    /// the party) killed one of these.
    pub fn on_kill(&self, monster: MonsterId, view: &dyn View, dice: &mut Dice) -> Vec<Entry> {
        self.beginning(self.kill.get(&monster), view, dice)
    }

    /// The `on_pickup` entries that begin when the character received such an
    /// item. Not to be asked for what an exchange of a story gave: a story
    /// that gives what it reacts to would never end.
    pub fn on_pickup(&self, item: ItemId, view: &dyn View, dice: &mut Dice) -> Vec<Entry> {
        self.beginning(self.pickup.get(&item), view, dice)
    }

    fn beginning(
        &self,
        entries: Option<&Vec<Entry>>,
        view: &dyn View,
        dice: &mut Dice,
    ) -> Vec<Entry> {
        let entries = entries.into_iter().flatten().copied();
        let beginning = entries.filter(|entry| {
            let Some((
                story,
                Step::OnKill { during, when, .. } | Step::OnPickup { during, when, .. },
            )) = self.step(*entry)
            else {
                return false;
            };
            let mut sight = Sight::new(view, story);
            sight.is_during(*during) && sight.holds(*when, dice)
        });
        beginning.collect()
    }

    /// Whether a run without a conversation may still begin where it was to
    /// begin: a run in between can have moved the quest on. For a stage: it is
    /// still the one, and ready. For an entry: it still belongs to this part
    /// of the quest; its condition has been asked and is not asked again.
    pub fn is_due(&self, entry: Entry, view: &dyn View) -> bool {
        let Some((story, step)) = self.step(entry) else {
            return false;
        };
        let during = match step {
            Step::Stage { .. } => During::Stage {
                stage: entry.node,
                ready: true,
            },
            Step::OnKill { during, .. } | Step::OnPickup { during, .. } => *during,
            _ => return false,
        };
        Sight::new(view, story).is_during(during)
    }

    /// The stages with an objective for this.
    pub(crate) fn stages_for(&self, target: Target) -> &[Entry] {
        self.objectives.get(&target).map_or(&[], Vec::as_slice)
    }

    fn step(&self, entry: Entry) -> Option<(&Story, &Step)> {
        let story = self.get(entry.story)?;
        Some((story, &story.node(entry.node)?.step))
    }
}
