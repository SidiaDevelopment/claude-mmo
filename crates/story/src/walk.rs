//! Plays a story in every way that a pretended character can, and says where
//! it goes wrong.
//!
//! Every state that the character can be in is visited once, the nearest
//! first, so each way that is reported is among the shortest. What an action
//! depends on besides the state (the hour, the dice, a full bag, ...) is tried
//! in all ways that make a difference to the story, and only if it was asked
//! for.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use ids::{AreaId, Id, ItemId, MonsterId, ObjectId, PersonId, SpotId, StoryId};

use crate::file::Op;
use crate::sandbox::Asked;
use crate::stories::{Step, Trigger};
use crate::values::{Num, Rule};
use crate::{
    By, Effect, Entry, Fault, Happened, Inside, Names, NodeId, Phase, Place, Quest, QuestBook,
    Sandbox, Stories, Story, Talked, Target, Titles, VarId, Waits, Weather, Who, FIRST_ONCE_VAR,
    MAX_REGARD,
};

/// What there is in the world without any story.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct World {
    /// Items that monsters drop or shops sell.
    pub items: HashSet<ItemId>,
    /// Monsters that can be met.
    pub monsters: HashSet<MonsterId>,
}

/// Where [`walk`] gives up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    /// Different states of the character.
    pub states: usize,
    /// Actions tried, in all states together.
    pub tries: usize,
}

impl Default for Bounds {
    /// A second or two at most.
    fn default() -> Self {
        Self {
            states: 10_000,
            tries: 300_000,
        }
    }
}

/// Something the character does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    /// Speaks to somebody, and if there are several topics, about that of this
    /// entry.
    Talk {
        who: Who,
        about: Option<Entry>,
    },
    Continue,
    /// The answer, by its place in the box.
    Choose(u8),
    /// Walks away from a conversation.
    Leave,
    Kill(MonsterId),
    PickUp {
        item: ItemId,
        count: u32,
    },
    /// Loses or sells all of an item.
    Drop(ItemId),
    Reach(SpotId),
    Enter(AreaId),
    Use(ObjectId),
    /// Is where the one who follows was to be brought.
    Arrive(PersonId),
    /// Loses the one who follows.
    Lose(PersonId),
    /// Lets so many seconds pass.
    Pass(u64),
    /// Leaves the game and comes back.
    LogOut,
    /// Says yes to a quest that somebody in the party has begun.
    Join(Entry),
}

/// How things are during a step, as far as it matters: None and what is not in
/// the lists make no difference and stay as they were.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Setting {
    pub hour: Option<u8>,
    pub weather: Option<Weather>,
    pub level: Option<u32>,
    pub gold: Option<u64>,
    pub bag_full: Option<bool>,
    /// Whoever is to be escorted is with somebody else.
    pub busy: Option<bool>,
    pub regards: Vec<(Who, i32)>,
    /// How far other quests are.
    pub quests: Vec<(StoryId, Phase, Option<NodeId>)>,
    /// What each of the dice shows, in the order in which they are thrown.
    pub dice: Vec<u32>,
}

/// See [`Sandbox::step`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WayStep {
    pub setting: Setting,
    pub act: Act,
}

/// From [`Walked::start`] on.
pub type Way = Vec<WayStep>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub found: Found,
    /// The box in the file of the story that it is about.
    pub node: Option<NodeId>,
    /// Where exactly, if that box is a `piece`.
    pub inside: Option<Inside>,
    /// The steps that lead there, for [`Sandbox::step`]. None: no way does.
    pub way: Option<Way>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Found {
    /// The quest cannot end any more, whatever the player does. The node is
    /// the stage that it stays in, if it is in one.
    Stuck,
    /// No run ever comes to this box.
    NeverReached,
    /// This `exchange` gives something, but never succeeds.
    NobodyGets,
    /// This box asks for an item that no story gives, no monster drops and no
    /// shop sells.
    NoSource(ItemId),
    /// A run ended with a mistake.
    Broken(Fault),
}

/// What [`walk`] found.
#[derive(Debug, Clone)]
pub struct Walked {
    pub findings: Vec<Finding>,
    /// The character before the first step: every quest that this one requires
    /// is done.
    pub start: Sandbox,
    /// The shortest way to where the quest is done.
    pub done: Option<Way>,
    pub states: usize,
    pub tries: usize,
    /// It gave up at one of the [`Bounds`]. What was found is true, but there
    /// can be more; what is never reached is not reported then.
    pub stopped: bool,
}

/// So many settings of one action in one state are tried.
const MAX_SETTINGS: usize = 3_000;

impl Sandbox {
    /// Does one step of a [`Way`].
    pub fn step(&mut self, stories: &Stories, step: &WayStep) -> Talked {
        let setting = &step.setting;
        self.hour = setting.hour.unwrap_or(self.hour);
        self.weather = setting.weather.unwrap_or(self.weather);
        self.level = setting.level.unwrap_or(self.level);
        self.gold = setting.gold.unwrap_or(self.gold);
        self.bag_full = setting.bag_full.unwrap_or(false);
        self.busy = setting.busy.unwrap_or(false);
        self.regards.extend(setting.regards.iter().copied());
        for (story, phase, stage) in &setting.quests {
            self.quests = with_quest(&self.quests, *story, *phase, *stage);
        }
        self.dice = setting.dice.iter().copied().collect();
        self.shared.clear();
        let talked = self.act(stories, &step.act);
        self.dice.clear();
        talked
    }

