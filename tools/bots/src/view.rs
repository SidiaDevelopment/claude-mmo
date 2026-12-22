//! What a bot knows about the world around it, from the events it received.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant, SystemTime};

use protocol::{
    EnteredWorld, EntityId, EntityKind, EntitySpawn, GameEvent, MoveAck, MoveUpdate, SelfStats,
    ServerMsg, Vec3,
};

#[derive(Debug, Clone)]
pub struct Me {
    pub id: EntityId,
    pub map: String,
    /// Last position confirmed by the server.
    pub position: Vec3,
    /// Newest input the server applied.
    pub acked_seq: u32,
    /// How many acknowledgements changed the position.
    pub position_changes: u32,
    pub stats: SelfStats,
    pub dead: bool,
}

#[derive(Debug, Clone)]
pub struct Entity {
    pub kind: EntityKind,
    pub position: Vec3,
    /// How many movement updates changed the position.
    pub position_changes: u32,
    last_tick: Option<u32>,
}

impl Entity {
    /// Health of a monster that is still alive.
    pub fn living_monster(&self) -> Option<u32> {
        match self.kind {
            EntityKind::Monster { hp, .. } if hp > 0 => Some(hp),
            _ => None,
        }
    }
}

/// Things worth counting over a bot's whole life, across sessions.
#[derive(Debug, Default, Clone)]
pub struct Counters {
    pub kills: u32,
    /// Monsters this bot had hit, but somebody else hit last. Their loot may
    /// still be this bot's: it goes to whoever did the most damage.
    pub kills_by_others: u32,
    pub hits_dealt: u32,
    pub skill_hits: u32,
    pub hits_taken: u32,
    pub deaths: u32,
    pub respawns: u32,
    pub items_looted: u32,
    pub operations_done: u32,
    pub operations_refused: u32,
    pub actions_rejected: u32,
    pub move_updates: u64,
    /// Longest time without any movement update while in the world.
    pub longest_silence: Duration,
    /// When that ended, to compare with the logs of the services.
    pub silence_ended: Option<SystemTime>,
    pub players_appeared: u32,
    /// Two living entities with one player's name were visible at once.
    pub duplicate_players: u32,
    /// Healing that did not come from a respawn.
    pub regenerations: u32,
}

/// `me` is `None` outside the world.
#[derive(Debug, Default)]
pub struct WorldView {
    pub me: Option<Me>,
    pub entities: HashMap<EntityId, Entity>,
    pub counters: Counters,
    /// Living monsters this bot has hit.
    wounded: HashSet<EntityId>,
    last_update: Option<Instant>,
}

impl WorldView {
    pub fn apply_msg(&mut self, msg: &ServerMsg) {
        match msg {
            ServerMsg::EnteredWorld(entered) => self.enter(entered),
            ServerMsg::LeftWorld { .. } => self.leave(),
            ServerMsg::Game(event) => self.apply_game(event),
            _ => {}
        }
    }

    pub fn leave(&mut self) {
        self.me = None;
        self.wounded.clear();
        self.entities.clear();
        self.last_update = None;
    }

    fn enter(&mut self, entered: &EnteredWorld) {
        self.entities.clear();
        self.last_update = Some(Instant::now());
        self.me = Some(Me {
            id: entered.you,
            map: entered.map.clone(),
            position: entered.position,
            acked_seq: entered.next_input_seq.wrapping_sub(1),
            position_changes: 0,
            stats: entered.stats,
            dead: entered.dead,
        });
    }

