//! State of the game while in the world: what the server told us, plus the
//! prediction of our own movement. No drawing, no UI, no networking: server
//! messages go in through [`World::on_event`] and [`World::on_moves`], and
//! requests come out through [`World::take_requests`].
//!
//! `now` is always the local time in seconds.

pub mod effects;
pub mod entities;
pub mod interpolation;
pub mod inventory;
pub mod log;
pub mod prediction;
pub mod skills;
pub mod targeting;

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::Context as _;
use collision::CollisionWorld;
use engine::Vec3;
use gamedata::{GameData, MapDef};
use protocol::{
    ActionKind, EnteredWorld, EntityId, GameEvent, GameRequest, ItemRequest, MoveInput, MoveUpdate,
    SelfStats,
};

use crate::text;
use effects::{Corpse, Effects, HitKind};
use entities::{Entity, Kind};
use interpolation::ServerClock;
use inventory::{item_name, Inventory, ItemRequests};
use log::{MessageLog, Tone};
use prediction::Predictor;
use skills::SkillBar;
use targeting::TabCycle;

pub fn to_glam(v: protocol::Vec3) -> Vec3 {
    Vec3::new(v.x, v.y, v.z)
}

pub fn to_wire(v: Vec3) -> protocol::Vec3 {
    protocol::Vec3::new(v.x, v.y, v.z)
}

/// Whether tick or sequence number `a` comes after `b`, also across the wrap.
pub fn is_newer(a: u32, b: u32) -> bool {
    a != b && a.wrapping_sub(b) < u32::MAX / 2
}

/// Distance on the ground.
pub fn ground_distance(a: Vec3, b: Vec3) -> f32 {
    (a.x - b.x).hypot(a.z - b.z)
}

/// Facing for a direction on the ground (see `protocol::MoveInput::yaw`).
pub fn yaw_towards(from: Vec3, to: Vec3) -> Option<f32> {
    let (dx, dz) = (to.x - from.x, to.z - from.z);
    (dx.hypot(dz) > 1e-3).then(|| dx.atan2(dz))
}

/// Monsters are drawn at least this far from the player, centre to centre.
const MONSTER_SPACE: f32 = 2.0;

pub struct World {
    pub data: Arc<GameData>,
    pub map: MapDef,
    pub collision: CollisionWorld,
    pub name: String,
    pub you: EntityId,
    pub me: Predictor,
    /// Where the player's own body is drawn in this frame.
    pub own_drawn: Vec3,
    pub stats: SelfStats,
    pub dead: bool,
    /// Template of the weapon in hand comes from the inventory.
    pub inventory: Inventory,
    pub entities: HashMap<EntityId, Entity>,
    pub skills: SkillBar,
    pub effects: Effects,
    pub log: MessageLog,
    /// Whether the last selected target died since it was selected.
    pub target_died: bool,
    target: Option<EntityId>,
    attacking: bool,
    clock: ServerClock,
    tab: TabCycle,
    item_requests: ItemRequests,
    requests: Vec<GameRequest>,
}

impl World {
    pub fn new(data: Arc<GameData>, name: String, entered: EnteredWorld) -> anyhow::Result<Self> {
        let map = data.maps.get(&entered.map).cloned().with_context(|| {
            format!(
                "The server put you on the map \"{}\", which this client does not have. \
                 The client's data files are out of date.",
                entered.map
            )
        })?;
        let player = &data.game.player;
        Ok(Self {
            collision: CollisionWorld::new(&map),
            map,
            name,
            you: entered.you,
            me: Predictor::new(
                to_glam(entered.position),
                entered.yaw,
                entered.next_input_seq,
                player.move_speed,
                player.radius,
            ),
            own_drawn: to_glam(entered.position),
            stats: entered.stats,
            dead: entered.dead,
            inventory: Inventory::new(entered.items),
            entities: HashMap::new(),
            skills: SkillBar::new(&data),
            effects: Effects::default(),
            log: MessageLog::default(),
            target_died: false,
            target: None,
            attacking: false,
            clock: ServerClock::default(),
            tab: TabCycle::default(),
            item_requests: ItemRequests::default(),
            requests: Vec::new(),
            data,
        })
    }

    // --- Queries ------------------------------------------------------------

    pub fn target(&self) -> Option<EntityId> {
        self.target
    }