    fn act(&mut self, stories: &Stories, act: &Act) -> Talked {
        match act {
            Act::Talk { who, about } => {
                let mut talked = self.talk(stories, *who);
                let is_there = |entry: &Entry| talked.topics.iter().any(|t| t.entry == *entry);
                if let Some(entry) = about.filter(is_there) {
                    let begun = self.begin(stories, entry, *who);
                    talked.topics.clear();
                    talked.turns.extend(begun.turns);
                    talked.busy.extend(begun.busy);
                    talked.traded.extend(begun.traded);
                }
                talked
            }
            Act::Continue => self
                .answer(stories, Happened::Continued)
                .unwrap_or_default(),
            Act::Choose(answer) => {
                let chosen = self.answer(stories, Happened::Chosen(*answer));
                chosen.unwrap_or_default()
            }
            Act::Leave => {
                self.leave();
                Talked::default()
            }
            Act::Kill(monster) => self.kill(stories, *monster),
            Act::PickUp { item, count } => self.pick_up(stories, *item, *count),
            Act::Drop(item) => self.drop_items(stories, *item, u32::MAX),
            Act::Reach(spot) => self.reach(stories, *spot),
            Act::Enter(area) => self.enter(stories, *area),
            Act::Use(object) => self.use_object(stories, *object),
            Act::Arrive(who) => self.arrive(stories, *who),
            Act::Lose(who) => self.lose(stories, *who),
            Act::Pass(seconds) => self.pass_time(stories, *seconds),
            Act::LogOut => self.log_out(stories),
            Act::Join(entry) => self.join(stories, *entry).unwrap_or_default(),
        }
    }
}

fn with_quest(book: &QuestBook, story: StoryId, phase: Phase, stage: Option<NodeId>) -> QuestBook {
    let others = book.iter().filter(|(id, _)| *id != story);
    let others = others.map(|(id, quest)| (id, quest.clone()));
    let quest = Quest {
        phase,
        stage,
        ..Quest::default()
    };
    others.chain([(story, quest)]).collect()
}

/// Plays a story in every way. For one that is no quest it only says what is
/// never reached.
///
/// None if there is no such story. Always gives the same for the same stories.
pub fn walk(stories: &Stories, world: &World, story: StoryId, bounds: Bounds) -> Option<Walked> {
    let story = stories.get(story)?;
    let required = story.quest.iter().flat_map(|quest| &quest.requires);
    let done: Vec<StoryId> = required.copied().collect();
    let explorer = Explorer::new(stories, world, story, bounds, &done, true);
    let mut walked = explorer.walked(false);
    let is_never = |finding: &Finding| finding.found == Found::NeverReached;
    if !done.is_empty() && walked.findings.iter().any(is_never) {
        // There can be something to hear before this quest can begin.
        let mut early = Explorer::new(stories, world, story, bounds, &[], true);
        early.play(false);
        walked.states += early.states.len();
        walked.tries += early.tries;
        walked.stopped |= early.stopped;
        let is_reached = |node: &NodeId| early.visited.contains_key(node);
        let is_left = |f: &Finding| !is_never(f) || !f.node.as_ref().is_some_and(is_reached);
        walked
            .findings
            .retain(|f| is_left(f) && !(is_never(f) && early.stopped));
    }
    Some(walked)
}

/// Everything about a story that says what to try.
struct Interest {
    people: Vec<Who>,
    monsters: Vec<MonsterId>,
    /// With the most that anything asks for.
    items: BTreeMap<ItemId, u32>,
    places: Vec<Place>,
    objects: Vec<ObjectId>,
    joins: Vec<Entry>,
    /// Variables that something depends on, with the highest number that they
    /// are compared with.
    vars: BTreeMap<VarId, i64>,
    hours: Vec<u8>,
    weathers: Vec<Weather>,
    levels: Vec<u32>,
    golds: Vec<u64>,
    regards: BTreeMap<Who, Vec<i32>>,
    quests: BTreeMap<StoryId, Vec<(Phase, Option<NodeId>)>>,
    /// Where the ways of the `random` boxes begin, by the sum of the weights.
    ways: BTreeMap<u32, BTreeSet<u32>>,
    /// The same for `chance`: below which number it is a yes.
    chances: BTreeSet<u32>,
}

/// The boxes behind a number, and all numbers written among them.
#[derive(Default)]
struct Behind {
    seen: BTreeSet<u16>,
    written: Vec<i64>,
    is_math: bool,
}

impl Behind {
    fn look(&mut self, story: &Story, num: Num) {
        let place = match num {
            Num::Written(number) => return self.written.push(number),
            Num::Box(place) => place,
        };
        if !self.seen.insert(place) {
            return;
        }
        match story.nodes.get(usize::from(place)).map(|node| &node.step) {
            Some(Step::Value(Rule::Math(a, _, b) | Rule::Roll(a, b))) => {
                self.is_math = true;
                self.look(story, *a);
                self.look(story, *b);
            }
            Some(Step::Value(Rule::Gives(crate::Value::Number(number)))) => {
                self.written.push(*number);
            }
            _ => {}
        }
    }

    fn rules<'a>(&'a self, story: &'a Story) -> impl Iterator<Item = &'a Rule> {
        let nodes = self
            .seen
            .iter()
            .filter_map(|p| story.nodes.get(usize::from(*p)));
        nodes.filter_map(|node| match &node.step {
            Step::Value(rule) => Some(rule),
            _ => None,
        })
    }
}

