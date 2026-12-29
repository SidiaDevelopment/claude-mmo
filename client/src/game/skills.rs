//! The skill buttons: which skills there are and when they can be used.

use gamedata::{GameData, SkillDef, SkillEffect};
use protocol::SkillId;

/// After sending a skill request, how long to wait for the answer before the
/// button works again.
const ANSWER_TIMEOUT: f64 = 1.0;

/// What pressing the button would do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Readiness {
    Ready,
    /// Asked; the answer is on its way.
    Asked,
    Cooldown,
    NoMana,
}

pub struct Skill {
    pub def: SkillDef,
    /// Set when the server shows that the skill was used.
    ready_at: f64,
    /// Waiting for the answer to a request until then.
    asked_until: f64,
}

impl Skill {
    pub fn remaining(&self, now: f64) -> f64 {
        (self.ready_at - now).max(0.0)
    }

    /// 1 right after use, 0 when ready.
    pub fn remaining_fraction(&self, now: f64) -> f32 {
        let total = f64::from(self.def.cooldown_ms) / 1000.0;
        if total <= 0.0 {
            return 0.0;
        }
        (self.remaining(now) / total).clamp(0.0, 1.0) as f32
    }

    /// In the order in which the server checks.
    pub fn readiness(&self, mana: u32, now: f64) -> Readiness {
        if self.remaining(now) > 0.0 {
            Readiness::Cooldown
        } else if mana < self.def.mana_cost {
            Readiness::NoMana
        } else if now < self.asked_until {
            Readiness::Asked
        } else {
            Readiness::Ready
        }
    }

    pub fn harms(&self) -> bool {
        self.def.effect != SkillEffect::Heal
    }

    /// What it does, for the button's tooltip.
    pub fn description(&self) -> String {
        let def = &self.def;
        let effect = match def.effect {
            SkillEffect::Damage => format!(
                "Hits the target for {:.0} % of your attack, up to {} m away.",
                def.damage_multiplier * 100.0,
                def.range
            ),
            SkillEffect::AreaDamage => format!(
                "Hits every monster within {} m for {:.0} % of your attack.",
                def.range,
                def.damage_multiplier * 100.0
            ),
            SkillEffect::Blast => format!(
                "Strikes the place of the target, up to {} m away: every monster within {} m for {:.0} % of your attack.",
                def.range,
                def.radius,
                def.damage_multiplier * 100.0
            ),
            SkillEffect::Heal => format!("Heals you for {}.", def.heal),
        };
        let cooldown = f64::from(def.cooldown_ms) / 1000.0;
        format!(
            "{effect}\n{} mana, ready again after {cooldown} s",
            def.mana_cost
        )
    }
}

/// All skills of the data files, ordered by hotkey, the secret one last.
pub struct SkillBar(pub Vec<Skill>);

impl SkillBar {
    pub fn new(data: &GameData) -> Self {
        let mut defs: Vec<_> = data.skills.iter().cloned().collect();
        defs.sort_by_key(|s| (s.hotkey.unwrap_or(u8::MAX), s.id));
        let skill = |def| Skill {
            def,
            ready_at: 0.0,
            asked_until: 0.0,
        };
        Self(defs.into_iter().map(skill).collect())
    }

    pub fn with_hotkey(&self, hotkey: u8) -> Option<usize> {
        self.0.iter().position(|s| s.def.hotkey == Some(hotkey))
    }

    /// The one that is on no button.
    pub fn secret(&self) -> Option<usize> {
        self.0.iter().position(|s| s.def.hotkey.is_none())
    }

    pub fn asked(&mut self, index: usize, now: f64) {
        if let Some(skill) = self.0.get_mut(index) {
            skill.asked_until = now + ANSWER_TIMEOUT;
        }
    }

    /// The server showed the player using a skill: the cooldown starts.
    pub fn used(&mut self, id: SkillId, now: f64) {
        if let Some(skill) = self.0.iter_mut().find(|s| s.def.id == id) {
            skill.ready_at = now + f64::from(skill.def.cooldown_ms) / 1000.0;
            skill.asked_until = 0.0;
        }
    }

    /// Every skill as if it had been used just now.
    pub fn block_all(&mut self, now: f64) {
        for skill in &mut self.0 {
            skill.ready_at = now + f64::from(skill.def.cooldown_ms) / 1000.0;
            skill.asked_until = 0.0;
        }
    }

    pub fn rejected(&mut self) {
        for skill in &mut self.0 {
            skill.asked_until = 0.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::testing::data;

    #[test]
    fn four_skills_on_their_keys() {
        let bar = SkillBar::new(&data());
        let keys: Vec<u8> = bar.0.iter().filter_map(|s| s.def.hotkey).collect();
        assert_eq!(keys, [1, 2, 3, 4]);
        assert_eq!(bar.with_hotkey(3), Some(2));
        assert_eq!(bar.with_hotkey(9), None);
    }

    #[test]
    fn cooldown_starts_with_the_servers_confirmation() {
        let mut bar = SkillBar::new(&data());
        let id = bar.0[0].def.id;
        let total = f64::from(bar.0[0].def.cooldown_ms) / 1000.0;
        assert_eq!(bar.0[0].readiness(50, 10.0), Readiness::Ready);
        bar.asked(0, 10.0);
        assert_eq!(bar.0[0].readiness(50, 10.1), Readiness::Asked);
        assert_eq!(bar.0[0].remaining(10.1), 0.0);
        bar.used(id, 10.2);
        assert!((bar.0[0].remaining_fraction(10.2 + total / 2.0) - 0.5).abs() < 1e-3);
        assert_eq!(bar.0[0].readiness(50, 10.1 + total), Readiness::Cooldown);
        assert_eq!(bar.0[0].readiness(50, 10.3 + total), Readiness::Ready);
        assert_eq!(bar.0[1].readiness(50, 10.3), Readiness::Ready, "its own");
    }

    #[test]
    fn mana_gates_the_button() {
        let bar = SkillBar::new(&data());
        let cost = bar.0[1].def.mana_cost;
        assert_eq!(bar.0[1].readiness(cost - 1, 0.0), Readiness::NoMana);
        assert_eq!(bar.0[1].readiness(cost, 0.0), Readiness::Ready);
    }

    #[test]
    fn a_rejection_or_silence_frees_the_button() {
        let mut bar = SkillBar::new(&data());
        bar.asked(0, 1.0);
        bar.rejected();
        assert_eq!(bar.0[0].readiness(50, 1.1), Readiness::Ready);
        bar.asked(0, 2.0);
        let later = 2.0 + ANSWER_TIMEOUT + 0.01;
        assert_eq!(bar.0[0].readiness(50, later), Readiness::Ready);
    }
}
