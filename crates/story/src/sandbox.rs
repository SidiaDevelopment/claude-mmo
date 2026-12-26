use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, VecDeque};

use ids::{AreaId, ItemId, MonsterId, ObjectId, PersonId, SpotId, StoryId};

use crate::{
    advance, By, Change, Effect, Entry, Escort, Event, Exchange, Happened, NodeId, QuestBook,
    QuestStatus, QuestStep, Run, Stories, Talk, Topic, Turn, Unexpected, VarId, View, Waits,
    Weather, Who,
};

/// Runs without a conversation that one action can cause, before it is taken
/// for an endless chain.
const MAX_RUNS: usize = 256;

/// A pretended character in a pretended world that performs all effects on
/// itself: to try out stories in tests and in the editor. The fields can be
/// changed at any time between two calls.
///
/// Its methods do what the server has to do, in the order in which it has to.
#[derive(Debug, Clone)]
pub struct Sandbox {
    pub player: String,
    pub hour: u8,
    pub weather: Weather,
    pub level: u32,
    pub gold: u64,
    pub xp: u64,
    /// Exchanges that give items fail.
    pub bag_full: bool,
    pub items: HashMap<ItemId, u32>,
    pub vars: HashMap<(StoryId, VarId), i32>,
    pub regards: HashMap<Who, i32>,
    pub quests: QuestBook,
    /// Whoever is to be escorted is with somebody else.
    pub busy: bool,
    /// Those who follow the character.
    pub escorts: Vec<Escort>,
    /// Seconds that have passed, see [`Sandbox::pass_time`].
    pub now: u64,
    /// Runs that go on at this time. A server loses them when the character
    /// leaves.
    pub later: Vec<(u64, Run)>,
    /// Quests that the party would have been asked to join, see
    /// [`Sandbox::join`].
    pub shared: Vec<Entry>,
    /// The conversation, while there is one.
    pub talk: Option<Run>,
    /// What the dice are made of: the same number, the same rolls.
    pub seed: u64,
    /// What the dice show first, before they go by the seed.
    pub dice: VecDeque<u32>,
    /// Runs still to begin. Empty between two actions.
    pub waiting: VecDeque<Entry>,
    /// Some: notes what was asked, for whoever wants to try it otherwise.
    pub asked: Option<Asked>,
}

/// What came of it depended on these.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Asked {
    pub hour: bool,
    pub weather: bool,
    pub level: bool,
    pub gold: bool,
    pub bag: bool,
    pub busy: bool,
    pub quests: BTreeSet<StoryId>,
    pub regards: BTreeSet<Who>,
    /// How many sides each of the dice had.
    pub dice: Vec<u32>,
}

/// What came of one action.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Talked {
    /// If not empty: call [`Sandbox::begin`] with the entry of one of them.
    pub topics: Vec<Topic>,
    /// The turns of all runs, in order. Their effects have been performed.
    pub turns: Vec<Turn>,
    /// What the player was told because somebody to be escorted is with
    /// somebody else.
    pub busy: Vec<String>,
    /// The `exchange` boxes that worked.
    pub traded: Vec<(StoryId, NodeId)>,
}

impl Talked {
    pub fn effects(&self) -> impl Iterator<Item = &Effect> {
        self.turns.iter().flat_map(|turn| &turn.effects)
    }
}

impl Default for Sandbox {
    fn default() -> Self {
        Self {
            player: "Somebody".into(),
            hour: 12,
            weather: Weather::Fair,
            level: 1,
            gold: 0,
            xp: 0,
            bag_full: false,
            items: HashMap::new(),
            vars: HashMap::new(),
            regards: HashMap::new(),
            busy: false,
            escorts: Vec::new(),
            now: 0,
            later: Vec::new(),
            shared: Vec::new(),
            dice: VecDeque::new(),
            asked: None,
            quests: QuestBook::default(),
            talk: None,
            seed: 1,
            waiting: VecDeque::new(),
        }
    }
}

/// The sandbox together with the stories.
struct Seen<'a>(&'a Sandbox, &'a Stories, Option<&'a RefCell<Asked>>);

