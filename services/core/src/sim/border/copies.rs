//! Copies of what other cores own: sending ours, keeping theirs.

use std::collections::HashSet;

use protocol::{EntityId, EntityKind, Vec3};

use super::{
    Area, Entered, Ghost, Message, Moved, Packet, Sent, Shape, Spot, Vital, LET_GO, RECENT, SILENCE,
};
use crate::sim::attributes::Attributes;
use crate::sim::grid::GridEntry;
use crate::sim::map::{weapon, MapState, Player};
use crate::sim::view::{Audience, Broadcast};

/// How long to wait for a new owner to say so, and for a fresh packet before asking again.
pub(super) const PATIENCE: u32 = 20;

/// An entity of ours, as the packets need it.
struct Own {
    id: EntityId,
    at: Vec3,
    yaw: f32,
    vital: Vital,
}

impl MapState {
    // -------------------------------------------------------------- receiving

    /// Takes in what another core has sent. Returns what is left to do.
    pub(in crate::sim) fn receive(&mut self, from: u8, packet: Packet) -> Vec<Message> {
        let tick = self.tick;
        let Some(area) = self.area.as_mut().filter(|a| a.index != from) else {
            return Vec::new();
        };
        let Some(other) = area.neighbours.get_mut(usize::from(from)) else {
            return Vec::new();
        };
        let restarted = other.boot != Some(packet.boot);
        if restarted {
            // It knows nothing of us.
            other.boot = Some(packet.boot);
            other.lost = true;
        }
        let expected = other.seq.wrapping_add(1);
        if packet.fresh {
            (other.wants_all, other.asked_at) = (false, None);
        } else if restarted || packet.seq != expected {
            other.wants_all = true;
        }
        other.lost |= packet.again;
        (other.seq, other.tick) = (packet.seq, packet.tick);
        (other.heard_at, other.alive) = (tick, true);

        if packet.fresh || restarted {
            let still: HashSet<EntityId> = packet.entered.iter().map(|e| e.id).collect();
            self.forget_ghosts(|id, ghost| ghost.area == from && !still.contains(&id));
        }
        for (id, to, hop) in packet.passed {
            if let Some(ghost) = self.ghosts.get_mut(&id).filter(|g| g.hop < hop) {
                (ghost.area, ghost.hop) = (to, hop);
                ghost.confirm_by = Some(tick.saturating_add(PATIENCE));
            }
        }
        for id in packet.gone {
            if self.ghosts.get(&id).is_some_and(|g| g.area == from) {
                self.remove_ghost(id);
            }
        }
        for entered in packet.entered {
            // Else it is older news than what we have.
            if self
                .ghosts
                .get(&entered.id)
                .is_none_or(|g| g.hop <= entered.hop)
            {
                self.enter_ghost(from, entered);
            }
        }
        let mut id = 0u32;
        for moved in packet.moved {
            id = id.wrapping_add(moved.id);
            self.move_ghost(from, EntityId(id), moved.at);
        }
        for (id, vital) in packet.changed {
            if let Some(ghost) = self.ghosts.get_mut(&id).filter(|g| g.area == from) {
                ghost.vital = vital;
            }
        }
        let origin = Some((from, packet.tick));
        let events = packet.events.into_iter();
        self.broadcasts
            .extend(events.map(|(audience, event)| Broadcast {
                audience,
                event,
                origin,
            }));
        packet.messages
    }

    fn enter_ghost(&mut self, from: u8, entered: Entered) {
        let Some(area) = &self.area else {
            return;
        };
        // It has been given to us since, or was never theirs.
        if self.owns(entered.id) {
            return;
        }
        let (at, yaw) = area.place(entered.at);
        let ghost = Ghost {
            area: from,
            hop: entered.hop,
            position: self.collision.ground_at(at),
            yaw,
            shape: entered.shape,
            vital: entered.vital,
            confirm_by: None,
        };
        self.put_ghost(entered.id, ghost);
    }

    /// Adds a copy, or replaces the one there is. Nobody notices the latter unless it is
    /// somewhere else.
    pub(in crate::sim) fn put_ghost(&mut self, id: EntityId, ghost: Ghost) {
        let is_player = matches!(ghost.shape, Shape::Player { .. });
        let (position, yaw) = (ghost.position, ghost.yaw);
        match self.ghosts.insert(id, ghost) {
            Some(before) if before.position == position => {}
            Some(before) => {
                let moved_tick = self.tick;
                let entry = GridEntry {
                    id,
                    is_player,
                    position,
                    yaw,
                    moved_tick,
                };
                self.grid.update(before.position, entry);
            }
            None => self.show(id, position, yaw, is_player),
        }
    }

