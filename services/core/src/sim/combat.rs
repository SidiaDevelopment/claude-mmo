//! Attacks, skills, damage, death, respawn and regeneration.

use std::collections::HashMap;

use collision::distance;
use gamedata::{GameData, SkillDef, SkillEffect};
use protocol::{ActionError, EntityId, GameEvent, SkillId, TradeClosed, Vec3};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::attributes::Attributes;
use super::grid::GridEntry;
use super::map::{ticks, MapState};
use super::monsters::State;
use super::view::Audience;

/// A player who neither dealt nor took damage for this long regenerates.
pub(super) const OUT_OF_COMBAT_TICKS: u32 = 8 * protocol::TICK_HZ;
const REGENERATION_TICKS: u32 = 5 * protocol::TICK_HZ;

/// The combat state of a player. Not saved to the database, but it outlives
/// a short absence (see [`super::timers`]).
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Fighter {
    pub target: Option<EntityId>,
    /// Survives stopping and changing targets, so neither speeds up attacks.
    next_attack: u32,
    /// Tick at which each used skill is ready again.
    ready: HashMap<SkillId, u32>,
    /// The same for all consumables together.
    pub potion_ready: u32,
    next_regeneration: u32,
    next_mana: u32,
    /// In combat before this tick: no logout can be started.
    pub combat_until: u32,
    /// When it last dealt or received damage.
    pub fought_at: Option<u32>,
}

/// A skill that was used and has not struck yet.
pub(super) struct Blast {
    /// Tick at which it does.
    due: u32,
    place: Vec3,
    caster: EntityId,
    skill: SkillId,
}

/// The same, on its way to another core with its caster.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct BlastState {
    due: u32,
    place: Vec3,
    skill: SkillId,
}

impl Fighter {
    pub fn new(tick: u32) -> Self {
        Self {
            target: None,
            next_attack: tick,
            ready: HashMap::new(),
            potion_ready: tick,
            next_regeneration: tick + REGENERATION_TICKS,
            next_mana: tick + REGENERATION_TICKS,
            combat_until: tick,
            fought_at: None,
        }
    }

    /// For somebody who may have used everything `away` ticks ago.
    pub fn after_absence(tick: u32, away: u32, data: &GameData) -> Self {
        let rest = |whole: u32| tick + whole.saturating_sub(away);
        let cooldowns = data.skills.iter();
        Self {
            target: None,
            next_attack: rest(ticks(data.game.player.attack_interval_ms)),
            ready: cooldowns
                .map(|s| (s.id, rest(ticks(s.cooldown_ms))))
                .collect(),
            potion_ready: rest(ticks(data.game.economy.potion_cooldown_ms)),
            next_regeneration: rest(OUT_OF_COMBAT_TICKS).max(tick + REGENERATION_TICKS),
            next_mana: tick + REGENERATION_TICKS,
            // Unlike the others this is not assumed: everybody who comes
            // through a portal would be refused, and a logout takes longer.
            combat_until: tick,
            fought_at: None,
        }
    }

    /// Damage was dealt or received: in combat until then.
    pub fn fought(&mut self, tick: u32, until: u32) {
        self.next_regeneration = tick + OUT_OF_COMBAT_TICKS;
        self.combat_until = until;
        self.fought_at = Some(tick);
    }

    /// The tick from which on this is no different from a new one.
    pub fn settled_at(&self) -> u32 {
        let ready = self.ready.values().copied();
        ready
            .chain([
                self.next_attack,
                self.potion_ready,
                self.next_regeneration,
                self.next_mana,
                self.combat_until,
            ])
            .max()
            .unwrap_or(0)
    }
}

impl MapState {
    pub fn start_attack(&mut self, player: EntityId, target: EntityId) -> Result<(), ActionError> {
        self.check_target(player, target)?;
        if let Some(player) = self.players.get_mut(&player) {
            player.fighter.target = Some(target);
        }
        Ok(())
    }

    pub fn stop_attack(&mut self, player: EntityId) {
        if let Some(player) = self.players.get_mut(&player) {
            player.fighter.target = None;
        }
    }

