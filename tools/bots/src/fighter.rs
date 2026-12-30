//! Plays the game: finds monsters, fights them, takes the loot, respawns,
//! and goes to town to sell it and to buy better things.
//! [`Fighter::decide`] is a pure function of what the bot knows, so it can be
//! tested without a server; [`play_frame`] carries its decisions out.

use std::collections::HashMap;
use std::time::Duration;

use anyhow::Result;
use collision::distance;
use gamedata::{GameData, ItemDef, ItemKind, SkillEffect};
use protocol::{
    ActionError, ActionKind, EntityId, EntityKind, GameEvent, GameRequest, ItemError, ItemId,
    ItemRequest, ItemView, MapId, NpcId, ShopRequest, SkillId, Vec3, BAG_SLOTS, EQUIP_SLOTS,
};
use rand::seq::IteratorRandom;
use rand::RngExt;
use tokio::time::Instant;
use uuid::Uuid;

use crate::belongings::Belongings;
use crate::bot::{ground, Bot};
use crate::dealer::Dealer;
use crate::places;
use crate::view::{Entity, Me, WorldView};

/// How a bot plays.
#[derive(Debug, Clone, Copy, Default)]
pub struct Style {
    /// Leave loot on the ground for now, and wait next to it.
    pub hoard: bool,
    /// Leave items alone except for picking them up.
    pub keep_items: bool,
    /// Constantly rearrange, equip and destroy items at random, with up to
    /// this many requests under way.
    pub churn: usize,
    /// Only walk around.
    pub peaceful: bool,
    /// Hunt every kind of monster instead of only wolves, which are the only
    /// ones a new character can fight alone.
    pub roam: bool,
    /// Go to town now and then: sell, buy, trade with other players.
    pub errands: bool,
    /// Does so after seconds of hunting instead of minutes.
    pub hurry: bool,
    /// Heals and drinks at the first scratch, and leaves town as soon as
    /// there is nothing left to buy or sell.
    pub brisk: bool,
}

/// What to do in one frame.
#[derive(Debug, Default, PartialEq)]
pub struct Intent {
    /// Walk here, up to this distance. `None`: stand still.
    pub goal: Option<(Vec3, f32)>,
    pub actions: Vec<GameRequest>,
    pub item: Option<ItemRequest>,
    pub shop: Option<ShopRequest>,
}

/// A visit to a merchant on another map.
#[derive(Debug, Clone, Copy)]
struct Errand {
    /// Since when there has been nothing left to buy or sell.
    done_since: Option<Instant>,
}

pub struct Fighter {
    pub style: Style,
    /// Where this bot hunts.
    home_map: MapId,
    home: Vec3,
    errand: Option<Errand>,
    next_errand: Option<Instant>,
    /// Trips to town finished.
    pub errands_done: u32,
    dealer: Dealer,
    last_shop_request: Option<Instant>,
    potion_ready: Option<Instant>,
    last_skill: Option<Instant>,
    target: Option<EntityId>,
    last_attack_request: Option<Instant>,
    skill_ready: HashMap<SkillId, Instant>,
    picking: Option<(EntityId, Instant)>,
    /// Things not worth trying again before a certain time.
    avoid: HashMap<EntityId, Instant>,
    last_respawn_request: Option<Instant>,
    last_item_request: Option<Instant>,
    wander_to: Option<Vec3>,
    /// Where the bot was a while ago, to notice being stuck.
    progress: Option<(Instant, Vec3)>,
    pub times_stuck: u32,
}

/// An unanswered pick-up blocks the next one for this long.
const PICK_UP_PATIENCE: Duration = Duration::from_secs(5);
/// Loot farther away than this is left alone.
const LOOT_REACH: f32 = 25.0;
const HUNTING_RADIUS: f32 = 14.0;
/// Bag slots kept free by throwing away the least useful items.
const FREE_SLOTS: usize = 6;
/// How long to stay in town for trades after shopping.
const MINGLING: Duration = Duration::from_secs(20);
/// Potions to have when leaving a merchant, by their keys in the data.
const POTIONS: [(&str, u32); 2] = [("health_potion", 4), ("mana_potion", 2)];

impl Fighter {
    pub fn new(home_map: MapId, home: Vec3, style: Style) -> Self {
        Self {
            style,
            home_map,
            home,
            errand: None,
            next_errand: None,
            errands_done: 0,
            dealer: Dealer::default(),
            last_shop_request: None,
            potion_ready: None,
            last_skill: None,
            target: None,
            last_attack_request: None,
            skill_ready: HashMap::new(),
            picking: None,
            avoid: HashMap::new(),
            last_respawn_request: None,
            last_item_request: None,
            wander_to: None,
            progress: None,
            times_stuck: 0,
        }
    }

