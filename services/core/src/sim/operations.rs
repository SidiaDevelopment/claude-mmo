//! Operations on items and gold: each is planned with the `rules` crate,
//! written to the database in one transaction, and only after the commit
//! applied in memory and announced.

use std::time::Instant;

use gamedata::{GameData, ItemKind};
use protocol::{
    ActionError, ActionKind, EntityId, GameEvent, GameRequest, ItemError, ItemId, ItemRequest,
    LogoutCancel, LogoutEvent, ServerMsg, ShopError, StoryId, TradeClosed, TradeError, TradeEvent,
};
use rpc::core::DropReason;
use rules::{Change, Inventory, Operation, Place, Reason, RuleError, TemplateRules};
use uuid::Uuid;

use super::attributes::Attributes;
use super::belongings::{differences, Assets, Check, Kind, Request, Running, MAX_GOLD};
use super::map::{ticks, weapon, MapState};
use super::stories::{recount, Recount};
use super::view::Audience;
use super::{Phase, Sim};
use crate::persistence::{Job, PickedDrop, StayId};
use crate::store::{GoldChange, GoldReason, ItemChange, Progress, StoreError, Truth, Write};

/// Earned gold is written again if that fails, but not for ever.
const GOLD_ATTEMPTS: u8 = 5;
/// Requests of one character that may be refused at once.
const MAX_REFUSED: usize = 64;

/// Everything an operation of one character changes.
#[derive(Debug)]
pub(super) struct Plan {
    pub op: Uuid,
    pub changes: Vec<Change>,
    pub gold: i64,
    pub gold_reason: GoldReason,
    /// The exchange of a story writes this as well.
    pub progress: Option<Progress>,
}

impl From<rules::Plan> for Plan {
    fn from(plan: rules::Plan) -> Self {
        Self {
            op: plan.op_id,
            changes: plan.changes,
            gold: 0,
            gold_reason: GoldReason::Loot,
            progress: None,
        }
    }
}

/// Why an operation is not done, in the words of its answer.
#[derive(Debug, Clone, Copy)]
pub(super) enum Refusal {
    Item(ItemError),
    PickUp(ActionError),
    Shop(ShopError),
    Trade(TradeError),
    /// Something is missing, or there is no room.
    Story,
    /// It could not be written.
    Failed,
}

pub(super) fn template_rules(data: &GameData, template: ItemId) -> TemplateRules {
    let item = data.items.get(template);
    TemplateRules {
        equipment_slot: item.and_then(|i| i.kind.equip_slot()),
        max_stack: item.map_or(1, |i| i.max_stack),
    }
}

fn operation(request: &ItemRequest) -> Operation {
    match *request {
        ItemRequest::MoveInBag { item, to_slot } => Operation::MoveInBag { item, to_slot },
        ItemRequest::Equip { item } => Operation::Equip { item },
        ItemRequest::Unequip { item } => Operation::Unequip { item },
        ItemRequest::Destroy { item } => Operation::Destroy { item },
        ItemRequest::Use { item } => Operation::Use { item },
    }
}

fn item_error(error: RuleError) -> ItemError {
    match error {
        RuleError::NoSuchItem => ItemError::NoSuchItem,
        RuleError::InvalidSlot => ItemError::InvalidSlot,
        RuleError::NotEquippable => ItemError::NotEquippable,
        RuleError::WrongLocation => ItemError::WrongLocation,
        RuleError::BagFull => ItemError::BagFull,
        // Part of an open trade offer.
        RuleError::Locked => ItemError::Busy,
        RuleError::InvalidQuantity | RuleError::Inconsistent => ItemError::Failed,
    }
}

impl Assets {
    /// What this becomes with a plan. None if the plan does not fit.
    fn with(&self, plan: &Plan) -> Option<Self> {
        let mut after = self.clone();
        after.inventory.apply(&plan.changes).ok()?;
        after.gold = self
            .gold
            .checked_add_signed(plan.gold)
            .filter(|gold| *gold <= MAX_GOLD)?;
        Some(after)
    }
}

