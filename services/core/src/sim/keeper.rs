//! The simulation's side of the line to the keeper of items and gold
//! (docs/architecture.md, section 5).
//!
//! A request is sent and the simulation goes on. If no answer comes, it is sent
//! again as it is, which cannot do anything twice. After [`PATIENCE`] the player
//! is told that it failed, and the request is *withdrawn*: the keeper then either
//! says that it was done all the same, or never does it.

use std::time::Instant;

use keeping::{Act, Ask, Change, EnterError, FromKeeper, Refusal, Standing, ToKeeper, TradeNews};
use protocol::{ActionError, EntityId, GameEvent, TICK_HZ};
use rpc::core::DropReason;
use rules::Item;
use tokio::sync::mpsc::UnboundedSender;
use uuid::Uuid;

use super::belongings::{Assets, Kind, Request, Running};
use super::border::Message;
use super::map::MapState;
use super::{Phase, Sim};

/// Something that was not answered is sent again after this many ticks.
const REPEAT: u32 = 3 * TICK_HZ;
/// A player waits for so long.
const PATIENCE: u32 = 8 * TICK_HZ;
/// Before gold is sent again that could not be written.
const PAUSE: u32 = TICK_HZ;

/// Where messages to the keeper go. Never waits.
#[derive(Clone)]
pub(super) struct KeeperLine(pub UnboundedSender<ToKeeper>);

impl KeeperLine {
    pub fn say(&self, message: ToKeeper) {
        if self.0.send(message).is_err() {
            tracing::error!("the line to the keeper is gone");
        }
    }
}

/// A drop of this core on its way into somebody's bag.
#[derive(Debug)]
pub(super) struct Grant {
    drop: EntityId,
    /// Who picks it up.
    pub player: EntityId,
    /// Of the core that asked for it, if that is another one.
    pub area: Option<u8>,
    ask: Ask,
    asked: u32,
    sent: u32,
}

impl MapState {
    /// Asks the keeper for the request whose turn it is.
    pub(super) fn ask(
        &mut self,
        entity: EntityId,
        request: Request,
        act: Act,
        used: Option<protocol::ItemId>,
    ) {
        let tick = self.tick;
        let Some(player) = self.players.get_mut(&entity) else {
            return;
        };
        let ask = Ask {
            id: Uuid::new_v4(),
            character: player.character.id,
            epoch: player.epoch,
            act,
            withdrawn: false,
        };
        self.keeper.say(ToKeeper::Ask(ask.clone()));
        player.character.belongings.running = Some(Running {
            ask,
            request,
            used,
            asked: tick,
            sent: tick,
            by_story: Vec::new(),
            others: Vec::new(),
        });
    }

    /// Wants to know everything that a character has.
    pub(super) fn sync(&mut self, entity: EntityId) {
        let tick = self.tick;
        if let Some(player) = self.players.get_mut(&entity) {
            player.character.belongings.syncing = Some(tick);
            self.keeper.say(ToKeeper::Enter {
                character: player.character.id,
                epoch: player.epoch,
                fresh: false,
            });
        }
    }

    /// Sends what was not answered again, and tells players who have waited for
    /// too long.
    pub(super) fn remind_keeper(&mut self) {
        let tick = self.tick;
        let mut failed = Vec::new();
        let mut unsynced = Vec::new();
        for (id, player) in &mut self.players {
            let belongings = &mut player.character.belongings;
            if belongings
                .syncing
                .is_some_and(|at| tick.saturating_sub(at) >= REPEAT)
            {
                unsynced.push(*id);
            }
            let Some(running) = &mut belongings.running else {
                continue;
            };
            let late = tick.saturating_sub(running.asked) >= PATIENCE;
            let mut again = tick.saturating_sub(running.sent) >= REPEAT;
            if late && running.request.is_requested() && !running.ask.withdrawn {
                running.ask.withdrawn = true;
                again = true;
                failed.push((*id, running.request.clone()));
                running.request.answer = false;
            }
            if again {
                running.sent = tick;
                self.keeper.say(ToKeeper::Ask(running.ask.clone()));
            }
            if late {
                belongings.is_stuck = true;
                let waiting = std::mem::take(&mut belongings.waiting);
                for request in waiting {
                    if request.is_requested() {
                        failed.push((*id, request));
                    } else {
                        belongings.waiting.push_back(request);
                    }
                }
            }
        }
        for id in unsynced {
            self.sync(id);
        }
        for (id, request) in failed {
            tracing::warn!(player = id.0, request = ?request.kind, "the keeper does not answer");
            self.finish(id, request, Err(Refusal::Failed));
        }
        self.remind_of_grants();
    }