    /// Hunts at one of the spawners of the map where the game begins, chosen by `number`.
    pub fn at_spawner(data: &GameData, number: usize, style: Style) -> Self {
        let wolf = data.monsters.id_of("wolf");
        let map = data.game.world.start_map;
        let mut spawners: Vec<_> = data.maps.get(map).map_or(vec![], |map| {
            let wanted = |s: &&gamedata::Spawner| style.roam || Some(s.monster) == wolf;
            map.spawner.iter().filter(wanted).collect()
        });
        // The nearest to the gate come first.
        let gate = ground(places::entrance(places::TOWN));
        let away = |s: &gamedata::Spawner| distance(gate, ground(s.center));
        spawners.sort_by(|a, b| away(a).total_cmp(&away(b)));
        match spawners.get(number % spawners.len().max(1)) {
            Some(spawner) => Self::new(map, ground(spawner.center), style),
            None => Self::new(map, Vec3::default(), style),
        }
    }

    /// Goes shopping now.
    pub fn go_to_town(&mut self) {
        self.errand.get_or_insert(Errand { done_since: None });
    }

    /// Entity ids mean something else after entering the world again, also
    /// through a portal.
    pub fn entered_world(&mut self) {
        let fresh = Self::new(self.home_map, self.home, self.style);
        *self = Self {
            times_stuck: self.times_stuck,
            errand: self.errand,
            next_errand: self.next_errand,
            errands_done: self.errands_done,
            skill_ready: std::mem::take(&mut self.skill_ready),
            potion_ready: self.potion_ready,
            ..fresh
        };
    }

    /// Learns from what happened in the last frame.
    pub fn observe(&mut self, events: &[GameEvent], me: Option<EntityId>, now: Instant) {
        let mut avoid = |id: Option<EntityId>, secs| {
            if let Some(id) = id {
                self.avoid.insert(id, now + Duration::from_secs(secs));
            }
        };
        for event in events {
            match event {
                GameEvent::ActionRejected {
                    action: ActionKind::StartAttack,
                    reason,
                } => {
                    if *reason == ActionError::InvalidTarget {
                        avoid(self.target.take(), 5);
                    }
                }
                GameEvent::ActionRejected {
                    action: ActionKind::UseSkill,
                    reason,
                } => {
                    let wait = if *reason == ActionError::OnCooldown {
                        1000
                    } else {
                        200
                    };
                    for ready in self.skill_ready.values_mut() {
                        *ready = now + Duration::from_millis(wait);
                    }
                    if *reason == ActionError::InvalidTarget {
                        avoid(self.target.take(), 3);
                    }
                }
                GameEvent::ActionRejected {
                    action: ActionKind::PickUp,
                    reason,
                } => {
                    let id = self.picking.take().map(|p| p.0);
                    match reason {
                        ActionError::NotYours | ActionError::InvalidTarget => avoid(id, 120),
                        _ => avoid(id, 1),
                    }
                }
                GameEvent::ItemResult {
                    result: Err(ItemError::OnCooldown),
                    ..
                } => self.potion_ready = Some(now + Duration::from_secs(1)),
                GameEvent::Died { id, .. } if self.target == Some(*id) || me == Some(*id) => {
                    self.target = None
                }
                _ => {}
            }
        }
    }

    pub fn decide(
        &mut self,
        view: &WorldView,
        belongings: &Belongings,
        at: Vec3,
        data: &GameData,
        now: Instant,
    ) -> Intent {
        let mut intent = Intent::default();
        let Some(me) = &view.me else { return intent };
        if me.dead {
            self.target = None;
            self.progress = None;
            if due(&mut self.last_respawn_request, now, 1000) {
                intent.actions.push(GameRequest::Respawn);
            }
            return intent;
        }
        self.avoid.retain(|_, until| *until > now);
        if self.style.peaceful {
            // Also on whichever map it has got to.
            if me.map != self.home_map {
                self.walk_to_map(me.map, data, &mut intent);
                return intent;
            }
        } else {
            self.survive(me, belongings, now, data, &mut intent);
            if self.style.errands {
                self.plan_errand(me, belongings, data, now);
            }
            if self.errand.is_some() || me.map != self.home_map {
                self.run_errand(view, me, belongings, at, data, now, &mut intent);
                return intent;
            }
            if self.picking.is_some_and(|(id, since)| {
                !view.entities.contains_key(&id) || now.duration_since(since) > PICK_UP_PATIENCE
            }) {
                self.picking = None;
            }
            if intent.item.is_none() {
                intent.item = self.item_request(belongings, data, now);
            }
            if self.loot(view, belongings, at, data, now, &mut intent)
                || self.fight(view, at, data, now, &mut intent)
            {
                self.notice_stuck(at, &intent, now);
                return intent;
            }
        }
        if self.style.hoard {
            // Waits next to its loot, ready to take it.
            let own = |e: &&Entity| matches!(e.kind, EntityKind::Loot { yours: true, .. });
            let far = |e: &&Entity| distance(at, e.position);
            let loot = view.entities.values().filter(own);
            if let Some(nearest) = loot.min_by(|a, b| far(a).total_cmp(&far(b))) {
                intent.goal = Some((nearest.position, 1.0));
                self.notice_stuck(at, &intent, now);
                return intent;
            }
        }
        // Nothing to do here: walk around the hunting ground.
        let goal = match self.wander_to {
            Some(goal) if distance(at, goal) > 1.0 => goal,
            _ => {
                let mut rng = rand::rng();
                let (sin, cos) = rng.random_range(0.0..std::f32::consts::TAU).sin_cos();
                let far = rng.random_range(0.0..HUNTING_RADIUS);
                Vec3::new(self.home.x + cos * far, 0.0, self.home.z + sin * far)
            }
        };
        self.wander_to = Some(goal);
        intent.goal = Some((goal, 0.5));
        self.notice_stuck(at, &intent, now);
        intent
    }