/// On both sides of what a comparison asks for.
fn edges(op: Op, number: i64) -> [i64; 2] {
    match op {
        Op::AtLeast | Op::Below => [number.saturating_sub(1), number],
        Op::AtMost | Op::Above | Op::Equal | Op::NotEqual => [number, number.saturating_add(1)],
    }
}

fn add_all<T: Ord + Copy, U: TryFrom<i64> + Ord + Copy>(
    to: &mut Vec<U>,
    numbers: impl IntoIterator<Item = T>,
    fits: impl Fn(U) -> bool,
) where
    i64: From<T>,
{
    for number in numbers {
        if let Ok(number) = U::try_from(i64::from(number)) {
            if fits(number) && !to.contains(&number) {
                to.push(number);
            }
        }
    }
}

impl Interest {
    fn of(story: &Story) -> Self {
        let mut all = Self {
            people: Vec::new(),
            monsters: Vec::new(),
            items: BTreeMap::new(),
            places: Vec::new(),
            objects: Vec::new(),
            joins: Vec::new(),
            vars: BTreeMap::new(),
            hours: vec![12],
            weathers: vec![Weather::Clear],
            levels: Vec::new(),
            golds: vec![RICH],
            regards: BTreeMap::new(),
            quests: BTreeMap::new(),
            ways: BTreeMap::new(),
            chances: BTreeSet::new(),
        };
        let is_shared = story.quest.as_ref().is_some_and(|quest| quest.share);
        for node in &story.nodes {
            match &node.step {
                Step::Talk { who: Some(who), .. } => push(&mut all.people, *who),
                Step::On { trigger, .. } => match trigger {
                    Trigger::Kill(monster) => push(&mut all.monsters, *monster),
                    Trigger::Pickup(item) => all.needs(*item, 1),
                    Trigger::Enter(area) => push(&mut all.places, Place::Area(*area)),
                    Trigger::Use(object) => push(&mut all.objects, *object),
                },
                Step::Stage { stage, .. } => {
                    for objective in &stage.objectives {
                        match objective.target {
                            Target::Kill(monster) => push(&mut all.monsters, monster),
                            Target::Collect(item) => all.needs(item, objective.count.into()),
                            Target::Talk(who) => push(&mut all.people, who),
                            Target::Reach(place) => push(&mut all.places, place),
                            Target::Use(object) => push(&mut all.objects, object),
                            Target::Escort { who, .. } => {
                                push(&mut all.people, Who::Person(who));
                            }
                        }
                    }
                }
                Step::Exchange { exchange, .. } => {
                    for (item, count) in &exchange.take {
                        let most = all.most(story, *count);
                        all.needs(*item, u32::try_from(most).unwrap_or(1).max(1));
                    }
                    let gold = all.most(story, exchange.take_gold);
                    add_all(&mut all.golds, [gold.saturating_sub(1)], |_| gold > 0);
                }
                Step::Random(outs) => {
                    let mut starts = BTreeSet::new();
                    let mut sum = 0u32;
                    for (weight, _) in outs {
                        starts.insert(sum);
                        sum = sum.saturating_add((*weight).into());
                    }
                    all.ways.entry(sum).or_default().extend(starts);
                }
                Step::Start(_) if is_shared => {
                    all.joins.push(Entry::new(story.id, node.id).by(By::Joined));
                }
                Step::Value(rule) => all.asks(story, rule),
                _ => {}
            }
        }
        // First the best and the worst: what most stories ask for.
        all.levels.push(100);
        all.golds.push(0);
        all
    }

    fn needs(&mut self, item: ItemId, count: u32) {
        let most = self.items.entry(item).or_default();
        *most = (*most).max(count.min(MOST_ITEMS));
    }

    /// The highest number that an amount can probably be, and what it is made
    /// of matters.
    fn most(&mut self, story: &Story, num: Num) -> i64 {
        let mut behind = Behind::default();
        behind.look(story, num);
        let most = behind.written.iter().copied().max().unwrap_or(1);
        for rule in behind.rules(story) {
            if let Rule::Var(var) = rule {
                let known = self.vars.entry(*var).or_default();
                *known = (*known).max(most);
            }
        }
        most
    }

    fn asks(&mut self, story: &Story, rule: &Rule) {
        match rule {
            Rule::Weather(weather) => push(&mut self.weathers, *weather),
            Rule::Chance(percent) => {
                let mut behind = Behind::default();
                behind.look(story, *percent);
                let sides = behind.written.iter().filter_map(|n| u32::try_from(*n).ok());
                self.chances.extend(sides);
            }
            Rule::Quest { story: other, .. } if *other != story.id => {
                let known = self.quests.entry(*other).or_default();
                for phase in [Phase::None, Phase::Active, Phase::Done, Phase::Failed] {
                    push(known, (phase, None));
                }
            }
            Rule::Stage { story: other, node } if *other != story.id => {
                let known = self.quests.entry(*other).or_default();
                push(known, (Phase::None, None));
                push(known, (Phase::Active, Some(*node)));
            }
            Rule::Compare(a, op, b) => self.compares(story, *a, *op, *b),
            _ => {}
        }
    }

