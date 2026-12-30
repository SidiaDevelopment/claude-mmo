//! Acting on what another core owns. The core of whoever acts checks whether it can; the owner
//! of the target decides what comes of it, and everybody learns that with the copies.

use protocol::{ActionError, EntityId, MonsterId, SkillId, Vec3, TICK_HZ};
use uuid::Uuid;

use super::copies::PATIENCE;
use super::travel::DropState;
use super::{Message, Shape, Vital, Wanted};
use crate::sim::map::MapState;
use crate::sim::progress::Earned;

/// After this long nobody answers any more who has a drop.
const DROP_PATIENCE: u32 = 2 * TICK_HZ;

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

    /// Asks the owner of a drop for it. None: it is no copy.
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
        area.post(to, Message::WantDrop { drop, character });
        Some(Ok(()))
    }

    /// Lets another core have a drop that one of its players may pick up.
    pub(in crate::sim) fn give_drop(&mut self, to: u8, id: EntityId, character: Uuid) {
        let free = |d: &&crate::sim::loot::Drop| !d.reserved && d.owner == character;
        let answer = if self.drops.get(&id).filter(free).is_some() {
            self.send_drop_off(id, to).map(Message::Drop)
        } else {
            None
        };
        self.post(to, answer.unwrap_or(Message::NoDrop { drop: id }));
    }

    /// Takes a drop out of our own. A copy of it stays.
    pub(super) fn send_drop_off(&mut self, id: EntityId, to: u8) -> Option<DropState> {
        let drop = self.drops.remove(&id)?;
        // The copy gets an entry of its own.
        self.grid.remove(id, drop.position);
        let state = DropState::of(id, drop);
        let ghost = state.ghost(to, self.tick.saturating_add(PATIENCE));
        self.put_ghost(id, ghost);
        if let Some(area) = &mut self.area {
            area.passed.insert(id, (to, state.hop));
        }
        Some(state)
    }

    /// A drop is ours now. Returns who wants to pick it up.
    pub(in crate::sim) fn receive_drop(&mut self, state: DropState) -> Option<EntityId> {
        let id = state.id;
        self.remove_ghost(id);
        let drop = state.into_drop();
        if self.drops.contains_key(&id) {
            return None;
        }
        self.show(id, drop.position, 0.0, false);
        self.drops.insert(id, drop);
        self.area.as_mut()?.wanted.remove(&id).map(|w| w.player)
    }

    /// Who wanted a drop that cannot be had.
    pub(in crate::sim) fn refused_drop(&mut self, id: EntityId) -> Option<EntityId> {
        self.area.as_mut()?.wanted.remove(&id).map(|w| w.player)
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