impl MapState {
    /// Checks the request whose turn it is. `Ok(None)` if it needs no write.
    fn plan(&mut self, entity: EntityId, kind: &Kind) -> Result<Option<Plan>, Refusal> {
        match kind {
            Kind::Item { op, .. } => self.plan_item(entity, op).map_err(Refusal::Item),
            Kind::PickUp { drop } => self
                .plan_pick_up(entity, *drop)
                .map(Some)
                .map_err(Refusal::PickUp),
            Kind::Shop { op, .. } => self
                .plan_shopping(entity, op)
                .map(Some)
                .map_err(Refusal::Shop),
            Kind::Gold { op, amount, .. } => Ok(Some(Plan {
                op: *op,
                changes: Vec::new(),
                gold: i64::from(*amount),
                gold_reason: GoldReason::Loot,
                progress: None,
            })),
            Kind::Offer { deal, items, gold } => self
                .set_offer(entity, *deal, items, *gold)
                .map(|()| None)
                .map_err(Refusal::Trade),
            Kind::Confirm { deal, version } => self
                .confirm(entity, *deal, *version)
                .map(|()| None)
                .map_err(Refusal::Trade),
            Kind::Story { order } => self.plan_exchange(entity, order).map(Some),
            Kind::Trade => Ok(None),
        }
    }

    fn plan_item(
        &self,
        entity: EntityId,
        request: &ItemRequest,
    ) -> Result<Option<Plan>, ItemError> {
        let data = &self.data;
        let player = self.player(entity).ok_or(ItemError::WrongState)?;
        let inventory = player.character.belongings.inventory();
        if let ItemRequest::Use { item } = request {
            if player.is_dead() {
                return Err(ItemError::WrongState);
            }
            let item = inventory.get(*item).ok_or(ItemError::NoSuchItem)?;
            let kind = data.items.get(item.template).map(|i| i.kind);
            if kind != Some(ItemKind::Consumable) {
                return Err(ItemError::NotUsable);
            }
            if self.tick < player.fighter.potion_ready {
                return Err(ItemError::OnCooldown);
            }
        }
        let plan = inventory
            .plan(Uuid::new_v4(), operation(request), |t| {
                template_rules(data, t)
            })
            .map_err(item_error)?;
        Ok((!plan.changes.is_empty()).then(|| plan.into()))
    }

    fn plan_pick_up(&mut self, entity: EntityId, drop: PickedDrop) -> Result<Plan, ActionError> {
        let data = self.data.clone();
        let gone = ActionError::InvalidTarget;
        let template = self.drop_template(drop).ok_or(gone)?;
        let inventory = self
            .player(entity)
            .ok_or(gone)?
            .character
            .belongings
            .inventory();
        let plan = inventory.plan_add(
            drop.drop_id,
            template,
            1,
            Reason::Loot,
            |t| template_rules(&data, t),
            || drop.drop_id,
        );
        match plan {
            Ok(plan) => Ok(plan.into()),
            Err(RuleError::BagFull) => Err(ActionError::BagFull),
            // An earlier pick-up did succeed, though its answer was lost.
            Err(_) => {
                self.take_drop(drop);
                Err(gone)
            }
        }
    }

