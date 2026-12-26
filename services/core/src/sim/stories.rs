//! Running stories (docs/story-graphs.md): what happens to a character makes
//! runs begin, and what a run asks for is done here. The rules are in the
//! `story` crate, the conversation around a run in [`super::talk`].
//!
//! One thing at a time: while the exchange of a run is being written, nothing
//! else begins or goes on for that character, but its objectives still count.
//!
//! ```text
//!  kill, pick-up, place, stage complete ▶ waiting ─┐
//!  conversation begins, goes on ───────────────────┴▶ go_on ─▶ take ─▶ effects
//!                                                       ▲                 │
//!                            written, or not possible ──┴──── exchange ◀──┘
//! ```

use std::collections::BTreeMap;
use std::sync::Arc;

use protocol::{EntityId, GameEvent, ItemId, MonsterId, MAX_TALK_TEXT, TICK_HZ};
use rules::{Inventory, Place, Reason};
use story::{
    advance, Change, Effect, Entry, Event, Exchange, Happened, NodeId, Phase, QuestStatus,
    QuestStep, Run, Stories, StoryId, Target, VarId, View, Waits, Weather, Who,
};
use uuid::Uuid;

use super::belongings::{Kind, Request, MAX_GOLD};
use super::hints::Hints;
use super::map::{ticks, Character, MapState};
use super::operations::{template_rules, Plan, Refusal};
use super::story_state::{Memory, Order, Origin};
use crate::store::{GoldReason, Progress};

/// Runs that one thing can cause before it is taken for an endless chain.
const MAX_RUNS: usize = 256;
/// When to try again to write an exchange.
const RETRY_MS: u32 = 5000;

/// A kind of item of which a character has more or fewer than before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Recount {
    pub item: ItemId,
    /// More altogether, not only taken off.
    pub received: bool,
}

/// An objective of a stage that a character is in.
pub(super) struct Wanted {
    pub story: StoryId,
    pub node: NodeId,
    pub target: Target,
    pub is_met: bool,
}

/// The character and its surroundings, as conditions see them.
struct Seen<'a> {
    character: &'a Character,
    stories: &'a Stories,
    hour: u8,
    weather: Weather,
}

impl View for Seen<'_> {
    fn player(&self) -> &str {
        &self.character.name
    }

    fn hour(&self) -> u8 {
        self.hour
    }

    fn weather(&self) -> Weather {
        self.weather
    }

    fn level(&self) -> u32 {
        self.character.level().into()
    }

    fn gold(&self) -> u64 {
        self.character.belongings.gold()
    }

    fn carried(&self, item: ItemId) -> u32 {
        in_bag(self.character.belongings.inventory(), item)
    }

    fn var(&self, story: StoryId, var: VarId) -> i32 {
        let vars = &self.character.stories.now.vars;
        vars.get(&(story, var)).copied().unwrap_or(0)
    }

    fn quest(&self, story: StoryId) -> QuestStatus {
        let quests = &self.character.stories.now.quests;
        quests.status(self.stories, story)
    }

    fn objective(&self, story: StoryId, objective: usize) -> u32 {
        let quests = &self.character.stories.now.quests;
        quests.objective(story, objective)
    }

    fn regard(&self, who: Who) -> i32 {
        let regards = &self.character.stories.now.regards;
        regards.get(&who).copied().unwrap_or(0)
    }
}

/// What a character carries: worn things are not at hand to be given away.
fn in_bag(inventory: &Inventory, item: ItemId) -> u32 {
    let in_bag = inventory
        .items()
        .filter(|i| i.template == item && matches!(i.place, Place::Bag(_)));
    in_bag.map(|i| u32::from(i.quantity)).sum()
}

fn dice(below: u32) -> u32 {
    fastrand::u32(0..below.max(1))
}

