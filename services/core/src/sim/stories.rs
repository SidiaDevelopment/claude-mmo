//! Running stories (docs/story-graphs.md): what happens to a character makes
//! runs begin, and what a run asks for is done here. The rules are in the
//! `story` crate, the conversation around a run in [`super::talk`].
//!
//! One thing at a time: while the exchange of a run is being written, nothing
//! else begins or goes on for that character, but its objectives still count.
//!
//! ```text
//!  kill, pick-up, spot, stage complete ─▶ waiting ─┐
//!  conversation begins, goes on ───────────────────┴▶ go_on ─▶ take ─▶ effects
//!                                                       ▲                 │
//!                            written, or not possible ──┴──── exchange ◀──┘
//! ```

use std::collections::BTreeMap;
use std::sync::Arc;

use collision::distance;
use protocol::{
    EntityId, GameEvent, ItemId, MonsterId, QuestPhase, Vec3, MAX_TALK_OPTIONS, MAX_TALK_TEXT,
};
use rules::{Inventory, Place, Reason};
use story::{
    advance, Change, Effect, Entry, Event, Exchange, Happened, NodeId, Phase, Quest, QuestStatus,
    Run, Stories, StoryId, Target, VarId, View, Weather, Who,
};
use uuid::Uuid;

use super::belongings::{Kind, Request, MAX_GOLD};
use super::map::{ticks, Character, MapState};
use super::operations::{template_rules, Plan, Refusal};
use super::story_state::{Memory, Order};
use crate::store::{GoldReason, Progress};

/// Within this distance of a spot's step, in metres, it has been reached.
const REACH_RANGE: f32 = 3.0;
/// Players look out for spots once in this many ticks.
const REACH_INTERVAL: u32 = 5;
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
struct Wanted {
    story: StoryId,
    node: NodeId,
    target: Target,
    is_met: bool,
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