impl Seen<'_> {
    fn note(&self, what: impl FnOnce(&mut Asked)) {
        if let Some(asked) = self.2 {
            what(&mut asked.borrow_mut());
        }
    }
}

impl View for Seen<'_> {
    fn player(&self) -> &str {
        &self.0.player
    }

    fn hour(&self) -> u8 {
        self.note(|asked| asked.hour = true);
        self.0.hour
    }

    fn weather(&self) -> Weather {
        self.note(|asked| asked.weather = true);
        self.0.weather
    }

    fn level(&self) -> u32 {
        self.note(|asked| asked.level = true);
        self.0.level
    }

    fn gold(&self) -> u64 {
        self.note(|asked| asked.gold = true);
        self.0.gold
    }

    fn carried(&self, item: ItemId) -> u32 {
        self.0.carried(item)
    }

    fn var(&self, story: StoryId, var: VarId) -> i32 {
        self.0.vars.get(&(story, var)).copied().unwrap_or(0)
    }

    fn regard(&self, who: Who) -> i32 {
        self.note(|asked| {
            asked.regards.insert(who);
        });
        self.0.regards.get(&who).copied().unwrap_or(0)
    }

    fn quest(&self, story: StoryId) -> QuestStatus {
        self.note(|asked| {
            asked.quests.insert(story);
        });
        self.0.quests.status(self.1, story)
    }

    fn objective(&self, story: StoryId, objective: usize) -> u32 {
        self.0.quests.objective(story, objective)
    }
}

impl Sandbox {
    /// The character as conditions see it.
    pub fn view<'a>(&'a self, stories: &'a Stories) -> impl View + 'a {
        Seen(self, stories, None)
    }

    pub fn carried(&self, item: ItemId) -> u32 {
        self.items.get(&item).copied().unwrap_or(0)
    }

    /// Speaks to somebody. An open conversation ends.
    pub fn talk(&mut self, stories: &Stories, who: Who) -> Talked {
        self.leave();
        let mut talked = Talked::default();
        // First the objectives and what follows from them, then the entries:
        // whoever is spoken to answers for the stage that this led to.
        self.happened(stories, Event::Talked(who));
        self.run_waiting(stories, &mut talked);
        let wanted = self.quests.escorts(stories).into_iter();
        let wanted: Vec<Escort> = wanted.filter(|e| Who::Person(e.who) == who).collect();
        for escort in wanted {
            self.escort(stories, escort, &mut talked);
        }
        match self.look(stories, |view, dice| stories.talk(who, view, dice)) {
            Talk::Nothing => {}
            Talk::Begin(entry) => {
                let begun = self.begin(stories, entry, who);
                talked.turns.extend(begun.turns);
                talked.busy.extend(begun.busy);
                talked.traded.extend(begun.traded);
            }
            Talk::Choose(topics) => talked.topics = topics,
        }
        talked
    }

    /// Begins with one of the [`Talked::topics`].
    pub fn begin(&mut self, stories: &Stories, entry: Entry, who: Who) -> Talked {
        let mut talked = Talked::default();
        // A new run always waits for this.
        let _ = self.run(stories, Run::talk(entry, who), Happened::Begun, &mut talked);
        self.run_waiting(stories, &mut talked);
        talked
    }

    /// [`Happened::Continued`] or [`Happened::Chosen`] in the conversation.
    /// Err, and nothing changes, if it does not wait for that or there is none.
    pub fn answer(&mut self, stories: &Stories, answer: Happened) -> Result<Talked, Unexpected> {
        let run = self.talk.clone().ok_or(Unexpected(answer))?;
        let mut talked = Talked::default();
        self.run(stories, run, answer, &mut talked)?;
        self.run_waiting(stories, &mut talked);
        Ok(talked)
    }

    /// Walks away.
    pub fn leave(&mut self) {
        self.talk = None;
    }

    pub fn kill(&mut self, stories: &Stories, monster: MonsterId) -> Talked {
        // First the entries, so that what they count is there when the last
        // kill completes the stage.
        let entries = self.look(stories, |v, dice| stories.on_kill(monster, v, dice));
        self.waiting.extend(entries);
        self.happened_later(stories, Event::Killed(monster))
    }

