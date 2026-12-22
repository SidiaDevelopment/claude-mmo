//! The skill buttons: which skills there are and when they are ready.

use gamedata::{GameData, SkillDef};

/// After sending a skill request, how long to wait for the answer before the
/// button works again.
const ANSWER_TIMEOUT: f64 = 1.0;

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
        (self.remaining(now) / total).clamp(0.0, 1.0) as f32
    }

    pub fn usable(&self, now: f64) -> bool {
        self.remaining(now) <= 0.0 && now >= self.asked_until
    }
}

/// All skills of the data files, ordered by key: the first is on key 1.
pub struct SkillBar(pub Vec<Skill>);

impl SkillBar {
    pub fn new(data: &GameData) -> Self {
        let mut defs: Vec<_> = data.skills.values().cloned().collect();
        defs.sort_by(|a, b| a.key.cmp(&b.key));
        let skill = |def| Skill {
            def,
            ready_at: 0.0,
            asked_until: 0.0,
        };
        Self(defs.into_iter().map(skill).collect())
    }

    pub fn asked(&mut self, index: usize, now: f64) {
        if let Some(skill) = self.0.get_mut(index) {
            skill.asked_until = now + ANSWER_TIMEOUT;
        }
    }

    /// The server showed the player using a skill: the cooldown starts.
    pub fn used(&mut self, key: &str, now: f64) {
        if let Some(skill) = self.0.iter_mut().find(|s| s.def.key == key) {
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
    fn cooldown_starts_with_the_servers_confirmation() {
        let mut bar = SkillBar::new(&data());
        let key = bar.0[0].def.key.clone();
        let total = f64::from(bar.0[0].def.cooldown_ms) / 1000.0;
        assert!(bar.0[0].usable(10.0));
        bar.asked(0, 10.0);
        assert!(!bar.0[0].usable(10.1), "waiting for the answer");
        assert_eq!(bar.0[0].remaining(10.1), 0.0);
        bar.used(&key, 10.2);
        assert!((bar.0[0].remaining_fraction(10.2 + total / 2.0) - 0.5).abs() < 1e-3);
        assert!(!bar.0[0].usable(10.1 + total));
        assert!(bar.0[0].usable(10.3 + total));
    }

    #[test]
    fn a_rejection_or_silence_frees_the_button() {
        let mut bar = SkillBar::new(&data());
        bar.asked(0, 1.0);
        bar.rejected();
        assert!(bar.0[0].usable(1.1));
        bar.asked(0, 2.0);
        assert!(bar.0[0].usable(2.0 + ANSWER_TIMEOUT + 0.01));
    }
}