    fn apply_game(&mut self, event: &GameEvent) {
        match event {
            GameEvent::Spawn(EntitySpawn {
                id, position, kind, ..
            }) => {
                if let EntityKind::Player { name, .. } = kind {
                    self.counters.players_appeared += 1;
                    self.counters.duplicate_players += u32::from(self.player(name).is_some());
                }
                let entity = Entity {
                    kind: kind.clone(),
                    position: *position,
                    position_changes: 0,
                    last_tick: None,
                };
                self.entities.insert(*id, entity);
            }
            GameEvent::Despawn { id } => {
                self.wounded.remove(id);
                self.entities.remove(id);
            }
            GameEvent::Attack {
                attacker,
                target,
                skill,
                target_hp,
                ..
            } => {
                self.set_hp(*target, *target_hp);
                if self.is_me(*attacker) {
                    self.counters.hits_dealt += 1;
                    self.wounded.insert(*target);
                    self.counters.skill_hits += u32::from(skill.is_some());
                }
                self.counters.hits_taken += u32::from(self.is_me(*target));
            }
            GameEvent::Health { id, hp, .. } => {
                self.counters.regenerations += u32::from(self.is_me(*id));
                self.set_hp(*id, *hp);
            }
            GameEvent::Died { id, killer } => {
                self.set_hp(*id, 0);
                let mine = killer.is_some_and(|k| self.is_me(k));
                self.counters.kills += u32::from(mine);
                if self.wounded.remove(id) && !mine {
                    self.counters.kills_by_others += 1;
                }
                if let Some(me) = self.me.as_mut().filter(|me| me.id == *id) {
                    me.dead = true;
                    self.counters.deaths += 1;
                }
            }
            GameEvent::Respawned { id, position, hp } => {
                self.set_hp(*id, *hp);
                if let Some(me) = self.me.as_mut().filter(|me| me.id == *id) {
                    me.dead = false;
                    me.position = *position;
                    self.counters.respawns += 1;
                } else if let Some(entity) = self.entities.get_mut(id) {
                    entity.position = *position;
                }
            }
            GameEvent::Stats(stats) => {
                if let Some(me) = &mut self.me {
                    me.stats = *stats;
                }
            }
            GameEvent::ActionRejected { .. } => self.counters.actions_rejected += 1,
            GameEvent::ItemResult { result: Ok(()), .. } => self.counters.operations_done += 1,
            GameEvent::ItemResult { result: Err(_), .. } => self.counters.operations_refused += 1,
            GameEvent::InventoryChanged { .. } => {}
            GameEvent::Appearance { id, weapon: new } => {
                if let Some(EntityKind::Player { weapon, .. }) =
                    self.entities.get_mut(id).map(|e| &mut e.kind)
                {
                    weapon.clone_from(new);
                }
            }
        }
    }

    fn is_me(&self, id: EntityId) -> bool {
        self.me.as_ref().is_some_and(|me| me.id == id)
    }

    fn set_hp(&mut self, id: EntityId, new: u32) {
        if let Some(me) = self.me.as_mut().filter(|me| me.id == id) {
            me.stats.hp = new;
        }
        match self.entities.get_mut(&id).map(|e| &mut e.kind) {
            Some(EntityKind::Player { hp, dead, .. }) => {
                *hp = new;
                *dead = new == 0;
            }
            Some(EntityKind::Monster { hp, .. }) => *hp = new,
            _ => {}
        }
    }

    /// Applies the staleness rules of the protocol (`MoveUpdate`). Returns the
    /// acknowledgement if it is news.
    pub fn apply_move(&mut self, update: &MoveUpdate) -> Option<MoveAck> {
        self.counters.move_updates += 1;
        let silence = self
            .last_update
            .map(|last| last.elapsed())
            .unwrap_or_default();
        if silence > self.counters.longest_silence {
            self.counters.longest_silence = silence;
            self.counters.silence_ended = Some(SystemTime::now());
        }
        if self.me.is_some() {
            self.last_update = Some(Instant::now());
        }
        let mut news = None;
        if let (Some(me), Some(ack)) = (&mut self.me, update.ack) {
            // `acked_seq` is u32::MAX if the first input is number 0.
            let newer = ack.input_seq.wrapping_sub(me.acked_seq);
            if newer != 0 && newer <= u32::MAX / 2 {
                me.acked_seq = ack.input_seq;
                me.position_changes += u32::from(ack.position != me.position);
                me.position = ack.position;
                news = Some(ack);
            }
        }
        for entry in &update.entities {
            let Some(entity) = self.entities.get_mut(&entry.id) else {
                continue;
            };
            if entity.last_tick.is_none_or(|last| update.tick > last) {
                entity.last_tick = Some(update.tick);
                entity.position_changes += u32::from(entry.position != entity.position);
                entity.position = entry.position;
            }
        }
        news
    }