    /// Whether this core simulates an entity.
    pub(super) fn owns(&self, id: EntityId) -> bool {
        self.players.contains_key(&id)
            || self.monsters.contains_key(&id)
            || self.drops.contains_key(&id)
            || self.fixtures.contains_key(&id)
            || self.townsfolk.person(id).is_some()
    }

    /// An entity that was just taken out of ours belongs to another core now: a copy of it stays.
    /// `spot`: where it was last shown, and its direction.
    pub(in crate::sim) fn pass_on(
        &mut self,
        id: EntityId,
        to: u8,
        hop: u32,
        spot: (Vec3, f32),
        shape: Shape,
        vital: Vital,
    ) {
        let (position, yaw) = spot;
        // The copy gets an entry of its own.
        self.grid.remove(id, position);
        let ghost = Ghost {
            area: to,
            hop,
            position,
            yaw,
            shape,
            vital,
            // Should it never arrive.
            confirm_by: Some(self.tick.saturating_add(PATIENCE)),
        };
        self.put_ghost(id, ghost);
        if let Some(area) = &mut self.area {
            area.passed.insert(id, (to, hop));
        }
    }

    fn move_ghost(&mut self, from: u8, id: EntityId, spot: Spot) {
        let Some(area) = &self.area else {
            return;
        };
        let (at, yaw) = area.place(spot);
        let position = self.collision.ground_at(at);
        let Some(ghost) = self.ghosts.get_mut(&id).filter(|g| g.area == from) else {
            return;
        };
        let before = std::mem::replace(&mut ghost.position, position);
        ghost.yaw = yaw;
        let entry = GridEntry {
            id,
            is_player: matches!(ghost.shape, Shape::Player { .. }),
            position,
            yaw,
            moved_tick: self.tick,
        };
        self.grid.update(before, entry);
    }

    pub(in crate::sim) fn remove_ghost(&mut self, id: EntityId) -> Option<Ghost> {
        let ghost = self.ghosts.remove(&id)?;
        self.grid.remove(id, ghost.position);
        Some(ghost)
    }

    fn forget_ghosts(&mut self, which: impl Fn(EntityId, &Ghost) -> bool) {
        let ghosts = self.ghosts.iter();
        let gone: Vec<EntityId> = ghosts
            .filter(|(id, ghost)| which(**id, ghost))
            .map(|(id, _)| *id)
            .collect();
        for id in gone {
            self.remove_ghost(id);
        }
    }

    /// Notices cores that have fallen silent.
    pub(in crate::sim) fn check_neighbours(&mut self) {
        let tick = self.tick;
        let Some(area) = &mut self.area else {
            return;
        };
        let mut dead = Vec::new();
        for (index, other) in (0u8..).zip(&mut area.neighbours) {
            if other.alive && tick.saturating_sub(other.heard_at) > SILENCE {
                tracing::warn!(area = index, "the core of an area is silent");
                (other.alive, other.wants_all, other.asked_at) = (false, true, None);
                dead.push(index);
            }
        }
        let confirmed = |g: &Ghost| g.confirm_by.is_none_or(|by| tick < by);
        if !dead.is_empty() || self.ghosts.values().any(|g| !confirmed(g)) {
            self.forget_ghosts(|_, g| dead.contains(&g.area) || !confirmed(g));
        }
    }

    pub(in crate::sim) fn ghost_kind(&self, ghost: &Ghost, viewer: &Player) -> Option<EntityKind> {
        Some(match (&ghost.shape, ghost.vital) {
            (
                Shape::Player { name, .. },
                Vital::Player {
                    hp,
                    max_hp,
                    weapon,
                    level,
                    ..
                },
            ) => EntityKind::Player {
                name: name.clone(),
                hp,
                max_hp,
                dead: hp == 0,
                weapon,
                level,
            },
            (Shape::Monster(monster), Vital::Monster { hp, .. }) => EntityKind::Monster {
                monster: *monster,
                hp,
                max_hp: self.data.monsters.get(*monster)?.max_hp,
            },
            (Shape::Loot { item, owner }, _) => EntityKind::Loot {
                item: *item,
                yours: *owner == viewer.character.id,
            },
            (Shape::Fixed(kind), _) => kind.clone(),
            (Shape::Person(person), Vital::Person { doing, .. }) => EntityKind::Townsperson {
                person: *person,
                doing,
            },
            _ => return None,
        })
    }

    // ---------------------------------------------------------------- sending

