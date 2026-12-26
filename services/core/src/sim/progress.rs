//! Rewards for kills: experience, levels and gold.

use collision::distance;
use protocol::{EntityId, GameEvent, MonsterId, Vec3};
use uuid::Uuid;

use super::attributes::Attributes;
use super::map::{MapState, Player};
use super::monsters::Monster;
use super::view::Audience;
use crate::social::Parties;

/// A monster that died in this tick.
pub(super) struct Kill {
    /// Who the loot belongs to.
    owner: Uuid,
    monster: MonsterId,
    position: Vec3,
    xp: u32,
    gold: u32,
}

/// Gold that a character has earned and that still has to be written.
#[derive(Debug, Clone, Copy)]
pub(super) struct Earned {
    pub character: Uuid,
    pub amount: u32,
}

impl MapState {
    pub(super) fn record_kill(&mut self, monster: &Monster) {
        let Some(owner) = monster.top_damager() else {
            return;
        };
        let [min, max] = monster.def.gold;
        self.kills.push(Kill {
            owner,
            monster: monster.def.id,
            position: monster.position,
            xp: monster.def.xp,
            gold: fastrand::u32(min..=max.max(min)),
        });
    }

    /// Hands out the rewards of this tick's kills. Whoever has left the map
    /// or is on the way to another one gets nothing.
    pub(super) fn reward_kills(&mut self, parties: &Parties) {
        for kill in std::mem::take(&mut self.kills) {
            let here = |p: &Player| !p.frozen;
            let present = self
                .players
                .values()
                .any(|p| p.character.id == kill.owner && here(p));
            if present && kill.gold > 0 {
                self.earned.push(Earned {
                    character: kill.owner,
                    amount: kill.gold,
                });
            }
            let party = parties.get(&kill.owner);
            let range = self.data.game.party.share_range;
            let sharing: Vec<EntityId> = self
                .players
                .iter()
                .filter(|(_, p)| here(p))
                .filter(|(_, p)| {
                    let member = party.is_some() && parties.get(&p.character.id) == party;
                    p.character.id == kill.owner
                        || (member
                            && !p.is_dead()
                            && distance(p.character.position, kill.position) <= range)
                })
                .map(|(id, _)| *id)
                .collect();
            let share = share(
                kill.xp,
                sharing.len(),
                self.data.game.party.bonus_per_member,
            );
            for player in sharing {
                if kill.xp > 0 {
                    self.gain_xp(player, share);
                }
                self.credit_kill(player, kill.monster);
            }
        }
    }

    pub(super) fn gain_xp(&mut self, id: EntityId, amount: u32) {
        let data = self.data.clone();
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        let character = &mut player.character;
        let before = character.level();
        character.gain_xp(amount, &data);
        let level = character.level();
        let max_hp = Attributes::of(character, &data).max_hp;
        if level > before {
            character.mana = Attributes::of(character, &data).max_mana;
            // A new level does not raise the dead.
            if character.hp > 0 {
                character.hp = max_hp;
            }
        }
        let hp = character.hp;
        player.stats_changed = true;
        player.hints.stale |= level > before;
        self.tell(Audience::Only(id), GameEvent::XpGained { amount });
        if level > before {
            self.tell(Audience::near(id), GameEvent::LevelUp { id, level });
            self.tell(Audience::near(id), GameEvent::Health { id, hp, max_hp });
        }
    }
}

/// What each of `members` gets for a kill worth `xp`.
fn share(xp: u32, members: usize, bonus_per_member: f32) -> u32 {
    let members = members.max(1) as f32;
    let total = xp as f32 * (1.0 + bonus_per_member * (members - 1.0));
    ((total / members).floor() as u32).max(1)
}

#[cfg(test)]
mod tests {
    use super::share;

    #[test]
    fn experience_is_split_evenly_with_a_bonus() {
        let shares: Vec<u32> = (1..=5).map(|n| share(20, n, 0.1)).collect();
        assert_eq!(shares, [20, 11, 8, 6, 5]);
        assert_eq!(share(70, 2, 0.1), 38, "38.5 rounded down");
        assert_eq!(share(1, 5, 0.0), 1, "at least 1");
        assert_eq!(share(u32::MAX, 1, 0.1), u32::MAX);
    }
}