    pub fn target_entity(&self) -> Option<&Entity> {
        self.entities.get(&self.target?)
    }

    pub fn attacking(&self) -> bool {
        self.attacking
    }

    /// Where another entity is drawn now. The server lets a monster stand so
    /// close that it would be drawn inside the player's body, and hidden by it;
    /// the picture keeps some space. Nothing but the picture uses this.
    pub fn drawn(&self, entity: &Entity, now: f64) -> (Vec3, f32) {
        let (position, yaw) = entity.track.at(self.clock.draw_time(now));
        let attacker = matches!(entity.kind, entities::Kind::Monster { .. });
        if !attacker || self.dead {
            return (position, yaw);
        }
        let away = (position - self.own_drawn).with_y(0.0);
        let distance = away.length();
        if distance >= MONSTER_SPACE {
            return (position, yaw);
        }
        let direction = if distance > 0.05 {
            away / distance
        } else {
            // On the same spot: it looks at the player from in front.
            -Vec3::new(yaw.sin(), 0.0, yaw.cos())
        };
        let apart = self.own_drawn + direction * MONSTER_SPACE;
        (apart.with_y(position.y), yaw)
    }

    pub fn distance_to(&self, entity: &Entity) -> f32 {
        ground_distance(self.me.position(), entity.newest_position())
    }

    /// The nearest entity that `wanted` accepts.
    pub fn nearest(&self, wanted: impl Fn(&Entity) -> bool) -> Option<(EntityId, &Entity)> {
        self.entities
            .iter()
            .filter(|(_, e)| wanted(e))
            .map(|(id, e)| (*id, e))
            .min_by(|a, b| self.distance_to(a.1).total_cmp(&self.distance_to(b.1)))
    }

    pub fn player_named(&self, name: &str) -> Option<(EntityId, &Entity)> {
        self.nearest(|e| e.is_player() && e.name.eq_ignore_ascii_case(name))
    }

    /// The player's own drop that the pick-up key would take.
    pub fn loot_in_reach(&self) -> Option<(EntityId, &Entity)> {
        self.nearest(Entity::is_my_loot)
            .filter(|(_, e)| self.distance_to(e) <= self.data.game.world.loot_pickup_range)
    }

    pub fn item_request_open(&self) -> bool {
        self.item_requests.any_open()
    }

    // --- Player's intentions --------------------------------------------------

    /// Requests to send since the last call.
    pub fn take_requests(&mut self) -> Vec<GameRequest> {
        std::mem::take(&mut self.requests)
    }

    /// One fixed step. `dir` is the wanted direction (x, z). Returns the
    /// inputs to send, none while dead.
    pub fn step(&mut self, dir: [f32; 2]) -> Vec<MoveInput> {
        if self.dead {
            return Vec::new();
        }
        let yaw = self.wanted_yaw(dir);
        self.me.step(&self.collision, dir, yaw);
        self.me.recent_inputs()
    }

    /// Faces the way it moves, or the enemy while standing and fighting.
    fn wanted_yaw(&self, dir: [f32; 2]) -> f32 {
        if dir[0].hypot(dir[1]) > 1e-3 {
            return dir[0].atan2(dir[1]);
        }
        let enemy = self.target_entity().filter(|e| {
            self.attacking && self.distance_to(e) < self.data.game.player.attack_range * 2.0
        });
        enemy
            .and_then(|e| yaw_towards(self.me.position(), e.newest_position()))
            .unwrap_or(self.me.yaw())
    }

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

    /// The selected enemy, or a message saying why there is none.
    fn enemy(&mut self, now: f64) -> Option<EntityId> {
        let problem = if self.dead {
            "You are dead."
        } else {
            match self.target {
                Some(id) if self.can_attack(id) => return Some(id),
                Some(_) => "You can only attack living monsters.",
                None => "Select a target first (Tab or click).",
            }
        };
        self.log.add(Tone::Problem, problem, now);
        None
    }

    pub fn start_attack(&mut self, now: f64) {
        if self.target.is_none() && !self.dead {
            self.select_next_monster(now);
        }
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
        let (key, name) = (skill.def.key.clone(), skill.def.name.clone());
        let ready = skill.remaining(now) <= 0.0;
        if ready && !skill.usable(now) {
            return; // Already asked; the answer is on its way.
        }
        let Some(target) = self.enemy(now) else {
            return;
        };
        if !ready {
            self.log
                .add(Tone::Problem, format!("{name} is not ready yet."), now);
            return;
        }
        self.skills.asked(index, now);
        self.requests
            .push(GameRequest::UseSkill { skill: key, target });
    }