    fn walk_to_map(&self, from: MapId, data: &GameData, intent: &mut Intent) {
        // Of the small maps there are two, so whatever portal there is leads to the other.
        let portals = data.maps.get(from).map(|m| m.portal.iter());
        if let Some(portal) = portals.into_iter().flatten().next() {
            intent.goal = Some((ground(portal.center), 0.3));
        }
    }

    /// Heals and drinks when it has to, wherever it is.
    fn survive(
        &mut self,
        me: &Me,
        belongings: &Belongings,
        now: Instant,
        data: &GameData,
        intent: &mut Intent,
    ) {
        let stats = &me.stats;
        // Percent of health to heal at, of health and of mana to drink at.
        let (heal_at, health_at, mana_at) = if self.style.brisk {
            (90, 90, 90)
        } else {
            (60, 45, 30)
        };
        let heal = data.skills.iter().find(|s| s.effect == SkillEffect::Heal);
        if let Some(heal) = heal {
            if stats.hp * 100 < stats.max_hp * heal_at {
                self.use_skill(me, heal.id, None, data, now, intent);
            }
        }
        if self.style.keep_items
            || !belongings.pending.is_empty()
            || self.potion_ready.is_some_and(|ready| ready > now)
        {
            return;
        }
        let drink = |wanted: fn(&ItemDef) -> bool| {
            belongings
                .bag()
                .find(|i| data.items.get(i.template).is_some_and(wanted))
        };
        let mut potion = None;
        if stats.hp * 100 < stats.max_hp * health_at {
            potion = drink(|d| d.kind == ItemKind::Consumable && d.heal > 0);
        }
        if potion.is_none() && stats.mana * 100 < stats.max_mana * mana_at {
            potion = drink(|d| d.kind == ItemKind::Consumable && d.restore_mana > 0);
        }
        if let Some(potion) = potion {
            let cooldown = u64::from(data.game.economy.potion_cooldown_ms) + 200;
            self.potion_ready = Some(now + Duration::from_millis(cooldown));
            intent.item = Some(ItemRequest::Use { item: potion.id });
        }
    }

    /// Asks for a skill unless it is known that it would be refused.
    fn use_skill(
        &mut self,
        me: &Me,
        id: SkillId,
        target: Option<EntityId>,
        data: &GameData,
        now: Instant,
        intent: &mut Intent,
    ) -> bool {
        let Some(skill) = data.skills.get(id) else {
            return false;
        };
        let cooling = self.skill_ready.get(&id).is_some_and(|ready| *ready > now);
        // One at a time, so that its cost is known before the next.
        if cooling || me.stats.mana < skill.mana_cost || !due(&mut self.last_skill, now, 300) {
            return false;
        }
        let cooldown = Duration::from_millis(u64::from(skill.cooldown_ms) + 100);
        self.skill_ready.insert(id, now + cooldown);
        intent
            .actions
            .push(GameRequest::UseSkill { skill: id, target });
        true
    }

    /// Decides to go to town after a while, or as soon as it is worth it.
    fn plan_errand(&mut self, me: &Me, belongings: &Belongings, data: &GameData, now: Instant) {
        if self.errand.is_some() {
            return;
        }
        let wait = if self.style.hurry { 5..30 } else { 60..180 };
        let secs = rand::rng().random_range(wait);
        let next = *self
            .next_errand
            .get_or_insert(now + Duration::from_secs(secs));
        let load: usize = belongings
            .bag()
            .filter(|i| is_ware(i, belongings, data))
            .count();
        if now >= next || load >= 8 || (me.map != self.home_map && load > 0) {
            self.errand = Some(Errand { done_since: None });
        }
    }

