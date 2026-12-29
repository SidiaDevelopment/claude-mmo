//! Monsters, skills and levels of the pretend server: enough to see them.

use collision::distance;
use gamedata::{MonsterDef, SkillEffect};
use protocol::{
    ActionError, ActionKind, EntityId, EntityKind, EntityMove, GameEvent, ItemId, MonsterId,
    SelfStats, SkillId, Vec3, TICK_DT, TICK_HZ,
};

use super::{FakeServer, ME};

pub struct Mob {
    pub position: Vec3,
    pub yaw: f32,
    pub home: Vec3,
    /// `None` for everybody else.
    pub monster: Option<MonsterId>,
    pub hp: u32,
    pub max_hp: u32,
    /// Stands still and never bites, for pictures.
    pub tame: bool,
    /// Item in it, for loot.
    pub loot: Option<ItemId>,
    angry: bool,
    goal: Option<Vec3>,
    /// Tick at which it does something again.
    next: u32,
}

impl Mob {
    pub fn new(position: Vec3, yaw: f32) -> Self {
        Self {
            position,
            yaw,
            home: position,
            monster: None,
            hp: 0,
            max_hp: 0,
            tame: false,
            loot: None,
            angry: false,
            goal: None,
            next: 0,
        }
    }
}

fn ticks(ms: u32) -> u32 {
    ms * TICK_HZ / 1000
}

impl FakeServer {
    pub(super) fn stats(&self) -> SelfStats {
        let (player, growth) = (&self.data.game.player, &self.data.game.progression);
        let (level, xp, xp_next) = growth.level_for(self.total_xp);
        let above_one = u32::from(level) - 1;
        let worn = self.bag.0.items();
        let worn = worn.filter(|i| matches!(i.place, rules::Place::Equipped(_)));
        let worn: Vec<_> = worn
            .filter_map(|i| self.data.items.get(i.template))
            .collect();
        SelfStats {
            hp: self.hp,
            max_hp: player.max_hp
                + growth.hp_per_level * above_one
                + worn.iter().map(|d| d.max_hp).sum::<u32>(),
            mana: self.mana,
            max_mana: player.max_mana + growth.mana_per_level * above_one,
            attack: player.base_attack
                + growth.attack_per_level * above_one
                + worn.iter().map(|d| d.attack).sum::<u32>(),
            defense: worn.iter().map(|d| d.defense).sum(),
            level,
            xp,
            xp_next,
            gold: self.gold,
        }
    }

    pub(super) fn send_stats(&mut self) {
        let stats = self.stats();
        self.event(GameEvent::Stats(stats));
    }

    pub(super) fn send_health(&mut self) {
        let (hp, max_hp) = (self.hp, self.stats().max_hp);
        self.event(GameEvent::Health { id: ME, hp, max_hp });
    }

    fn reject(&mut self, action: ActionKind, reason: ActionError) {
        self.event(GameEvent::ActionRejected { action, reason });
    }

    fn monster(&self, id: EntityId) -> Option<&MonsterDef> {
        let mob = self.mobs.get(&id).filter(|m| m.hp > 0)?;
        self.data.monsters.get(mob.monster?)
    }

    pub(super) fn start_attack(&mut self, target: EntityId) {
        if self.map.safe {
            self.reject(ActionKind::StartAttack, ActionError::SafeZone);
        } else if self.monster(target).is_none() {
            self.reject(ActionKind::StartAttack, ActionError::InvalidTarget);
        } else {
            self.target = Some(target);
        }
    }