    pub fn pick_up_nearest(&mut self, now: f64) {
        match self.loot_in_reach().map(|(id, _)| id) {
            Some(id) => self.pick_up(id, now),
            None => {
                let text = if self.nearest(Entity::is_my_loot).is_some() {
                    "Your loot is too far away."
                } else {
                    "There is no loot of yours here."
                };
                self.log.add(Tone::Problem, text, now);
            }
        }
    }

    pub fn pick_up(&mut self, drop: EntityId, now: f64) {
        let Some(loot) = self.entities.get(&drop) else {
            return;
        };
        let problem = if self.dead {
            Some("You are dead.")
        } else if !loot.is_my_loot() {
            Some("That loot belongs to someone else.")
        } else if self.distance_to(loot) > self.data.game.world.loot_pickup_range {
            Some("Your loot is too far away.")
        } else if self.inventory.bag_full() {
            Some("Your bag is full.")
        } else {
            None
        };
        match problem {
            Some(text) => self.log.add(Tone::Problem, text, now),
            None => self.requests.push(GameRequest::PickUp { drop }),
        }
    }

    pub fn respawn(&mut self) {
        if self.dead {
            self.requests.push(GameRequest::Respawn);
        }
    }

    pub fn item(&mut self, op: ItemRequest) {
        let req = self.item_requests.open(&op);
        self.requests.push(GameRequest::Item { req, op });
    }

    // --- What the server says -------------------------------------------------

    pub fn on_moves(&mut self, update: &MoveUpdate, now: f64) {
        self.clock.observe(update.tick, now);
        if let Some(ack) = &update.ack {
            // Also while dead: the server acknowledges steps that were still on
            // their way at the moment of death without applying them, so the
            // acks are what puts the body back where the server has it.
            self.me.acknowledge(&self.collision, update.tick, ack);
        }
        for m in &update.entities {
            // Unknown ids: the `Spawn` is still on its way, or it is gone.
            if let Some(entity) = self.entities.get_mut(&m.id) {
                entity.track.push(update.tick, to_glam(m.position), m.yaw);
            }
        }
    }

    pub fn on_event(&mut self, event: GameEvent, now: f64) {
        match event {
            GameEvent::Spawn(spawn) => {
                if spawn.id != self.you {
                    self.entities
                        .insert(spawn.id, Entity::new(&self.data, spawn));
                }
            }
            GameEvent::Despawn { id } => self.despawn(id, now),
            GameEvent::Attack {
                attacker,
                target,
                skill,
                damage,
                target_hp,
            } => self.on_attack(attacker, target, skill, damage, target_hp, now),
            GameEvent::Health { id, hp, max_hp } => {
                if id == self.you {
                    self.stats.hp = hp;
                    self.stats.max_hp = max_hp;
                } else if let Some(entity) = self.entities.get_mut(&id) {
                    entity.hp = hp;
                    entity.max_hp = max_hp;
                }
            }
            GameEvent::Died { id, killer } => self.on_death(id, killer, now),
            GameEvent::Respawned { id, position, hp } => {
                if id == self.you {
                    self.dead = false;
                    self.stats.hp = hp;
                    self.me.teleport(to_glam(position));
                } else if let Some(entity) = self.entities.get_mut(&id) {
                    entity.dead = false;
                    entity.hp = hp;
                    entity.track.teleport(to_glam(position));
                }
            }
            GameEvent::ActionRejected { action, reason } => {
                match action {
                    ActionKind::StartAttack => self.attacking = false,
                    ActionKind::UseSkill => self.skills.rejected(),
                    ActionKind::PickUp | ActionKind::Respawn => {}
                }
                self.log
                    .add(Tone::Problem, text::action_error(action, reason), now);
            }
            GameEvent::Stats(stats) => self.stats = stats,
            GameEvent::ItemResult { req, result } => {
                let what = self.item_requests.close(req);
                if let Err(error) = result {
                    self.log
                        .add(Tone::Problem, text::item_error(what, error), now);
                }
            }
            GameEvent::InventoryChanged { upserts, removed } => {
                for item in self.inventory.apply(upserts, &removed) {
                    let name = item_name(&self.data, &item.template);
                    self.log
                        .add(Tone::Gain, format!("You received: {name}."), now);
                }
            }
            GameEvent::Appearance { id, weapon } => {
                if let Some(entity) = self.entities.get_mut(&id) {
                    if let Kind::Player { weapon: current } = &mut entity.kind {
                        *current = weapon;
                    }
                }
            }
        }
    }

