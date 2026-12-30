//! Requests about items and gold: each is checked as far as it depends on the
//! world (who is near, alive, ready), asked of the keeper, and announced when the
//! keeper has answered. See [`super::keeper`] for the asking.

use gamedata::ItemKind;
use keeping::{Act, Refusal};
use protocol::{
    ActionError, ActionKind, EntityId, GameEvent, GameRequest, ItemError, ItemId, ItemRequest,
    LogoutCancel, LogoutEvent, ServerMsg, ShopError, StoryId, TradeError, TradeEvent,
};
use rules::{Inventory, Place};
use uuid::Uuid;

use super::attributes::Attributes;
use super::belongings::{differences, Assets, Kind, Request};
use super::map::{ticks, weapon, MapState};
use super::stories::{recount, Recount};
use super::view::Audience;
use super::Sim;

/// Requests of one character that may be refused at once.
const MAX_REFUSED: usize = 64;

/// What the keeper is asked for, and the consumable that is used up by it.
type Asked = (Act, Option<ItemId>);

impl MapState {
    /// Checks the request whose turn it is.
    fn plan(&mut self, entity: EntityId, kind: &Kind) -> Result<Asked, Refusal> {
        let act = match kind {
            Kind::Item { op, .. } => return self.plan_item(entity, op).map_err(Refusal::Item),
            Kind::Shop { op, .. } => self.plan_shopping(entity, op).map_err(Refusal::Shop)?,
            Kind::Gold { amount } => Act::Earn { gold: *amount },
            Kind::Story { order } => self.plan_exchange(entity, order)?,
            Kind::Invite { partner } => Act::Invite { partner: *partner },
            Kind::Accept { deal } => Act::Accept { deal: *deal },
            Kind::Offer { deal, items, gold } => Act::Offer {
                deal: *deal,
                items: items.clone(),
                gold: *gold,
            },
            Kind::Confirm { deal, version } => Act::Confirm {
                deal: *deal,
                version: *version,
            },
        };
        Ok((act, None))
    }

    fn plan_item(&self, entity: EntityId, request: &ItemRequest) -> Result<Asked, ItemError> {
        let player = self.player(entity).ok_or(ItemError::WrongState)?;
        let mut used = None;
        if let ItemRequest::Use { item } = request {
            if player.is_dead() {
                return Err(ItemError::WrongState);
            }
            let inventory = player.character.belongings.inventory();
            let item = inventory.get(*item).ok_or(ItemError::NoSuchItem)?;
            let kind = self.data.items.get(item.template).map(|i| i.kind);
            if kind != Some(ItemKind::Consumable) {
                return Err(ItemError::NotUsable);
            }
            if self.tick < player.fighter.potion_ready {
                return Err(ItemError::OnCooldown);
            }
            used = Some(item.template);
        }
        Ok((Act::Item(request.clone()), used))
    }

    /// Replaces what a player has by what the keeper says, and tells everybody
    /// concerned. The caller tells the stories what has changed.
    pub(super) fn commit(&mut self, entity: EntityId, after: Assets) -> Vec<Recount> {
        let data = self.data.clone();
        let Some(player) = self.players.get_mut(&entity) else {
            return Vec::new();
        };
        let character = &mut player.character;
        let before = Attributes::of(character, &data);
        let old = &character.belongings.assets;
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
    pub(super) fn use_consumable(&mut self, entity: EntityId, template: ItemId) {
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

    /// Answers a request.
    pub(super) fn finish(
        &mut self,
        entity: EntityId,
        request: Request,
        outcome: Result<(), Refusal>,
    ) {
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
            (
                Kind::Invite { .. }
                | Kind::Accept { .. }
                | Kind::Offer { .. }
                | Kind::Confirm { .. },
                Err(refusal),
            ) => {
                let reason = match refusal {
                    Refusal::Trade(error) => error,
                    _ => TradeError::Busy,
                };
                GameEvent::Trade(TradeEvent::Rejected { reason })
            }
            (Kind::Story { .. }, outcome) => return self.exchanged(entity, outcome),
            // Announced already, or nothing to say.
            _ => return,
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
    /// The items of a character on the map.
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

    /// What somebody thinks of a character on the map.
    pub fn regard(&self, character: Uuid, who: story::Who) -> Option<i32> {
        let (map, entity) = self.on_map(character)?;
        let state = &self.maps[map].player(entity)?.character.stories;
        Some(state.now.regards.get(&who).copied().unwrap_or(0))
    }

    /// The gold of a character on the map.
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
                // For one of another core, that core asks the keeper.
                let picked = match state.fetch_drop(entity, drop) {
                    None => state.pick_up(entity, drop),
                    Some(asked) => asked,
                };
                (ActionKind::PickUp, picked)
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

    /// Has the keeper asked for the next waiting request, if it is not busy with an
    /// earlier one of the character.
    pub(super) fn run(&mut self, character: Uuid) {
        let Some((map, entity)) = self.on_map(character) else {
            return;
        };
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
            // What a story does is worked out with everything the character has.
            let next = belongings.waiting.front().map(|request| &request.kind);
            let blind = belongings.syncing.is_some() && matches!(next, Some(Kind::Story { .. }));
            if belongings.running.is_some() || blind {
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
                Ok((act, used)) => return state.ask(entity, request, act, used),
            }
        }
    }

    /// Nothing is being written for the character and nothing waits: the
    /// moment for what needs its belongings to be settled.
    fn idle(&mut self, character: Uuid, map: usize, entity: EntityId) {
        if self.is_transferring(character) {
            let player = self.maps[map].player(entity);
            if player.is_some_and(|p| p.character.stories.pending.is_none()) {
                self.save_for_transfer(character);
            }
        }
    }
}

impl MapState {
    /// False if too many requests are waiting already.
    pub(super) fn enqueue(&mut self, entity: EntityId, kind: Kind) -> bool {
        self.player_mut(entity)
            .is_some_and(|p| p.character.belongings.enqueue(kind))
    }
}