    fn compares(&mut self, story: &Story, a: Num, op: Op, b: Num) {
        let mut behind = Behind::default();
        behind.look(story, a);
        behind.look(story, b);
        let mut numbers: Vec<i64> = Vec::new();
        for number in &behind.written {
            numbers.extend(edges(op, *number));
            if behind.is_math {
                numbers.extend([number.saturating_sub(1), number.saturating_add(1)]);
            }
        }
        let most = numbers.iter().copied().max().unwrap_or(1);
        let small = u32::try_from(most).unwrap_or(1);
        let rules: Vec<Rule> = behind.rules(story).cloned().collect();
        for rule in rules {
            let numbers = numbers.iter().copied();
            match rule {
                Rule::Var(var) => {
                    let known = self.vars.entry(var).or_default();
                    *known = (*known).max(most);
                }
                Rule::Carried(item) => self.needs(item, small.max(1)),
                Rule::Hour => add_all(&mut self.hours, numbers, |hour| hour < 24),
                Rule::Level => add_all(&mut self.levels, numbers, |level| level > 0),
                Rule::Gold => add_all(&mut self.golds, numbers, |_| true),
                Rule::Regard(Some(who)) => {
                    let known = self.regards.entry(who).or_insert_with(|| vec![0]);
                    let most = MAX_REGARD;
                    add_all(known, numbers, |regard| (-most..=most).contains(&regard));
                }
                _ => {}
            }
        }
    }

    /// The settings that have to be tried instead of one in which something
    /// was asked for that it does not say. None: it says everything.
    fn open(
        &self,
        setting: &Setting,
        asked: &Asked,
        known: &BTreeSet<StoryId>,
    ) -> Option<Vec<Setting>> {
        fn each<T: Clone>(
            setting: &Setting,
            values: &[T],
            put: impl Fn(&mut Setting, T),
        ) -> Option<Vec<Setting>> {
            let settings = values.iter().map(|value| {
                let mut setting = setting.clone();
                put(&mut setting, value.clone());
                setting
            });
            Some(settings.collect())
        }
        const EITHER: &[bool] = &[false, true];
        if asked.hour && setting.hour.is_none() {
            return each(setting, &self.hours, |s, hour| s.hour = Some(hour));
        }
        if asked.weather && setting.weather.is_none() {
            // One that nothing asks for stands for all others.
            let mut weathers = self.weathers.clone();
            let all = [Weather::Fair, Weather::Mist, Weather::Rain];
            weathers.extend(all.into_iter().find(|w| !self.weathers.contains(w)));
            return each(setting, &weathers, |s, weather| s.weather = Some(weather));
        }
        if asked.level && setting.level.is_none() {
            return each(setting, &self.levels, |s, level| s.level = Some(level));
        }
        if asked.gold && setting.gold.is_none() {
            return each(setting, &self.golds, |s, gold| s.gold = Some(gold));
        }
        if asked.bag && setting.bag_full.is_none() {
            return each(setting, EITHER, |s, full| s.bag_full = Some(full));
        }
        if asked.busy && setting.busy.is_none() {
            return each(setting, EITHER, |s, busy| s.busy = Some(busy));
        }
        let regards = |who: &&Who| !setting.regards.iter().any(|(other, _)| other == *who);
        if let Some(who) = asked.regards.iter().find(regards) {
            let values = self.regards.get(who).map_or(&[0][..], Vec::as_slice);
            return each(setting, values, |s, regard| s.regards.push((*who, regard)));
        }
        let quests = |id: &&StoryId| {
            !known.contains(id) && !setting.quests.iter().any(|(other, ..)| other == *id)
        };
        if let Some(id) = asked.quests.iter().find(quests) {
            let none = [(Phase::None, None)];
            let values = self.quests.get(id).map_or(&none[..], Vec::as_slice);
            return each(setting, values, |s, (phase, stage)| {
                s.quests.push((*id, phase, stage));
            });
        }
        if let Some(sides) = asked.dice.get(setting.dice.len()) {
            let mut values = BTreeSet::from([0, sides.saturating_sub(1)]);
            values.extend(self.ways.get(sides).into_iter().flatten());
            if *sides == 100 {
                values.extend(&self.chances);
            }
            values.retain(|value| value < sides);
            let values: Vec<u32> = values.into_iter().collect();
            return each(setting, &values, |s, value| s.dice.push(value));
        }
        None
    }
}

/// Enough gold for everything.
const RICH: u64 = 1_000_000;
/// More of an item is not told apart.
const MOST_ITEMS: u32 = 50;

fn push<T: PartialEq>(list: &mut Vec<T>, new: T) {
    if !list.contains(&new) {
        list.push(new);
    }
}

/// Where the character was, and how it came there.
struct State {
    who: Sandbox,
    from: Option<(usize, WayStep)>,
    next: Vec<usize>,
}

struct Explorer<'a> {
    all: &'a Stories,
    story: &'a Story,
    /// Only this story: the others would only be in the way.
    one: Stories,
    world: &'a World,
    bounds: Bounds,
    interest: Interest,
    /// Quests whose state is not to be tried out.
    known: BTreeSet<StoryId>,
    start: Sandbox,
    states: Vec<State>,
    places: HashMap<String, usize>,
    tries: usize,
    stopped: bool,
    /// With the state in which it first happened, and the step from there.
    visited: BTreeMap<NodeId, (usize, WayStep)>,
    traded: BTreeSet<NodeId>,
    broken: Vec<(Fault, usize, WayStep)>,
}

impl<'a> Explorer<'a> {
    /// `free`: try all states of quests that are not among those `done`.
    fn new(
        all: &'a Stories,
        world: &'a World,
        story: &'a Story,
        bounds: Bounds,
        done: &[StoryId],
        free: bool,
    ) -> Self {
        let interest = Interest::of(story);
        let mut known: BTreeSet<StoryId> = done.iter().copied().chain([story.id]).collect();
        if !free {
            known.extend(all.iter().map(|story| story.id));
        }
        let mut start = Sandbox::default();
        for id in done {
            start.quests = with_quest(&start.quests, *id, Phase::Done, None);
        }
        Self {
            all,
            story,
            one: std::iter::once(story.clone()).collect(),
            world,
            bounds,
            interest,
            known,
            start,
            states: Vec::new(),
            places: HashMap::new(),
            tries: 0,
            stopped: false,
            visited: BTreeMap::new(),
            traded: BTreeSet::new(),
            broken: Vec::new(),
        }
    }