    fn on_attack(
        &mut self,
        attacker: EntityId,
        target: EntityId,
        skill: Option<String>,
        damage: u32,
        target_hp: u32,
        now: f64,
    ) {
        let at = if target == self.you {
            self.stats.hp = target_hp;
            Some(self.me.position())
        } else if let Some(entity) = self.entities.get_mut(&target) {
            entity.hp = target_hp;
            let entity = &self.entities[&target];
            Some(self.drawn(entity, now).0)
        } else {
            None
        };
        if attacker == self.you {
            if let Some(key) = &skill {
                self.skills.used(key, now);
            }
        }
        self.effects.hit(attacker, target, now);
        if let Some(at) = at {
            let kind = match (attacker == self.you, target == self.you, &skill) {
                (_, true, _) => HitKind::Taken,
                (true, _, Some(_)) => HitKind::DealtSkill,
                (true, _, None) => HitKind::Dealt,
                _ => HitKind::Other,
            };
            self.effects.add_number(at, damage, kind, now);
        }
    }

    fn on_death(&mut self, id: EntityId, killer: Option<EntityId>, now: f64) {
        if id == self.you {
            self.dead = true;
            self.stats.hp = 0;
            // The server ends the attack by itself.
            self.attacking = false;
            let killer = killer.and_then(|k| self.entities.get(&k));
            let text = match killer {
                Some(killer) => format!("You were killed by: {}.", killer.name),
                None => "You died.".to_owned(),
            };
            self.log.add(Tone::Problem, text, now);
            return;
        }
        if self.target == Some(id) {
            self.target_died = true;
            self.attacking = false;
        }
        if let Some(entity) = self.entities.get_mut(&id) {
            entity.dead = true;
            entity.hp = 0;
            if killer == Some(self.you) {
                let text = format!("You killed: {}.", entity.name);
                self.log.add(Tone::Info, text, now);
            }
        }
    }

    fn despawn(&mut self, id: EntityId, now: f64) {
        let Some(entity) = self.entities.remove(&id) else {
            return;
        };
        if self.target == Some(id) {
            self.target = None;
            self.attacking = false;
        }
        if let Kind::Monster { key } = &entity.kind {
            if entity.dead {
                let (position, yaw) = self.drawn(&entity, now);
                self.effects.corpses.push(Corpse {
                    monster: key.clone(),
                    position,
                    yaw,
                    start: now,
                });
            }
        }
    }
}

#[cfg(test)]
pub mod testing {
    use super::*;
    use protocol::{EntityKind, EntitySpawn, ItemLocation, ItemView};
    use uuid::Uuid;

    pub fn data() -> GameData {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../data");
        GameData::load(dir).expect("data/ must load")
    }

    pub fn item(template: &str, slot: u16) -> ItemView {
        ItemView {
            id: Uuid::new_v4(),
            template: template.into(),
            location: ItemLocation::Bag,
            slot,
        }
    }

    pub const YOU: EntityId = EntityId(1);

    pub fn world() -> World {
        let entered = EnteredWorld {
            character_id: Uuid::nil(),
            map: "meadow".into(),
            you: YOU,
            position: protocol::Vec3::default(),
            yaw: 0.0,
            stats: SelfStats {
                hp: 100,
                max_hp: 100,
                attack: 5,
            },
            dead: false,
            items: Vec::new(),
            next_input_seq: 1,
        };
        World::new(Arc::new(data()), "Hero".into(), entered).unwrap()
    }

    pub fn spawn(id: u32, x: f32, kind: EntityKind) -> GameEvent {
        GameEvent::Spawn(EntitySpawn {
            id: EntityId(id),
            position: protocol::Vec3::new(x, 0.0, 0.0),
            yaw: 0.0,
            kind,
        })
    }

