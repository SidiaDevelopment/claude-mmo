//! Attacks, damage, death, respawn and regeneration.

use std::collections::HashMap;

use collision::distance;
use protocol::{ActionError, EntityId, GameEvent};

use super::grid::GridEntry;
use super::map::{ticks, MapState};
use super::monsters::State;

/// A player who neither dealt nor took damage for this long regenerates.
const OUT_OF_COMBAT_TICKS: u32 = 8 * protocol::TICK_HZ;
const REGENERATION_TICKS: u32 = 5 * protocol::TICK_HZ;

/// The combat state of a player. Not saved to the database, but it outlives
/// a short absence (see [`super::map::Timers`]).
pub(super) struct Fighter {
    pub target: Option<EntityId>,
    /// Survives stopping and changing targets, so neither speeds up attacks.
    next_attack: u32,
    /// Tick at which each used skill is ready again.
    ready: HashMap<String, u32>,
    next_regeneration: u32,
}

impl Fighter {
    pub fn new(tick: u32) -> Self {
        Self {
            target: None,
            next_attack: tick,
            ready: HashMap::new(),
            next_regeneration: tick + REGENERATION_TICKS,
        }
    }

    /// The tick from which on this is no different from a new one.
    pub fn settled_at(&self) -> u32 {
        let ready = self.ready.values().copied();
        ready
            .chain([self.next_attack, self.next_regeneration])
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
        skill: &str,
        target: EntityId,
    ) -> Result<(), ActionError> {
        let data = self.data.clone();
        let player = self
            .players
            .get(&player_id)
            .ok_or(ActionError::WrongState)?;
        if player.is_dead() {
            return Err(ActionError::WrongState);
        }
        let skill = data.skills.get(skill).ok_or(ActionError::UnknownSkill)?;
        let monster = self.check_target(player_id, target)?;
        if self
            .monsters
            .get(&monster)
            .is_some_and(|m| m.is_returning())
        {
            return Err(ActionError::InvalidTarget);
        }
        if player
            .fighter
            .ready
            .get(&skill.key)
            .is_some_and(|ready| self.tick < *ready)
        {
            return Err(ActionError::OnCooldown);
        }
        if !self.in_range(player_id, target, skill.range) {
            return Err(ActionError::OutOfRange);
        }
        let ready = self.tick + ticks(skill.cooldown_ms);
        if let Some(player) = self.players.get_mut(&player_id) {
            player.fighter.ready.insert(skill.key.clone(), ready);
        }
        self.hit_monster(player_id, target, Some(&skill.key), skill.damage_multiplier);
        Ok(())
    }

    /// Brings a dead player back to life at the map's spawn.
    pub fn respawn_player(&mut self, id: EntityId) -> Result<(), ActionError> {
        let position = self.spawn_position();
        let rules = &self.data.game.player;
        let hp =
            (u64::from(rules.max_hp) * u64::from(rules.respawn_hp_percent) / 100).max(1) as u32;
        let player = self
            .players
            .get_mut(&id)
            .filter(|p| p.is_dead())
            .ok_or(ActionError::WrongState)?;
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
        self.broadcast([id; 2], GameEvent::Respawned { id, position, hp });
        Ok(())
    }

    /// A living player may attack monsters it sees.
    fn check_target(&self, player: EntityId, target: EntityId) -> Result<EntityId, ActionError> {
        let player = self
            .players
            .get(&player)
            .filter(|p| !p.is_dead())
            .ok_or(ActionError::WrongState)?;
        if self.monsters.contains_key(&target) && player.sees(target) {
            Ok(target)
        } else {
            Err(ActionError::InvalidTarget)
        }
    }

    fn in_range(&self, player: EntityId, monster: EntityId, range: f32) -> bool {
        match (self.players.get(&player), self.monsters.get(&monster)) {
            (Some(p), Some(m)) => distance(p.character.position, m.position) <= range,
            _ => false,
        }
    }

    pub(super) fn auto_attack(&mut self) {
        let mut hits = Vec::new();
        for (id, player) in &mut self.players {
            let Some(target) = player.fighter.target else {
                continue;
            };
            let monster = self
                .monsters
                .get(&target)
                .filter(|_| player.view.binary_search(&target).is_ok());
            let Some(monster) = monster else {
                player.fighter.target = None;
                continue;
            };
            let rules = &self.data.game.player;
            let near = distance(player.character.position, monster.position) <= rules.attack_range;
            if near && !monster.is_returning() && self.tick >= player.fighter.next_attack {
                player.fighter.next_attack = self.tick + ticks(rules.attack_interval_ms);
                hits.push((*id, target));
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
        skill: Option<&str>,
        multiplier: f32,
    ) {
        let Some(player) = self.players.get(&player_id) else {
            return;
        };
        let damage = roll_damage(self.attack_power(&player.character), multiplier);
        let character = player.character.id;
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
        self.enter_combat(player_id);
        let skill = skill.map(str::to_owned);
        self.broadcast(
            [player_id, monster_id],
            GameEvent::Attack {
                attacker: player_id,
                target: monster_id,
                skill,
                damage,
                target_hp,
            },
        );
        if target_hp == 0 {
            self.broadcast(
                [monster_id; 2],
                GameEvent::Died {
                    id: monster_id,
                    killer: Some(player_id),
                },
            );
            self.kill_monster(monster_id);
        }
    }

    pub(super) fn hit_player(&mut self, monster_id: EntityId, attack: u32, player_id: EntityId) {
        let Some(player) = self.players.get_mut(&player_id).filter(|p| !p.is_dead()) else {
            return;
        };
        let damage = roll_damage(attack, 1.0);
        player.character.hp = player.character.hp.saturating_sub(damage);
        let target_hp = player.character.hp;
        if target_hp == 0 {
            player.fighter.target = None;
        }
        self.enter_combat(player_id);
        self.broadcast(
            [monster_id, player_id],
            GameEvent::Attack {
                attacker: monster_id,
                target: player_id,
                skill: None,
                damage,
                target_hp,
            },
        );
        if target_hp == 0 {
            self.broadcast(
                [player_id; 2],
                GameEvent::Died {
                    id: player_id,
                    killer: Some(monster_id),
                },
            );
        }
    }

    fn enter_combat(&mut self, player: EntityId) {
        if let Some(player) = self.players.get_mut(&player) {
            player.fighter.next_regeneration = self.tick + OUT_OF_COMBAT_TICKS;
        }
    }

    pub(super) fn regenerate(&mut self) {
        let rules = &self.data.game.player;
        let (max_hp, amount) = (rules.max_hp, rules.hp_regen_per_5s);
        for (id, player) in &mut self.players {
            if self.tick < player.fighter.next_regeneration {
                continue;
            }
            player.fighter.next_regeneration = self.tick + REGENERATION_TICKS;
            let hp = player.character.hp;
            if hp == 0 || hp >= max_hp || amount == 0 {
                continue;
            }
            let hp = hp.saturating_add(amount).min(max_hp);
            player.character.hp = hp;
            self.broadcasts.push(super::view::Broadcast::new(
                *id,
                GameEvent::Health {
                    id: *id,
                    hp,
                    max_hp,
                },
            ));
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