    /// Fills in the states, `to_done` only until the quest is done for the
    /// first time. Gives how many were explored, and in which the quest is done.
    fn play(&mut self, to_done: bool) -> (usize, Option<usize>) {
        let start = self.start.clone();
        self.places.insert(self.key(&start), 0);
        self.states.push(State {
            who: start,
            from: None,
            next: Vec::new(),
        });
        let mut open = 0;
        let mut done = None;
        while open < self.states.len() && !self.stopped {
            if done.is_none() && self.phase(open) == Phase::Done {
                done = Some(open);
                if to_done {
                    break;
                }
            }
            self.explore(open);
            open += 1;
        }
        (open, done)
    }

    fn walked(mut self, to_done: bool) -> Walked {
        let (explored, done) = self.play(to_done);
        let findings = if to_done {
            Vec::new()
        } else {
            self.findings(explored)
        };
        Walked {
            findings,
            done: done.map(|state| self.way(state)),
            start: self.start,
            states: self.states.len(),
            tries: self.tries,
            stopped: self.stopped,
        }
    }

    fn phase(&self, state: usize) -> Phase {
        let quest = self
            .states
            .get(state)
            .and_then(|s| s.who.quests.get(self.story.id));
        quest.map_or(Phase::None, |quest| quest.phase)
    }

    /// Two characters with the same key can do the same.
    fn key(&self, who: &Sandbox) -> String {
        use std::fmt::Write;
        let mut key = String::new();
        // Writing to a text never fails.
        if let Some(quest) = who.quests.get(self.story.id) {
            let (stage, counts) = (quest.stage.map(|s| s.0), &quest.counts);
            let timed = quest.deadline.is_some();
            let _ = write!(key, "{:?} {stage:?} {counts:?} {timed}", quest.phase);
        }
        let mut vars: Vec<(VarId, i64)> = Vec::new();
        for ((_, var), value) in &who.vars {
            let value = i64::from(*value);
            if *var >= FIRST_ONCE_VAR {
                vars.push((*var, value));
            } else if let Some(most) = self.interest.vars.get(var) {
                let most = most.saturating_add(1);
                vars.push((*var, value.clamp(-1, most.max(1))));
            }
        }
        vars.retain(|(_, value)| *value != 0);
        vars.sort_unstable();
        let _ = write!(key, "|{vars:?}|");
        for (item, most) in &self.interest.items {
            let _ = write!(key, "{},", who.carried(*item).min(*most));
        }
        let run = who
            .talk
            .as_ref()
            .map(|run| (run.node.0, &run.waits, &run.rolls, run.who));
        let _ = write!(key, "|{run:?}|{:?}|", who.escorts);
        // Several that wait at the same box do nothing that one does not.
        let waiting: BTreeSet<NodeId> = who.later.iter().map(|(_, run)| run.node).collect();
        let _ = write!(key, "{waiting:?}");
        key
    }

    /// What can be done in a state, without the topics of conversations.
    fn acts(&self, who: &Sandbox) -> Vec<Act> {
        if let Some(run) = &who.talk {
            return match &run.waits {
                Waits::Choice(shown) => {
                    let answers = shown.iter().map(|answer| Act::Choose(*answer));
                    answers.chain([Act::Leave]).collect()
                }
                _ => vec![Act::Continue, Act::Leave],
            };
        }
        let all = &self.interest;
        let talk = |who: &Who| Act::Talk {
            who: *who,
            about: None,
        };
        let mut acts: Vec<Act> = all.people.iter().map(talk).collect();
        let met = all
            .monsters
            .iter()
            .filter(|m| self.world.monsters.contains(m));
        acts.extend(met.map(|monster| Act::Kill(*monster)));
        for (item, most) in &all.items {
            let carried = who.carried(*item);
            if carried < *most && self.is_found(*item) {
                let item = *item;
                acts.push(Act::PickUp { item, count: 1 });
                if most - carried > 1 {
                    let count = most - carried;
                    acts.push(Act::PickUp { item, count });
                }
            }
            if carried > 0 {
                acts.push(Act::Drop(*item));
            }
        }
        acts.extend(all.places.iter().map(|place| match place {
            Place::Spot(spot) => Act::Reach(*spot),
            Place::Area(area) => Act::Enter(*area),
        }));
        acts.extend(all.objects.iter().map(|object| Act::Use(*object)));
        for escort in &who.escorts {
            acts.extend([Act::Arrive(escort.who), Act::Lose(escort.who)]);
        }
        let events = who.later.iter().map(|(at, _)| *at);
        let next = events.chain(who.quests.next_deadline()).min();
        acts.extend(next.map(|at| Act::Pass(at.saturating_sub(who.now))));
        if !who.later.is_empty() {
            acts.push(Act::LogOut);
        }
        acts.extend(all.joins.iter().map(|entry| Act::Join(*entry)));
        acts
    }

    /// Whether there is any without this story.
    fn is_found(&self, item: ItemId) -> bool {
        let gives = |story: &Story| {
            story.id != self.story.id
                && story.nodes.iter().any(|node| match &node.step {
                    Step::Exchange { exchange, .. } => exchange.give.iter().any(|g| g.0 == item),
                    _ => false,
                })
        };
        self.world.items.contains(&item) || self.all.iter().any(gives)
    }