    /// Walks to the merchant, sells and buys, stays for some trades with
    /// other players, and walks back.
    #[allow(clippy::too_many_arguments)] // everything there is to know
    fn run_errand(
        &mut self,
        view: &WorldView,
        me: &Me,
        belongings: &Belongings,
        at: Vec3,
        data: &GameData,
        now: Instant,
        intent: &mut Intent,
    ) {
        let shop = data.maps.get(me.map).and_then(|m| {
            m.npc
                .iter()
                .find(|n| data.npcs.get(n.npc).is_some_and(|d| !d.sells.is_empty()))
        });
        let (Some(shop), Some(mut errand)) = (shop, self.errand) else {
            // On the way there or back.
            self.walk_to_map(me.map, data, intent);
            return;
        };
        let counter = ground(shop.position);
        intent.goal = Some((counter, data.game.economy.shop_range * 0.6));
        let merchant = view.entities.iter().find(|(_, e)| {
            matches!(&e.kind, EntityKind::Npc { npc } if *npc == shop.npc)
                && distance(at, e.position) <= data.game.economy.shop_range * 0.8
        });
        let Some((npc, _)) = merchant else { return };
        let trade = self.dealer.decide(view, belongings, at, data, true, now);
        intent.actions.extend(trade.map(GameRequest::Trade));
        if view.trading.partner.is_none() && belongings.pending.is_empty() {
            if let Some(item) = better_equipment(belongings, data) {
                intent.item.get_or_insert(ItemRequest::Equip { item });
                return;
            }
            if due(&mut self.last_shop_request, now, 300) {
                intent.shop = next_deal(*npc, shop.npc, belongings, me.stats.gold, data);
                if intent.shop.is_none() {
                    errand.done_since.get_or_insert(now);
                }
            }
        }
        self.errand = Some(errand);
        let stay = if self.style.brisk {
            Duration::ZERO
        } else {
            MINGLING
        };
        let done = errand
            .done_since
            .is_some_and(|since| now.duration_since(since) > stay);
        if done && !self.dealer.is_busy() {
            self.errand = None;
            self.next_errand = None;
            self.errands_done += 1;
        }
    }

    fn loot(
        &mut self,
        view: &WorldView,
        belongings: &Belongings,
        at: Vec3,
        data: &GameData,
        now: Instant,
        intent: &mut Intent,
    ) -> bool {
        if self.style.hoard || belongings.bag().count() >= usize::from(BAG_SLOTS) {
            return false;
        }
        let nearest = view
            .entities
            .iter()
            .filter(|(id, e)| {
                matches!(e.kind, EntityKind::Loot { yours: true, .. })
                    && !self.avoid.contains_key(id)
            })
            .filter(|(id, _)| self.picking.is_none_or(|(picking, _)| picking != **id))
            .map(|(id, e)| (*id, e.position, distance(at, e.position)))
            .filter(|(_, _, far)| *far < LOOT_REACH)
            .min_by(|a, b| a.2.total_cmp(&b.2));
        let Some((id, position, far)) = nearest else {
            return false;
        };
        let reach = data.game.world.loot_pickup_range * 0.7;
        if far <= reach && self.picking.is_none() {
            self.picking = Some((id, now));
            intent.actions.push(GameRequest::PickUp { drop: id });
        }
        intent.goal = Some((position, reach * 0.8));
        true
    }