/// Compares what a character carries before and after an operation.
pub(super) fn recount(before: &Inventory, after: &Inventory) -> Vec<Recount> {
    // Units in the bag, and altogether.
    let count = |inventory: &Inventory| {
        let mut counts: BTreeMap<ItemId, (u32, u32)> = BTreeMap::new();
        for item in inventory.items() {
            let (bag, all) = counts.entry(item.template).or_default();
            *all += u32::from(item.quantity);
            if matches!(item.place, Place::Bag(_)) {
                *bag += u32::from(item.quantity);
            }
        }
        counts
    };
    let (before, after) = (count(before), count(after));
    let mut items: Vec<ItemId> = before.keys().chain(after.keys()).copied().collect();
    items.sort_unstable();
    items.dedup();
    let of = |counts: &BTreeMap<ItemId, (u32, u32)>, item| {
        counts.get(&item).copied().unwrap_or_default()
    };
    let changed = items
        .into_iter()
        .filter(|item| of(&before, *item) != of(&after, *item));
    changed
        .map(|item| Recount {
            item,
            received: of(&after, item).1 > of(&before, item).1,
        })
        .collect()
}

/// No longer than a client can expect.
pub(super) fn cut(text: &str) -> String {
    text.chars().take(MAX_TALK_TEXT).collect()
}

impl MapState {
    /// Asks the stories something about a character.
    pub(super) fn ask_stories<T>(
        &self,
        id: EntityId,
        ask: impl FnOnce(&Stories, &dyn View, &mut story::Dice) -> T,
    ) -> Option<T> {
        let (hour, weather) = self.hour_and_weather();
        let stories = &self.data.stories;
        let seen = Seen {
            character: &self.player(id)?.character,
            stories,
            hour,
            weather,
        };
        Some(ask(stories, &seen, &mut dice))
    }

    // ------------------------------------------------- what makes runs begin

    /// A new session is attached: tells its client about all quests, and
    /// counts what the character has now.
    pub(super) fn enter_stories(&mut self, id: EntityId) {
        let data = self.data.clone();
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        // The client knows nothing yet.
        player.offers.clear();
        player.hints = Hints::default();
        let state = &mut player.character.stories;
        let given_up = std::mem::take(&mut state.given_up);
        let quests: Vec<StoryId> = state.now.quests.iter().map(|(id, _)| id).collect();
        let collected: Vec<ItemId> = self
            .objectives(id)
            .into_iter()
            .filter_map(|open| match open.target {
                Target::Collect(item) => Some(item),
                _ => None,
            })
            .collect();
        for story in quests {
            self.show_quest(id, story);
        }
        for story in given_up {
            if let Some(story) = data.stories.get(story) {
                let text = format!("The quest \"{}\" has changed. Begin it again.", story.name);
                self.send(id, GameEvent::Notice { text: cut(&text) });
            }
        }
        for item in collected {
            self.count_carried(id, item);
        }
        // What was over while the character was away.
        self.check_deadlines(id);
        self.go_on(id);
    }

    /// The objectives of all quests of a player.
    pub(super) fn objectives(&self, id: EntityId) -> Vec<Wanted> {
        let Some(player) = self.player(id) else {
            return Vec::new();
        };
        let mut wanted = Vec::new();
        for (story, quest) in player.character.stories.now.quests.iter() {
            let Some(node) = quest.stage.filter(|_| quest.phase == Phase::Active) else {
                continue;
            };
            let stage = self.data.stories.get(story).and_then(|s| s.stage(node));
            let objectives = stage.into_iter().flat_map(|s| &s.objectives);
            let counts = quest.counts.iter().copied().chain(std::iter::repeat(0));
            for (objective, count) in objectives.zip(counts) {
                wanted.push(Wanted {
                    story,
                    node,
                    target: objective.target,
                    is_met: count >= objective.count,
                });
            }
        }
        wanted
    }

    /// A monster has died and a player has a share in it.
    pub(super) fn credit_kill(&mut self, id: EntityId, monster: MonsterId) {
        // First the entries: what they count is there when the last kill
        // completes the stage.
        let begin = self.ask_stories(id, |s, view, dice| s.on_kill(monster, view, dice));
        self.begin_all(id, begin.unwrap_or_default());
        self.go_on(id);
        self.happened(id, Event::Killed(monster));
        self.go_on(id);
    }

