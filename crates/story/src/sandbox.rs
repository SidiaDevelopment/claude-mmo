use std::collections::{HashMap, VecDeque};

use ids::{ItemId, MonsterId, SpotId, StoryId};

use crate::{
    advance, Change, Effect, Entry, Event, Exchange, Happened, QuestBook, QuestStatus, Run,
    Stories, Talk, Topic, Turn, Unexpected, VarId, View, Waits, Weather, Who,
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
    pub quests: QuestBook,
    /// The conversation, while there is one.
    pub talk: Option<Run>,
    /// What the dice are made of: the same number, the same rolls.
    pub seed: u64,
    /// Runs still to begin. Empty between two actions.
    pub waiting: VecDeque<Entry>,
}

/// What came of one action.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Talked {
    /// If not empty: call [`Sandbox::begin`] with the entry of one of them.
    pub topics: Vec<Topic>,
    /// The turns of all runs, in order. Their effects have been performed.
    pub turns: Vec<Turn>,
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
            quests: QuestBook::default(),
            talk: None,
            seed: 1,
            waiting: VecDeque::new(),
        }
    }
}

/// The sandbox together with the stories.
struct Seen<'a>(&'a Sandbox, &'a Stories);

impl View for Seen<'_> {
    fn player(&self) -> &str {
        &self.0.player
    }

    fn hour(&self) -> u8 {
        self.0.hour
    }

    fn weather(&self) -> Weather {
        self.0.weather
    }

    fn level(&self) -> u32 {
        self.0.level
    }

    fn gold(&self) -> u64 {
        self.0.gold
    }

    fn carried(&self, item: ItemId) -> u32 {
        self.0.carried(item)
    }

    fn var(&self, story: StoryId, var: VarId) -> i32 {
        self.0.vars.get(&(story, var)).copied().unwrap_or(0)
    }

    fn quest(&self, story: StoryId) -> QuestStatus {
        self.0.quests.status(self.1, story)
    }

    fn objective(&self, story: StoryId, objective: usize) -> u32 {
        self.0.quests.objective(story, objective)
    }
}

impl Sandbox {
    /// The character as conditions see it.
    pub fn view<'a>(&'a self, stories: &'a Stories) -> impl View + 'a {
        Seen(self, stories)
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
        match self.look(stories, |view, dice| stories.talk(who, view, dice)) {
            Talk::Nothing => {}
            Talk::Begin(entry) => talked.turns.extend(self.begin(stories, entry, who).turns),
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
    }

    fn run_waiting(&mut self, stories: &Stories, talked: &mut Talked) {
        for _ in 0..MAX_RUNS {
            let Some(entry) = self.waiting.pop_front() else {
                return;
            };
            // The run before it may have moved the quest on.
            if stories.is_due(entry, &Seen(self, stories)) {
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
                outcome = self.perform(stories, effect);
            }
            let next = turn.run.clone();
            talked.turns.push(turn);
            match (next, outcome) {
                // An exchange is the last effect of a turn.
                (Some(waiting), Some(done)) if waiting.waits == Waits::Exchange => {
                    (run, happened) = (waiting, done);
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
    fn perform(&mut self, stories: &Stories, effect: &Effect) -> Option<Happened> {
        match effect {
            Effect::SetVar { story, var, value } => {
                let (var, value) = (*var, *value);
                self.change(stories, *story, Change::SetVar { var, value });
            }
            Effect::Quest { story, step } => self.change(stories, *story, Change::Quest(*step)),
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
                    self.change(stories, *story, *change);
                }
                for (item, _) in exchange.take.iter().chain(&exchange.give) {
                    let now = self.carried(*item);
                    self.happened(stories, Event::Carries { item: *item, now });
                }
                return Some(Happened::ExchangeOk);
            }
            Effect::Line { .. }
            | Effect::Options(_)
            | Effect::OpenShop(_)
            | Effect::Notify(_)
            | Effect::Report(_)
            | Effect::Ended(_) => {}
        }
        None
    }

    fn change(&mut self, stories: &Stories, story: StoryId, change: Change) {
        let step = match change {
            Change::SetVar { var, value } => {
                self.vars.insert((story, var), value);
                return;
            }
            Change::Quest(step) => step,
        };
        let items = &self.items;
        let carried = |item| items.get(&item).copied().unwrap_or(0);
        // It is refused only if the quest changed since the run was advanced,
        // which nothing here does.
        if let Ok(ready) = self.quests.change(stories, story, step, carried) {
            self.waiting.extend(ready);
        }
    }

    fn can(&self, exchange: &Exchange) -> bool {
        let mut take = exchange.take.iter();
        take.all(|(item, count)| self.carried(*item) >= u32::from(*count))
            && self.gold >= u64::from(exchange.take_gold)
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
        // SplitMix64: any start is as good as any other.
        let mut dice = |below: u32| {
            state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            let rolled = (z ^ (z >> 31)) % u64::from(below.max(1));
            u32::try_from(rolled).unwrap_or(0)
        };
        let result = with(&Seen(self, stories), &mut dice);
        self.seed = state;
        result
    }
}