    /// Finds items: not for those of an exchange.
    pub fn pick_up(&mut self, stories: &Stories, item: ItemId, count: u32) -> Talked {
        let had = self.carried(item);
        self.items.insert(item, had.saturating_add(count));
        let entries = self.look(stories, |v, dice| stories.on_pickup(item, v, dice));
        self.waiting.extend(entries);
        let now = self.carried(item);
        self.happened_later(stories, Event::Carries { item, now })
    }

    pub fn drop_items(&mut self, stories: &Stories, item: ItemId, count: u32) -> Talked {
        let now = self.carried(item).saturating_sub(count);
        self.items.insert(item, now);
        self.happened_later(stories, Event::Carries { item, now })
    }

    pub fn reach(&mut self, stories: &Stories, spot: SpotId) -> Talked {
        self.happened_later(stories, Event::Reached(spot))
    }

    /// Comes into an area.
    pub fn enter(&mut self, stories: &Stories, area: AreaId) -> Talked {
        let entries = self.look(stories, |v, dice| stories.on_enter(area, v, dice));
        self.waiting.extend(entries);
        self.happened_later(stories, Event::Entered(area))
    }

    pub fn use_object(&mut self, stories: &Stories, object: ObjectId) -> Talked {
        let entries = self.look(stories, |v, dice| stories.on_use(object, v, dice));
        self.waiting.extend(entries);
        self.happened_later(stories, Event::Used(object))
    }

    /// Is where somebody who follows was to be brought, together with them.
    pub fn arrive(&mut self, stories: &Stories, who: PersonId) -> Talked {
        let mut talked = Talked::default();
        for escort in self.escorts.clone() {
            if escort.who == who {
                let to = escort.to;
                self.happened(stories, Event::Escorted { who, to });
            }
        }
        self.run_waiting(stories, &mut talked);
        talked
    }

    /// Loses somebody who follows.
    pub fn lose(&mut self, stories: &Stories, who: PersonId) -> Talked {
        let mut talked = Talked::default();
        for escort in self.escorts.clone() {
            if escort.who == who {
                self.waiting.extend(self.quests.lost(stories, escort));
            }
        }
        self.escorts.retain(|escort| escort.who != who);
        self.run_waiting(stories, &mut talked);
        talked
    }

    /// Leaves the game: the conversation ends, whoever follows is lost, and
    /// runs that wait for a time are forgotten.
    pub fn log_out(&mut self, stories: &Stories) -> Talked {
        self.leave();
        self.later.clear();
        let mut talked = Talked::default();
        for escort in std::mem::take(&mut self.escorts) {
            self.waiting.extend(self.quests.lost(stories, escort));
        }
        self.run_waiting(stories, &mut talked);
        self.later.clear();
        talked
    }

    /// Lets time pass: runs go on that wait for it, and stages end whose time
    /// is over, each at its moment.
    pub fn pass_time(&mut self, stories: &Stories, seconds: u64) -> Talked {
        let end = self.now.saturating_add(seconds);
        let mut talked = Talked::default();
        for _ in 0..MAX_RUNS {
            let runs = self.later.iter().map(|(at, _)| *at).min();
            let next = runs.into_iter().chain(self.quests.next_deadline()).min();
            let Some(next) = next.filter(|next| *next <= end) else {
                break;
            };
            self.now = self.now.max(next);
            let over = self.quests.time_over(self.now);
            self.waiting.extend(over);
            self.run_waiting(stories, &mut talked);
            let due = self.later.iter().position(|(at, _)| *at <= self.now);
            if let Some(due) = due {
                let (_, run) = self.later.remove(due);
                let _ = self.run(stories, run, Happened::Waited, &mut talked);
                self.run_waiting(stories, &mut talked);
            }
        }
        self.now = end;
        talked
    }

    /// Says yes to a quest that somebody else in the party has begun: one of
    /// the [`Sandbox::shared`] of theirs. None if this character cannot begin
    /// it.
    pub fn join(&mut self, stories: &Stories, entry: Entry) -> Option<Talked> {
        if entry.by != By::Joined || !stories.is_due(entry, &Seen(self, stories, None)) {
            return None;
        }
        let mut talked = Talked::default();
        self.waiting.push_back(entry);
        self.run_waiting(stories, &mut talked);
        Some(talked)
    }