    pub fn use_skill(
        &mut self,
        player_id: EntityId,
        skill: SkillId,
        target: Option<EntityId>,
    ) -> Result<(), ActionError> {
        let data = self.data.clone();
        let player = self
            .players
            .get(&player_id)
            .filter(|p| p.is_active())
            .ok_or(ActionError::WrongState)?;
        let skill = data.skills.get(skill).ok_or(ActionError::UnknownSkill)?;
        let at = player.character.position;
        if self.def.is_safe_at(at.x, at.z) && skill.effect != SkillEffect::Heal {
            return Err(ActionError::SafeZone);
        }
        let target = match skill.effect {
            SkillEffect::Damage | SkillEffect::Blast => {
                let target = target.ok_or(ActionError::InvalidTarget)?;
                self.check_target(player_id, target)?;
                if self.foe(target).is_some_and(|(_, returning)| returning) {
                    return Err(ActionError::InvalidTarget);
                }
                Some(target)
            }
            SkillEffect::AreaDamage | SkillEffect::Heal => None,
        };
        let ready = player.fighter.ready.get(&skill.id);
        if ready.is_some_and(|ready| self.tick < *ready) {
            return Err(ActionError::OnCooldown);
        }
        if player.character.mana < skill.mana_cost {
            return Err(ActionError::NotEnoughMana);
        }
        if target.is_some_and(|target| !self.in_range(player_id, target, skill.range)) {
            return Err(ActionError::OutOfRange);
        }

        let ready = self.tick + ticks(skill.cooldown_ms);
        if let Some(player) = self.players.get_mut(&player_id) {
            player.fighter.ready.insert(skill.id, ready);
            player.character.mana -= skill.mana_cost;
            player.stats_changed = true;
        }
        let blast = skill.effect == SkillEffect::Blast;
        let aimed = target.filter(|_| blast);
        let at = aimed.and_then(|target| Some(self.foe(target)?.0));
        self.tell(
            Audience::near(player_id),
            GameEvent::SkillUsed {
                caster: player_id,
                skill: skill.id,
                at,
            },
        );
        if let Some(place) = at {
            // Nobody leaves the world between a blast and its use.
            self.enter_combat(player_id);
            self.blasts.push(Blast {
                due: self.tick + ticks(skill.delay_ms),
                place,
                caster: player_id,
                skill: skill.id,
            });
            return Ok(());
        }
        match target {
            Some(target) => {
                self.hit_monster(player_id, target, Some(skill.id), skill.damage_multiplier)
            }
            None if skill.effect == SkillEffect::Heal => self.heal(player_id, skill.heal),
            None => {
                if let Some(player) = self.players.get(&player_id) {
                    let place = player.character.position;
                    self.hit_around(player_id, place, skill.range, skill);
                }
            }
        }
        Ok(())
    }

    /// The blasts whose time has come. One whose caster has left the map does
    /// nothing; a caster who has died since still strikes.
    pub(super) fn strike_blasts(&mut self) {
        let tick = self.tick;
        let due: Vec<_> = self.blasts.extract_if(.., |b| b.due <= tick).collect();
        let data = self.data.clone();
        for blast in due {
            if let Some(skill) = data.skills.get(blast.skill) {
                self.hit_around(blast.caster, blast.place, skill.radius, skill);
            }
        }
    }

    /// The blasts of a player who goes to another core.
    pub(super) fn take_blasts(&mut self, caster: EntityId) -> Vec<BlastState> {
        let blasts = self.blasts.extract_if(.., |blast| blast.caster == caster);
        let blasts = blasts.map(
            |Blast {
                 due, place, skill, ..
             }| BlastState { due, place, skill },
        );
        blasts.collect()
    }

    pub(super) fn add_blasts(&mut self, caster: EntityId, blasts: Vec<BlastState>) {
        let blasts = blasts.into_iter();
        self.blasts
            .extend(blasts.map(|BlastState { due, place, skill }| Blast {
                due,
                place,
                caster,
                skill,
            }));
    }

    /// Hits every monster this close to a place, except those that cannot be
    /// hurt because they are on their way home or in a safe place.
    fn hit_around(&mut self, player_id: EntityId, place: Vec3, radius: f32, skill: &SkillDef) {
        let mut targets = Vec::new();
        self.grid.for_each_within(place, radius, |e| {
            let foe = self.foe(e.id).filter(|(_, returning)| !returning);
            if foe.is_some_and(|(at, _)| !self.def.is_safe_at(at.x, at.z)) {
                targets.push(e.id);
            }
        });
        targets.sort_unstable();
        for target in targets {
            self.hit_monster(player_id, target, Some(skill.id), skill.damage_multiplier);
        }
    }