    // ------------------------------------------------------------- answers

    /// The keeper has answered a request, or the same one of the core that the
    /// player came from.
    fn answered(
        &mut self,
        entity: EntityId,
        id: Uuid,
        result: Result<(), Refusal>,
        change: Option<Change>,
        repeated: bool,
    ) {
        let changes = change.map_or_else(Vec::new, |change| self.take_change(entity, change));
        let tick = self.tick;
        let Some(player) = self.players.get_mut(&entity) else {
            return;
        };
        let belongings = &mut player.character.belongings;
        let Some(mut running) = belongings.running.take_if(|r| r.ask.id == id) else {
            return self.recounted(entity, &changes, false);
        };
        belongings.is_stuck = false;
        running.by_story.extend(changes);
        match result {
            Ok(()) => {
                if repeated {
                    // What it has changed came with an answer that was lost.
                    self.sync(entity);
                }
                self.succeed(entity, running);
            }
            // The same request again: a new one could do it twice, if the first one is
            // done after all.
            Err(Refusal::Failed) if !running.request.is_requested() => {
                running.sent = (tick + PAUSE).saturating_sub(REPEAT);
                belongings.running = Some(running);
            }
            Err(Refusal::Stale) => {
                let seen = match &running.ask.act {
                    Act::Exchange(exchange) => exchange.seen,
                    _ => 0,
                };
                let outdated = seen == belongings.rev;
                belongings.waiting.push_front(running.request);
                if outdated && belongings.syncing.is_none() {
                    self.sync(entity);
                }
                self.recounted(entity, &running.by_story, false);
                self.recounted(entity, &running.others, false);
            }
            Err(refusal) => {
                self.recounted(entity, &running.by_story, false);
                self.recounted(entity, &running.others, false);
                self.finish(entity, running.request, Err(refusal));
                if refusal == Refusal::Failed && self.player(entity).is_some() {
                    // Perhaps because it has something else than this core thinks.
                    self.sync(entity);
                }
            }
        }
    }

    /// What a request has done is in place: the rest of it.
    fn succeed(&mut self, entity: EntityId, running: Running) {
        if let Kind::Gold { amount } = running.request.kind {
            self.send(entity, GameEvent::GoldLooted { amount });
        }
        let order = match &running.request.kind {
            Kind::Story { order } => Some(order.clone()),
            _ => None,
        };
        // Before the items are counted: a stage that is left now must not see
        // that they are gone.
        if let Some(order) = &order {
            self.complete_exchange(entity, order);
        }
        if let Some(template) = running.used {
            self.use_consumable(entity, template);
        }
        self.recounted(entity, &running.by_story, order.is_some());
        self.recounted(entity, &running.others, false);
        self.finish(entity, running.request, Ok(()));
    }

    /// Applies a change, unless it is known. Returns what the stories have to be
    /// told.
    fn take_change(&mut self, entity: EntityId, change: Change) -> Vec<super::stories::Recount> {
        let Some(player) = self.players.get_mut(&entity) else {
            return Vec::new();
        };
        let belongings = &mut player.character.belongings;
        let rev = change.rev;
        match belongings.after(change) {
            Ok(Some(after)) => {
                belongings.rev = rev;
                self.commit(entity, after)
            }
            Ok(None) => Vec::new(),
            Err(()) => {
                if belongings.syncing.is_none() {
                    self.sync(entity);
                }
                Vec::new()
            }
        }
    }

    /// Everything that a character has, and its trade.
    fn synced(&mut self, entity: EntityId, standing: Standing) {
        let Some(player) = self.players.get_mut(&entity) else {
            return;
        };
        let belongings = &mut player.character.belongings;
        belongings.syncing = None;
        if standing.rev >= belongings.rev {
            let items = standing.items.into_iter().map(Item::from);
            match Assets::of(items, standing.gold) {
                Ok(after) => {
                    belongings.rev = standing.rev;
                    let recounts = self.commit(entity, after);
                    self.tell_stories(entity, recounts, true);
                }
                Err(error) => {
                    tracing::error!(player = entity.0, %error, "what the keeper says makes no sense");
                }
            }
        }
        self.sync_deal(entity, standing.deal, standing.closed);
    }