    pub(super) fn use_skill(&mut self, id: SkillId, target: Option<EntityId>) {
        let Some(skill) = self.data.skills.get(id).cloned() else {
            return self.reject(ActionKind::UseSkill, ActionError::UnknownSkill);
        };
        let harms = skill.effect != SkillEffect::Heal;
        let near = |mob: &EntityId| {
            let mob = self.mobs.get(mob);
            mob.is_some_and(|m| distance(m.position, self.position) <= skill.range)
        };
        let ready = self.cooldowns.get(&id).is_none_or(|t| *t <= self.tick);
        let target = target.filter(|id| self.monster(*id).is_some());
        let single = matches!(skill.effect, SkillEffect::Damage | SkillEffect::Blast);
        let problem = if self.dead {
            Some(ActionError::WrongState)
        } else if harms && self.map.safe {
            Some(ActionError::SafeZone)
        } else if single && target.is_none() {
            Some(ActionError::InvalidTarget)
        } else if !ready {
            Some(ActionError::OnCooldown)
        } else if self.mana < skill.mana_cost {
            Some(ActionError::NotEnoughMana)
        } else if single && !target.is_some_and(|t| near(&t)) {
            Some(ActionError::OutOfRange)
        } else {
            None
        };
        if let Some(problem) = problem {
            return self.reject(ActionKind::UseSkill, problem);
        }
        let mut victims: Vec<EntityId> = match skill.effect {
            SkillEffect::Damage => target.into_iter().collect(),
            SkillEffect::AreaDamage => self.mobs.keys().copied().filter(near).collect(),
            SkillEffect::Heal | SkillEffect::Blast => Vec::new(),
        };
        victims.sort();
        self.mana -= skill.mana_cost;
        let ready = self.tick + ticks(skill.cooldown_ms);
        self.cooldowns.insert(id, ready);
        let blast = skill.effect == SkillEffect::Blast;
        let at = target.filter(|_| blast).map(|t| self.mobs[&t].position);
        if let Some(at) = at {
            let due = self.tick + ticks(skill.delay_ms);
            self.blasts.push((due, at, id));
        }
        let used = GameEvent::SkillUsed {
            caster: ME,
            skill: id,
            at,
        };
        self.event(used);
        let damage = self.stats().attack as f32 * skill.damage_multiplier;
        for victim in victims {
            self.hit(victim, damage.round() as u32, Some(id));
        }
        if skill.heal > 0 {
            self.hp = (self.hp + skill.heal).min(self.stats().max_hp);
            self.send_health();
        }
        self.send_stats();
    }

    /// Call once in every tick.
    pub(super) fn strike_blasts(&mut self) {
        let tick = self.tick;
        let due: Vec<_> = self.blasts.extract_if(.., |b| b.0 <= tick).collect();
        for (_, place, id) in due {
            let Some(skill) = self.data.skills.get(id).cloned() else {
                continue;
            };
            let damage = self.stats().attack as f32 * skill.damage_multiplier;
            let near = |m: &Mob| distance(m.position, place) <= skill.radius;
            let mobs = self.mobs.iter().filter(|(_, m)| near(m));
            let mut victims: Vec<_> = mobs.map(|(id, _)| *id).collect();
            victims.sort();
            for victim in victims {
                self.hit(victim, damage.round() as u32, Some(id));
            }
        }
    }

    fn hit(&mut self, target: EntityId, damage: u32, skill: Option<SkillId>) {
        if self.monster(target).is_none() {
            return;
        }
        let Some(mob) = self.mobs.get_mut(&target) else {
            return;
        };
        mob.hp = mob.hp.saturating_sub(damage);
        mob.angry = true;
        let target_hp = mob.hp;
        self.in_combat();
        self.event(GameEvent::Attack {
            attacker: ME,
            target,
            skill,
            damage,
            target_hp,
        });
        if target_hp == 0 {
            self.kill(target);
        }
    }

    fn kill(&mut self, id: EntityId) {
        let Some(mob) = self.mobs.get(&id) else {
            return;
        };
        let at = [mob.position.x + 0.4, mob.position.z + 0.3];
        let def = mob.monster.and_then(|id| self.data.monsters.get(id));
        let Some(def) = def.cloned() else {
            return;
        };
        if let Some(drop) = def.loot.first() {
            let item = drop.item;
            let kind = EntityKind::Loot { item, yours: true };
            let loot = self.spawn(kind, at, 0.7);
            if let Some(mob) = self.mobs.get_mut(&loot) {
                mob.loot = Some(item);
            }
        }
        let killer = Some(ME);
        self.event(GameEvent::Died { id, killer });
        if self.target == Some(id) {
            self.target = None;
        }
        self.gain_xp(def.xp);
        if def.gold[1] > 0 {
            let amount = def.gold[1];
            self.gold += u64::from(amount);
            self.event(GameEvent::GoldLooted { amount });
        }
        self.send_stats();
        self.remove(id);
        self.story_kill(def.id);
    }