    /// Replaces what a player has by what is committed now, and tells
    /// everybody concerned. The caller tells the stories what has changed.
    fn commit(&mut self, entity: EntityId, mut after: Assets) -> Vec<Recount> {
        let data = self.data.clone();
        let Some(player) = self.players.get_mut(&entity) else {
            return Vec::new();
        };
        let character = &mut player.character;
        let before = Attributes::of(character, &data);
        let old = &character.belongings.assets;
        // What is offered in a trade stays locked, as far as it still exists.
        let locked: Vec<Uuid> = old.inventory.items().map(|i| i.id).collect();
        let locked = locked
            .into_iter()
            .filter(|id| old.inventory.is_locked(*id) && after.inventory.get(*id).is_some())
            .collect::<Vec<_>>();
        let _ = after.inventory.set_locked(locked);
        let (upserts, removed) = differences(&old.inventory, &after.inventory);
        let gold_changed = old.gold != after.gold;
        let recounts = recount(&old.inventory, &after.inventory);
        let worn = |i: &Inventory| -> Vec<_> {
            let equipped = i.items().filter(|i| matches!(i.place, Place::Equipped(_)));
            equipped.map(|i| (i.place, i.template)).collect()
        };
        let old_worn = worn(&old.inventory);
        let equipment_changed = old_worn != worn(&after.inventory);
        let old_weapon = weapon(character);
        character.belongings.assets = after;
        player.hints.stale = true;

        let attributes = Attributes::of(character, &data);
        character.hp = character.hp.min(attributes.max_hp);
        character.mana = character.mana.min(attributes.max_mana);
        let hp = character.hp;
        let new_weapon = weapon(character);
        let items_changed = !upserts.is_empty() || !removed.is_empty();
        if items_changed {
            let event = GameEvent::InventoryChanged { upserts, removed };
            player.send(&ServerMsg::Game(event));
        }
        if equipment_changed || gold_changed {
            player.send_stats(&data);
        }
        if attributes.max_hp != before.max_hp {
            let max_hp = attributes.max_hp;
            let health = GameEvent::Health {
                id: entity,
                hp,
                max_hp,
            };
            self.tell(Audience::near(entity), health);
        }
        if new_weapon != old_weapon {
            let appearance = GameEvent::Appearance {
                id: entity,
                weapon: new_weapon,
            };
            self.tell(Audience::Others(entity), appearance);
        }
        recounts
    }

    /// The effect of a consumable, one unit of which has just been used up.
    fn use_consumable(&mut self, entity: EntityId, template: ItemId) {
        let data = self.data.clone();
        let ready = self.tick + ticks(data.game.economy.potion_cooldown_ms);
        let (Some(item), Some(player)) = (data.items.get(template), self.players.get_mut(&entity))
        else {
            return;
        };
        player.fighter.potion_ready = ready;
        // Dying in the meantime wastes it.
        if player.is_dead() {
            return;
        }
        if item.restore_mana > 0 {
            let max_mana = Attributes::of(&player.character, &data).max_mana;
            let mana = player.character.mana.saturating_add(item.restore_mana);
            player.character.mana = mana.min(max_mana);
            player.stats_changed = true;
        }
        if item.heal > 0 {
            self.heal(entity, item.heal);
        }
    }

    /// Answers a request and settles the drop it was about.
    fn finish(&mut self, entity: EntityId, request: Request, outcome: Result<(), Refusal>) {
        let event = match (request.kind, outcome) {
            (Kind::Item { req, .. }, outcome) => GameEvent::ItemResult {
                req,
                result: outcome.map_err(|refusal| match refusal {
                    Refusal::Item(error) => error,
                    _ => ItemError::Failed,
                }),
            },
            (Kind::Shop { req, .. }, outcome) => GameEvent::ShopResult {
                req,
                result: outcome.map_err(|refusal| match refusal {
                    Refusal::Shop(error) => error,
                    _ => ShopError::Failed,
                }),
            },
            (Kind::PickUp { drop }, Ok(())) => {
                self.take_drop(drop);
                return;
            }
            (Kind::PickUp { drop }, Err(refusal)) => {
                self.free_drop(drop);
                let reason = match refusal {
                    Refusal::PickUp(error) => error,
                    _ => ActionError::Busy,
                };
                GameEvent::ActionRejected {
                    action: ActionKind::PickUp,
                    reason,
                }
            }
            (Kind::Offer { .. } | Kind::Confirm { .. }, Err(refusal)) => {
                let reason = match refusal {
                    Refusal::Trade(error) => error,
                    _ => TradeError::Busy,
                };
                GameEvent::Trade(TradeEvent::Rejected { reason })
            }
            (Kind::Trade, outcome) => {
                let reason = match outcome {
                    Ok(()) => TradeClosed::Completed,
                    Err(_) => TradeClosed::Failed,
                };
                GameEvent::Trade(TradeEvent::Closed { reason })
            }
            (Kind::Story { .. }, outcome) => return self.exchanged(entity, outcome),
            // Announced already, or nothing to say.
            (Kind::Gold { .. } | Kind::Offer { .. } | Kind::Confirm { .. }, _) => return,
        };
        if request.answer {
            self.send(entity, event);
        }
    }