    fn own_entities(&self) -> Vec<Own> {
        let players = self.players.iter().map(|(id, player)| Own {
            id: *id,
            at: player.character.position,
            yaw: player.character.yaw,
            vital: self.vital_of(player),
        });
        let monsters = self.monsters.iter().map(|(id, monster)| Own {
            id: *id,
            at: monster.position,
            yaw: monster.yaw,
            vital: Vital::Monster {
                hp: monster.hp,
                returning: monster.is_returning(),
                prey: monster.prey(),
            },
        });
        let drops = self.drops.iter().map(|(id, drop)| Own {
            id: *id,
            at: drop.position,
            yaw: 0.0,
            vital: Vital::Still,
        });
        let fixtures = self.fixtures.iter().map(|(id, fixture)| Own {
            id: *id,
            at: fixture.position,
            yaw: fixture.yaw,
            vital: Vital::Still,
        });
        let people = self.townsfolk.shown().map(|(id, [x, z], yaw, doing)| Own {
            id,
            // Its height is worked out by whoever gets it.
            at: Vec3::new(x, 0.0, z),
            yaw,
            vital: Vital::Person {
                doing,
                hurried: self.townsfolk.is_in_a_hurry(id),
            },
        });
        players
            .chain(monsters)
            .chain(drops)
            .chain(fixtures)
            .chain(people)
            .collect()
    }

    pub(in crate::sim) fn vital_of(&self, player: &Player) -> Vital {
        let character = &player.character;
        Vital::Player {
            hp: character.hp,
            max_hp: Attributes::of(character, &self.data).max_hp,
            weapon: weapon(character),
            level: character.level(),
            frozen: player.frozen,
        }
    }

    fn shape_of(&self, id: EntityId) -> Option<(u32, Shape)> {
        if let Some(player) = self.players.get(&id) {
            let shape = Shape::Player {
                character: player.character.id,
                name: player.character.name.clone(),
            };
            return Some((player.hop, shape));
        }
        if let Some(monster) = self.monsters.get(&id) {
            return Some((0, Shape::Monster(monster.def.id)));
        }
        if let Some(drop) = self.drops.get(&id) {
            let shape = Shape::Loot {
                item: drop.template,
                owner: drop.owner,
            };
            return Some((drop.hop, shape));
        }
        if let Some(fixture) = self.fixtures.get(&id) {
            return Some((0, Shape::Fixed(fixture.kind.clone())));
        }
        let (person, _) = self.townsfolk.whereabouts(id)?;
        Some((self.townsfolk.hop_of(id), Shape::Person(person)))
    }

    /// The packets of this tick, one for each core that can be reached.
    pub(in crate::sim) fn packets(&mut self, reachable: impl Fn(u8) -> bool) -> Vec<(u8, Packet)> {
        let Some(mut area) = self.area.take() else {
            return Vec::new();
        };
        let mut own = self.own_entities();
        // Most are far from everybody else.
        own.retain(|e| {
            let inside = area.grid.index_at(e.at.x, e.at.z) == area.index;
            !inside || area.grid.depth_inside(e.at.x, e.at.z) <= area.reach + LET_GO
        });
        own.sort_unstable_by_key(|e| e.id);
        let mut packets = Vec::new();
        for to in 0..area.grid.count() {
            if to != area.index {
                packets.extend(self.packet(&mut area, to, &own, reachable(to)));
            }
        }
        area.passed.clear();
        self.area = Some(area);
        packets
    }

    fn packet(
        &self,
        area: &mut Area,
        to: u8,
        own: &[Own],
        reachable: bool,
    ) -> Option<(u8, Packet)> {
        let tick = self.tick;
        let mut other = std::mem::take(area.neighbours.get_mut(usize::from(to))?);
        let events = std::mem::take(&mut other.events);
        let messages = std::mem::take(&mut other.messages);
        if !reachable {
            other.lost = true;
            other.sent.clear();
            area.neighbours[usize::from(to)] = other;
            return None;
        }
        let fresh = std::mem::take(&mut other.lost);
        if fresh {
            other.sent.clear();
        }
        let asks = other.wants_all
            && other
                .asked_at
                .is_none_or(|at| tick.saturating_sub(at) >= PATIENCE);
        if asks {
            other.asked_at = Some(tick);
        }
        other.sent_seq = other.sent_seq.wrapping_add(1);
        let mut packet = Packet {
            boot: area.boot,
            seq: other.sent_seq,
            tick,
            fresh,
            again: asks,
            passed: Vec::new(),
            gone: Vec::new(),
            entered: Vec::new(),
            moved: Vec::new(),
            changed: Vec::new(),
            events,
            messages,
        };
        let mut last = 0u32;
        for one in own {
            let away = area.distance_to(to, one.at);
            let known = other.sent.get_mut(&one.id);
            let limit = area.reach + if known.is_some() { LET_GO } else { 0.0 };
            if away > limit {
                continue;
            }
            let at = area.spot(one.at, one.yaw);
            let Some(known) = known else {
                let Some((hop, shape)) = self.shape_of(one.id) else {
                    continue;
                };
                packet.entered.push(Entered {
                    id: one.id,
                    hop,
                    at,
                    shape,
                    vital: one.vital,
                });
                let sent = Sent {
                    at,
                    vital: one.vital,
                    looked: tick,
                };
                other.sent.insert(one.id, sent);
                continue;
            };
            known.looked = tick;
            if known.at != at {
                known.at = at;
                packet.moved.push(Moved {
                    id: one.id.0.wrapping_sub(last),
                    at,
                });
                last = one.id.0;
            }
            if known.vital != one.vital {
                known.vital = one.vital;
                packet.changed.push((one.id, one.vital));
            }
        }
        other.sent.retain(|id, sent| {
            if sent.looked == tick {
                return true;
            }
            match area.passed.get(id) {
                Some((owner, hop)) => packet.passed.push((*id, *owner, *hop)),
                None => packet.gone.push(*id),
            }
            false
        });
        area.neighbours[usize::from(to)] = other;
        Some((to, packet))
    }

