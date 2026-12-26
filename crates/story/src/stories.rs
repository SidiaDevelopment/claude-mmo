//! The compiled form, and which entries begin when.

use std::collections::{BTreeMap, HashMap};

use ids::{AreaId, ItemId, MonsterId, ObjectId, PersonId, StoryId};
use serde::{Deserialize, Serialize};

use crate::file::{During, SetOp};
use crate::marks::Aim;
use crate::values::{Num, Rule, Sight, When, WhyNot};
use crate::{
    Dice, Inside, NodeId, Outcome, Place, QuestStatus, Run, Speaker, Text, Value, VarId, View, Who,
    FIRST_ONCE_VAR,
};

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
    /// Of all nodes that come from pieces.
    pub(crate) inside: BTreeMap<NodeId, Inside>,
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
    /// Whoever begins it asks the party along, see [`crate::Effect::Share`].
    pub share: bool,
}

/// What entries wait for, but for a conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Trigger {
    Kill(MonsterId),
    Pickup(ItemId),
    Enter(AreaId),
    Use(ObjectId),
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
    On {
        trigger: Trigger,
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
    ChangeRegard {
        /// None only while a story with a mistake is checked.
        who: Option<Who>,
        by: Num,
        next: Next,
    },
    Wait {
        seconds: Num,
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
        timeout: Next,
        lost: Next,
    },
    /// Does nothing: the way into a piece, or out of it.
    Pass(Next),
    /// Where a piece begins that is checked by itself.
    In(Next),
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
    pub once: bool,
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
    /// So many seconds after it was entered it is over.
    pub time_limit: Option<u32>,
    /// What to say if the one to be escorted is with somebody else.
    pub busy: Text,
}

impl Stage {
    /// Its place, who, and where to. A stage has one at most.
    pub(crate) fn escort(&self) -> Option<(usize, PersonId, Place)> {
        let mut objectives = self.objectives.iter().enumerate();
        objectives.find_map(|(i, objective)| match objective.target {
            Target::Escort { who, to } => Some((i, who, to)),
            _ => None,
        })
    }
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
    Reach(Place),
    Use(ObjectId),
    /// Bring somebody there: met when both are.
    Escort {
        who: PersonId,
        to: Place,
    },
}

impl Step {
    /// Has no input.
    pub fn is_entry(&self) -> bool {
        matches!(self, Self::Talk { .. } | Self::On { .. } | Self::In(_))
    }

    /// Where a run goes on from here, all that can follow a stage included.
    pub fn outputs(&self) -> Vec<u16> {
        let outputs = match self {
            Self::Talk { next, .. }
            | Self::On { next, .. }
            | Self::Say { next, .. }
            | Self::Set { next, .. }
            | Self::ChangeRegard { next, .. }
            | Self::Wait { next, .. }
            | Self::Start(next)
            | Self::Pass(next)
            | Self::In(next)
            | Self::Notify { next, .. } => vec![*next],
            Self::Stage {
                done,
                timeout,
                lost,
                ..
            } => vec![*done, *timeout, *lost],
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
        let (Step::Talk { during, when, .. } | Step::On { during, when, .. }) =
            &self.node(entry)?.step
        else {
            return None;
        };
        let mut sight = Sight::new(view, self);
        let why = sight.not_during(*during);
        why.or_else(|| (!sight.holds(*when, dice)).then_some(WhyNot::Condition))
    }

    /// Where a node comes from that is not in the file of the story: from
    /// which piece. None: it is in the file.
    pub fn inside(&self, node: NodeId) -> Option<&Inside> {
        self.inside.get(&node)
    }

    /// The numbers that the text of a stage shows, in the order of
    /// [`Text::shows`]: what the server sends along with the quest, for
    /// [`Text::fill_in`]. None if there is no such stage.
    pub fn stage_values(
        &self,
        stage: NodeId,
        view: &dyn View,
        dice: &mut Dice,
    ) -> Option<Vec<i64>> {
        let text = &self.stage(stage)?.text;
        Some(Sight::new(view, self).numbers(text, dice))
    }

    /// What to tell a player who enters this stage while the one to be
    /// escorted is with somebody else.
    pub fn busy_text(&self, stage: NodeId, view: &dyn View, dice: &mut Dice) -> Option<String> {
        let text = &self.stage(stage)?.busy;
        Some(Sight::new(view, self).fill(text, dice))
    }

    pub fn node_ids(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.nodes.iter().map(|n| n.id)
    }
}

/// A node where a run can begin: an entry, a stage that something has
/// happened to, or the `start` of a quest that somebody joins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Entry {
    pub story: StoryId,
    pub node: NodeId,
    pub by: By,
}