    /// What a player has has changed. `by_story`: through an exchange, which
    /// makes nothing begin with a pick-up.
    pub(super) fn recounted(&mut self, id: EntityId, changes: &[Recount], by_story: bool) {
        for Recount { item, received } in changes {
            if *received && !by_story {
                let begin = self.ask_stories(id, |s, view, dice| s.on_pickup(*item, view, dice));
                self.begin_all(id, begin.unwrap_or_default());
                self.go_on(id);
            }
            self.count_carried(id, *item);
        }
        self.go_on(id);
    }

    fn count_carried(&mut self, id: EntityId, item: ItemId) {
        let Some(player) = self.player(id) else {
            return;
        };
        let now = in_bag(player.character.belongings.inventory(), item);
        self.happened(id, Event::Carries { item, now });
    }

    /// The clock for the time limits of stages: world time, which goes on while
    /// a character or the core is away.
    pub(super) fn story_time(&self) -> u64 {
        // Never negative, and far from where a `f64` has no whole seconds.
        self.world_time() as u64
    }

    /// Lets runs go on that let time pass, and ends the stages whose time is
    /// over.
    pub(super) fn check_times(&mut self) {
        let (tick, now) = (self.tick, self.story_time());
        let mut due = Vec::new();
        for (id, player) in &self.players {
            if player.frozen {
                continue;
            }
            let state = &player.character.stories;
            let looks = tick.wrapping_add(id.0).is_multiple_of(TICK_HZ);
            let is_over = looks && state.now.quests.next_deadline().is_some_and(|at| at <= now);
            if is_over || state.has_due(tick) {
                due.push(*id);
            }
        }
        for id in due {
            self.check_deadlines(id);
            self.go_on(id);
        }
    }

    fn check_deadlines(&mut self, id: EntityId) {
        let now = self.story_time();
        if let Some(player) = self.players.get_mut(&id) {
            let over = player.character.stories.now.quests.time_over(now);
            self.begin_all(id, over);
        }
    }

    /// Counts for the objectives. The runs that follow begin with
    /// [`go_on`](Self::go_on).
    pub(super) fn happened(&mut self, id: EntityId, event: Event) {
        let data = self.data.clone();
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        let state = &mut player.character.stories;
        let happening = state.now.quests.happened(&data.stories, event);
        state.complete(happening.ready);
        let mut changed: Vec<StoryId> = happening.progress.iter().map(|p| p.story).collect();
        changed.dedup();
        if changed.is_empty() {
            return;
        }
        player.hints.stale = true;
        for story in changed {
            self.show_quest(id, story);
        }
        self.dismiss_followers(id);
    }

    pub(super) fn begin_all(&mut self, id: EntityId, entries: Vec<Entry>) {
        if let Some(player) = self.players.get_mut(&id) {
            for entry in entries {
                player.character.stories.begin_later(entry);
            }
        }
    }

    // --------------------------------------------------------------- running

    /// Lets everything begin and go on that can: first what waits, then the
    /// conversation, which answers for where that led.
    pub(super) fn go_on(&mut self, id: EntityId) {
        for _ in 0..MAX_RUNS {
            let Some(player) = self.players.get_mut(&id) else {
                return;
            };
            let state = &mut player.character.stories;
            if state.pending.is_some() {
                return;
            }
            if let Some(entry) = state.next_entry() {
                let is_due = self.ask_stories(id, |s, view, _| s.is_due(entry, view));
                if is_due == Some(true) {
                    let origin = Some(Origin::at(entry));
                    self.take(id, Run::silent(entry), Happened::Begun, origin);
                }
            } else if let Some((run, origin)) = state.take_due(self.tick) {
                self.take(id, run, Happened::Waited, origin);
            } else if !self.go_on_talking(id) {
                return;
            }
        }
        if let Some(player) = self.players.get_mut(&id) {
            tracing::error!(character = %player.character.id, "stories go on without end");
            player.character.stories.waiting.clear();
        }
    }