    pub(super) fn pick_up_refused(&self, entity: EntityId, reason: ActionError) {
        let action = ActionKind::PickUp;
        self.send(entity, GameEvent::ActionRejected { action, reason });
    }

    pub(super) fn send(&self, entity: EntityId, event: GameEvent) {
        if let Some(player) = self.player(entity) {
            player.send(&ServerMsg::Game(event));
        }
    }

    /// Answers a request without looking at it.
    fn refuse(&self, entity: EntityId, request: GameRequest, busy: bool) {
        let action_error = if busy {
            ActionError::Busy
        } else {
            ActionError::WrongState
        };
        let reject = |action| GameEvent::ActionRejected {
            action,
            reason: action_error,
        };
        let event = match request {
            GameRequest::StopAttack
            | GameRequest::CancelLogout
            | GameRequest::Talk { .. }
            | GameRequest::TalkContinue
            | GameRequest::TalkChoose { .. }
            | GameRequest::TalkLeave
            | GameRequest::Use { .. }
            | GameRequest::AnswerQuest { .. } => return,
            // The countdown would end with the map.
            GameRequest::Logout => GameEvent::Logout(LogoutEvent::Cancelled {
                reason: LogoutCancel::MapChange,
            }),
            GameRequest::StartAttack { .. } => reject(ActionKind::StartAttack),
            GameRequest::UseSkill { .. } => reject(ActionKind::UseSkill),
            GameRequest::PickUp { .. } => reject(ActionKind::PickUp),
            GameRequest::Respawn => reject(ActionKind::Respawn),
            GameRequest::Item { req, .. } => GameEvent::ItemResult {
                req,
                result: Err(if busy {
                    ItemError::Busy
                } else {
                    ItemError::WrongState
                }),
            },
            GameRequest::Shop { req, .. } => GameEvent::ShopResult {
                req,
                result: Err(if busy {
                    ShopError::Busy
                } else {
                    ShopError::WrongState
                }),
            },
            GameRequest::Trade(_) => GameEvent::Trade(TradeEvent::Rejected {
                reason: if busy {
                    TradeError::Busy
                } else {
                    TradeError::WrongState
                },
            }),
        };
        self.send(entity, event);
    }
}

impl Sim {
    /// The committed items of a character on the map.
    pub fn inventory(&self, character: Uuid) -> Option<&Inventory> {
        let (map, entity) = self.on_map(character)?;
        let player = self.maps[map].player(entity)?;
        Some(player.character.belongings.inventory())
    }

    /// A quest of a character on the map. None if it was never begun.
    pub fn quest(&self, character: Uuid, story: StoryId) -> Option<&story::Quest> {
        let (map, entity) = self.on_map(character)?;
        let player = self.maps[map].player(entity)?;
        player.character.stories.now.quests.get(story)
    }

    /// A variable of a story, 0 until it is set.
    pub fn story_var(&self, character: Uuid, story: StoryId, var: story::VarId) -> Option<i32> {
        let (map, entity) = self.on_map(character)?;
        let vars = &self.maps[map].player(entity)?.character.stories.now.vars;
        Some(vars.get(&(story, var)).copied().unwrap_or(0))
    }