/// Why a run begins at an [`Entry`].
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum By {
    /// What the entry waits for has happened. Of a stage: all its objectives
    /// are met, it goes on with `done`.
    #[default]
    Itself,
    /// The time of the stage is over.
    Timeout,
    /// The one who is escorted in the stage was lost.
    Lost,
    /// Of a `start`: the character said yes to a quest that somebody in the
    /// party has begun.
    Joined,
}

impl Entry {
    pub fn new(story: StoryId, node: NodeId) -> Self {
        let by = By::Itself;
        Self { story, node, by }
    }

    pub fn by(self, by: By) -> Self {
        Self { by, ..self }
    }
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
    talk: HashMap<Who, Vec<(Entry, Aim)>>,
    on: HashMap<Trigger, Vec<Entry>>,
    /// Who is escorted in any stage, and what the objectives are.
    escorted: HashMap<PersonId, Vec<Target>>,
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
                let entry = Entry::new(story.id, node.id);
                match &node.step {
                    Step::Talk { who: Some(who), .. } => {
                        let aim = Aim::of(story, node);
                        all.talk.entry(*who).or_default().push((entry, aim));
                    }
                    Step::On { trigger, .. } => {
                        all.on.entry(*trigger).or_default().push(entry);
                    }
                    Step::Stage { stage, .. } => {
                        if let Some((_, who, to)) = stage.escort() {
                            let targets = all.escorted.entry(who).or_default();
                            targets.push(Target::Escort { who, to });
                        }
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
        self.talk.contains_key(&who) || !self.escorts_of(who).is_empty()
    }

    pub(crate) fn escorts_of(&self, who: Who) -> &[Target] {
        match who {
            Who::Person(id) => self.escorted.get(&id).map_or(&[], Vec::as_slice),
            Who::Npc(_) => &[],
        }
    }

    /// Which `talk` entries apply when the character speaks to somebody.
    /// Of those without a topic only the one with the lowest story and node id
    /// counts. A single entry begins at once; among several the player
    /// chooses, and the one without a topic is [`OTHER_TOPIC`].
    pub fn talk(&self, who: Who, view: &dyn View, dice: &mut Dice) -> Talk {
        let (mut topics, mut default) = (Vec::new(), None);
        self.offered(who, view, dice, &mut |entry, _, topic, sight, dice| {
            if topic.is_empty() {
                default = Some(entry);
            } else {
                let text = sight.fill(topic, dice);
                topics.push(Topic { entry, text });
            }
        });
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

    /// Every `talk` entry that applies, in order, with its topic.
    pub(crate) fn offered(
        &self,
        who: Who,
        view: &dyn View,
        dice: &mut Dice,
        found: &mut dyn FnMut(Entry, Aim, &Text, &mut Sight, &mut Dice),
    ) {
        let mut has_default = false;
        for &(entry, aim) in self.talk.get(&who).into_iter().flatten() {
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
            if (topic.is_empty() && has_default)
                || !sight.is_during(*during)
                || !sight.holds(*when, dice)
            {
                continue;
            }
            has_default |= topic.is_empty();
            found(entry, aim, topic, &mut sight, dice);
        }
    }

    /// The `on_kill` entries that begin, one run each, when the character (or
    /// the party) killed one of these.
    pub fn on_kill(&self, monster: MonsterId, view: &dyn View, dice: &mut Dice) -> Vec<Entry> {
        self.beginning(Trigger::Kill(monster), view, dice)
    }

    /// The `on_pickup` entries that begin when the character received such an
    /// item. Not to be asked for what an exchange of a story gave: a story
    /// that gives what it reacts to would never end.
    pub fn on_pickup(&self, item: ItemId, view: &dyn View, dice: &mut Dice) -> Vec<Entry> {
        self.beginning(Trigger::Pickup(item), view, dice)
    }

    /// The `on_enter` entries that begin when the character came into an area:
    /// not while it stays there.
    pub fn on_enter(&self, area: AreaId, view: &dyn View, dice: &mut Dice) -> Vec<Entry> {
        self.beginning(Trigger::Enter(area), view, dice)
    }

    /// The `on_use` entries that begin when the character used an object.
    pub fn on_use(&self, object: ObjectId, view: &dyn View, dice: &mut Dice) -> Vec<Entry> {
        self.beginning(Trigger::Use(object), view, dice)
    }

    /// Whether anything would come of using this object now: an entry begins,
    /// or an objective counts it. For the hint at the object.
    pub fn is_useful(&self, object: ObjectId, view: &dyn View, dice: &mut Dice) -> bool {
        self.is_wanted(Target::Use(object), view) || !self.on_use(object, view, dice).is_empty()
    }

    /// Whether a stage that a quest is in still counts this.
    pub(crate) fn is_wanted(&self, target: Target, view: &dyn View) -> bool {
        self.stages_for(target).iter().any(|entry| {
            let quest = view.quest(entry.story);
            let stage = self.get(entry.story).and_then(|s| s.stage(entry.node));
            is_in(quest, entry.node)
                && stage.is_some_and(|stage| {
                    let mut objectives = stage.objectives.iter().enumerate();
                    objectives.any(|(i, o)| {
                        o.target == target && view.objective(entry.story, i) < o.count.into()
                    })
                })
        })
    }

    fn beginning(&self, trigger: Trigger, view: &dyn View, dice: &mut Dice) -> Vec<Entry> {
        let entries = self.on.get(&trigger).into_iter().flatten().copied();
        let beginning = entries.filter(|entry| {
            let Some((story, Step::On { during, when, .. })) = self.step(*entry) else {
                return false;
            };
            let mut sight = Sight::new(view, story);
            sight.is_during(*during) && sight.holds(*when, dice)
        });
        beginning.collect()
    }

    /// Whether a run without a conversation may still begin where it was to
    /// begin: a run in between can have moved the quest on. For a stage: it is
    /// still the one, and what the run is about still holds. For an entry: it
    /// still belongs to this part of the quest; its condition has been asked
    /// and is not asked again. For a `start`: the quest can begin, which is
    /// also the question whom of the party to ask.
    pub fn is_due(&self, entry: Entry, view: &dyn View) -> bool {
        let Some((story, step)) = self.step(entry) else {
            return false;
        };
        let quest = view.quest(entry.story);
        let during = match (step, entry.by) {
            (Step::Stage { .. }, By::Itself) => During::Stage {
                stage: entry.node,
                ready: true,
            },
            // Entered again since then, it has a new time.
            (Step::Stage { .. }, By::Timeout) => {
                return is_in(quest, entry.node) && !quest.timed;
            }
            (Step::Stage { stage, .. }, By::Lost) => {
                let open = |(i, ..): (usize, PersonId, Place)| view.objective(entry.story, i) == 0;
                return is_in(quest, entry.node) && stage.escort().is_some_and(open);
            }
            (Step::On { during, .. }, By::Itself) => *during,
            (Step::Start(_), By::Joined) if story.quest.as_ref().is_some_and(|q| q.share) => {
                During::Before
            }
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

/// Whether a quest is in this stage.
fn is_in(quest: QuestStatus, stage: NodeId) -> bool {
    quest.phase == crate::Phase::Active && quest.stage == Some(stage)
}

/// The variable with the answers of a choice that were chosen already.
pub(crate) fn once_var(choice: NodeId) -> VarId {
    VarId(FIRST_ONCE_VAR.0.saturating_add(choice.0))
}

/// The bit of an answer in it.
pub(crate) fn once_bit(answer: usize) -> i32 {
    u32::try_from(answer)
        .ok()
        .and_then(|answer| 1i32.checked_shl(answer))
        .unwrap_or(0)
}