    fn explore(&mut self, from: usize) {
        let Some(state) = self.states.get(from) else {
            return;
        };
        let before = state.who.clone();
        for act in self.acts(&before) {
            let mut open = VecDeque::from([WayStep {
                setting: Setting::default(),
                act,
            }]);
            let mut settings = 0;
            while let Some(step) = open.pop_front() {
                settings += 1;
                self.tries += 1;
                if settings > MAX_SETTINGS || self.tries > self.bounds.tries {
                    self.stopped = true;
                    return;
                }
                let mut who = before.clone();
                who.asked = Some(Asked::default());
                let talked = who.step(&self.one, &step);
                let asked = who.asked.take().unwrap_or_default();
                if let Some(more) = self.interest.open(&step.setting, &asked, &self.known) {
                    let act = &step.act;
                    open.extend(more.into_iter().map(|setting| WayStep {
                        setting,
                        act: act.clone(),
                    }));
                    continue;
                }
                if !talked.topics.is_empty() {
                    if let Act::Talk { who, .. } = step.act {
                        open.extend(talked.topics.iter().map(|topic| WayStep {
                            setting: step.setting.clone(),
                            act: Act::Talk {
                                who,
                                about: Some(topic.entry),
                            },
                        }));
                        continue;
                    }
                }
                self.arrived(from, named(self.story, step, &talked), who, &talked);
                if self.stopped {
                    return;
                }
            }
        }
    }

    fn arrived(&mut self, from: usize, step: WayStep, who: Sandbox, talked: &Talked) {
        for node in talked.turns.iter().flat_map(|turn| &turn.visited) {
            if !self.visited.contains_key(node) {
                self.visited.insert(*node, (from, step.clone()));
            }
        }
        self.traded
            .extend(talked.traded.iter().map(|(_, node)| *node));
        for effect in talked.effects() {
            if let Effect::Ended(Some(fault)) | Effect::Report(fault) = effect {
                if !self.broken.iter().any(|(other, ..)| other == fault) {
                    self.broken.push((*fault, from, step.clone()));
                }
            }
        }
        let key = self.key(&who);
        let next = match self.places.get(&key) {
            Some(place) => *place,
            None if self.states.len() >= self.bounds.states => {
                self.stopped = true;
                return;
            }
            None => {
                let place = self.states.len();
                self.places.insert(key, place);
                self.states.push(State {
                    who,
                    from: Some((from, step)),
                    next: Vec::new(),
                });
                place
            }
        };
        if let Some(state) = self.states.get_mut(from) {
            push(&mut state.next, next);
        }
    }

    fn way(&self, state: usize) -> Way {
        let mut way = Vec::new();
        let mut place = Some(state);
        // Each state comes from an earlier one.
        while let Some((from, step)) = place
            .and_then(|place| self.states.get(place))
            .and_then(|state| state.from.as_ref())
        {
            way.push(step.clone());
            place = Some(*from);
        }
        way.reverse();
        way
    }

    fn way_with(&self, (from, step): &(usize, WayStep)) -> Way {
        let mut way = self.way(*from);
        way.push(step.clone());
        way
    }

    fn finding(&self, found: Found, node: Option<NodeId>, way: Option<Way>) -> Finding {
        let inside = node.and_then(|node| self.story.inside(node));
        Finding {
            found,
            node: inside.map(|inside| inside.at).or(node),
            inside: inside.cloned(),
            way,
        }
    }

    /// `explored`: so many of the states.
    fn findings(&self, explored: usize) -> Vec<Finding> {
        let mut findings = Vec::new();
        for (fault, from, step) in &self.broken {
            let way = self.way_with(&(*from, step.clone()));
            findings.push(self.finding(Found::Broken(*fault), Some(fault.node), Some(way)));
        }
        findings.extend(self.stuck(explored));
        for node in &self.story.nodes {
            let id = node.id;
            if let Step::Stage { stage, .. } = &node.step {
                for objective in &stage.objectives {
                    if let Target::Collect(item) = objective.target {
                        findings.extend(self.no_source(id, item));
                    }
                }
            }
            let Step::Exchange { exchange, .. } = &node.step else {
                continue;
            };
            for (item, _) in &exchange.take {
                findings.extend(self.no_source(id, *item));
            }
            let is_nothing = |num: Num| num == Num::Written(0);
            let gives = !exchange.give.is_empty()
                || !is_nothing(exchange.give_gold)
                || !is_nothing(exchange.give_xp);
            let visited = self.visited.get(&id);
            if gives && !self.stopped && !self.traded.contains(&id) {
                if let Some(visited) = visited {
                    let way = Some(self.way_with(visited));
                    findings.push(self.finding(Found::NobodyGets, Some(id), way));
                }
            }
        }
        if !self.stopped {
            // A story need not use all of a piece.
            let steps = self.story.nodes.iter().filter(|node| {
                !matches!(node.step, Step::Value(_)) && self.story.inside(node.id).is_none()
            });
            let never = steps.filter(|node| !self.visited.contains_key(&node.id));
            findings.extend(never.map(|n| self.finding(Found::NeverReached, Some(n.id), None)));
        }
        findings
    }

