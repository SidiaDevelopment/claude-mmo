//! Interest management: what each client is told about its surroundings.

use serde::{Deserialize, Serialize};

use protocol::{EntityId, EntityKind, EntityMove, EntitySpawn, GameEvent, MoveAck, MoveUpdate};

use super::attributes::{self_stats, Attributes};
use super::grid::GridEntry;
use super::map::{weapon, MapState, Player};

/// An entity that stopped stays in the movement updates for this many more
/// ticks. Updates are unreliable: without the repeats, losing the last one
/// would leave the entity standing in the wrong place on that client.
pub const SETTLE_TICKS: u32 = 5;

/// An entity that is seen stays in view until it is this much farther away
/// than the view distance (as a factor). Otherwise somebody moving about at
/// the very edge would appear and disappear for everybody all the time, each
/// time with reliable messages.
const LOSE_SIGHT: f32 = 1.05;

/// Who is told about an event.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub(super) enum Audience {
    /// Everyone who sees one of the two entities, or is one of them.
    Near([EntityId; 2]),
    /// Everyone who sees the player, but not the player itself.
    Others(EntityId),
    Only(EntityId),
}

impl Audience {
    pub fn near(id: EntityId) -> Self {
        Audience::Near([id; 2])
    }

    fn includes(self, viewer: EntityId, sees: impl Fn(EntityId) -> bool) -> bool {
        match self {
            Audience::Near(about) => about.into_iter().any(|id| id == viewer || sees(id)),
            Audience::Others(about) => about != viewer && sees(about),
            Audience::Only(player) => player == viewer,
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct Broadcast {
    pub audience: Audience,
    pub event: GameEvent,
    /// The area that it happened in, and in which tick. None until others have been told, and
    /// for what concers only one player.
    pub origin: Option<(u8, u32)>,
}

impl MapState {
    /// Sends an event with the next update, after those told before it.
    pub(super) fn tell(&mut self, audience: Audience, event: GameEvent) {
        self.broadcasts.push(Broadcast {
            audience,
            event,
            origin: None,
        });
    }

    /// Sends every attached player what changed around it, in this order:
    /// what appeared, what happened, its own new stats, what disappeared, what
    /// moved. So a client knows the entities of an event if it can see them at all.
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
            let at = viewer.character.position;
            self.grid
                .for_each_within(at, view_distance * LOSE_SIGHT, |e| {
                    let close = collision::distance_squared(at, e.position)
                        <= view_distance * view_distance;
                    if e.id != *viewer_id && (close || viewer.sees(e.id)) {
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

            let heard = viewer.heard.as_ref();
            let missed = self.missed_by(viewer);
            for broadcast in missed.into_iter().flatten().chain(&self.broadcasts) {
                // By the core that it came from.
                let origin = broadcast.origin;
                if heard.is_some_and(|h| origin.is_some_and(|at| h.knows(at))) {
                    continue;
                }
                let sees = |id: EntityId| {
                    viewer.sees(id) || near.binary_search_by_key(&id, |e| e.id).is_ok()
                };
                if broadcast.audience.includes(*viewer_id, sees) {
                    session.send_event(broadcast.event.clone());
                }
            }
            if viewer.stats_changed {
                let stats = self_stats(&viewer.character, &self.data);
                session.send_event(GameEvent::Stats(stats));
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

            if let Some(viewer) = self.players.get_mut(viewer_id) {
                viewer.stats_changed = false;
                let tick = self.tick;
                viewer.heard = viewer.heard.take().filter(|heard| !heard.is_over(tick));
                if let Some(heard) = &mut viewer.heard {
                    heard.is_new = false;
                }
                if appeared || !gone.is_empty() {
                    viewer.hints.view_changed(&gone);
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
                max_hp: Attributes::of(&player.character, &self.data).max_hp,
                dead: player.is_dead(),
                weapon: weapon(&player.character),
                level: player.character.level(),
            }
        } else if let Some(monster) = self.monsters.get(&entry.id) {
            EntityKind::Monster {
                monster: monster.def.id,
                hp: monster.hp,
                max_hp: monster.def.max_hp,
            }
        } else if let Some(fixture) = self.fixtures.get(&entry.id) {
            fixture.kind.clone()
        } else if let Some(person) = self.townsfolk.person(entry.id) {
            person.describe()
        } else if let Some(ghost) = self.ghosts.get(&entry.id) {
            self.ghost_kind(ghost, viewer)?
        } else {
            let drop = self.drops.get(&entry.id)?;
            EntityKind::Loot {
                item: drop.template,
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
