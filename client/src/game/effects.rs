//! Short-lived things to show: damage numbers, hit flashes, fallen monsters.
//! They follow from server events and change nothing in the game.

use std::collections::HashMap;

use engine::Vec3;
use protocol::EntityId;

pub const NUMBER_SECONDS: f64 = 1.2;
pub const FLASH_SECONDS: f64 = 0.18;
pub const LUNGE_SECONDS: f64 = 0.25;
pub const CORPSE_SECONDS: f64 = 2.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitKind {
    /// The player hit something.
    Dealt,
    /// The player hit something with a skill.
    DealtSkill,
    /// The player was hit.
    Taken,
    /// Others fighting.
    Other,
}

#[derive(Debug, Clone)]
pub struct DamageNumber {
    pub at: Vec3,
    pub amount: u32,
    pub kind: HitKind,
    pub start: f64,
    /// Numbers that appear close together get different columns.
    pub column: u8,
}

/// A monster that died and is no longer an entity.
#[derive(Debug, Clone)]
pub struct Corpse {
    pub monster: String,
    pub position: Vec3,
    pub yaw: f32,
    pub start: f64,
}

#[derive(Debug, Default)]
pub struct Effects {
    pub numbers: Vec<DamageNumber>,
    pub corpses: Vec<Corpse>,
    hits: HashMap<EntityId, f64>,
    lunges: HashMap<EntityId, f64>,
}

impl Effects {
    pub fn hit(&mut self, attacker: EntityId, target: EntityId, now: f64) {
        self.lunges.insert(attacker, now);
        self.hits.insert(target, now);
    }

    pub fn add_number(&mut self, at: Vec3, amount: u32, kind: HitKind, now: f64) {
        let near = |n: &&DamageNumber| now - n.start < 0.7 && n.at.distance(at) < 2.5;
        let taken: Vec<u8> = self.numbers.iter().filter(near).map(|n| n.column).collect();
        let column = (0..5).find(|c| !taken.contains(c)).unwrap_or(0);
        self.numbers.push(DamageNumber {
            at,
            amount,
            kind,
            start: now,
            column,
        });
    }

    /// 1 at the moment `id` was hit, falling to 0.
    pub fn flash(&self, id: EntityId, now: f64) -> f32 {
        fade(self.hits.get(&id), FLASH_SECONDS, now)
    }

    /// 0 to 1 and back to 0 while `id` strikes.
    pub fn lunge(&self, id: EntityId, now: f64) -> f32 {
        let left = fade(self.lunges.get(&id), LUNGE_SECONDS, now);
        (left * std::f32::consts::PI).sin().max(0.0)
    }

    pub fn expire(&mut self, now: f64) {
        self.numbers.retain(|n| now - n.start < NUMBER_SECONDS);
        self.corpses.retain(|c| now - c.start < CORPSE_SECONDS);
        self.hits.retain(|_, start| now - *start < FLASH_SECONDS);
        self.lunges.retain(|_, start| now - *start < LUNGE_SECONDS);
    }
}

fn fade(start: Option<&f64>, seconds: f64, now: f64) -> f32 {
    start.map_or(0.0, |start| {
        (1.0 - (now - start) / seconds).clamp(0.0, 1.0) as f32
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simultaneous_numbers_do_not_cover_each_other() {
        let mut effects = Effects::default();
        let columns = |e: &Effects| e.numbers.iter().map(|n| n.column).collect::<Vec<_>>();
        effects.add_number(Vec3::ZERO, 5, HitKind::Dealt, 0.0);
        effects.add_number(Vec3::ZERO, 14, HitKind::DealtSkill, 0.1);
        effects.add_number(Vec3::X * 20.0, 5, HitKind::Dealt, 0.1);
        effects.add_number(Vec3::ZERO, 5, HitKind::Dealt, 1.0);
        assert_eq!(columns(&effects), [0, 1, 0, 0]);
    }
}
