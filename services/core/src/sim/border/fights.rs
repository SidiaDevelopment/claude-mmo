//! Acting on what another core owns. The core of whoever acts checks whether it can; the owner
//! of the target decides what comes of it, and everybody learns that with the copies.

use protocol::{ActionError, EntityId, MonsterId, SkillId, Vec3, TICK_HZ};
use uuid::Uuid;

use super::{Message, Shape, Vital, Wanted};
use crate::sim::map::MapState;
use crate::sim::progress::Earned;

/// After this long nobody answers any more who has a drop. Longer than the keeper may take.
const DROP_PATIENCE: u32 = 10 * TICK_HZ;

impl MapState {
    /// Where a monster is, of ours or a copy, and whether it is on its way home and cannot be
    /// hurt.
    pub(in crate::sim) fn foe(&self, id: EntityId) -> Option<(Vec3, bool)> {
        if let Some(monster) = self.monsters.get(&id) {
            return Some((monster.position, monster.is_returning()));
        }
        let ghost = self.ghosts.get(&id)?;
        match ghost.vital {
            Vital::Monster { hp, returning, .. } if hp > 0 => Some((ghost.position, returning)),
            _ => None,
        }
    }

    pub(in crate::sim) fn post(&mut self, to: u8, message: Message) {
        if let Some(area) = &mut self.area {
            area.post(to, message);
        }
    }

    /// Sends a hit to the owner of a monster.
    pub(in crate::sim) fn strike_ghost(
        &mut self,
        attacker: EntityId,
        character: Uuid,
        monster: EntityId,
        skill: Option<SkillId>,
        damage: u32,
    ) {
        let Some(area) = self.ghosts.get(&monster).map(|g| g.area) else {
            return;
        };
        let strike = Message::Strike {
            attacker,
            character,
            monster,
            skill,
            damage,
        };
        self.post(area, strike);
    }

    /// A monster has hit a player, whoever owns that.
    pub(in crate::sim) fn bite(&mut self, monster: EntityId, attack: u32, player: EntityId) {
        if self.players.contains_key(&player) {
            return self.hit_player(monster, attack, player);
        }
        if let Some(area) = self.ghosts.get(&player).map(|g| g.area) {
            let bite = Message::Bite {
                monster,
                attack,
                player,
            };
            self.post(area, bite);
        }
    }

    /// What a character gets for a kill, whoever owns it. If nobody near does, it is gone, like
    /// that of somebody who has left the map.
    pub(in crate::sim) fn reward(
        &mut self,
        character: Uuid,
        monster: MonsterId,
        xp: u32,
        gold: u32,
    ) {
        let mut players = self.players.iter();
        let here = players.find(|(_, p)| p.character.id == character);
        if let Some((id, player)) = here {
            if player.frozen {
                return;
            }
            let id = *id;
            if gold > 0 {
                let amount = gold;
                self.earned.push(Earned { character, amount });
            }
            if xp > 0 {
                self.gain_xp(id, xp);
            }
            self.credit_kill(id, monster);
            return;
        }
        let mut ghosts = self.ghosts.values();
        let owner = ghosts.find(|g| g.character() == Some(character));
        if let Some(area) = owner.map(|g| g.area) {
            let reward = Message::Reward {
                character,
                monster,
                xp,
                gold,
            };
            self.post(area, reward);
        }
    }

    // ----------------------------------------------------------------- drops

    /// Asks the core that has a drop to let a player pick it up. None: it is no copy.
    pub(in crate::sim) fn fetch_drop(
        &mut self,
        player: EntityId,
        drop: EntityId,
    ) -> Option<Result<(), ActionError>> {
        let ghost = self.ghosts.get(&drop)?;
        let Shape::Loot { owner, .. } = ghost.shape else {
            return None;
        };
        let (to, position) = (ghost.area, ghost.position);
        let check = || {
            let player = self.player(player).filter(|p| p.is_active());
            let player = player.ok_or(ActionError::WrongState)?;
            if !player.sees(drop) {
                return Err(ActionError::InvalidTarget);
            }
            if owner != player.character.id {
                return Err(ActionError::NotYours);
            }
            let range = self.data.game.world.loot_pickup_range;
            if collision::distance(player.character.position, position) > range {
                return Err(ActionError::OutOfRange);
            }
            Ok(player.character.id)
        };
        let character = match check() {
            Ok(character) => character,
            Err(error) => return Some(Err(error)),
        };
        let until = self.tick.saturating_add(DROP_PATIENCE);
        let area = self.area.as_mut()?;
        if area.wanted.contains_key(&drop) {
            return Some(Err(ActionError::Busy));
        }
        area.wanted.insert(drop, Wanted { player, until });
        let message = Message::PickUp {
            drop,
            player,
            character,
        };
        area.post(to, message);
        Some(Ok(()))
    }

    /// A player of another core picks up a drop of ours. That core has checked everything that
    /// is about the player.
    pub(in crate::sim) fn pick_up_for(
        &mut self,
        area: u8,
        drop: EntityId,
        player: EntityId,
        character: Uuid,
    ) {
        match self.reserve_drop(drop, character, true) {
            Ok(()) => self.grant(drop, player, Some(area)),
            Err(reason) => self.tell_picker(drop, player, Some(area), character, reason),
        }
    }

    /// Whoever wanted a drop of another core knows now, or will not be told any more.
    pub(in crate::sim) fn answer_wish(&mut self, drop: EntityId) {
        if let Some(area) = &mut self.area {
            area.wanted.remove(&drop);
        }
    }

    /// Those whose wish for a drop was not answered.
    pub(in crate::sim) fn tired_of_waiting(&mut self) -> Vec<EntityId> {
        let tick = self.tick;
        let Some(area) = &mut self.area else {
            return Vec::new();
        };
        let late = area.wanted.extract_if(|_, w| tick >= w.until);
        late.map(|(_, w)| w.player).collect()
    }
}