    /// Tells the stories what has changed: not before the exchange that one waits
    /// for. `by_it`: that may be the reason.
    fn tell_stories(
        &mut self,
        entity: EntityId,
        recounts: Vec<super::stories::Recount>,
        by_it: bool,
    ) {
        let player = self.players.get_mut(&entity);
        let running = player.and_then(|p| p.character.belongings.running.as_mut());
        match running.filter(|r| matches!(r.request.kind, Kind::Story { .. })) {
            Some(running) if by_it => running.by_story.extend(recounts),
            Some(running) => running.others.extend(recounts),
            None => self.recounted(entity, &recounts, false),
        }
    }

    // ---------------------------------------------------------------- drops

    /// Has a reserved drop of this core put into somebody's bag. Whoever owns the
    /// character is told what it has then by the keeper.
    pub(super) fn grant(&mut self, drop: EntityId, player: EntityId, area: Option<u8>) {
        let Some(found) = self.drops.get(&drop) else {
            return;
        };
        let ask = Ask {
            id: found.drop_id,
            character: found.owner,
            // Loot needs no owner.
            epoch: 0,
            act: Act::Loot {
                item: found.template,
            },
            withdrawn: false,
        };
        self.keeper.say(ToKeeper::Ask(ask.clone()));
        let (asked, sent) = (self.tick, self.tick);
        let grant = Grant {
            drop,
            player,
            area,
            ask,
            asked,
            sent,
        };
        self.grants.insert(grant.ask.id, grant);
    }

    fn remind_of_grants(&mut self) {
        let tick = self.tick;
        let mut late = Vec::new();
        for grant in self.grants.values_mut() {
            let gives_up = !grant.ask.withdrawn && tick.saturating_sub(grant.asked) >= PATIENCE;
            if gives_up {
                grant.ask.withdrawn = true;
                late.push((grant.drop, grant.player, grant.area, grant.ask.character));
            }
            if gives_up || tick.saturating_sub(grant.sent) >= REPEAT {
                grant.sent = tick;
                self.keeper.say(ToKeeper::Ask(grant.ask.clone()));
            }
        }
        for (drop, player, area, character) in late {
            self.tell_picker(drop, player, area, character, ActionError::Busy);
        }
    }

    /// False if that was no drop of this map.
    fn granted(&mut self, drop: Uuid, result: Result<(), Refusal>) -> bool {
        let Some(grant) = self.grants.remove(&drop) else {
            return false;
        };
        match result {
            Ok(()) => {
                self.take_drop(grant.drop);
                if let Some(area) = grant.area {
                    self.post(area, Message::Picked { drop: grant.drop });
                }
            }
            Err(refusal) => {
                self.free_drop(grant.drop);
                let reason = match refusal {
                    Refusal::Loot(reason) => reason,
                    _ => ActionError::Busy,
                };
                // Otherwise it was told before.
                if !grant.ask.withdrawn {
                    self.tell_picker(
                        grant.drop,
                        grant.player,
                        grant.area,
                        grant.ask.character,
                        reason,
                    );
                }
            }
        }
        true
    }

    /// Tells a player, here or on another core, that it does not get a drop.
    pub(super) fn tell_picker(
        &mut self,
        drop: EntityId,
        player: EntityId,
        area: Option<u8>,
        character: Uuid,
        reason: ActionError,
    ) {
        self.answer_wish(drop);
        if self.player(player).is_some() {
            return self.pick_up_refused(player, reason);
        }
        // It may have crossed a border since.
        let now = self.ghosts.get(&player).map(|ghost| ghost.area);
        if let Some(area) = now.or(area) {
            self.post(
                area,
                Message::NotPicked {
                    drop,
                    player,
                    character,
                    reason,
                },
            );
        }
    }
}