    /// The committed gold of a character on the map.
    /// What somebody thinks of a character on the map.
    pub fn regard(&self, character: Uuid, who: story::Who) -> Option<i32> {
        let (map, entity) = self.on_map(character)?;
        let state = &self.maps[map].player(entity)?.character.stories;
        Some(state.now.regards.get(&who).copied().unwrap_or(0))
    }

    pub fn gold(&self, character: Uuid) -> Option<u64> {
        let (map, entity) = self.on_map(character)?;
        let player = self.maps[map].player(entity)?;
        Some(player.character.belongings.gold())
    }

    /// Handles a request of the session attached to a player.
    pub(super) fn request(
        &mut self,
        character: Uuid,
        map: usize,
        entity: EntityId,
        request: GameRequest,
    ) {
        let state = &mut self.maps[map];
        // On the way to another map nothing can be done any more.
        if state.player(entity).is_none_or(|p| p.frozen) {
            return state.refuse(entity, request, false);
        }
        let (action, result) = match request {
            GameRequest::StartAttack { target } => {
                (ActionKind::StartAttack, state.start_attack(entity, target))
            }
            GameRequest::StopAttack => return state.stop_attack(entity),
            GameRequest::Logout => return state.start_logout(entity),
            GameRequest::CancelLogout => {
                return state.cancel_logout(entity, LogoutCancel::Requested)
            }
            GameRequest::Talk { target } => {
                state.begin_talk(entity, target);
                return self.run(character);
            }
            GameRequest::TalkContinue => {
                state.continue_talk(entity);
                return self.run(character);
            }
            GameRequest::TalkChoose { option } => {
                state.choose_talk(entity, option);
                return self.run(character);
            }
            GameRequest::TalkLeave => return state.end_talk(entity, None),
            GameRequest::Use { object } => {
                state.use_object(entity, object);
                return self.run(character);
            }
            GameRequest::AnswerQuest { story, accept } => {
                state.answer_offer(entity, story, accept);
                return self.run(character);
            }
            GameRequest::UseSkill { skill, target } => {
                (ActionKind::UseSkill, state.use_skill(entity, skill, target))
            }
            GameRequest::Respawn => (ActionKind::Respawn, state.respawn_player(entity)),
            GameRequest::PickUp { drop } => {
                // One of another core has to come here first.
                match state.fetch_drop(entity, drop) {
                    None => self.pick_up(map, entity, drop),
                    Some(Ok(())) => {}
                    Some(Err(reason)) => state.pick_up_refused(entity, reason),
                }
                return self.run(character);
            }
            GameRequest::Item { req, op } => {
                if !state.enqueue(
                    entity,
                    Kind::Item {
                        req,
                        op: op.clone(),
                    },
                ) {
                    state.refuse(entity, GameRequest::Item { req, op }, true);
                }
                return self.run(character);
            }
            GameRequest::Shop { req, op } => {
                if !state.enqueue(
                    entity,
                    Kind::Shop {
                        req,
                        op: op.clone(),
                    },
                ) {
                    state.refuse(entity, GameRequest::Shop { req, op }, true);
                }
                return self.run(character);
            }
            GameRequest::Trade(request) => {
                if let Err(reason) = state.trade_request(entity, request) {
                    state.send(entity, GameEvent::Trade(TradeEvent::Rejected { reason }));
                }
                return self.run(character);
            }
        };
        if let Err(reason) = result {
            state.send(entity, GameEvent::ActionRejected { action, reason });
        }
        self.run(character);
    }

