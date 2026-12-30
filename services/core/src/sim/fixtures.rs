//! Entities that never move or change: non-player characters and portals.

use gamedata::{MapDef, NpcDef};
use protocol::{EntityId, EntityKind, Vec3, TICK_HZ};

use super::map::MapState;

/// After a transfer that did not work, a player who stands in the portal has
/// to wait this long for the next attempt.
const PORTAL_RETRY_TICKS: u32 = 3 * TICK_HZ;

pub(super) struct Fixture {
    pub position: Vec3,
    pub yaw: f32,
    pub kind: EntityKind,
}

/// A player stands in the portal with this index.
#[derive(Debug, Clone, Copy)]
pub(super) struct PortalEntry {
    pub player: EntityId,
    pub portal: usize,
}

impl MapState {
    pub(super) fn place_fixtures(&mut self, def: &MapDef) {
        for npc in &def.npc {
            let kind = EntityKind::Npc { npc: npc.npc };
            let position = self.collision.ground_at(npc.position);
            self.place_fixture(position, npc.yaw_degrees.to_radians(), kind);
        }
        for portal in &def.portal {
            let kind = EntityKind::Portal {
                name: portal.name.clone(),
                target_map: portal.target_map,
            };
            let position = self.collision.ground_at(portal.center);
            self.place_fixture(position, 0.0, kind);
        }
    }

    fn place_fixture(&mut self, position: Vec3, yaw: f32, kind: EntityKind) {
        let area = self.area.as_ref();
        if area.is_some_and(|area| !area.is_home([position.x, position.z])) {
            return;
        }
        let id = self.new_entity_id();
        self.show(id, position, yaw, false);
        self.fixtures.insert(
            id,
            Fixture {
                position,
                yaw,
                kind,
            },
        );
    }

    pub(super) fn npc(&self, id: EntityId) -> Option<(&NpcDef, Vec3)> {
        let (kind, position) = match self.fixtures.get(&id) {
            Some(fixture) => (&fixture.kind, fixture.position),
            // They stand still, so a copy is as good.
            None => self.ghosts.get(&id)?.fixture()?,
        };
        let EntityKind::Npc { npc } = kind else {
            return None;
        };
        Some((self.data.npcs.get(*npc)?, position))
    }

    /// Finds the players who shall be taken to another map.
    pub(super) fn check_portals(&mut self) {
        if self.def.portal.is_empty() {
            return;
        }
        for (id, player) in &self.players {
            // Without a client nobody walks, and nobody could be told.
            let busy = player.session.is_none() || player.crossing;
            if !player.is_active() || busy || self.tick < player.portal_ready {
                continue;
            }
            let at = player.character.position;
            let inside = self.def.portal.iter().position(|p| {
                let center = Vec3::new(p.center[0], 0.0, p.center[1]);
                collision::distance(at, center) <= p.radius
            });
            if let Some(portal) = inside {
                self.portal_entries.push(PortalEntry {
                    player: *id,
                    portal,
                });
            }
        }
    }

    /// Takes a player out of the game for the time of a transfer: it cannot
    /// act and nothing happens to it.
    pub(super) fn freeze(&mut self, id: EntityId) {
        if let Some(player) = self.players.get_mut(&id) {
            player.frozen = true;
            player.fighter.target = None;
            player.input.clear_pending();
        }
    }

    pub(super) fn unfreeze(&mut self, id: EntityId) {
        let tick = self.tick;
        if let Some(player) = self.players.get_mut(&id) {
            player.frozen = false;
            player.portal_ready = tick + PORTAL_RETRY_TICKS;
        }
    }
}