    fn no_source(&self, node: NodeId, item: ItemId) -> Option<Finding> {
        let own = self.story.nodes.iter().any(|node| match &node.step {
            Step::Exchange { exchange, .. } => exchange.give.iter().any(|g| g.0 == item),
            _ => false,
        });
        let is_there = own || self.is_found(item);
        (!is_there).then(|| self.finding(Found::NoSource(item), Some(node), None))
    }

    /// States of the active quest from which no way leads to its end: for each
    /// stage the first.
    fn stuck(&self, explored: usize) -> Vec<Finding> {
        if self.story.quest.is_none() {
            return Vec::new();
        }
        let mut before: Vec<Vec<usize>> = vec![Vec::new(); self.states.len()];
        for (place, state) in self.states.iter().enumerate() {
            for next in &state.next {
                if let Some(before) = before.get_mut(*next) {
                    before.push(place);
                }
            }
        }
        // The one in which it gave up was explored in part.
        let last = if self.stopped {
            explored.saturating_sub(1)
        } else {
            explored
        };
        // What was not explored may lead anywhere.
        let ends = |place: usize| {
            place >= last || matches!(self.phase(place), Phase::Done | Phase::Failed)
        };
        let mut can_end = vec![false; self.states.len()];
        let mut open: Vec<usize> = (0..self.states.len())
            .filter(|place| ends(*place))
            .collect();
        while let Some(place) = open.pop() {
            if let Some(can) = can_end.get_mut(place) {
                if !std::mem::replace(can, true) {
                    open.extend(before.get(place).into_iter().flatten());
                }
            }
        }
        let mut stages = BTreeSet::new();
        let mut findings = Vec::new();
        for place in 0..last.min(can_end.len()) {
            if can_end.get(place) != Some(&false) || self.phase(place) != Phase::Active {
                continue;
            }
            let who = self.states.get(place).map(|state| &state.who);
            let quest = who.and_then(|who| who.quests.get(self.story.id));
            let stage = quest.and_then(|quest| quest.stage);
            if stages.insert(stage) {
                let way = Some(self.way(place));
                findings.push(self.finding(Found::Stuck, stage, way));
            }
        }
        findings
    }
}

/// A conversation that began by itself, with its entry: among other stories
/// there can be other topics.
fn named(story: &Story, mut step: WayStep, talked: &Talked) -> WayStep {
    if let Act::Talk { about, .. } = &mut step.act {
        let first = talked
            .turns
            .iter()
            .rev()
            .filter_map(|turn| turn.visited.first());
        let mut first = first.copied();
        let is_talk = |node: &NodeId| {
            let step = story.node(*node).map(|node| &node.step);
            matches!(step, Some(Step::Talk { .. }))
        };
        *about = about.or_else(|| Some(Entry::new(story.id, first.find(is_talk)?)));
    }
    step
}

// ----------------------------------------------- the start of a quest ---

/// Why there is no way, in words for whoever asked for it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NoWay {
    #[error("There is no such quest.")]
    NoQuest,
    #[error("The quests require each other in a circle.")]
    Circle,
    #[error("No way was found on which the quest {0:?} gets done.")]
    NotDone(String),
    #[error(
        "The way through the quest {0:?} does not lead to its end when all stories are there."
    )]
    Differs(String),
}

/// The way of a new character to where this quest can begin: through all
/// quests that come before it in its storyline or that are required for them,
/// each by its shortest way.
///
/// To be done from `Sandbox::default()` on, with all stories.
pub fn way_to_start(
    stories: &Stories,
    world: &World,
    story: StoryId,
    bounds: Bounds,
) -> Result<Way, NoWay> {
    let goal = stories.get(story).ok_or(NoWay::NoQuest)?;
    let quest = goal.quest.as_ref().ok_or(NoWay::NoQuest)?;
    let mut wanted: BTreeSet<StoryId> = BTreeSet::new();
    let mut open = quest.requires.clone();
    if !quest.line.is_empty() {
        let earlier = stories.iter().filter(|other| {
            let other = other.quest.as_ref();
            other.is_some_and(|o| o.line == quest.line && o.order < quest.order)
        });
        open.extend(earlier.map(|story| story.id));
    }
    while let Some(id) = open.pop() {
        if id == story {
            return Err(NoWay::Circle);
        }
        if wanted.insert(id) {
            let quest = stories.get(id).and_then(|story| story.quest.as_ref());
            open.extend(quest.into_iter().flat_map(|quest| &quest.requires));
        }
    }
    let mut way = Way::new();
    let mut who = Sandbox::default();
    let mut done: Vec<StoryId> = Vec::new();
    while !wanted.is_empty() {
        // The next whose requirements are met, the first in the line.
        let ready = wanted
            .iter()
            .filter_map(|id| stories.get(*id))
            .filter(|story| {
                let requires = story.quest.iter().flat_map(|quest| &quest.requires);
                requires.into_iter().all(|id| done.contains(id))
            });
        let place = |story: &&Story| (story.quest.as_ref().map(|q| q.order), story.id);
        let next = ready.min_by_key(place).ok_or(NoWay::Circle)?;
        wanted.remove(&next.id);
        let explorer = Explorer::new(stories, world, next, bounds, &done, false);
        let part = explorer.walked(true).done;
        let part = part.ok_or_else(|| NoWay::NotDone(next.name.clone()))?;
        for step in &part {
            who.step(stories, step);
        }
        who.leave();
        if who.quests.get(next.id).map(|quest| quest.phase) != Some(Phase::Done) {
            return Err(NoWay::Differs(next.name.clone()));
        }
        way.extend(part);
        done.push(next.id);
    }
    Ok(way)
}

// ------------------------------------------------------------- in words ---