    pub(super) fn gain_xp(&mut self, amount: u32) {
        let before = self.stats().level;
        self.total_xp += u64::from(amount);
        self.event(GameEvent::XpGained { amount });
        let stats = self.stats();
        if stats.level > before {
            (self.hp, self.mana) = (stats.max_hp, stats.max_mana);
            let level = stats.level;
            self.event(GameEvent::LevelUp { id: ME, level });
        }
    }

    pub(super) fn pick_up(&mut self, drop: EntityId) {
        let item = self.mobs.get(&drop).and_then(|m| m.loot);
        let Some(item) = item else {
            return self.reject(ActionKind::PickUp, ActionError::InvalidTarget);
        };
        if self.gain(item, 1) {
            self.remove(drop);
            self.story_item(item);
        } else {
            self.reject(ActionKind::PickUp, ActionError::BagFull);
        }
    }

    pub(super) fn respawn(&mut self) {
        if !self.dead {
            return self.reject(ActionKind::Respawn, ActionError::WrongState);
        }
        self.dead = false;
        self.hp = self.stats().max_hp;
        self.position = self.collision.ground_at(self.map.spawn);
        for mob in self.mobs.values_mut() {
            mob.angry = false;
        }
        self.event(GameEvent::Respawned {
            id: ME,
            position: self.position,
            hp: self.hp,
        });
    }

    /// The player's own blows.
    pub(super) fn fight(&mut self) {
        let Some(target) = self.target.filter(|_| !self.dead) else {
            return;
        };
        let player = &self.data.game.player;
        let (range, interval) = (player.attack_range, ticks(player.attack_interval_ms));
        let near = self.mobs.get(&target);
        let near = near.is_some_and(|m| distance(m.position, self.position) <= range);
        if near && self.tick >= self.next_attack {
            self.next_attack = self.tick + interval;
            self.hit(target, self.stats().attack, None);
        }
    }

    /// Monsters stroll around, or run after the player and bite.
    pub(super) fn move_mobs(&mut self) -> Vec<EntityMove> {
        let mut moved = Vec::new();
        let mut ids: Vec<EntityId> = self.mobs.keys().copied().collect();
        ids.sort();
        for id in ids {
            let Some(def) = self.monster(id).cloned() else {
                continue;
            };
            let wish = (self.chance(), self.chance(), self.chance());
            let Some(mob) = self.mobs.get_mut(&id) else {
                continue;
            };
            let away = distance(mob.position, self.position);
            if !self.dead && !mob.tame && away < def.aggro_radius {
                mob.angry = true;
            }
            if mob.angry && !self.dead {
                mob.goal = (away > def.attack_range * 0.8).then_some(self.position);
                turn(mob, self.position);
                if away <= def.attack_range && self.tick >= mob.next {
                    mob.next = self.tick + ticks(def.attack_interval_ms);
                    self.bite(id, &def);
                }
            } else if !mob.tame && mob.goal.is_none() && self.tick >= mob.next {
                mob.next = self.tick + 60 + (wish.2 * 160.0) as u32;
                let (x, z) = ((wish.0 - 0.5) * 9.0, (wish.1 - 0.5) * 9.0);
                let goal = [mob.home.x + x, mob.home.z + z];
                mob.goal = Some(self.collision.ground_at(goal));
            }
            let speed = |angry| def.move_speed * if angry { 1.0 } else { 0.45 };
            let Some(mob) = self.mobs.get_mut(&id) else {
                continue;
            };
            if let Some(goal) = mob.goal {
                turn(mob, goal);
                let dir = [mob.yaw.sin(), mob.yaw.cos()];
                let from = mob.position;
                let speed = speed(mob.angry);
                mob.position = self.collision.step(from, dir, speed, def.radius, TICK_DT);
                let stuck = distance(from, mob.position) < 0.02;
                if stuck || distance(mob.position, goal) < 0.4 {
                    mob.goal = None;
                }
                moved.extend(self.move_of(id));
            }
        }
        moved
    }

