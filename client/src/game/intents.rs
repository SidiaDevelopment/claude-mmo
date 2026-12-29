//! What the player wants to do. Everything becomes a request to the server;
//! what it would certainly refuse is explained at once instead.

use character::steps::heading;
use protocol::{EntityId, GameRequest, ItemId, ItemRequest, MoveInput, ShopRequest, TradeRequest};
use uuid::Uuid;

use super::entities::{Entity, Kind};
use super::inventory::Potion;
use super::log::Tone;
use super::marks::Business;
use super::shop::{buy_price, OpenShop, MAX_QUANTITY};
use super::skills::Readiness;
use super::trade::Invite;
use super::{yaw_towards, Destination, Leaving, World};
use crate::text;

impl World {
    /// Requests to send since the last call.
    pub fn take_requests(&mut self) -> Vec<GameRequest> {
        std::mem::take(&mut self.requests)
    }

    // --- Moving ---------------------------------------------------------------

    /// One fixed step. `dir` is the wanted direction (x, z); whoever is
    /// leaving the world stands still. Returns the inputs to send, none while
    /// dead.
    pub fn step(&mut self, dir: [f32; 2]) -> Vec<MoveInput> {
        if self.dead {
            return Vec::new();
        }
        let dir = if self.leaving.is_some() {
            [0.0, 0.0]
        } else {
            dir
        };
        let yaw = self.wanted_yaw(dir);
        self.me.step(&self.collision, dir, yaw);
        self.me.recent_inputs()
    }

    /// Faces the way it moves, or the enemy while standing and fighting.
    fn wanted_yaw(&self, dir: [f32; 2]) -> f32 {
        if let Some(yaw) = heading(dir) {
            return yaw;
        }
        let enemy = self.target_entity().filter(|e| {
            self.attacking && self.distance_to(e) < self.data.game.player.attack_range * 2.0
        });
        enemy
            .and_then(|e| yaw_towards(self.me.position(), e.newest_position()))
            .unwrap_or(self.me.yaw())
    }

    // --- Fighting -------------------------------------------------------------

    pub fn select(&mut self, target: Option<EntityId>) {
        let target = target.filter(|id| self.entities.get(id).is_some_and(Entity::is_targetable));
        if target == self.target {
            return;
        }
        self.target = target;
        self.target_died = false;
        if self.attacking {
            // The attack follows the selection.
            match target {
                Some(id) if self.can_attack(id) => {
                    self.requests.push(GameRequest::StartAttack { target: id });
                }
                _ => self.stop_attack(),
            }
        }
    }

    pub fn select_next_monster(&mut self, now: f64) {
        let candidates: Vec<_> = self
            .entities
            .iter()
            .filter(|(_, e)| e.is_monster() && !e.dead)
            .map(|(id, e)| (*id, self.distance_to(e)))
            .collect();
        match self.tab.next(&candidates, self.target, now) {
            Some(next) => self.select(Some(next)),
            None => self.log.add(Tone::Info, "No monsters nearby.", now),
        }
    }

    fn can_attack(&self, id: EntityId) -> bool {
        self.entities
            .get(&id)
            .is_some_and(|e| e.is_monster() && !e.dead)
    }

    /// The enemy to act on: the selected one, or the nearest if nothing is
    /// selected. Says why if there is none.
    fn enemy(&mut self, now: f64) -> Option<EntityId> {
        let problem = if self.dead {
            "You are dead."
        } else if self.map.safe {
            "You cannot fight here: this is a safe place."
        } else {
            if self.target.is_none() {
                self.select_next_monster(now);
            }
            match self.target {
                Some(id) if self.can_attack(id) => return Some(id),
                Some(_) => "You can only attack living monsters.",
                None => "Select a target first (Tab or click).",
            }
        };
        self.refuse(problem, now);
        None
    }

    pub fn start_attack(&mut self, now: f64) {
        if let Some(target) = self.enemy(now) {
            self.attacking = true;
            self.requests.push(GameRequest::StartAttack { target });
        }
    }

    pub fn stop_attack(&mut self) {
        if std::mem::take(&mut self.attacking) {
            self.requests.push(GameRequest::StopAttack);
        }
    }

    pub fn toggle_attack(&mut self, now: f64) {
        if self.attacking {
            self.stop_attack();
        } else {
            self.start_attack(now);
        }
    }

    pub fn use_skill(&mut self, index: usize, now: f64) {
        let Some(skill) = self.skills.0.get(index) else {
            return;
        };
        let (id, name) = (skill.def.id, skill.def.name.clone());
        let needs_target = matches!(
            skill.def.effect,
            gamedata::SkillEffect::Damage | gamedata::SkillEffect::Blast
        );
        let harms = skill.harms();
        let problem = match skill.readiness(self.stats.mana, now) {
            _ if self.dead => Some("You are dead.".to_owned()),
            Readiness::Asked => return,
            Readiness::Cooldown => Some(format!("{name} is not ready yet.")),
            Readiness::NoMana => Some(format!(
                "Not enough mana for {name}: it needs {}, you have {}.",
                skill.def.mana_cost, self.stats.mana
            )),
            Readiness::Ready if harms && self.map.safe => {
                Some("You cannot fight here: this is a safe place.".to_owned())
            }
            Readiness::Ready => None,
        };
        if let Some(problem) = problem {
            return self.refuse(problem, now);
        }
        let target = if needs_target {
            match self.enemy(now) {
                Some(target) => Some(target),
                None => return,
            }
        } else {
            None
        };
        self.skills.asked(index, now);
        self.requests
            .push(GameRequest::UseSkill { skill: id, target });
    }