fn called<'a, I: Id>(
    ids: impl IntoIterator<Item = (&'a String, I)>,
    titles: &HashMap<String, String>,
    id: I,
) -> String {
    let mut ids = ids.into_iter();
    match ids.find(|(_, other)| *other == id) {
        Some((key, _)) => titles.get(key).unwrap_or(key).clone(),
        None => format!("{} {id}", I::KIND),
    }
}

fn copied<I: Copy>(ids: &HashMap<String, I>) -> impl Iterator<Item = (&String, I)> {
    ids.iter().map(|(key, id)| (key, *id))
}

fn called_who(names: &Names, titles: &Titles, who: Who) -> String {
    match who {
        Who::Person(id) => called(copied(&names.persons), &titles.who, id),
        Who::Npc(id) => {
            let ids = names.npcs.iter().map(|(key, npc)| (key, npc.id));
            called(ids, &titles.who, id)
        }
    }
}

impl WayStep {
    /// "At 23:00, with a full bag: speak to Berta Pike about "The hunt is
    /// over.""
    pub fn words(&self, stories: &Stories, names: &Names, titles: &Titles) -> String {
        let person = |id| called_who(names, titles, Who::Person(id));
        let item = |id| called(copied(&names.items), &titles.items, id);
        let act = match &self.act {
            Act::Talk { who, about } => {
                let who = called_who(names, titles, *who);
                let step = about.and_then(|entry| {
                    let story = stories.get(entry.story)?;
                    story.node(entry.node)
                });
                match step.map(|node| &node.step) {
                    Some(Step::Talk { topic, .. }) if !topic.is_empty() => {
                        format!("speak to {who} about \"{}\"", topic.fill_in("Player", &[]))
                    }
                    _ => format!("speak to {who}"),
                }
            }
            Act::Continue => "go on".into(),
            Act::Choose(answer) => format!("give answer {}", u16::from(*answer) + 1),
            Act::Leave => "walk away".into(),
            Act::Kill(id) => format!(
                "kill {}",
                called(copied(&names.monsters), &titles.monsters, *id)
            ),
            Act::PickUp { item: id, count } => format!("find {count} {}", item(*id)),
            Act::Drop(id) => format!("lose all {}", item(*id)),
            Act::Reach(id) => format!("go to {}", called(copied(&names.spots), &titles.spots, *id)),
            Act::Enter(id) => format!("go to {}", called(copied(&names.areas), &titles.areas, *id)),
            Act::Use(id) => format!(
                "use {}",
                called(copied(&names.objects), &titles.objects, *id)
            ),
            Act::Arrive(id) => format!("arrive with {}", person(*id)),
            Act::Lose(id) => format!("lose {} on the way", person(*id)),
            Act::Pass(seconds) => format!("let {seconds} seconds pass"),
            Act::LogOut => "leave the game and come back".into(),
            Act::Join(entry) => {
                let name = stories.get(entry.story).map(|story| story.name.as_str());
                format!("join the party in \"{}\"", name.unwrap_or("?"))
            }
        };
        let setting = self.setting.words(names, titles);
        if setting.is_empty() {
            act
        } else {
            format!("{}: {act}", setting.join(", "))
        }
    }
}

impl Setting {
    fn words(&self, names: &Names, titles: &Titles) -> Vec<String> {
        let mut words = Vec::new();
        words.extend(self.hour.map(|hour| format!("at {hour}:00")));
        words.extend(self.weather.map(|weather| {
            let weather = match weather {
                Weather::Clear => "a clear sky",
                Weather::Fair => "fair weather",
                Weather::Overcast => "clouds",
                Weather::Mist => "mist",
                Weather::Rain => "rain",
                Weather::HeavyRain => "heavy rain",
                Weather::Storm => "a thunderstorm",
            };
            format!("in {weather}")
        }));
        words.extend(self.level.map(|level| format!("at level {level}")));
        words.extend(self.gold.map(|gold| match gold {
            RICH => "with a lot of gold".into(),
            gold => format!("with {gold} gold"),
        }));
        words.extend(
            self.bag_full
                .filter(|full| *full)
                .map(|_| "with a full bag".into()),
        );
        if self.busy == Some(true) {
            words.push("while the one to be brought is with somebody else".into());
        }
        for (who, regard) in &self.regards {
            let who = called_who(names, titles, *who);
            words.push(format!("while {who} thinks {regard} of the player"));
        }
        for (story, phase, _) in &self.quests {
            let ids = names.stories.iter().map(|(key, known)| (key, known.id));
            let story = called(ids, &HashMap::new(), *story);
            let story = titles
                .stories
                .get(&story)
                .map_or(story, |title| title.name.clone());
            let phase = match phase {
                Phase::None => "has not begun",
                Phase::Active => "is active",
                Phase::Done => "is done",
                Phase::Failed => "has failed",
            };
            words.push(format!("while \"{story}\" {phase}"));
        }
        words
    }
}

impl Finding {
    /// In words, without the way.
    pub fn words(&self, names: &Names, titles: &Titles) -> String {
        match self.found {
            Found::Stuck => "the quest cannot end any more from here".into(),
            Found::NeverReached => "nothing ever leads here".into(),
            Found::NobodyGets => "nobody ever gets what this gives".into(),
            Found::NoSource(item) => {
                let item = called(copied(&names.items), &titles.items, item);
                format!("there is no way to get {item}: no story gives it, no monster drops it and no shop sells it")
            }
            Found::Broken(fault) => fault.reason.to_string(),
        }
    }
}
