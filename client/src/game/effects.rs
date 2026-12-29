//! Short-lived things to show: damage numbers, hit flashes, skill effects,
//! fallen monsters. They follow from server events and change nothing in the
//! game.

use protocol::MonsterId;
use std::collections::HashMap;

use engine::Vec3;
use protocol::EntityId;

pub const NUMBER_SECONDS: f64 = 1.2;
pub const FLASH_SECONDS: f64 = 0.18;
pub const CORPSE_SECONDS: f64 = 4.0;
/// Attack events closer together than this are one swing: an area skill hits
/// several monsters at once.
const ONE_SWING: f64 = 0.3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitKind {
    /// The player hit something.
    Dealt,
    /// The player hit something with a skill.
    DealtSkill,
    /// The player was hit.
    Taken,
    /// The player was healed.
    Healed,
    /// Experience and gold.
    Reward,
    /// Others fighting.
    Other,
}

#[derive(Debug, Clone)]
pub struct FloatingText {
    pub at: Vec3,
    pub text: String,
    pub kind: HitKind,
    pub start: f64,
    /// Different for each number, for the view to remember where it put it.
    pub id: u64,
}

/// A monster that died and is no longer an entity.
#[derive(Debug, Clone)]
pub struct Corpse {
    pub id: EntityId,
    pub monster: MonsterId,
    pub position: Vec3,
    pub yaw: f32,
    pub start: f64,
}

/// A skill with an effect of `assets/vfx` that has just been used.
#[derive(Debug, Clone, PartialEq)]
pub struct Spell {
    pub caster: EntityId,
    /// Name of the effect.
    pub vfx: String,
    pub target: Vec3,
}

/// What a skill looks like.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Flare {
    /// A ring that grows to this radius.
    Burst { center: Vec3, radius: f32 },
    /// Something that flies from one place to another.
    Bolt { from: Vec3, to: Vec3 },
    /// Light rising around someone.
    Glow { center: Vec3 },
}

impl Flare {
    pub fn seconds(&self) -> f64 {
        match self {
            Self::Burst { .. } => 0.45,
            Self::Bolt { from, to } => f64::from(from.distance(*to) / 34.0).max(0.08),
            Self::Glow { .. } => 0.9,
        }
    }
}

#[derive(Debug, Default)]
pub struct Effects {
    pub numbers: Vec<FloatingText>,
    pub corpses: Vec<Corpse>,
    pub flares: Vec<(Flare, f64)>,
    hits: HashMap<EntityId, f64>,
    /// Number and time of the last swing of each attacker.
    swings: HashMap<EntityId, (u32, f64)>,
    next_number: u64,
}

impl Effects {
    pub fn swing(&mut self, attacker: EntityId, now: f64) {
        let swing = self
            .swings
            .entry(attacker)
            .or_insert((0, f64::NEG_INFINITY));
        if now - swing.1 > ONE_SWING {
            *swing = (swing.0.wrapping_add(1), now);
        }
    }

    /// Changes whenever `id` swings. 0 if it never did.
    pub fn swing_count(&self, id: EntityId) -> u32 {
        self.swings.get(&id).map_or(0, |s| s.0)
    }

    pub fn hit(&mut self, target: EntityId, now: f64) {
        self.hits.insert(target, now);
    }

    pub fn flare(&mut self, flare: Flare, now: f64) {
        self.flares.push((flare, now));
    }

    pub fn add_text(&mut self, at: Vec3, text: String, kind: HitKind, now: f64) {
        self.next_number += 1;
        self.numbers.push(FloatingText {
            at,
            text,
            kind,
            start: now,
            id: self.next_number,
        });
    }

    /// 1 at the moment `id` was hit, falling to 0.
    pub fn flash(&self, id: EntityId, now: f64) -> f32 {
        self.hits.get(&id).map_or(0.0, |start| {
            (1.0 - (now - start) / FLASH_SECONDS).clamp(0.0, 1.0) as f32
        })
    }

    /// Forgets what is over. `exists`: entities still in the game.
    pub fn expire(&mut self, now: f64, exists: impl Fn(&EntityId) -> bool) {
        self.numbers.retain(|n| now - n.start < NUMBER_SECONDS);
        self.corpses.retain(|c| now - c.start < CORPSE_SECONDS);
        self.flares.retain(|(f, start)| now - start < f.seconds());
        self.hits.retain(|_, start| now - *start < FLASH_SECONDS);
        self.swings.retain(|id, _| exists(id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hits_of_one_area_skill_are_one_swing() {
        let mut effects = Effects::default();
        let me = EntityId(1);
        for _ in 0..3 {
            effects.swing(me, 10.0);
        }
        assert_eq!(effects.swing_count(me), 1);
        effects.swing(me, 11.2);
        assert_eq!(effects.swing_count(me), 2);
        effects.expire(12.0, |_| false);
        assert_eq!(effects.swing_count(me), 0);
    }
}