    /// Takes a run to where it waits next, or to its end, and does what it
    /// asks for on the way. `origin`: where it began, see there.
    pub(super) fn take(
        &mut self,
        id: EntityId,
        run: Run,
        happened: Happened,
        mut origin: Option<Origin>,
    ) {
        let turn = self.ask_stories(id, |stories, view, dice| {
            advance(stories, &run, happened, view, dice)
        });
        // The caller has checked what the run waits for.
        let Some(Ok(turn)) = turn else {
            return;
        };
        let Some(player) = self.players.get(&id) else {
            return;
        };
        let asks = matches!(turn.effects.last(), Some(Effect::Exchange { .. }));
        let before = asks.then(|| player.character.stories.now.clone());
        let talks = run.who.is_some();
        let came_from = origin;
        let mut shop = None;
        let mut order = None;
        let mut pause = None;
        for effect in turn.effects {
            match effect {
                Effect::Exchange {
                    story,
                    exchange,
                    with,
                } => {
                    order = Some(Arc::new(Order {
                        story,
                        exchange,
                        with,
                    }));
                }
                Effect::SetVar { story, var, value } => {
                    self.change_story(id, story, &[Change::SetVar { var, value }]);
                    origin = origin.map(Origin::saved);
                }
                Effect::SetRegard { who, value } => {
                    self.change_story(id, run.story, &[Change::SetRegard { who, value }]);
                    origin = origin.map(Origin::saved);
                }
                Effect::Share(entry) => self.change_story(id, run.story, &[Change::Share(entry)]),
                Effect::Wait { seconds } => pause = Some(seconds),
                Effect::Quest { story, step } => {
                    origin = None;
                    self.change_story(id, story, &[Change::Quest(step)]);
                }
                Effect::Notify(text) => self.send(id, GameEvent::Notice { text: cut(&text) }),
                Effect::Line { speaker, text } => self.say(id, speaker, &text),
                Effect::Options(options) => {
                    self.offer(id, options.iter().map(|o| cut(&o.text)).collect());
                }
                Effect::OpenShop(npc) => shop = Some(Who::Npc(npc)),
                Effect::Ended(Some(fault)) => {
                    tracing::error!(player = id.0, %fault, "a story ended with a fault");
                }
                Effect::Report(fault) => {
                    tracing::warn!(player = id.0, %fault, "a mistake in a story");
                }
                Effect::Ended(None) => {}
            }
        }
        match (turn.run, order, before) {
            (Some(run), Some(order), Some(before)) => {
                let Some(player) = self.players.get_mut(&id) else {
                    return;
                };
                let state = &mut player.character.stories;
                state.suspend(run, order.clone(), [came_from, origin], before);
                player.character.belongings.wait_for_story(order);
                self.stirred.push(player.character.id);
            }
            (run, ..) if talks => self.talked(id, run, shop),
            (Some(run), ..) if run.waits == Waits::Time => {
                let pause = pause.unwrap_or(1).saturating_mul(TICK_HZ);
                let at = self.tick.saturating_add(pause);
                if let Some(player) = self.players.get_mut(&id) {
                    player.character.stories.go_on_at(at, run, origin);
                }
            }
            _ => {}
        }
    }

    /// Performs changes to quests, variables and regard, tells the client, and
    /// sees to what follows from them: who is escorted, and who else is asked.
    fn change_story(&mut self, id: EntityId, story: StoryId, changes: &[Change]) {
        let data = self.data.clone();
        let now = self.story_time();
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        let character = &mut player.character;
        let inventory = character.belongings.inventory();
        let state = &mut character.stories;
        let carried = |item| in_bag(inventory, item);
        player.hints.stale = true;
        match state.now.apply(&data.stories, story, changes, now, carried) {
            Ok(ready) => state.complete(ready),
            // Checked when the run asked for it, and nothing happened since.
            Err(reason) => {
                tracing::error!(%story, %reason, "a quest could not be changed");
            }
        }
        if changes.iter().any(|c| matches!(c, Change::Quest(_))) {
            self.show_quest(id, story);
            self.dismiss_followers(id);
        }
        for change in changes {
            match change {
                Change::Quest(QuestStep::Stage(node)) => {
                    self.begin_escorts(id, |e| e.story == story && e.stage == *node);
                }
                Change::Share(entry) => self.shares.push((id, *entry)),
                _ => {}
            }
        }
    }

    // ------------------------------------------------------------- exchanges