    /// Lets the cores near an event know of what is about to be told here, and keeps it for
    /// players who arrive soon.
    pub(in crate::sim) fn share_broadcasts(&mut self) {
        let Some(mut area) = self.area.take() else {
            return;
        };
        let tick = self.tick;
        let mut broadcasts = std::mem::take(&mut self.broadcasts);
        for broadcast in &mut broadcasts {
            let about = match broadcast.audience {
                Audience::Near(both) => both,
                Audience::Others(one) => [one; 2],
                Audience::Only(_) => continue,
            };
            if broadcast.origin.is_none() {
                broadcast.origin = Some((area.index, tick));
                let places = about.map(|id| self.position_of(id));
                for to in 0..area.grid.count() {
                    let near = |at: &Option<Vec3>| {
                        at.is_some_and(|at| area.distance_to(to, at) <= area.reach)
                    };
                    let near = places.iter().any(near);
                    let Some(other) = area.neighbours.get_mut(usize::from(to)) else {
                        continue;
                    };
                    // What has just died is nowhere any more, but it was known there.
                    let known = about.iter().any(|id| other.sent.contains_key(id));
                    if to != area.index && other.alive && (near || known) {
                        let event = broadcast.event.clone();
                        other.events.push((broadcast.audience, event));
                    }
                }
            }
            area.recent.push_back((tick, broadcast.clone()));
        }
        while area
            .recent
            .front()
            .is_some_and(|(at, _)| tick.saturating_sub(*at) > RECENT)
        {
            area.recent.pop_front();
        }
        self.broadcasts = broadcasts;
        self.area = Some(area);
    }

    /// What was told before a player came from another core, if it has just done so.
    pub(in crate::sim) fn missed_by(
        &self,
        viewer: &Player,
    ) -> Option<impl Iterator<Item = &Broadcast>> {
        let area = self.area.as_ref()?;
        let tick = self.tick;
        let is_new = viewer.heard.as_ref().is_some_and(|heard| heard.is_new);
        let recent = area.recent.iter().filter(move |(at, _)| *at < tick);
        is_new.then(|| recent.map(|(_, broadcast)| broadcast))
    }

    fn position_of(&self, id: EntityId) -> Option<Vec3> {
        if let Some(player) = self.players.get(&id) {
            return Some(player.character.position);
        }
        if let Some(monster) = self.monsters.get(&id) {
            return Some(monster.position);
        }
        if let Some(ghost) = self.ghosts.get(&id) {
            return Some(ghost.position);
        }
        let (_, [x, z]) = self.townsfolk.whereabouts(id)?;
        Some(Vec3::new(x, 0.0, z))
    }

    // ------------------------------------------------------- for the debug view

    /// The area that owns what a player sees, itself first. None on a map that is one piece.
    pub(in crate::sim) fn owners_in_view(&self, player: EntityId) -> Option<Vec<(EntityId, u8)>> {
        let own = self.area.as_ref()?.index;
        let view = &self.players.get(&player)?.view;
        let owner = |id: &EntityId| self.ghosts.get(id).map_or(own, |ghost| ghost.area);
        let seen = view.iter().map(|id| (*id, owner(id)));
        Some(std::iter::once((player, own)).chain(seen).collect())
    }

    /// Tells those who want to know what has another owner now.
    pub(in crate::sim) fn show_owners(&mut self) {
        let watching = self.players.iter().filter(|(_, p)| p.owners.is_some());
        let watching: Vec<EntityId> = watching.map(|(id, _)| *id).collect();
        for id in watching {
            let Some(seen) = self.owners_in_view(id) else {
                return;
            };
            let Some(player) = self.players.get_mut(&id) else {
                continue;
            };
            let news = player.owners.as_mut().and_then(|view| view.update(seen));
            if let Some(news) = news {
                player.send(&news);
            }
        }
    }
}