    /// The player with this name, other than this bot.
    pub fn player(&self, wanted: &str) -> Option<&Entity> {
        self.entities.values().find(|entity| match &entity.kind {
            EntityKind::Player { name, .. } => name == wanted,
            _ => false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::EntityMove;

    fn at(x: f32) -> Vec3 {
        Vec3::new(x, 0.0, 0.0)
    }

    fn moved(tick: u32, ack: u32, id: u32, x: f32) -> MoveUpdate {
        MoveUpdate {
            tick,
            ack: Some(MoveAck {
                input_seq: ack,
                position: at(x),
            }),
            entities: vec![EntityMove {
                id: EntityId(id),
                position: at(x),
                yaw: 0.0,
            }],
        }
    }

    fn entered() -> WorldView {
        let mut view = WorldView::default();
        view.apply_msg(&ServerMsg::EnteredWorld(Box::new(EnteredWorld {
            character_id: uuid::Uuid::nil(),
            map: "meadow".into(),
            you: EntityId(1),
            position: at(0.0),
            yaw: 0.0,
            stats: SelfStats {
                hp: 100,
                max_hp: 100,
                attack: 5,
            },
            dead: false,
            items: vec![],
            next_input_seq: 0,
        })));
        view
    }

    fn spawn(view: &mut WorldView, id: u32, kind: EntityKind) {
        let spawn = EntitySpawn {
            id: EntityId(id),
            position: at(9.0),
            yaw: 0.0,
            kind,
        };
        view.apply_msg(&ServerMsg::Game(GameEvent::Spawn(spawn)));
    }

    fn other() -> EntityKind {
        EntityKind::Player {
            name: "Other".into(),
            hp: 1,
            max_hp: 1,
            dead: false,
            weapon: None,
        }
    }

    #[test]
    fn stale_and_unknown_movement_is_ignored() {
        let mut view = entered();
        spawn(&mut view, 2, other());
        assert!(view.apply_move(&moved(10, 0, 2, 1.0)).is_some());
        assert!(view.apply_move(&moved(12, 2, 2, 3.0)).is_some());
        // Overtaken by the one before; another part of the same tick; never spawned.
        assert!(view.apply_move(&moved(11, 1, 2, 2.0)).is_none());
        assert!(view.apply_move(&moved(12, 2, 2, 5.0)).is_none());
        assert!(view.apply_move(&moved(13, 2, 99, 7.0)).is_none());
        let me = view.me.as_ref().unwrap();
        assert_eq!(
            (me.acked_seq, me.position, me.position_changes),
            (2, at(3.0), 2)
        );
        let other = view.player("Other").unwrap();
        assert_eq!((other.position, other.position_changes), (at(3.0), 2));
        assert_eq!(view.entities.len(), 1);
        view.apply_msg(&ServerMsg::Game(GameEvent::Despawn { id: EntityId(2) }));
        assert!(view.player("Other").is_none());
    }

    #[test]
    fn a_player_shown_twice_is_noticed() {
        let mut view = entered();
        spawn(&mut view, 2, other());
        assert_eq!(view.counters.duplicate_players, 0);
        spawn(&mut view, 3, other());
        assert_eq!(view.counters.duplicate_players, 1);
    }

    #[test]
    fn a_kill_belongs_to_whoever_hits_last() {
        let mut view = entered();
        let monster = || EntityKind::Monster {
            monster: "wolf".into(),
            hp: 40,
            max_hp: 40,
        };
        let died = |id| {
            ServerMsg::Game(GameEvent::Died {
                id: EntityId(id),
                killer: Some(EntityId(2)),
            })
        };
        spawn(&mut view, 5, monster());
        spawn(&mut view, 6, monster());
        view.apply_msg(&ServerMsg::Game(GameEvent::Attack {
            attacker: EntityId(1),
            target: EntityId(5),
            skill: None,
            damage: 32,
            target_hp: 8,
        }));
        view.apply_msg(&died(5));
        // Never touched this one.
        view.apply_msg(&died(6));
        let c = &view.counters;
        assert_eq!((c.hits_dealt, c.kills, c.kills_by_others), (1, 0, 1));
    }

    #[test]
    fn fights_are_followed() {
        let mut view = entered();
        spawn(
            &mut view,
            5,
            EntityKind::Monster {
                monster: "wolf".into(),
                hp: 40,
                max_hp: 40,
            },
        );
        let hit = |attacker, target, target_hp| {
            let (attacker, target) = (EntityId(attacker), EntityId(target));
            ServerMsg::Game(GameEvent::Attack {
                attacker,
                target,
                skill: None,
                damage: 1,
                target_hp,
            })
        };
        view.apply_msg(&hit(1, 5, 30));
        assert_eq!(view.entities[&EntityId(5)].living_monster(), Some(30));
        view.apply_msg(&hit(5, 1, 0));
        view.apply_msg(&ServerMsg::Game(GameEvent::Died {
            id: EntityId(1),
            killer: Some(EntityId(5)),
        }));
        assert!(view.me.as_ref().unwrap().dead);
        view.apply_msg(&ServerMsg::Game(GameEvent::Respawned {
            id: EntityId(1),
            position: at(4.0),
            hp: 100,
        }));
        view.apply_msg(&hit(1, 5, 0));
        view.apply_msg(&ServerMsg::Game(GameEvent::Died {
            id: EntityId(5),
            killer: Some(EntityId(1)),
        }));
        assert_eq!(view.entities[&EntityId(5)].living_monster(), None);
        let c = &view.counters;
        assert_eq!(
            (c.kills, c.deaths, c.respawns, c.hits_dealt, c.hits_taken),
            (1, 1, 1, 2, 1)
        );
        assert_eq!(view.me.unwrap().position, at(4.0));
    }
}