    /// TODO, revision 4: server agent. It is neither kept nor stored yet, so
    /// nobody thinks anything of anybody.
    fn regard(&self, _who: Who) -> i32 {
        0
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

/// None if there is nothing to tell: never begun, or of a story that is not
/// here.
fn quest_event(stories: &Stories, id: StoryId, quest: &Quest) -> Option<GameEvent> {
    stories.get(id)?;
    let phase = match quest.phase {
        Phase::None => return None,
        Phase::Active => QuestPhase::Active,
        Phase::Done => QuestPhase::Done,
        Phase::Failed => QuestPhase::Failed,
    };
    Some(GameEvent::Quest {
        story: id,
        phase,
        stage: quest.stage.map(|NodeId(node)| node),
        counts: quest
            .counts
            .iter()
            .copied()
            .take(MAX_TALK_OPTIONS)
            .collect(),
    })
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
        let state = &mut player.character.stories;
        let given_up = std::mem::take(&mut state.given_up);
        let events: Vec<GameEvent> = state
            .now
            .quests
            .iter()
            .filter_map(|(id, quest)| quest_event(&data.stories, id, quest))
            .collect();
        let collected: Vec<ItemId> = self
            .objectives(id)
            .into_iter()
            .filter_map(|open| match open.target {
                Target::Collect(item) => Some(item),
                _ => None,
            })
            .collect();
        for event in events {
            self.send(id, event);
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
        self.go_on(id);
    }

    /// The objectives of all quests of a player.
    fn objectives(&self, id: EntityId) -> Vec<Wanted> {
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

    /// Finds the players who have come to a spot that they look for.
    pub(super) fn check_spots(&mut self) {
        let data = self.data.clone();
        let Some(people) = data.people.get(self.id) else {
            return;
        };
        let turn = self.tick % REACH_INTERVAL;
        let players: Vec<EntityId> = self
            .players
            .iter()
            .filter(|(id, p)| id.0 % REACH_INTERVAL == turn && p.is_active())
            .map(|(id, _)| *id)
            .collect();
        for id in players {
            let Some(at) = self.player(id).map(|p| p.character.position) else {
                continue;
            };
            let is_here = |spot| {
                let step = people.spots.get(spot).map(|s| s.step);
                step.is_some_and(|[x, z]| distance(at, Vec3::new(x, 0.0, z)) <= REACH_RANGE)
            };
            let here: Vec<_> = self
                .objectives(id)
                .into_iter()
                .filter(|wanted| !wanted.is_met)
                .filter_map(|wanted| match wanted.target {
                    // TODO, revision 4: server agent. Areas are not looked at
                    // yet: `Stories::on_enter`, `Event::Entered`.
                    Target::Reach(story::Place::Spot(spot)) if is_here(spot) => {
                        Some((wanted.story, wanted.node, spot))
                    }
                    _ => None,
                })
                .collect();
            let Some(player) = self.players.get_mut(&id) else {
                continue;
            };
            // Whoever stays there comes only once.
            let known = std::mem::replace(&mut player.spots, here.clone());
            let mut new: Vec<_> = here
                .iter()
                .filter(|h| !known.contains(h))
                .map(|(.., spot)| *spot)
                .collect();
            new.dedup();
            for spot in new {
                self.happened(id, Event::Reached(spot));
            }
            self.go_on(id);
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
        for story in changed {
            self.show_quest(id, story);
        }
    }

    fn show_quest(&self, id: EntityId, story: StoryId) {
        let quest = self
            .player(id)
            .and_then(|p| p.character.stories.now.quests.get(story));
        let event = quest.and_then(|q| quest_event(&self.data.stories, story, q));
        if let Some(event) = event {
            self.send(id, event);
        }
    }

    fn begin_all(&mut self, id: EntityId, entries: Vec<Entry>) {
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
            if let Some(entry) = state.waiting.pop_front() {
                let is_due = self.ask_stories(id, |s, view, _| s.is_due(entry, view));
                if is_due == Some(true) {
                    self.take(id, Run::silent(entry), Happened::Begun, Some(entry));
                }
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
    /// asks for on the way. `origin`: where it begins, if it does.
    pub(super) fn take(
        &mut self,
        id: EntityId,
        run: Run,
        happened: Happened,
        origin: Option<Entry>,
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
        let mut shop = None;
        let mut order = None;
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
                }
                Effect::Quest { story, step } => {
                    self.change_story(id, story, &[Change::Quest(step)]);
                }
                Effect::Notify(text) => self.send(id, GameEvent::Notice { text: cut(&text) }),
                Effect::Line { speaker, text } => self.say(id, speaker, &text),
                Effect::Options(options) => {
                    self.offer(id, options.iter().map(|o| cut(&o.text)).collect());
                }
                Effect::OpenShop(npc) => shop = Some(Who::Npc(npc)),
                // TODO, revision 4: server agent. What people think, runs that
                // wait and offers to the party are not there yet. A run that
                // waits ends here.
                Effect::SetRegard { who, .. } => {
                    tracing::debug!(player = id.0, ?who, "regard is not kept yet");
                }
                Effect::Wait { seconds } => {
                    tracing::warn!(player = id.0, seconds, "a story cannot wait yet: it ends");
                }
                Effect::Share(entry) => {
                    tracing::debug!(player = id.0, story = %entry.story, "quests are not shared yet");
                }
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
                state.suspend(run, order.clone(), origin, before);
                player.character.belongings.wait_for_story(order);
                self.stirred.push(player.character.id);
            }
            (run, ..) if talks => self.talked(id, run, shop),
            _ => {}
        }
    }

    /// Performs changes to quests and variables and tells the client.
    fn change_story(&mut self, id: EntityId, story: StoryId, changes: &[Change]) {
        let data = self.data.clone();
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        let character = &mut player.character;
        let inventory = character.belongings.inventory();
        let state = &mut character.stories;
        let carried = |item| in_bag(inventory, item);
        match state.now.apply(&data.stories, story, changes, carried) {
            Ok(ready) => state.complete(ready),
            // Checked when the run asked for it, and nothing happened since.
            Err(reason) => {
                tracing::error!(%story, %reason, "a quest could not be changed");
            }
        }
        if changes.iter().any(|c| matches!(c, Change::Quest(_))) {
            self.show_quest(id, story);
        }
    }

    // ------------------------------------------------------------- exchanges

    /// Checks an exchange and works out everything that it writes.
    pub(super) fn plan_exchange(&mut self, id: EntityId, order: &Order) -> Result<Plan, Refusal> {
        let data = self.data.clone();
        let offered = self.offered_gold(id);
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
            .apply(&data.stories, order.story, &order.with, carried)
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
            self.take(id, pending.run, happened, None);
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