    /// Lets a player pick up a drop of this core, as soon as nothing else is being written.
    pub(super) fn pick_up(&mut self, map: usize, entity: EntityId, drop: EntityId) {
        let state = &mut self.maps[map];
        let reserved = state.reserve_drop(entity, drop);
        let queued = reserved.and_then(|drop| {
            let drop = PickedDrop { map, ..drop };
            if state.enqueue(entity, Kind::PickUp { drop }) {
                return Ok(());
            }
            state.free_drop(drop);
            Err(ActionError::Busy)
        });
        if let Err(reason) = queued {
            state.pick_up_refused(entity, reason);
        }
    }

    /// Queues the gold earned in this tick.
    pub(super) fn collect_earnings(&mut self) {
        for map in 0..self.maps.len() {
            for earned in std::mem::take(&mut self.maps[map].earned) {
                let Some((at, entity)) = self.on_map(earned.character) else {
                    continue;
                };
                if let Some(player) = self.maps[at].player_mut(entity).filter(|_| at == map) {
                    player.character.belongings.earn(earned.amount);
                    self.run(earned.character);
                }
            }
        }
    }

    /// Starts waiting operations until one has to be written.
    pub(super) fn run(&mut self, character: Uuid) {
        let Some((map, entity)) = self.on_map(character) else {
            return;
        };
        // Everything waits for the core that it goes to, or until it stays after all.
        if self.is_crossing(character) {
            return;
        }
        let mut refused = 0;
        loop {
            let state = &mut self.maps[map];
            // Stories that go round in circles must not hold up the world.
            if refused >= MAX_REFUSED {
                state.stirred.push(character);
                return;
            }
            let Some(player) = state.player_mut(entity) else {
                return;
            };
            let belongings = &mut player.character.belongings;
            if belongings.running.is_some() {
                return;
            }
            let Some(request) = belongings.waiting.pop_front() else {
                return self.idle(character, map, entity);
            };
            match state.plan(entity, &request.kind) {
                Err(refusal) => {
                    refused += 1;
                    state.finish(entity, request, Err(refusal));
                }
                Ok(None) => state.finish(entity, request, Ok(())),
                Ok(Some(plan)) => {
                    if self.start_write(character, map, entity, request, plan) {
                        return;
                    }
                }
            }
        }
    }

    /// Nothing is being written for the character and nothing waits: the
    /// moment for what needs its belongings to be settled.
    fn idle(&mut self, character: Uuid, map: usize, entity: EntityId) {
        if self.is_transferring(character) {
            // An exchange that is to be tried again is not done either.
            let player = self.maps[map].player(entity);
            if player.is_some_and(|p| p.character.stories.pending.is_none()) {
                self.save_for_transfer(character);
            }
        } else {
            self.try_trade(map, entity);
        }
    }

    /// False if the plan is impossible after all.
    fn start_write(
        &mut self,
        character: Uuid,
        map: usize,
        entity: EntityId,
        request: Request,
        plan: Plan,
    ) -> bool {
        let Some((stay, epoch)) = self.stay_id(character) else {
            return false;
        };
        let state = &mut self.maps[map];
        let Some(player) = state.player_mut(entity) else {
            return false;
        };
        let belongings = &mut player.character.belongings;
        let Some(after) = belongings.assets.with(&plan) else {
            tracing::error!(%character, ?plan, "an operation is not possible");
            state.finish(entity, request, Err(Refusal::Failed));
            return false;
        };
        let balance_after = i64::try_from(after.gold).unwrap_or(i64::MAX);
        let drop = match request.kind {
            Kind::PickUp { drop } => Some(drop),
            _ => None,
        };
        belongings.running = Some(Running {
            op: plan.op,
            request,
            after,
            check: None,
            repeated: false,
            rev: plan.progress.as_ref().map(|p| p.rev),
        });
        let gold = (plan.gold != 0).then_some(GoldChange {
            character,
            delta: plan.gold,
            balance_after,
            reason: plan.gold_reason,
            counterparty: None,
        });
        let items = plan.changes.into_iter().map(|change| ItemChange {
            owner: character,
            previous_owner: None,
            change,
        });
        let write = Write {
            op: plan.op,
            owners: vec![(character, epoch)],
            items: items.collect(),
            gold: gold.into_iter().collect(),
            progress: plan.progress.map(|progress| (character, progress)),
        };
        self.submit(Job::Write {
            stays: vec![stay],
            write,
            drop,
        });
        true
    }