    /// Asks to leave the world; the server counts down before it lets go. The
    /// character stops at once.
    pub fn leave(&mut self, to: Destination) {
        if self.leaving.is_none() {
            self.stop_attack();
            self.requests.push(GameRequest::Logout);
            self.destination = to;
            self.leaving = Some(Leaving { to, until: None });
        }
    }

    /// Asks to stay after all. False if the character is not leaving. A running
    /// countdown is over when the server says so. Before it has started there
    /// may never be an answer (between two maps the servers drop both
    /// requests), so then the player is free at once.
    pub fn stay(&mut self) -> bool {
        let Some(leaving) = self.leaving else {
            return false;
        };
        self.requests.push(GameRequest::CancelLogout);
        if leaving.until.is_none() {
            self.leaving = None;
        }
        true
    }

    pub fn respawn(&mut self) {
        if self.dead {
            self.requests.push(GameRequest::Respawn);
        }
    }

    // --- Things and merchants --------------------------------------------------

    /// The E key: a conversation goes on; otherwise loot first, then whoever
    /// is there to talk to, or something to use. A shop opens at the end of what its merchant says.
    pub fn interact(&mut self, now: f64) {
        if self.talk.is_some() {
            return self.talk_on(now);
        }
        if self.loot_in_reach().is_none() {
            if self.shop.is_some() {
                self.shop = None;
                return;
            }
            match self.business() {
                Some(Business::Talk(target, _)) => return self.talk_to(target, now),
                Some(Business::Use(object)) => {
                    let object = object.id;
                    return self.use_object(object);
                }
                None => {}
            }
        }
        self.pick_up_nearest(now);
    }

    pub fn pick_up_nearest(&mut self, now: f64) {
        match self.loot_in_reach().map(|(id, _)| id) {
            Some(id) => self.pick_up(id, now),
            None => {
                let text = if self.nearest(Entity::is_my_loot).is_some() {
                    "Your loot is too far away."
                } else {
                    "There is nothing here to pick up or to talk to."
                };
                self.refuse(text, now);
            }
        }
    }

    pub fn pick_up(&mut self, drop: EntityId, now: f64) {
        let Some(loot) = self.entities.get(&drop) else {
            return;
        };
        let Kind::Loot { item, yours } = &loot.kind else {
            return;
        };
        let room = match self.data.items.get(*item) {
            Some(def) => self.inventory.has_room(def, 1),
            None => !self.inventory.bag_full(),
        };
        let problem = if self.dead {
            Some("You are dead.")
        } else if !yours {
            Some("That loot belongs to someone else.")
        } else if self.distance_to(loot) > self.data.game.world.loot_pickup_range {
            Some("Your loot is too far away.")
        } else if !room {
            Some("Your bag is full.")
        } else {
            None
        };
        match problem {
            Some(text) => self.refuse(text, now),
            None => self.requests.push(GameRequest::PickUp { drop }),
        }
    }

    pub fn item(&mut self, op: ItemRequest) {
        let req = self.item_requests.open(op.clone());
        self.requests.push(GameRequest::Item { req, op });
    }

    pub fn use_potion(&mut self, potion: Potion, now: f64) {
        let found = self.inventory.potion(&self.data, potion);
        let found = found.map(|(item, _)| item.id);
        let (what, full) = match potion {
            Potion::Health => ("health", self.stats.hp >= self.stats.max_hp),
            Potion::Mana => ("mana", self.stats.mana >= self.stats.max_mana),
        };
        let problem = if self.dead {
            "You are dead.".to_owned()
        } else if full {
            format!("Your {what} is already full.")
        } else if self.potion_wait(now).0 > 0.0 {
            "You cannot drink another potion yet.".to_owned()
        } else if let Some(item) = found {
            return self.item(ItemRequest::Use { item });
        } else {
            format!("You have no {what} potion. The merchant in town sells them.")
        };
        self.refuse(problem, now);
    }

    /// The server has opened it.
    pub(super) fn open_shop(&mut self, npc: EntityId, now: f64) {
        let Some(entity) = self.entities.get(&npc) else {
            return;
        };
        let Kind::Npc { id, sells: true } = entity.kind else {
            return;
        };
        if self.dead {
            return self.refuse("You are dead.", now);
        }
        if self.distance_to(entity) > self.data.game.economy.shop_range {
            let text = format!("Walk closer to {} to trade.", entity.name);
            return self.refuse(text, now);
        }
        self.shop = Some(OpenShop { npc, keeper: id });
    }