    fn bite(&mut self, attacker: EntityId, def: &MonsterDef) {
        let damage = def.attack.saturating_sub(self.stats().defense).max(1);
        self.in_combat();
        self.hp = self.hp.saturating_sub(damage);
        self.event(GameEvent::Attack {
            attacker,
            target: ME,
            skill: None,
            damage,
            target_hp: self.hp,
        });
        if self.hp == 0 {
            self.dead = true;
            self.target = None;
            let killer = Some(attacker);
            self.event(GameEvent::Died { id: ME, killer });
        }
    }

    pub(super) fn regenerate(&mut self) {
        if self.tick.is_multiple_of(5 * TICK_HZ) && !self.dead {
            let more = self.data.game.player.mana_regen_per_5s;
            let mana = (self.mana + more).min(self.stats().max_mana);
            if mana != self.mana {
                self.mana = mana;
                self.send_stats();
            }
        }
    }

    pub(super) fn fight_cue(&mut self, name: &str) -> bool {
        match name {
            // One of each, side by side in front of the player.
            "line_up" => {
                let kinds = ["wolf", "boar", "bandit", "alpha_wolf"];
                let kinds = kinds.map(|key| self.data.monsters.id_of(key));
                for (i, monster) in kinds.into_iter().flatten().enumerate() {
                    let side = (i as f32 - 1.5) * 2.7;
                    let ahead = 6.0;
                    let (sin, cos) = self.yaw.sin_cos();
                    let at = [
                        self.position.x + sin * ahead - cos * side,
                        self.position.z + cos * ahead + sin * side,
                    ];
                    let id = self.spawn_monster(monster, at, true);
                    if let Some(mob) = self.mobs.get_mut(&id) {
                        turn(mob, self.position);
                        mob.home = mob.position;
                    }
                    self.turned(id);
                }
            }
            // One wolf after the other, 40, 60 and 80 m in front of the player.
            "far_wolves" => {
                let Some(wolf) = self.data.monsters.id_of("wolf") else {
                    return false;
                };
                let (sin, cos) = self.yaw.sin_cos();
                for (i, ahead) in [40.0, 60.0, 80.0].into_iter().enumerate() {
                    let side = (i as f32 - 1.0) * 5.0;
                    let at = [
                        self.position.x + sin * ahead - cos * side,
                        self.position.z + cos * ahead + sin * side,
                    ];
                    let id = self.spawn_monster(wolf, at, true);
                    if let Some(mob) = self.mobs.get_mut(&id) {
                        turn(mob, self.position);
                        mob.home = mob.position;
                    }
                }
            }
            "wake" => {
                for mob in self.mobs.values_mut() {
                    mob.tame = false;
                }
            }
            // Everybody forgets the player.
            "calm" => {
                for mob in self.mobs.values_mut() {
                    (mob.tame, mob.angry, mob.goal) = (true, false, None);
                }
            }
            "low_mana" => {
                self.mana = 11;
                self.send_stats();
            }
            "low_health" => {
                self.hp = 14;
                self.send_health();
            }
            "almost_level" => {
                let stats = self.stats();
                self.total_xp += u64::from(stats.xp_next.saturating_sub(stats.xp + 5));
                self.send_stats();
            }
            "level_up" => {
                let stats = self.stats();
                self.gain_xp(stats.xp_next.saturating_sub(stats.xp));
                self.send_stats();
            }
            _ => return false,
        }
        true
    }

    pub(super) fn turned(&mut self, id: EntityId) {
        if let Some(moved) = self.move_of(id) {
            let update = protocol::MoveUpdate {
                tick: self.tick,
                ack: None,
                entities: vec![moved],
            };
            self.out.push_back(netclient::Event::Move(update));
        }
    }
}

pub(super) fn turn(mob: &mut Mob, towards: Vec3) {
    let (dx, dz) = (towards.x - mob.position.x, towards.z - mob.position.z);
    if dx.hypot(dz) > 0.05 {
        mob.yaw = dx.atan2(dz);
    }
}