    pub fn wolf(id: u32, x: f32) -> GameEvent {
        spawn(
            id,
            x,
            EntityKind::Monster {
                monster: "wolf".into(),
                hp: 40,
                max_hp: 40,
            },
        )
    }

    pub fn loot(id: u32, x: f32, yours: bool) -> GameEvent {
        spawn(
            id,
            x,
            EntityKind::Loot {
                item: "rusty_sword".into(),
                yours,
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;
    use protocol::{ActionError, EntityMove, ItemError, MoveAck};

    fn attack(attacker: u32, target: u32, damage: u32, target_hp: u32) -> GameEvent {
        GameEvent::Attack {
            attacker: EntityId(attacker),
            target: EntityId(target),
            skill: None,
            damage,
            target_hp,
        }
    }

    fn moved(tick: u32, id: u32, x: f32) -> MoveUpdate {
        MoveUpdate {
            tick,
            ack: None,
            entities: vec![EntityMove {
                id: EntityId(id),
                position: protocol::Vec3::new(x, 0.0, 0.0),
                yaw: 0.0,
            }],
        }
    }

    #[test]
    fn a_close_monster_is_drawn_in_front_of_the_player_not_inside() {
        let mut w = world();
        w.on_event(wolf(7, 1.0), 0.0);
        w.on_event(wolf(8, 5.0), 0.0);
        let at = |w: &World, id| w.drawn(&w.entities[&EntityId(id)], 0.0).0;
        assert!((at(&w, 7).x - MONSTER_SPACE).abs() < 1e-4);
        assert!((at(&w, 8).x - 5.0).abs() < 1e-4);
        let real = w.distance_to(&w.entities[&EntityId(7)]);
        assert!((real - 1.0).abs() < 1e-4, "only the picture changes");
        w.own_drawn = Vec3::X;
        assert!(at(&w, 7).is_finite(), "on the same spot");
    }

    #[test]
    fn tick_order_survives_the_wrap() {
        assert!(is_newer(5, 4) && !is_newer(4, 5) && !is_newer(4, 4));
        assert!(is_newer(1, u32::MAX) && !is_newer(u32::MAX, 1));
    }

    #[test]
    fn unknown_and_stale_movement_is_ignored() {
        let mut w = world();
        w.on_moves(&moved(10, 7, 3.0), 0.0);
        assert!(w.entities.is_empty());
        w.on_event(wolf(7, 3.0), 0.0);
        w.on_moves(&moved(12, 7, 3.4), 0.1);
        w.on_moves(&moved(11, 7, 3.2), 0.1);
        assert_eq!(w.entities[&EntityId(7)].newest_position().x, 3.4);
    }

    #[test]
    fn killing_a_monster() {
        let mut w = world();
        w.on_event(wolf(7, 2.0), 0.0);
        w.start_attack(0.0);
        assert_eq!(w.target(), Some(EntityId(7)), "takes the nearest");
        assert_eq!(
            w.take_requests(),
            vec![GameRequest::StartAttack {
                target: EntityId(7)
            }]
        );
        w.on_event(attack(1, 7, 40, 0), 1.0);
        assert_eq!(w.effects.numbers[0].kind, HitKind::Dealt);
        w.on_event(
            GameEvent::Died {
                id: EntityId(7),
                killer: Some(YOU),
            },
            1.0,
        );
        assert!(w.target_died && !w.attacking());
        w.on_event(GameEvent::Despawn { id: EntityId(7) }, 1.0);
        assert!(w.target().is_none() && w.target_died);
        assert_eq!(w.effects.corpses.len(), 1);
        assert!(w.take_requests().is_empty());
    }

    #[test]
    fn the_attack_follows_the_selection() {
        let mut w = world();
        w.on_event(wolf(7, 2.0), 0.0);
        w.on_event(wolf(8, 3.0), 0.0);
        w.start_attack(0.0);
        w.take_requests();
        w.select_next_monster(0.5);
        assert_eq!(
            w.take_requests(),
            vec![GameRequest::StartAttack {
                target: EntityId(8)
            }]
        );
        w.select(None);
        assert_eq!(w.take_requests(), vec![GameRequest::StopAttack]);
        assert!(!w.attacking());
    }

    #[test]
    fn a_refused_attack_ends_and_is_explained() {
        let mut w = world();
        w.on_event(wolf(7, 2.0), 0.0);
        w.start_attack(0.0);
        w.on_event(
            GameEvent::ActionRejected {
                action: ActionKind::StartAttack,
                reason: ActionError::InvalidTarget,
            },
            0.1,
        );
        assert!(!w.attacking());
        assert_eq!(w.log.recent(0.1, 5.0, 5).count(), 1);
    }

    #[test]
    fn dying_and_coming_back() {
        let mut w = world();
        w.on_event(wolf(7, 2.0), 0.0);
        w.on_event(attack(7, 1, 6, 94), 0.0);
        assert_eq!(w.stats.hp, 94);
        let died = GameEvent::Died {
            id: YOU,
            killer: Some(EntityId(7)),
        };
        w.on_event(died, 1.0);
        assert!(w.dead && w.stats.hp == 0);
        assert!(w.step([1.0, 0.0]).is_empty(), "the dead do not move");
        w.start_attack(1.0);
        assert!(w.take_requests().is_empty());
        w.respawn();
        assert_eq!(w.take_requests(), vec![GameRequest::Respawn]);
        w.on_event(
            GameEvent::Respawned {
                id: YOU,
                position: protocol::Vec3::new(1.0, 0.0, 2.0),
                hp: 100,
            },
            2.0,
        );
        assert!(!w.dead && w.stats.hp == 100);
        assert_eq!(w.me.position(), Vec3::new(1.0, 0.0, 2.0));
        assert_eq!(w.step([0.0, 0.0]).len(), 1);
    }

    #[test]
    fn loot_rules_are_explained_before_asking() {
        let mut w = world();
        w.pick_up_nearest(0.0);
        w.on_event(loot(5, 1.0, false), 0.0);
        w.on_event(loot(6, 20.0, true), 0.0);
        w.pick_up_nearest(0.0);
        w.pick_up(EntityId(5), 0.0);
        assert!(w.take_requests().is_empty());
        assert_eq!(w.log.recent(0.0, 5.0, 9).count(), 3);
        w.on_event(loot(9, 2.0, true), 0.0);
        w.pick_up_nearest(0.0);
        assert_eq!(
            w.take_requests(),
            vec![GameRequest::PickUp { drop: EntityId(9) }]
        );
    }

    #[test]
    fn skill_use_and_its_cooldown() {
        let mut w = world();
        w.use_skill(0, 0.0);
        assert!(w.take_requests().is_empty(), "no target");
        w.on_event(wolf(7, 2.0), 0.0);
        w.select(Some(EntityId(7)));
        w.use_skill(0, 1.0);
        w.use_skill(0, 1.1);
        assert_eq!(w.take_requests().len(), 1, "asked once");
        let skill = Some(w.skills.0[0].def.key.clone());
        w.on_event(
            GameEvent::Attack {
                attacker: YOU,
                target: EntityId(7),
                skill,
                damage: 12,
                target_hp: 28,
            },
            1.2,
        );
        w.use_skill(0, 2.0);
        assert!(w.take_requests().is_empty(), "on cooldown");
        assert_eq!(w.effects.numbers[0].kind, HitKind::DealtSkill);
    }

    #[test]
    fn item_errors_name_the_request() {
        let mut w = world();
        let it = item("wolf_pelt", 0);
        w.item(ItemRequest::Equip { item: it.id });
        let requests = w.take_requests();
        let GameRequest::Item { req, .. } = requests[0] else {
            panic!("{requests:?}");
        };
        assert!(w.item_request_open());
        w.on_event(
            GameEvent::ItemResult {
                req,
                result: Err(ItemError::NotEquippable),
            },
            0.0,
        );
        assert!(!w.item_request_open());
        let line = w.log.recent(0.0, 5.0, 1).next().unwrap().text.clone();
        assert!(line.contains("equip the item"), "{line}");
    }

    #[test]
    fn acks_reach_the_prediction() {
        let mut w = world();
        w.step([0.0, 1.0]);
        let ack = MoveAck {
            input_seq: 1,
            position: protocol::Vec3::new(2.0, 0.0, 2.0),
        };
        w.on_moves(
            &MoveUpdate {
                tick: 5,
                ack: Some(ack),
                entities: vec![],
            },
            0.0,
        );
        assert_eq!(w.me.position(), Vec3::new(2.0, 0.0, 2.0));
    }
}