    /// Restores health of a living player and tells everyone who sees it.
    pub(super) fn heal(&mut self, id: EntityId, amount: u32) {
        let Some(player) = self.players.get_mut(&id).filter(|p| !p.is_dead()) else {
            return;
        };
        let max_hp = Attributes::of(&player.character, &self.data).max_hp;
        let hp = player.character.hp.saturating_add(amount).min(max_hp);
        player.character.hp = hp;
        self.tell(Audience::near(id), GameEvent::Health { id, hp, max_hp });
    }

    /// Brings a dead player back to life at the map's spawn.
    pub fn respawn_player(&mut self, id: EntityId) -> Result<(), ActionError> {
        let position = self.spawn_position();
        let percent = u64::from(self.data.game.player.respawn_hp_percent);
        let player = self
            .players
            .get_mut(&id)
            .filter(|p| p.is_dead())
            .ok_or(ActionError::WrongState)?;
        let max_hp = Attributes::of(&player.character, &self.data).max_hp;
        let hp = (u64::from(max_hp) * percent / 100).max(1) as u32;
        let previous = player.character.position;
        player.character.position = position;
        player.character.hp = hp;
        player.input.clear_pending();
        player.fighter.next_regeneration = self.tick + REGENERATION_TICKS;
        let yaw = player.character.yaw;
        self.grid.update(
            previous,
            GridEntry {
                id,
                is_player: true,
                position,
                yaw,
                moved_tick: self.tick,
            },
        );
        self.tell(
            Audience::near(id),
            GameEvent::Respawned { id, position, hp },
        );
        Ok(())
    }

    /// A living player may attack monsters it sees.
    fn check_target(&self, player: EntityId, target: EntityId) -> Result<EntityId, ActionError> {
        let player = self
            .players
            .get(&player)
            .filter(|p| p.is_active())
            .ok_or(ActionError::WrongState)?;
        let safe = |at: Vec3| self.def.is_safe_at(at.x, at.z);
        if safe(player.character.position) {
            return Err(ActionError::SafeZone);
        }
        match self.foe(target).filter(|_| player.sees(target)) {
            Some((at, _)) if safe(at) => Err(ActionError::SafeZone),
            Some(_) => Ok(target),
            None => Err(ActionError::InvalidTarget),
        }
    }

    fn in_range(&self, player: EntityId, monster: EntityId, range: f32) -> bool {
        match (self.players.get(&player), self.foe(monster)) {
            (Some(p), Some((at, _))) => distance(p.character.position, at) <= range,
            _ => false,
        }
    }

    pub(super) fn auto_attack(&mut self) {
        let mut hits = Vec::new();
        let targets = self.players.iter().filter_map(|(id, player)| {
            let target = player.fighter.target?;
            let foe = self.foe(target).filter(|_| player.sees(target));
            Some((*id, target, foe))
        });
        let targets: Vec<_> = targets.collect();
        let rules = &self.data.game.player;
        for (id, target, foe) in targets {
            let Some(player) = self.players.get_mut(&id) else {
                continue;
            };
            let Some((position, returning)) = foe else {
                player.fighter.target = None;
                continue;
            };
            let at = player.character.position;
            let near = distance(at, position) <= rules.attack_range;
            let safe = [at, position].iter().any(|p| self.def.is_safe_at(p.x, p.z));
            if near && !safe && !returning && self.tick >= player.fighter.next_attack {
                player.fighter.next_attack = self.tick + ticks(rules.attack_interval_ms);
                hits.push((id, target));
            }
        }
        for (player, target) in hits {
            // Someone else may have killed it in this very tick.
            self.hit_monster(player, target, None, 1.0);
        }
    }

    fn hit_monster(
        &mut self,
        player_id: EntityId,
        monster_id: EntityId,
        skill: Option<SkillId>,
        multiplier: f32,
    ) {
        let Some(player) = self.players.get(&player_id) else {
            return;
        };
        let attack = Attributes::of(&player.character, &self.data).attack;
        let damage = roll_damage(attack, multiplier);
        let character = player.character.id;
        if self.monsters.contains_key(&monster_id) {
            self.enter_combat(player_id);
            self.damage_monster(player_id, character, monster_id, skill, damage);
        } else if self.foe(monster_id).is_some() {
            self.enter_combat(player_id);
            self.strike_ghost(player_id, character, monster_id, skill, damage);
        }
    }