    pub fn buy(&mut self, item: ItemId, quantity: u16, now: f64) {
        let (Some(shop), Some(def)) = (&self.shop, self.data.items.get(item)) else {
            return self.refuse("There is no shop open.", now);
        };
        let npc = shop.npc;
        let quantity = quantity.clamp(1, MAX_QUANTITY);
        let price = buy_price(def, quantity);
        if price > self.stats.gold {
            let missing = price - self.stats.gold;
            let text = format!("You need {missing} more gold to buy {}.", def.name);
            return self.refuse(text, now);
        }
        if !self.inventory.has_room(def, quantity) {
            return self.refuse("Your bag is full.", now);
        }
        self.ask_shop(ShopRequest::Buy {
            npc,
            item,
            quantity,
        });
    }

    pub fn sell(&mut self, item: Uuid, quantity: u16, now: f64) {
        let Some(npc) = self.shop.as_ref().map(|s| s.npc) else {
            return self.refuse("There is no shop open.", now);
        };
        self.ask_shop(ShopRequest::Sell {
            npc,
            item,
            quantity: quantity.clamp(1, MAX_QUANTITY),
        });
    }

    fn ask_shop(&mut self, op: ShopRequest) {
        let sold = match &op {
            ShopRequest::Sell { item, .. } => self.inventory.get(*item),
            ShopRequest::Buy { .. } => None,
        };
        let template = sold.map(|i| i.template);
        let req = self.shop_requests.open((op.clone(), template));
        self.requests.push(GameRequest::Shop { req, op });
    }

    // --- Trading with players ---------------------------------------------------

    pub fn trade_invite(&mut self, target: EntityId, now: f64) {
        let Some(partner) = self.entities.get(&target).filter(|e| e.is_player()) else {
            return self.refuse("That player is no longer here.", now);
        };
        let name = partner.name.clone();
        let too_far = self.distance_to(partner) > self.data.game.economy.trade_range;
        let problem = if self.dead {
            "You are dead.".to_owned()
        } else if self.trade.open.is_some() {
            "Finish the open trade first.".to_owned()
        } else if too_far {
            format!("Walk closer to {name} to trade.")
        } else {
            // They asked first: that is an answer.
            if self.trade.invites.iter().any(|i| i.from == target) {
                return self.trade_answer(target, true, now);
            }
            self.trade.asked = Some(Invite {
                from: target,
                name: name.clone(),
                until: now + self.invite_seconds(),
            });
            let text = format!("You asked {name} to trade. Waiting for an answer.");
            self.log.add(Tone::Info, text, now);
            return self.ask_trade(TradeRequest::Invite { target });
        };
        self.refuse(problem, now);
    }

    pub(super) fn invite_seconds(&self) -> f64 {
        f64::from(self.data.game.economy.trade_invite_secs)
    }

    pub fn trade_answer(&mut self, from: EntityId, accept: bool, now: f64) {
        let invites = &mut self.trade.invites;
        let Some(at) = invites.iter().position(|i| i.from == from) else {
            return self.refuse("That invitation is over.", now);
        };
        if accept {
            // Stays until the trade opens, in case the server refuses.
            self.ask_trade(TradeRequest::Accept { from });
        } else {
            invites.remove(at);
            self.ask_trade(TradeRequest::Decline { from });
        }
    }

    /// A click on a bag item while a trade is open.
    pub fn trade_toggle(&mut self, item: Uuid, now: f64) {
        let request = self.trade.toggle_item(item, now);
        self.requests.extend(request.map(GameRequest::Trade));
    }

    pub fn trade_gold(&mut self, gold: u64, now: f64) {
        if gold > self.stats.gold {
            let text = format!("You have only {} gold.", self.stats.gold);
            return self.refuse(text, now);
        }
        let request = self.trade.offer_gold(gold, now);
        self.requests.extend(request.map(GameRequest::Trade));
    }

    /// `version`: of the offers that were on the screen.
    pub fn trade_confirm(&mut self, version: u32, now: f64) {
        let request = self.trade.confirm(version, now);
        self.requests.extend(request.map(GameRequest::Trade));
    }

    pub fn trade_cancel(&mut self) {
        if self.trade.open.is_some() || self.trade.asked.take().is_some() {
            self.ask_trade(TradeRequest::Cancel);
        }
    }

    fn ask_trade(&mut self, request: TradeRequest) {
        self.requests.push(GameRequest::Trade(request));
    }

    /// Completes "Could not ..." for an answered shop request.
    pub(super) fn shop_error(
        &self,
        asked: Option<(ShopRequest, Option<ItemId>)>,
        error: protocol::ShopError,
    ) -> String {
        let what = asked.map_or_else(
            || "trade with the merchant".to_owned(),
            |(op, template)| super::shop::describe(&self.data, &op, template),
        );
        text::shop_error(&what, error)
    }
}