    /// The database has answered a write.
    pub(super) fn written(
        &mut self,
        stays: Vec<StayId>,
        op: Uuid,
        drop: Option<PickedDrop>,
        result: Result<(), StoreError>,
        now: Instant,
    ) {
        let shared = stays.len() > 1;
        for stay in stays {
            let present = self.written_for(stay, op, &result, shared, now);
            // The character has left meanwhile; only the drop is still here.
            // If the outcome is unknown the drop stays: should it have been
            // picked up, the database refuses to do it again.
            if let Some(drop) = drop.filter(|_| !present) {
                match result {
                    Ok(()) | Err(StoreError::AlreadyWritten) => self.maps[drop.map].take_drop(drop),
                    Err(_) => self.maps[drop.map].free_drop(drop),
                }
            }
        }
    }

    /// False if the character does not wait for this result any more.
    fn written_for(
        &mut self,
        stay: StayId,
        op: Uuid,
        result: &Result<(), StoreError>,
        shared: bool,
        now: Instant,
    ) -> bool {
        let character = stay.character;
        let Some((map, entity)) = self.on_map(character).filter(|_| self.is_current(stay)) else {
            return false;
        };
        let state = &mut self.maps[map];
        let Some(player) = state.player_mut(entity) else {
            return false;
        };
        let belongings = &mut player.character.belongings;
        let Some(mut running) = belongings.running.take_if(|r| r.op == op) else {
            return false;
        };
        match result {
            Ok(()) => {
                self.succeed(map, entity, running, None);
                self.run(character);
                return true;
            }
            Err(StoreError::Unavailable(error))
                if !matches!(running.request.kind, Kind::Gold { .. }) =>
            {
                tracing::warn!(%character, %error, "operation failed");
                state.finish(entity, running.request, Err(Refusal::Failed));
                self.run(character);
                return true;
            }
            // Of a trade, this only says that one of the two is lost.
            Err(StoreError::NotOwner | StoreError::NotFound) if !shared => {
                tracing::warn!(%character, "operation rejected: no longer the owner; unloading");
                if let Kind::PickUp { drop } = running.request.kind {
                    state.free_drop(drop);
                }
                self.discard(character, DropReason::NotOwner);
                return true;
            }
            Err(error) => {
                running.repeated = matches!(error, StoreError::AlreadyWritten);
                tracing::warn!(%character, %error, "reading what is stored");
            }
        }
        running.check = Some(Check::new(now));
        belongings.running = Some(running);
        self.start_checks(now);
        true
    }

    /// An operation is committed: `truth` if that was read back, otherwise
    /// what was planned.
    fn succeed(&mut self, map: usize, entity: EntityId, running: Running, truth: Option<Assets>) {
        let state = &mut self.maps[map];
        let used = match &running.request.kind {
            Kind::Item {
                op: ItemRequest::Use { item },
                ..
            } => state.player(entity).and_then(|p| {
                let item = p.character.belongings.inventory().get(*item)?;
                Some(item.template)
            }),
            _ => None,
        };
        if let Kind::Gold { amount, .. } = running.request.kind {
            if !running.repeated {
                state.send(entity, GameEvent::GoldLooted { amount });
            }
        }
        let recounts = state.commit(entity, truth.unwrap_or(running.after));
        let order = match &running.request.kind {
            Kind::Story { order } => Some(order.clone()),
            _ => None,
        };
        // Before the items are counted: a stage that is left now must not see
        // that they are gone.
        if let Some(order) = &order {
            state.complete_exchange(entity, order);
        }
        if let Some(template) = used {
            state.use_consumable(entity, template);
        }
        state.recounted(entity, &recounts, order.is_some());
        state.finish(entity, running.request, Ok(()));
    }

