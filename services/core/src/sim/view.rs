//! Interest management: what each client is told about its surroundings.

use protocol::{EntityId, EntityKind, EntityMove, EntitySpawn, GameEvent, MoveAck, MoveUpdate};

use super::grid::GridEntry;
use super::map::{weapon, MapState, Player};

/// An entity that stopped stays in the movement updates for this many more
/// ticks. Updates are unreliable: without the repeats, losing the last one
/// would leave the entity standing in the wrong place on that client.
pub const SETTLE_TICKS: u32 = 5;

/// An event for everyone who sees one of the entities it is about (or is
/// one of them).
pub(super) struct Broadcast {
    about: [EntityId; 2],
    except: Option<EntityId>,
    event: GameEvent,
}

impl Broadcast {
    pub fn new(about: EntityId, event: GameEvent) -> Self {
        Self {
            about: [about; 2],
            except: None,
            event,
        }
    }
}

impl MapState {
    pub(super) fn broadcast(&mut self, about: [EntityId; 2], event: GameEvent) {
        self.broadcasts.push(Broadcast {
            about,
            except: None,
            event,
        });
    }

    /// For everyone who sees the entity, but not to the player it is.
    pub(super) fn broadcast_to_others(&mut self, about: EntityId, event: GameEvent) {
        self.broadcasts.push(Broadcast {
            about: [about; 2],
            except: Some(about),
            event,
        });
    }

    /// Sends every attached player what changed around it, in this order:
    /// what appeared, what happened, what disappeared, what moved. So a
    /// client knows the entities of an event if it can see them at all.
    pub(super) fn update_clients(&mut self) {
        let mut viewers = std::mem::take(&mut self.scratch.viewers);
        let mut near = std::mem::take(&mut self.scratch.near);
        let mut gone = std::mem::take(&mut self.scratch.gone);
        let view_distance = self.data.game.world.view_distance;
        viewers.clear();
        viewers.extend(
            self.players
                .iter()
                .filter(|(_, p)| p.session.is_some())
                .map(|(id, _)| *id),
        );

        for viewer_id in &viewers {
            let Some(viewer) = self.players.get(viewer_id) else {
                continue;
            };
            let Some(session) = &viewer.session else {
                continue;
            };
            near.clear();
            self.grid
                .for_each_within(viewer.character.position, view_distance, |e| {
                    if e.id != *viewer_id {
                        near.push(*e);
                    }
                });
            near.sort_unstable_by_key(|e| e.id);

            // Both lists are sorted: walk them side by side.
            let mut entities = Vec::new();
            let mut appeared = false;
            gone.clear();
            let mut known = viewer.view.iter().copied().peekable();
            for entry in &near {
                while let Some(id) = known.next_if(|id| *id < entry.id) {
                    gone.push(id);
                }
                if known.next_if_eq(&entry.id).is_none() {
                    if let Some(spawn) = self.describe(entry, viewer) {
                        session.send_event(GameEvent::Spawn(spawn));
                    }
                    appeared = true;
                } else if self.tick.wrapping_sub(entry.moved_tick) <= SETTLE_TICKS {
                    entities.push(EntityMove {
                        id: entry.id,
                        position: entry.position,
                        yaw: entry.yaw,
                    });
                }
            }
            gone.extend(known);

            for broadcast in &self.broadcasts {
                let sees = |id: EntityId| {
                    id == *viewer_id
                        || viewer.sees(id)
                        || near.binary_search_by_key(&id, |e| e.id).is_ok()
                };
                if broadcast.except != Some(*viewer_id) && broadcast.about.into_iter().any(sees) {
                    session.send_event(broadcast.event.clone());
                }
            }
            for id in &gone {
                session.send_event(GameEvent::Despawn { id: *id });
            }
            let ack = MoveAck {
                input_seq: viewer.input.last_seq(),
                position: viewer.character.position,
            };
            session.send_moves(&MoveUpdate {
                tick: self.tick,
                ack: Some(ack),
                entities,
            });

            if appeared || !gone.is_empty() {
                if let Some(viewer) = self.players.get_mut(viewer_id) {
                    viewer.view.clear();
                    viewer.view.extend(near.iter().map(|e| e.id));
                }
            }
        }
        self.broadcasts.clear();
        self.scratch.viewers = viewers;
        self.scratch.near = near;
        self.scratch.gone = gone;
    }

    fn describe(&self, entry: &GridEntry, viewer: &Player) -> Option<EntitySpawn> {
        let kind = if let Some(player) = self.players.get(&entry.id) {
            EntityKind::Player {
                name: player.character.name.clone(),
                hp: player.character.hp,
                max_hp: self.data.game.player.max_hp,
                dead: player.is_dead(),
                weapon: weapon(&player.character),
            }
        } else if let Some(monster) = self.monsters.get(&entry.id) {
            EntityKind::Monster {
                monster: monster.def.key.clone(),
                hp: monster.hp,
                max_hp: monster.def.max_hp,
            }
        } else {
            let drop = self.drops.get(&entry.id)?;
            EntityKind::Loot {
                item: drop.template.clone(),
                yours: drop.owner == viewer.character.id,
            }
        };
        Some(EntitySpawn {
            id: entry.id,
            position: entry.position,
            yaw: entry.yaw,
            kind,
        })
    }
}