    /// Somebody begins to follow, or is with somebody else.
    fn escort(&mut self, stories: &Stories, escort: Escort, talked: &mut Talked) {
        if self.escorts.contains(&escort) {
            return;
        }
        if let Some(asked) = &mut self.asked {
            asked.busy = true;
        }
        if !self.busy {
            self.escorts.push(escort);
            return;
        }
        let text = self.look(stories, |view, dice| {
            let story = stories.get(escort.story)?;
            story.busy_text(escort.stage, view, dice)
        });
        talked.busy.extend(text.filter(|text| !text.is_empty()));
    }

    /// Runs what already waits, then what the event leads to.
    fn happened_later(&mut self, stories: &Stories, event: Event) -> Talked {
        let mut talked = Talked::default();
        self.run_waiting(stories, &mut talked);
        self.happened(stories, event);
        self.run_waiting(stories, &mut talked);
        talked
    }

    fn happened(&mut self, stories: &Stories, event: Event) {
        let happening = self.quests.happened(stories, event);
        self.waiting.extend(happening.ready);
        self.send_home(stories);
    }

    /// Whoever follows for nothing any more.
    fn send_home(&mut self, stories: &Stories) {
        if !self.escorts.is_empty() {
            let wanted = self.quests.escorts(stories);
            self.escorts.retain(|escort| wanted.contains(escort));
        }
    }

    fn run_waiting(&mut self, stories: &Stories, talked: &mut Talked) {
        for _ in 0..MAX_RUNS {
            let Some(entry) = self.waiting.pop_front() else {
                return;
            };
            // The run before it may have moved the quest on.
            if stories.is_due(entry, &Seen(self, stories, None)) {
                let _ = self.run(stories, Run::silent(entry), Happened::Begun, talked);
            }
        }
        self.waiting.clear();
    }

    /// Takes a run to where it waits for the player, or to its end.
    fn run(
        &mut self,
        stories: &Stories,
        mut run: Run,
        mut happened: Happened,
        talked: &mut Talked,
    ) -> Result<(), Unexpected> {
        let talks = run.who.is_some();
        loop {
            let turn = self.look(stories, |view, dice| {
                advance(stories, &run, happened, view, dice)
            })?;
            let mut outcome = None;
            for effect in &turn.effects {
                outcome = self.perform(stories, effect, talked);
            }
            let next = turn.run.clone();
            talked.turns.push(turn);
            match (next, outcome) {
                // An exchange is the last effect of a turn.
                (Some(waiting), Some(done)) if waiting.waits == Waits::Exchange => {
                    if done == Happened::ExchangeOk {
                        talked.traded.push((waiting.story, waiting.node));
                    }
                    (run, happened) = (waiting, done);
                }
                (Some(waiting), _) if waiting.waits == Waits::Time => {
                    let seconds = talked.turns.last().into_iter().flat_map(|t| &t.effects);
                    let seconds = seconds.filter_map(|effect| match effect {
                        Effect::Wait { seconds } => Some(u64::from(*seconds)),
                        _ => None,
                    });
                    let at = self.now.saturating_add(seconds.max().unwrap_or(1));
                    self.later.push((at, waiting));
                    return Ok(());
                }
                (next, _) => {
                    if talks {
                        self.talk = next;
                    }
                    return Ok(());
                }
            }
        }
    }