    /// Reads what is stored for characters with an operation of unknown
    /// outcome.
    pub(super) fn start_checks(&mut self, now: Instant) {
        let mut jobs = Vec::new();
        for (character, stay) in &self.stays {
            let Phase::Active { map, entity, .. } = stay.phase else {
                continue;
            };
            let Some(player) = self.maps[map].player_mut(entity) else {
                continue;
            };
            let Some(running) = player.character.belongings.running.as_mut() else {
                continue;
            };
            if running.check.as_mut().is_some_and(|c| c.start(now)) {
                jobs.push(Job::Truth {
                    stay: StayId {
                        character: *character,
                        instance: stay.instance,
                    },
                    epoch: stay.epoch,
                    op: running.op,
                });
            }
        }
        for job in jobs {
            self.submit(job);
        }
    }

    pub(super) fn truth_read(
        &mut self,
        stay: StayId,
        op: Uuid,
        result: Result<Truth, StoreError>,
        now: Instant,
    ) {
        let character = stay.character;
        let Some((map, entity)) = self.on_map(character).filter(|_| self.is_current(stay)) else {
            return;
        };
        let Some(player) = self.maps[map].player_mut(entity) else {
            return;
        };
        let belongings = &mut player.character.belongings;
        let Some(mut running) = belongings.running.take_if(|r| r.op == op) else {
            return;
        };
        let restored = match result {
            Ok(truth) => Assets::restore(truth.possessions)
                .map(|assets| match running.rev {
                    // Nothing else is written meanwhile, so nothing else can
                    // have this number.
                    Some(rev) => (assets, truth.progress_rev == rev),
                    None => (assets, truth.written),
                })
                .map_err(|e| e.to_string()),
            Err(StoreError::NotOwner | StoreError::NotFound) => {
                self.discard(character, DropReason::NotOwner);
                return;
            }
            Err(error) => Err(error.to_string()),
        };
        let (truth, written) = match restored {
            Ok(restored) => restored,
            Err(error) => {
                tracing::warn!(%character, %error, "could not read what is stored; trying again");
                if let Some(check) = &mut running.check {
                    check.failed(now);
                }
                belongings.running = Some(running);
                return;
            }
        };
        if written && (!running.repeated || running.rev.is_some()) {
            self.succeed(map, entity, running, Some(truth));
        } else if written {
            // Done long ago, and announced or seen on entering.
            let state = &mut self.maps[map];
            let recounts = state.commit(entity, truth);
            state.recounted(entity, &recounts, false);
            if let Kind::PickUp { drop } = running.request.kind {
                state.take_drop(drop);
            }
            let gone = Refusal::PickUp(ActionError::InvalidTarget);
            state.finish(entity, running.request, Err(gone));
        } else {
            let state = &mut self.maps[map];
            let recounts = state.commit(entity, truth);
            state.recounted(entity, &recounts, false);
            self.failed(map, entity, running.request);
        }
        self.run(character);
    }

    /// An operation is known not to have been written.
    fn failed(&mut self, map: usize, entity: EntityId, mut request: Request) {
        let state = &mut self.maps[map];
        if let Kind::Gold { failures, .. } = &mut request.kind {
            *failures += 1;
            if *failures < GOLD_ATTEMPTS {
                if let Some(player) = state.player_mut(entity) {
                    player.character.belongings.waiting.push_front(request);
                }
                return;
            }
            tracing::error!(?request, "giving up on writing earned gold");
        }
        state.finish(entity, request, Err(Refusal::Failed));
    }
}

impl MapState {
    /// False if too many requests are waiting already.
    pub(super) fn enqueue(&mut self, entity: EntityId, kind: Kind) -> bool {
        self.player_mut(entity)
            .is_some_and(|p| p.character.belongings.enqueue(kind))
    }
}