    /// A player of another core has hit one of our monsters.
    pub(super) fn take_strike(
        &mut self,
        player_id: EntityId,
        character: Uuid,
        monster_id: EntityId,
        skill: Option<SkillId>,
        damage: u32,
    ) {
        // Much can have happened since.
        let monster = self.monsters.get(&monster_id);
        if monster.is_some_and(|m| !m.is_returning()) {
            self.damage_monster(player_id, character, monster_id, skill, damage);
        }
    }

    fn damage_monster(
        &mut self,
        player_id: EntityId,
        character: Uuid,
        monster_id: EntityId,
        skill: Option<SkillId>,
        damage: u32,
    ) {
        let Some(monster) = self.monsters.get_mut(&monster_id) else {
            return;
        };
        // Only what was really taken off counts for the loot.
        monster.record_damage(character, damage.min(monster.hp));
        monster.hp = monster.hp.saturating_sub(damage);
        if matches!(monster.state, State::Idle) {
            monster.chase(player_id);
        }
        let target_hp = monster.hp;
        self.tell(
            Audience::Near([player_id, monster_id]),
            GameEvent::Attack {
                attacker: player_id,
                target: monster_id,
                skill,
                damage,
                target_hp,
            },
        );
        if target_hp == 0 {
            self.tell(
                Audience::near(monster_id),
                GameEvent::Died {
                    id: monster_id,
                    killer: Some(player_id),
                },
            );
            self.kill_monster(monster_id);
        }
    }

    pub(super) fn hit_player(&mut self, monster_id: EntityId, attack: u32, player_id: EntityId) {
        let Some(player) = self.players.get_mut(&player_id).filter(|p| p.is_active()) else {
            return;
        };
        let defense = Attributes::of(&player.character, &self.data).defense;
        let damage = roll_damage(attack, 1.0).saturating_sub(defense).max(1);
        player.character.hp = player.character.hp.saturating_sub(damage);
        let target_hp = player.character.hp;
        if target_hp == 0 {
            player.fighter.target = None;
        }
        self.enter_combat(player_id);
        self.end_talk(player_id, None);
        self.tell(
            Audience::Near([monster_id, player_id]),
            GameEvent::Attack {
                attacker: monster_id,
                target: player_id,
                skill: None,
                damage,
                target_hp,
            },
        );
        if target_hp == 0 {
            self.tell(
                Audience::near(player_id),
                GameEvent::Died {
                    id: player_id,
                    killer: Some(monster_id),
                },
            );
            self.leave_deal(player_id, TradeClosed::Died, Some(TradeClosed::Died));
            self.lose_followers(player_id);
        }
    }

    pub(super) fn regenerate(&mut self) {
        let rules = &self.data.game.player;
        let mut healed = Vec::new();
        for (id, player) in &mut self.players {
            if player.frozen {
                continue;
            }
            if self.tick >= player.fighter.next_mana {
                player.fighter.next_mana = self.tick + REGENERATION_TICKS;
                let max_mana = Attributes::of(&player.character, &self.data).max_mana;
                if player.character.mana < max_mana && rules.mana_regen_per_5s > 0 {
                    let mana = player
                        .character
                        .mana
                        .saturating_add(rules.mana_regen_per_5s);
                    player.character.mana = mana.min(max_mana);
                    player.stats_changed = true;
                }
            }
            if self.tick >= player.fighter.next_regeneration {
                player.fighter.next_regeneration = self.tick + REGENERATION_TICKS;
                let max_hp = Attributes::of(&player.character, &self.data).max_hp;
                let hp = player.character.hp;
                if hp > 0 && hp < max_hp && rules.hp_regen_per_5s > 0 {
                    healed.push((*id, rules.hp_regen_per_5s));
                }
            }
        }
        for (id, amount) in healed {
            self.heal(id, amount);
        }
    }
}

/// Attack power x multiplier x 0.85..1.15, at least 1.
fn roll_damage(attack: u32, multiplier: f32) -> u32 {
    let spread = 0.85 + fastrand::f32() * 0.3;
    // The cast saturates; it cannot overflow.
    ((attack as f32 * multiplier * spread).round() as u32).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn damage_stays_in_its_range() {
        let rolls: Vec<u32> = (0..10_000).map(|_| roll_damage(100, 2.0)).collect();
        let (min, max) = (*rolls.iter().min().unwrap(), *rolls.iter().max().unwrap());
        assert!(
            (170..=175).contains(&min) && (225..=230).contains(&max),
            "{min}..{max}"
        );
        assert_eq!(roll_damage(0, 1.0), 1);
        assert_eq!(roll_damage(u32::MAX, f32::MAX), u32::MAX);
    }
}
