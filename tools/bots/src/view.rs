//! What a bot knows about the world around it, from the events it received.

use std::collections::HashMap;

use netclient::Event;
use protocol::{
    EnteredWorld, EntityId, EntityKind, EntitySpawn, GameEvent, MoveUpdate, ServerMsg, Vec3,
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
}

#[derive(Debug, Clone)]
pub struct Entity {
    pub kind: EntityKind,
    pub position: Vec3,
    /// How many movement updates changed the position.
    pub position_changes: u32,
    last_tick: Option<u32>,
}

/// `me` is `None` outside the world.
#[derive(Debug, Default)]
pub struct WorldView {
    pub me: Option<Me>,
    pub entities: HashMap<EntityId, Entity>,
}

impl WorldView {
    pub fn apply(&mut self, event: &Event) {
        match event {
            Event::Msg(ServerMsg::EnteredWorld(entered)) => self.enter(entered),
            Event::Msg(ServerMsg::LeftWorld { .. }) | Event::Closed(_) => *self = Self::default(),
            Event::Msg(ServerMsg::Game(event)) => self.apply_game(event),
            Event::Msg(_) => {}
            Event::Move(update) => self.apply_move(update),
        }
    }

    fn enter(&mut self, entered: &EnteredWorld) {
        self.entities.clear();
        self.me = Some(Me {
            id: entered.you,
            map: entered.map.clone(),
            position: entered.position,
            acked_seq: entered.next_input_seq.wrapping_sub(1),
            position_changes: 0,
        });
    }

    fn apply_game(&mut self, event: &GameEvent) {
        match event {
            GameEvent::Spawn(EntitySpawn {
                id, position, kind, ..
            }) => {
                let entity = Entity {
                    kind: kind.clone(),
                    position: *position,
                    position_changes: 0,
                    last_tick: None,
                };
                self.entities.insert(*id, entity);
            }
            GameEvent::Despawn { id } => {
                self.entities.remove(id);
            }
            _ => {}
        }
    }

    /// Applies the staleness rules of the protocol (`MoveUpdate`).
    fn apply_move(&mut self, update: &MoveUpdate) {
        if let (Some(me), Some(ack)) = (&mut self.me, update.ack) {
            // `acked_seq` is u32::MAX if the first input is number 0.
            let newer = ack.input_seq.wrapping_sub(me.acked_seq);
            if newer != 0 && newer <= u32::MAX / 2 {
                me.acked_seq = ack.input_seq;
                me.position_changes += u32::from(ack.position != me.position);
                me.position = ack.position;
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
    }

    /// The player with this name, other than this bot.
    pub fn player(&self, wanted: &str) -> Option<&Entity> {
        let me = self.me.as_ref()?.id;
        self.entities
            .iter()
            .find_map(|(id, entity)| match &entity.kind {
                EntityKind::Player { name, .. } if name == wanted && *id != me => Some(entity),
                _ => None,
            })
    }
}

/// Distance on the ground plane.
pub fn distance(a: Vec3, b: Vec3) -> f32 {
    (a.x - b.x).hypot(a.z - b.z)
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::{EntityMove, MoveAck, SelfStats};

    fn at(x: f32) -> Vec3 {
        Vec3::new(x, 0.0, 0.0)
    }

    fn moved(tick: u32, ack: u32, id: u32, x: f32) -> Event {
        Event::Move(MoveUpdate {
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
        })
    }

    #[test]
    fn stale_and_unknown_movement_is_ignored() {
        let mut view = WorldView::default();
        view.apply(&Event::Msg(ServerMsg::EnteredWorld(Box::new(
            EnteredWorld {
                character_id: uuid::Uuid::nil(),
                map: "meadow".into(),
                you: EntityId(1),
                position: at(0.0),
                yaw: 0.0,
                stats: SelfStats {
                    hp: 1,
                    max_hp: 1,
                    attack: 1,
                },
                dead: false,
                items: vec![],
                next_input_seq: 0,
            },
        ))));
        let kind = EntityKind::Player {
            name: "Other".into(),
            hp: 1,
            max_hp: 1,
            dead: false,
            weapon: None,
        };
        let spawn = EntitySpawn {
            id: EntityId(2),
            position: at(9.0),
            yaw: 0.0,
            kind,
        };
        view.apply(&Event::Msg(ServerMsg::Game(GameEvent::Spawn(spawn))));

        view.apply(&moved(10, 0, 2, 1.0));
        view.apply(&moved(12, 2, 2, 3.0));
        view.apply(&moved(11, 1, 2, 2.0)); // Overtaken by the one before.
        view.apply(&moved(12, 2, 2, 5.0)); // Another part of the same tick.
        view.apply(&moved(13, 2, 99, 7.0)); // Never spawned.
        let me = view.me.as_ref().unwrap();
        assert_eq!(
            (me.acked_seq, me.position, me.position_changes),
            (2, at(3.0), 2)
        );
        let other = view.player("Other").unwrap();
        assert_eq!((other.position, other.position_changes), (at(3.0), 2));
        assert_eq!(view.entities.len(), 1);

        view.apply(&Event::Msg(ServerMsg::Game(GameEvent::Despawn {
            id: EntityId(2),
        })));
        assert!(view.player("Other").is_none());
    }
}