impl Sim {
    /// Something from the keeper.
    pub(super) fn heed_keeper(&mut self, message: FromKeeper, now: Instant) {
        match message {
            FromKeeper::Entered {
                character,
                epoch,
                result,
            } => self.entered(character, epoch, result, now),
            FromKeeper::Answer {
                id,
                character,
                epoch,
                result,
                change,
                repeated,
            } => {
                if self.maps.iter_mut().any(|map| map.granted(id, result)) {
                    return;
                }
                let stay = self.stays.get(&character);
                if stay.is_none_or(|stay| stay.epoch != epoch) {
                    return;
                }
                let Some((map, entity)) = self.on_map(character) else {
                    return self.paid(character, id, result);
                };
                if result == Err(Refusal::NotOwner) {
                    // Asked again by the core that it goes to, or here if it stays.
                    if !self.is_crossing(character) {
                        tracing::warn!(%character, "request rejected: no longer the owner; unloading");
                        self.discard(character, DropReason::NotOwner);
                    }
                    return;
                }
                self.maps[map].answered(entity, id, result, change, repeated);
                self.run(character);
            }
            FromKeeper::Changed { character, change } => {
                if let Some((map, entity)) = self.on_map(character) {
                    let recounts = self.maps[map].take_change(entity, change);
                    self.maps[map].tell_stories(entity, recounts, false);
                    self.run(character);
                } else if let Some(stay) = self.stays.get_mut(&character) {
                    // Loot from before it left the last time, for example.
                    let Phase::Waiting {
                        character: waiting, ..
                    } = &mut stay.phase
                    else {
                        return;
                    };
                    let rev = change.rev;
                    if let Ok(Some(after)) = waiting.belongings.after(change) {
                        (waiting.belongings.assets, waiting.belongings.rev) = (after, rev);
                    }
                }
            }
            FromKeeper::Trade { character, news } => {
                if let Some((map, entity)) = self.on_map(character) {
                    match news {
                        TradeNews::Is(deal) => self.maps[map].deal_is(entity, deal),
                        TradeNews::Closed { deal, reason } => {
                            self.maps[map].deal_closed(entity, deal, reason)
                        }
                    }
                }
            }
        }
    }

    fn entered(
        &mut self,
        character: Uuid,
        epoch: i64,
        result: Result<Standing, EnterError>,
        now: Instant,
    ) {
        let Some(stay) = self.stays.get_mut(&character) else {
            return;
        };
        if stay.epoch != epoch {
            return;
        }
        match &mut stay.phase {
            Phase::Loading(loading) => {
                loading.standing = Some(result);
                self.loaded_all(character, now);
            }
            Phase::Waiting {
                character: waiting, ..
            } => {
                let belongings = result.ok().and_then(|s| super::Belongings::new(s).ok());
                if let Some(belongings) = belongings {
                    waiting.belongings = belongings;
                }
            }
            Phase::Active { map, entity, .. } => {
                let (map, entity) = (*map, *entity);
                match result {
                    Ok(standing) => {
                        self.maps[map].synced(entity, standing);
                        self.run(character);
                    }
                    Err(EnterError::NotOwner | EnterError::NotFound) => {
                        if !self.is_crossing(character) {
                            tracing::warn!(%character, epoch, "the keeper knows another owner; unloading");
                            self.discard(character, DropReason::NotOwner);
                        }
                    }
                    // It is asked again.
                    Err(error) => tracing::warn!(%character, ?error, "the keeper could not say"),
                }
            }
            Phase::Leaving(_) => {}
        }
    }

    /// The line to the keeper is new: whatever was on the old one may be lost.
    pub(super) fn keeper_is_back(&mut self) {
        let present = self.stays.iter().map(|(id, stay)| (*id, stay.epoch));
        let keeper = KeeperLine(self.outputs.keeper.clone());
        keeper.say(ToKeeper::Present(present.collect()));
        for (character, stay) in &self.stays {
            let fresh = matches!(stay.phase, Phase::Loading(_));
            match stay.phase {
                Phase::Active { map, entity, .. } => self.maps[map].sync(entity),
                Phase::Loading(_) | Phase::Waiting { .. } => keeper.say(ToKeeper::Enter {
                    character: *character,
                    epoch: stay.epoch,
                    fresh,
                }),
                Phase::Leaving(ref leaving) => {
                    for ask in &leaving.owed {
                        keeper.say(ToKeeper::Ask(ask.clone()));
                    }
                }
            }
        }
        for map in &mut self.maps {
            map.ask_all_again();
        }
    }
}

impl MapState {
    fn ask_all_again(&mut self) {
        let tick = self.tick;
        for player in self.players.values_mut() {
            if let Some(running) = &mut player.character.belongings.running {
                running.sent = tick;
                self.keeper.say(ToKeeper::Ask(running.ask.clone()));
            }
        }
        for grant in self.grants.values_mut() {
            grant.sent = tick;
            self.keeper.say(ToKeeper::Ask(grant.ask.clone()));
        }
    }
}

impl MapState {
    /// For a character from another core: brings everything up to date, and asks
    /// again what that core was not told.
    pub(super) fn ask_after_arrival(&mut self, entity: EntityId) {
        self.sync(entity);
        let player = self.players.get(&entity);
        let running = player.and_then(|p| p.character.belongings.running.as_ref());
        if let Some(running) = running {
            self.keeper.say(ToKeeper::Ask(running.ask.clone()));
        }
    }
}