    /// Checks an exchange and works out everything that it writes.
    pub(super) fn plan_exchange(&mut self, id: EntityId, order: &Order) -> Result<Plan, Refusal> {
        let data = self.data.clone();
        let offered = self.offered_gold(id);
        let now = self.story_time();
        let player = self.players.get_mut(&id).ok_or(Refusal::Story)?;
        let character = &mut player.character;
        let Exchange {
            take,
            take_gold,
            give,
            give_gold,
            give_xp,
        } = &order.exchange;
        // Gold in an open offer is spoken for, like the items in it.
        let left = character.belongings.gold().checked_sub(offered);
        left.and_then(|left| left.checked_sub((*take_gold).into()))
            .ok_or(Refusal::Story)?;
        let gold = i64::from(*give_gold) - i64::from(*take_gold);
        let balance = character.belongings.gold().checked_add_signed(gold);
        if balance.is_none_or(|gold| gold > MAX_GOLD) {
            return Err(Refusal::Story);
        }
        let inventory = character.belongings.inventory();
        let plan = inventory
            .plan_exchange(
                Uuid::new_v4(),
                take,
                give,
                Reason::Story,
                |t| template_rules(&data, t),
                Uuid::new_v4,
            )
            .map_err(|_| Refusal::Story)?;
        let mut items = inventory.clone();
        items.apply(&plan.changes).map_err(|_| Refusal::Story)?;
        let mut after: Memory = character.stories.now.clone();
        let carried = |item| in_bag(&items, item);
        let ready = after
            .apply(&data.stories, order.story, &order.with, now, carried)
            .map_err(|reason| {
                tracing::error!(story = %order.story, %reason, "what belongs to an exchange does not fit");
                Refusal::Story
            })?;
        let (xp, level) = character.xp_after(*give_xp, &data);
        let progress = Progress {
            rev: character.stories.next_rev(),
            level,
            xp,
            stories: character
                .stories
                .take_for_write(&data.stories, &after, ready),
        };
        Ok(Plan {
            gold,
            gold_reason: GoldReason::Story,
            progress: Some(progress),
            ..plan.into()
        })
    }

    /// An exchange is written, and the items and the gold are in place: the
    /// rest of it.
    pub(super) fn complete_exchange(&mut self, id: EntityId, order: &Order) {
        self.change_story(id, order.story, &order.with);
        if order.exchange.give_xp > 0 {
            self.gain_xp(id, order.exchange.give_xp);
        }
    }

    /// The outcome of the exchange that a run waits for.
    pub(super) fn exchanged(&mut self, id: EntityId, outcome: Result<(), Refusal>) {
        let retry = self.tick.saturating_add(ticks(RETRY_MS));
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        let state = &mut player.character.stories;
        let happened = match outcome {
            Ok(()) => Happened::ExchangeOk,
            Err(Refusal::Story) => Happened::ExchangeFailed,
            Err(_) => {
                if let Some(pending) = &mut state.pending {
                    pending.retry_at = Some(retry);
                }
                return;
            }
        };
        if let Some(pending) = state.pending.take() {
            let moved = |change: &Change| matches!(change, Change::Quest(_));
            let origin = match happened {
                Happened::ExchangeOk if pending.order.with.iter().any(moved) => None,
                Happened::ExchangeOk => pending.left.map(Origin::saved),
                _ => pending.left,
            };
            self.take(id, pending.run, happened, origin);
            self.go_on(id);
        }
    }

    /// Tries exchanges again that could not be written.
    pub(super) fn retry_exchanges(&mut self) {
        let tick = self.tick;
        for player in self.players.values_mut() {
            let character = &mut player.character;
            let Some(pending) = &mut character.stories.pending else {
                continue;
            };
            if pending.retry_at.is_some_and(|at| tick >= at) {
                pending.retry_at = None;
                let order = pending.order.clone();
                character.belongings.wait_for_story(order);
                self.stirred.push(character.id);
            }
        }
    }
}

impl super::belongings::Belongings {
    /// Lets the exchange of a story wait for its turn. There is never more
    /// than one.
    fn wait_for_story(&mut self, order: Arc<Order>) {
        self.waiting.push_back(Request::new(Kind::Story { order }));
    }
}