    /// Some: how an exchange went.
    fn perform(
        &mut self,
        stories: &Stories,
        effect: &Effect,
        talked: &mut Talked,
    ) -> Option<Happened> {
        match effect {
            Effect::SetVar { story, var, value } => {
                let (var, value) = (*var, *value);
                self.change(stories, *story, Change::SetVar { var, value }, talked);
            }
            Effect::SetRegard { who, value } => {
                self.regards.insert(*who, *value);
            }
            Effect::Quest { story, step } => {
                self.change(stories, *story, Change::Quest(*step), talked);
            }
            Effect::Share(entry) => self.shared.push(*entry),
            Effect::Exchange {
                story,
                exchange,
                with,
            } => {
                if !self.can(exchange) {
                    return Some(Happened::ExchangeFailed);
                }
                // In one transaction. The changes come between the items and
                // what is counted of them: a stage that they enter looks at
                // what is carried now, and one that they leave does not see
                // that its items are gone.
                self.exchange(exchange);
                for change in with {
                    self.change(stories, *story, *change, talked);
                }
                for (item, _) in exchange.take.iter().chain(&exchange.give) {
                    let now = self.carried(*item);
                    self.happened(stories, Event::Carries { item: *item, now });
                }
                return Some(Happened::ExchangeOk);
            }
            // [`Sandbox::run`] does it, which has the run.
            Effect::Wait { .. }
            | Effect::Line { .. }
            | Effect::Options(_)
            | Effect::OpenShop(_)
            | Effect::Notify(_)
            | Effect::Report(_)
            | Effect::Ended(_) => {}
        }
        None
    }

    fn change(&mut self, stories: &Stories, story: StoryId, change: Change, talked: &mut Talked) {
        let step = match change {
            Change::SetVar { var, value } => {
                self.vars.insert((story, var), value);
                return;
            }
            Change::SetRegard { who, value } => {
                self.regards.insert(who, value);
                return;
            }
            Change::Share(entry) => {
                self.shared.push(entry);
                return;
            }
            Change::Quest(step) => step,
        };
        let items = &self.items;
        let carried = |item| items.get(&item).copied().unwrap_or(0);
        // It is refused only if the quest changed since the run was advanced,
        // which nothing here does.
        if let Ok(ready) = self.quests.change(stories, story, step, self.now, carried) {
            self.waiting.extend(ready);
        }
        self.send_home(stories);
        if let QuestStep::Stage(stage) = step {
            let mut wanted = self.quests.escorts(stories).into_iter();
            if let Some(escort) = wanted.find(|e| (e.story, e.stage) == (story, stage)) {
                self.escort(stories, escort, talked);
            }
        }
    }

    fn can(&mut self, exchange: &Exchange) -> bool {
        let mut take = exchange.take.iter();
        let has = take.all(|(item, count)| self.carried(*item) >= u32::from(*count));
        if let Some(asked) = &mut self.asked {
            asked.gold |= exchange.take_gold > 0;
            asked.bag |= !exchange.give.is_empty();
        }
        has && self.gold >= u64::from(exchange.take_gold)
            && (exchange.give.is_empty() || !self.bag_full)
    }

    fn exchange(&mut self, exchange: &Exchange) {
        self.gold = self.gold - u64::from(exchange.take_gold) + u64::from(exchange.give_gold);
        self.xp += u64::from(exchange.give_xp);
        for (item, count) in &exchange.take {
            let left = self.carried(*item) - u32::from(*count);
            self.items.insert(*item, left);
        }
        for (item, count) in &exchange.give {
            let now = self.carried(*item) + u32::from(*count);
            self.items.insert(*item, now);
        }
    }

    /// Something that needs the view and the dice.
    fn look<T>(
        &mut self,
        stories: &Stories,
        with: impl FnOnce(&dyn View, &mut crate::Dice) -> T,
    ) -> T {
        let mut state = self.seed;
        let mut fixed = std::mem::take(&mut self.dice);
        let mut rolled = Vec::new();
        let asked = self.asked.take().map(RefCell::new);
        // SplitMix64: any start is as good as any other.
        let mut dice = |below: u32| {
            rolled.push(below);
            if let Some(fixed) = fixed.pop_front() {
                return fixed % below.max(1);
            }
            state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            let rolled = (z ^ (z >> 31)) % u64::from(below.max(1));
            u32::try_from(rolled).unwrap_or(0)
        };
        let result = with(&Seen(self, stories, asked.as_ref()), &mut dice);
        self.seed = state;
        self.dice = fixed;
        self.asked = asked.map(|asked| {
            let mut asked = asked.into_inner();
            asked.dice.extend(rolled);
            asked
        });
        result
    }
}