    fn fight(
        &mut self,
        view: &WorldView,
        at: Vec3,
        data: &GameData,
        now: Instant,
        intent: &mut Intent,
    ) -> bool {
        let alive = |id: &EntityId| {
            view.entities
                .get(id)
                .filter(|e| e.living_monster().is_some())
        };
        if self.target.is_none_or(|t| alive(&t).is_none()) {
            self.target = view
                .entities
                .iter()
                .filter(|(id, e)| e.living_monster().is_some() && !self.avoid.contains_key(id))
                // Close to the bot, but not far from its hunting ground.
                .map(|(id, e)| {
                    (
                        *id,
                        distance(at, e.position)
                            + (distance(self.home, e.position) - 20.0).max(0.0) * 5.0,
                    )
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(id, _)| id);
            self.last_attack_request = None;
        }
        let Some((id, monster)) = self.target.and_then(|t| Some((t, alive(&t)?))) else {
            return false;
        };
        let Some(me) = &view.me else { return false };
        let far = distance(at, monster.position);
        let range = data.game.player.attack_range;
        intent.goal = Some((monster.position, range * 0.6));
        if far <= range {
            // Repeated now and then, in case the server stopped the attack.
            if due(&mut self.last_attack_request, now, 3000) {
                intent.actions.push(GameRequest::StartAttack { target: id });
            }
        }
        // The first that makes sense and is not refused.
        let near = |reach: f32| {
            let living = view
                .entities
                .values()
                .filter(|e| e.living_monster().is_some());
            living
                .filter(|e| distance(at, e.position) <= reach * 0.9)
                .count()
        };
        let mut skills: Vec<_> = data.skills.iter().collect();
        // Those never used come first, then the hardest hitting.
        let used = |id: SkillId| view.counters.skills_used.contains_key(&id);
        skills.sort_by(|a, b| {
            let rank = |s: &gamedata::SkillDef| (used(s.id), -s.damage_multiplier);
            rank(a)
                .partial_cmp(&rank(b))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        for skill in skills {
            let (sensible, target) = match skill.effect {
                SkillEffect::Damage => (far <= skill.range * 0.9, Some(id)),
                SkillEffect::AreaDamage => {
                    let enough = if used(skill.id) { 2 } else { 1 };
                    (near(skill.range) >= enough, None)
                }
                // Bots do not know the secret one.
                SkillEffect::Heal | SkillEffect::Blast => (false, None),
            };
            if sensible && self.use_skill(me, skill.id, target, data, now, intent) {
                break;
            }
        }
        true
    }

    fn item_request(
        &mut self,
        belongings: &Belongings,
        data: &GameData,
        now: Instant,
    ) -> Option<ItemRequest> {
        if self.style.keep_items {
            return None;
        }
        if self.style.churn > 0 {
            // Stays below the gateway's limit of 30 messages per second.
            let busy = belongings.pending.len() >= self.style.churn;
            if busy || !due(&mut self.last_item_request, now, 90) {
                return None;
            }
            return random_operation(belongings);
        }
        if !belongings.pending.is_empty() || !due(&mut self.last_item_request, now, 500) {
            return None;
        }
        tidy_up(belongings, data)
    }

    /// Goes somewhere else after wanting to walk for a while and not getting
    /// anywhere.
    fn notice_stuck(&mut self, at: Vec3, intent: &Intent, now: Instant) {
        let walking = intent
            .goal
            .is_some_and(|(goal, near)| distance(at, goal) > near);
        match self.progress {
            Some((since, from)) if walking && distance(from, at) < 1.0 => {
                if now.duration_since(since) > Duration::from_secs(4) {
                    self.times_stuck += 1;
                    self.progress = None;
                    self.wander_to = None;
                    if let Some(target) = self.target.take() {
                        self.avoid.insert(target, now + Duration::from_secs(10));
                    }
                }
            }
            _ => self.progress = Some((now, at)),
        }
    }
}

/// Whether `interval` has passed since the last time; if so, it is now.
fn due(last: &mut Option<Instant>, now: Instant, interval_ms: u64) -> bool {
    let due = last.is_none_or(|t| now.duration_since(t) >= Duration::from_millis(interval_ms));
    if due {
        *last = Some(now);
    }
    due
}

/// How good a piece of equipment is, to compare those for one slot.
fn worth(def: &ItemDef) -> u32 {
    if def.kind.equip_slot().is_none() {
        return 0;
    }
    def.attack + def.defense + def.max_hp / 10
}

fn worth_of(item: &ItemView, data: &GameData) -> u32 {
    data.items.get(item.template).map_or(0, worth)
}

fn slot_of(item: &ItemView, data: &GameData) -> Option<u16> {
    data.items.get(item.template)?.kind.equip_slot()
}

/// Something in the bag that is better than what is worn in its place.
pub fn better_equipment(belongings: &Belongings, data: &GameData) -> Option<Uuid> {
    (0..EQUIP_SLOTS).find_map(|slot| {
        let worn = belongings.worn(slot).map_or(0, |i| worth_of(i, data));
        let best = belongings
            .bag()
            .filter(|i| slot_of(i, data) == Some(slot))
            .max_by_key(|i| worth_of(i, data))?;
        (worth_of(best, data) > worn).then_some(best.id)
    })
}

/// Something to sell: materials, and equipment no better than what is worn.
pub fn is_ware(item: &ItemView, belongings: &Belongings, data: &GameData) -> bool {
    let Some(def) = data.items.get(item.template) else {
        return false;
    };
    let sellable = match def.kind.equip_slot() {
        Some(slot) => {
            let worn = belongings.worn(slot).map_or(0, |i| worth_of(i, data));
            worth(def) <= worn
        }
        None => def.kind == ItemKind::Material,
    };
    def.value > 0 && sellable
}

/// The next purchase or sale at a merchant: first sells everything useless,
/// then buys potions, then better equipment.
pub fn next_deal(
    npc: EntityId,
    kind: NpcId,
    belongings: &Belongings,
    gold: u64,
    data: &GameData,
) -> Option<ShopRequest> {
    if let Some(ware) = belongings.bag().find(|i| is_ware(i, belongings, data)) {
        return Some(ShopRequest::Sell {
            npc,
            item: ware.id,
            quantity: ware.quantity,
        });
    }
    let sells = &data.npcs.get(kind)?.sells;
    let price = |id: ItemId| data.items.get(id).map_or(u64::MAX, |d| u64::from(d.value));
    let potions = POTIONS.map(|(key, wanted)| data.items.id_of(key).map(|id| (id, wanted)));
    for (potion, wanted) in potions.into_iter().flatten() {
        let missing = wanted.saturating_sub(belongings.units_of(potion));
        let affordable = gold / price(potion).max(1);
        let quantity = u64::from(missing).min(affordable) as u16;
        if quantity > 0 && sells.contains(&potion) {
            return Some(ShopRequest::Buy {
                npc,
                item: potion,
                quantity,
            });
        }
    }
    let wanted = sells.iter().filter_map(|id| data.items.get(*id)).find(|d| {
        d.kind.equip_slot().is_some_and(|slot| {
            belongings.worn(slot).map_or(0, |i| worth_of(i, data)) < worth(d)
                && u64::from(d.value) <= gold
        })
    });
    wanted.map(|d| ShopRequest::Buy {
        npc,
        item: d.id,
        quantity: 1,
    })
}

/// Equips the best things; makes room when the bag gets full.
fn tidy_up(belongings: &Belongings, data: &GameData) -> Option<ItemRequest> {
    if let Some(item) = better_equipment(belongings, data) {
        return Some(ItemRequest::Equip { item });
    }
    if belongings.bag().count() + FREE_SLOTS > usize::from(BAG_SLOTS) {
        let worst = belongings.bag().min_by_key(|i| worth_of(i, data))?;
        return Some(ItemRequest::Destroy { item: worst.id });
    }
    None
}

/// Any operation a player could do, most of them sensible.
fn random_operation(belongings: &Belongings) -> Option<ItemRequest> {
    let mut rng = rand::rng();
    let bag = belongings.bag().count();
    let item = belongings.bag().choose(&mut rng).map(|i| i.id);
    let worn = (0..EQUIP_SLOTS).filter_map(|slot| belongings.worn(slot));
    Some(match rng.random_range(0..100) {
        0..12 => ItemRequest::Unequip {
            item: worn.choose(&mut rng)?.id,
        },
        12..35 => ItemRequest::Equip { item: item? },
        35..45 if bag > 5 => ItemRequest::Destroy { item: item? },
        _ => ItemRequest::MoveInBag {
            item: item?,
            to_slot: rng.random_range(0..BAG_SLOTS),
        },
    })
}

/// Lets the fighter decide, does it, and lives one frame.
pub async fn play_frame(bot: &mut Bot, fighter: &mut Fighter) -> Result<()> {
    let at = bot.position()?;
    let intent = fighter.decide(
        &bot.view,
        &bot.belongings,
        at,
        &bot.backend().data,
        Instant::now(),
    );
    for action in intent.actions {
        bot.request(action)?;
    }
    if let Some(op) = intent.item {
        bot.item_request(op)?;
    }
    if let Some(op) = intent.shop {
        bot.shop_request(op)?;
    }
    let changes = bot.view.counters.map_changes;
    let events = match intent.goal {
        Some((goal, near)) => bot.frame_toward(goal, near).await?,
        None => bot.frame([0.0, 0.0]).await?,
    };
    let me = bot.view.me.as_ref().map(|me| me.id);
    let stuck = fighter.times_stuck;
    if bot.view.counters.map_changes != changes {
        fighter.entered_world();
    }
    fighter.observe(&events, me, Instant::now());
    if fighter.times_stuck > stuck {
        bot.steering.turn_around();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::{EnteredWorld, EntitySpawn, ItemLocation, SelfStats, ServerMsg};

    struct Scene {
        view: WorldView,
        belongings: Belongings,
        data: GameData,
        fighter: Fighter,
        now: Instant,
    }

    impl Scene {
        fn new(style: Style) -> Self {
            let data = GameData::load(concat!(env!("CARGO_MANIFEST_DIR"), "/../../data")).unwrap();
            let mut view = WorldView::default();
            view.apply_msg(&ServerMsg::EnteredWorld(Box::new(EnteredWorld {
                character_id: Uuid::nil(),
                map: data.maps["meadow"].id,
                you: EntityId(1),
                position: Vec3::default(),
                yaw: 0.0,
                stats: SelfStats {
                    hp: 100,
                    max_hp: 100,
                    mana: 50,
                    max_mana: 50,
                    attack: 5,
                    defense: 0,
                    level: 1,
                    xp: 0,
                    xp_next: 100,
                    gold: 0,
                },
                dead: false,
                items: vec![],
                next_input_seq: 1,
                world_time_at_tick_zero: 1.8e9,
            })));
            let fighter = Fighter::new(data.maps["meadow"].id, Vec3::default(), style);
            Self {
                view,
                belongings: Belongings::default(),
                data,
                fighter,
                now: Instant::now(),
            }
        }

        fn spawn(&mut self, id: u32, x: f32, kind: EntityKind) {
            let spawn = EntitySpawn {
                id: EntityId(id),
                position: Vec3::new(x, 0.0, 0.0),
                yaw: 0.0,
                kind,
            };
            self.view
                .apply_msg(&ServerMsg::Game(GameEvent::Spawn(spawn)));
        }

        fn wolf(&mut self, id: u32, x: f32) {
            self.spawn(
                id,
                x,
                EntityKind::Monster {
                    monster: self.data.monsters["wolf"].id,
                    hp: 40,
                    max_hp: 40,
                },
            );
        }

        fn loot(&mut self, id: u32, x: f32, yours: bool) {
            self.spawn(
                id,
                x,
                EntityKind::Loot {
                    item: self.data.items["wolf_pelt"].id,
                    yours,
                },
            );
        }

        fn has(&mut self, template: &str, location: ItemLocation, slot: u16) -> Uuid {
            let item = ItemView {
                id: Uuid::new_v4(),
                template: self.data.items[template].id,
                location,
                slot,
                quantity: 1,
            };
            self.belongings.items.insert(item.id, item.clone());
            item.id
        }

        fn decide_after(&mut self, ms: u64) -> Intent {
            self.now += Duration::from_millis(ms);
            self.fighter.decide(
                &self.view,
                &self.belongings,
                Vec3::default(),
                &self.data,
                self.now,
            )
        }
    }

    /// The skills asked for.
    fn skills<'a>(data: &'a GameData, intent: &Intent) -> Vec<(&'a str, Option<EntityId>)> {
        let skill = |a: &'_ GameRequest| matches!(a, GameRequest::UseSkill { .. });
        let all = intent.actions.iter().filter(|a| skill(a));
        all.filter_map(|a| match a {
            GameRequest::UseSkill { skill, target } => {
                Some((data.skills.get(*skill)?.key.as_str(), *target))
            }
            _ => None,
        })
        .collect()
    }

    #[test]
    fn attacks_the_nearest_monster_and_respects_cooldown_and_mana() {
        let mut s = Scene::new(Style::default());
        s.wolf(5, 20.0);
        s.wolf(6, 2.0);
        let intent = s.decide_after(0);
        let target = EntityId(6);
        assert_eq!(intent.actions[0], GameRequest::StartAttack { target });
        assert_eq!(skills(&s.data, &intent), [("power_strike", Some(target))]);
        assert_eq!(s.decide_after(50).actions, vec![]);
        // Another skill in the meantime, but not the same.
        let next = s.decide_after(400);
        assert_eq!(skills(&s.data, &next), [("fire_bolt", Some(target))]);
        let next = s.decide_after(400);
        assert!(skills(&s.data, &next) == [("whirlwind", None)]);
        let next = s.decide_after(400);
        assert_eq!(skills(&s.data, &next), []);
        let next = s.decide_after(6000);
        assert_eq!(skills(&s.data, &next).len(), 1);
        s.view.me.as_mut().unwrap().stats.mana = 3;
        let next = s.decide_after(60_000);
        assert_eq!(skills(&s.data, &next), []);
    }

    #[test]
    fn walks_to_a_distant_monster_and_shoots_on_the_way() {
        let mut s = Scene::new(Style::default());
        s.wolf(5, 10.0);
        let intent = s.decide_after(0);
        assert_eq!(skills(&s.data, &intent), [("fire_bolt", Some(EntityId(5)))]);
        assert_eq!(intent.actions.len(), 1, "{intent:?}");
        assert_eq!(intent.goal.unwrap().0.x, 10.0);
    }

    #[test]
    fn heals_and_drinks_when_weak() {
        let mut s = Scene::new(Style::default());
        let potion = s.has("health_potion", ItemLocation::Bag, 0);
        s.view.me.as_mut().unwrap().stats.hp = 40;
        let intent = s.decide_after(0);
        assert_eq!(skills(&s.data, &intent), [("mend", None)]);
        assert_eq!(intent.item, Some(ItemRequest::Use { item: potion }));
        assert_eq!(s.decide_after(5000).item, None, "potions share a cooldown");
        assert!(s.decide_after(4000).item.is_some());
    }

    #[test]
    fn a_brisk_one_drinks_at_the_first_scratch() {
        let brisk = Style {
            brisk: true,
            ..Style::default()
        };
        for (style, drinks) in [(Style::default(), false), (brisk, true)] {
            let mut s = Scene::new(style);
            let mana = s.has("mana_potion", ItemLocation::Bag, 0);
            let health = s.has("health_potion", ItemLocation::Bag, 1);
            s.view.me.as_mut().unwrap().stats.mana = 40;
            let first = drinks.then_some(ItemRequest::Use { item: mana });
            assert_eq!(s.decide_after(0).item, first);
            s.view.me.as_mut().unwrap().stats.hp = 85;
            let second = drinks.then_some(ItemRequest::Use { item: health });
            assert_eq!(s.decide_after(9000).item, second);
        }
    }

    #[test]
    fn goes_shopping_when_told_to_and_hurries_back() {
        let brisk = Style {
            brisk: true,
            ..Style::default()
        };
        let mut s = Scene::new(brisk);
        s.view.me.as_mut().unwrap().map = s.data.maps["town"].id;
        s.fighter.go_to_town();
        let merchant = s.data.maps["town"].npc[0].position;
        s.spawn(
            7,
            1.0,
            EntityKind::Npc {
                npc: s.data.npcs["merchant"].id,
            },
        );
        let goal = s.decide_after(0).goal.unwrap().0;
        assert_eq!(goal, ground(merchant));
        // Without gold or wares there is nothing to do.
        s.decide_after(400);
        assert_eq!(s.fighter.errands_done, 1);
        let portal = ground(s.data.maps["town"].portal[0].center);
        assert_eq!(s.decide_after(400).goal.unwrap().0, portal);
    }

    #[test]
    fn sells_what_is_useless_and_buys_what_helps() {
        let mut s = Scene::new(Style::default());
        let npc = EntityId(9);
        let deal = |s: &Scene, gold| {
            next_deal(
                npc,
                s.data.npcs["merchant"].id,
                &s.belongings,
                gold,
                &s.data,
            )
        };
        s.has("iron_sword", ItemLocation::Equipped, 0);
        let sword = s.has("rusty_sword", ItemLocation::Bag, 0);
        let sale = Some(ShopRequest::Sell {
            npc,
            item: sword,
            quantity: 1,
        });
        assert_eq!(deal(&s, 100), sale);
        s.belongings.items.remove(&sword);
        let [potion, cap, vest] =
            ["health_potion", "leather_cap", "leather_vest"].map(|key| s.data.items[key].id);
        let buys = |s: &Scene, gold| match deal(s, gold) {
            Some(ShopRequest::Buy { item, quantity, .. }) => Some((item, quantity)),
            other => {
                assert_eq!(other, None);
                None
            }
        };
        assert_eq!(buys(&s, 5), None);
        assert_eq!(buys(&s, 30), Some((potion, 2)));
        for slot in 0..4 {
            s.has("health_potion", ItemLocation::Bag, slot);
            s.has("mana_potion", ItemLocation::Bag, slot + 4);
        }
        assert_eq!(buys(&s, 45), Some((cap, 1)));
        s.has("leather_cap", ItemLocation::Equipped, 1);
        assert_eq!(buys(&s, 45), None);
        assert_eq!(buys(&s, 60), Some((vest, 1)));
    }

    #[test]
    fn goes_through_the_portal_to_where_it_hunts() {
        let mut s = Scene::new(Style::default());
        s.view.me.as_mut().unwrap().map = s.data.maps["town"].id;
        let portal = ground(s.data.maps["town"].portal[0].center);
        assert_eq!(s.decide_after(0).goal.unwrap().0, portal);
        s.view.me.as_mut().unwrap().map = s.data.maps["meadow"].id;
        s.fighter.errand = Some(Errand { done_since: None });
        assert_eq!(s.decide_after(0).goal.unwrap().0.z, 14.0);
    }

    #[test]
    fn picks_up_only_its_own_loot_one_at_a_time() {
        let mut s = Scene::new(Style::default());
        s.loot(7, 1.0, false);
        s.loot(8, 1.5, true);
        s.loot(9, 1.8, true);
        assert_eq!(
            s.decide_after(0).actions,
            [GameRequest::PickUp { drop: EntityId(8) }]
        );
        assert_eq!(s.decide_after(50).actions, vec![]);
        // Refused for good: goes on with the other one.
        let refused = GameEvent::ActionRejected {
            action: ActionKind::PickUp,
            reason: ActionError::NotYours,
        };
        s.fighter.observe(&[refused], None, s.now);
        assert_eq!(
            s.decide_after(50).actions,
            [GameRequest::PickUp { drop: EntityId(9) }]
        );
        // Hoarding: waits next to the loot.
        s.fighter.style.hoard = true;
        s.fighter.picking = None;
        let intent = s.decide_after(50);
        assert_eq!(intent.actions, vec![]);
        assert_eq!(intent.goal.unwrap().0.x, 1.5);
    }

    #[test]
    fn respawns_when_dead_and_nothing_else() {
        let mut s = Scene::new(Style::default());
        s.wolf(5, 1.0);
        s.view.apply_msg(&ServerMsg::Game(GameEvent::Died {
            id: EntityId(1),
            killer: None,
        }));
        assert_eq!(
            s.decide_after(0),
            Intent {
                actions: vec![GameRequest::Respawn],
                ..Intent::default()
            }
        );
        assert_eq!(s.decide_after(50), Intent::default());
        assert_eq!(s.decide_after(1000).actions, [GameRequest::Respawn]);
    }

    #[test]
    fn wears_the_best_weapon_and_keeps_room_in_the_bag() {
        let mut s = Scene::new(Style::default());
        s.has("rusty_sword", ItemLocation::Equipped, 0);
        let better = s.has("iron_sword", ItemLocation::Bag, 0);
        assert_eq!(
            s.decide_after(0).item,
            Some(ItemRequest::Equip { item: better })
        );
        s.belongings.items.remove(&better);
        s.has("rusty_sword", ItemLocation::Bag, 0);
        assert_eq!(s.decide_after(600).item, None);
        for slot in 1..28 {
            s.has("wolf_pelt", ItemLocation::Bag, slot);
        }
        let Some(ItemRequest::Destroy { item }) = s.decide_after(600).item else {
            panic!("must make room")
        };
        assert_eq!(
            s.belongings.items[&item].template,
            s.data.items["wolf_pelt"].id
        );
    }

    #[test]
    fn gives_up_a_target_it_cannot_reach() {
        let mut s = Scene::new(Style::default());
        s.wolf(5, 10.0);
        s.decide_after(0);
        s.decide_after(4100);
        assert_eq!(s.fighter.times_stuck, 1);
        assert_ne!(s.decide_after(50).goal.unwrap().0.x, 10.0);
    }
}
