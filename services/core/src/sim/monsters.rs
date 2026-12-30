//! Monsters: spawners and behaviour.
//!
//! ```text
//!  Idle ─ player near, or hit ─▶ Chase ─ too far from home, or target gone ─▶ Return
//!   ▲                                                                           │
//!   └────────────────────────────── home again ─────────────────────────────────┘
//! ```
//!
//! A returning monster heals to full at once and can neither be hurt nor
//! provoked until it is home; otherwise players could kill it on the way back
//! without it ever defending itself.

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::Context;
use collision::path::{NavGrid, PathFinder};
use collision::{distance, CollisionWorld};
use gamedata::{GameData, MapDef, MonsterDef};
use protocol::{EntityId, GameEvent, Vec3, TICK_DT, TICK_HZ};
use uuid::Uuid;

use super::border::Area;
use super::grid::GridEntry;
use super::map::{facing, ticks, MapState};
use super::view::Audience;

/// An idle monster looks for players every this many ticks.
const LOOK_INTERVAL: u32 = 4;
/// A path to a moving target is searched again after this many ticks.
const PATH_LIFETIME: u32 = TICK_HZ / 2;
/// Bound on path searches in one tick; the others wait for the next.
const SEARCHES_PER_TICK: u32 = 4;
/// Close in to this share of the attack range, so that a target taking a
/// small step is not out of range at once.
const CLOSE_IN: f32 = 0.8;
/// A monster that cannot find home in this time is put there.
const RETURN_LIMIT: u32 = 60 * TICK_HZ;

pub(super) struct Spawner {
    def: Arc<MonsterDef>,
    center: [f32; 2],
    radius: f32,
    count: u32,
    nav: Arc<NavGrid>,
}

impl Spawner {
    pub fn load(
        map: &MapDef,
        data: &GameData,
        collision: &CollisionWorld,
        area: Option<&Area>,
    ) -> anyhow::Result<Vec<Self>> {
        let mut grids: HashMap<u32, Arc<NavGrid>> = HashMap::new();
        let (min, max) = area.map_or((map.min, map.max), Area::window);
        map.spawner
            .iter()
            .filter(|s| area.is_none_or(|area| area.is_home(s.center)))
            .map(|s| {
                let def = data
                    .monsters
                    .get(s.monster)
                    .with_context(|| format!("unknown monster {:?}", s.monster))?;
                let center = Vec3::new(s.center[0], 0.0, s.center[1]);
                collision
                    .nearest_free(center, def.radius)
                    .with_context(|| format!("map {}: no free place for {}", map.key, def.key))?;
                let nav = grids
                    .entry(def.radius.to_bits())
                    .or_insert_with(|| {
                        Arc::new(NavGrid::within(map, collision, def.radius, min, max))
                    })
                    .clone();
                Ok(Self {
                    def: Arc::new(def.clone()),
                    center: s.center,
                    radius: s.radius,
                    count: s.count,
                    nav,
                })
            })
            .collect()
    }
}

/// A dead monster's replacement.
pub(super) struct Respawn {
    due: u32,
    spawner: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum State {
    Idle,
    Chase { target: EntityId },
    Return { give_up: u32 },
}

pub(super) struct Monster {
    pub def: Arc<MonsterDef>,
    pub position: Vec3,
    pub hp: u32,
    pub state: State,
    pub yaw: f32,
    spawner: usize,
    /// Its own spawn point.
    home: Vec3,
    next_attack: u32,
    /// Damage taken per character, in the order of their first hits.
    damage: Vec<(Uuid, u64)>,
    route: Route,
}

/// The way around an obstacle, if the direct one is blocked.
#[derive(Default)]
struct Route {
    /// Way points, the next one last.
    points: Vec<Vec3>,
    searched: Option<u32>,
}

impl Monster {
    pub fn is_returning(&self) -> bool {
        matches!(self.state, State::Return { .. })
    }

    /// Whom it is after.
    pub fn prey(&self) -> Option<EntityId> {
        match self.state {
            State::Chase { target } => Some(target),
            _ => None,
        }
    }

    pub fn chase(&mut self, target: EntityId) {
        self.state = State::Chase { target };
        self.route = Route::default();
    }

    pub fn record_damage(&mut self, character: Uuid, amount: u32) {
        match self.damage.iter_mut().find(|(c, _)| *c == character) {
            Some((_, total)) => *total += u64::from(amount),
            None => self.damage.push((character, u64::from(amount))),
        }
    }

    /// Who dealt the most damage; between equals, who hit it first.
    pub fn top_damager(&self) -> Option<Uuid> {
        let most = self.damage.iter().map(|(_, d)| *d).max()?;
        self.damage
            .iter()
            .find(|(_, d)| *d == most)
            .map(|(c, _)| *c)
    }
}

/// What monsters need to find their way.
struct Terrain<'a> {
    collision: &'a CollisionWorld,
    paths: &'a mut PathFinder,
    searches_left: u32,
    tick: u32,
}

impl MapState {
    /// Fills all spawners.
    pub(super) fn populate(&mut self) {
        for spawner in 0..self.spawners.len() {
            for _ in 0..self.spawners[spawner].count {
                self.spawn_monster(spawner);
            }
        }
    }

    fn spawn_monster(&mut self, index: usize) {
        let spawner = &self.spawners[index];
        let def = spawner.def.clone();
        // `Spawner::load` made sure that there is room.
        let Some(home) = self.scatter(spawner.center, spawner.radius, def.radius) else {
            return;
        };
        let id = self.new_entity_id();
        let yaw = (fastrand::f32() * 2.0 - 1.0) * std::f32::consts::PI;
        self.show(id, home, yaw, false);
        let monster = Monster {
            position: home,
            hp: def.max_hp,
            def,
            state: State::Idle,
            yaw,
            spawner: index,
            home,
            next_attack: 0,
            damage: Vec::new(),
            route: Route::default(),
        };
        self.monsters.insert(id, monster);
    }

    /// Removes a monster whose health is gone, leaving its loot.
    pub(super) fn kill_monster(&mut self, id: EntityId) {
        let Some(monster) = self.monsters.remove(&id) else {
            return;
        };
        self.grid.remove(id, monster.position);
        let wait = ticks(monster.def.respawn_secs.saturating_mul(1000));
        self.respawns.push(Respawn {
            due: self.tick.saturating_add(wait),
            spawner: monster.spawner,
        });
        self.drop_loot(&monster);
        self.record_kill(&monster);
    }

    pub(super) fn respawn_monsters(&mut self) {
        let tick = self.tick;
        let mut due = Vec::new();
        self.respawns.retain(|r| {
            let waiting = tick < r.due;
            if !waiting {
                due.push(r.spawner);
            }
            waiting
        });
        for spawner in due {
            self.spawn_monster(spawner);
        }
    }

    pub(super) fn move_monsters(&mut self) {
        let tick = self.tick;
        // Where somebody is whom monsters can go for, of ours or a copy.
        let (players, ghosts, def) = (&self.players, &self.ghosts, &self.def);
        let prey = |id: &EntityId| {
            let own = players.get(id).filter(|p| p.is_active());
            let copy = || ghosts.get(id).filter(|g| g.is_prey()).map(|g| g.position);
            let at = own.map(|p| p.character.position).or_else(copy);
            at.filter(|at| !def.is_safe_at(at.x, at.z))
        };
        let mut hits = Vec::new();
        let mut healed = Vec::new();
        let mut terrain = Terrain {
            collision: &self.collision,
            paths: &mut self.paths,
            searches_left: SEARCHES_PER_TICK,
            tick,
        };
        for (id, monster) in &mut self.monsters {
            let (from, from_yaw) = (monster.position, monster.yaw);
            let nav = &self.spawners[monster.spawner].nav;

            if monster.state == State::Idle && tick.wrapping_add(id.0) % LOOK_INTERVAL == 0 {
                let mut nearest = (f32::MAX, None);
                self.grid
                    .for_each_within(monster.position, monster.def.aggro_radius, |e| {
                        let d = distance(monster.position, e.position);
                        if e.is_player && d < nearest.0 && prey(&e.id).is_some() {
                            nearest = (d, Some(e.id));
                        }
                    });
                if let Some(target) = nearest.1 {
                    monster.chase(target);
                }
            }
            if let State::Chase { target } = monster.state {
                let target_position = prey(&target);
                let strayed = distance(monster.position, monster.home) > monster.def.leash_radius;
                match target_position.filter(|_| !strayed) {
                    Some(at) => {
                        let range = monster.def.attack_range;
                        monster.walk(at, range * CLOSE_IN, nav, &mut terrain);
                        if distance(monster.position, at) <= range {
                            monster.yaw = facing(monster.position, at).unwrap_or(monster.yaw);
                            if tick >= monster.next_attack {
                                monster.next_attack = tick + ticks(monster.def.attack_interval_ms);
                                hits.push((*id, monster.def.attack, target));
                            }
                        }
                    }
                    None => {
                        monster.state = State::Return {
                            give_up: tick.saturating_add(RETURN_LIMIT),
                        };
                        monster.route = Route::default();
                        monster.damage.clear();
                        if monster.hp < monster.def.max_hp {
                            monster.hp = monster.def.max_hp;
                            healed.push((*id, monster.hp));
                        }
                    }
                }
            } else if let State::Return { give_up } = monster.state {
                let home = monster.home;
                monster.walk(home, 0.0, nav, &mut terrain);
                if tick >= give_up {
                    monster.position = home;
                }
                if distance(monster.position, home) < 0.05 {
                    monster.state = State::Idle;
                }
            }

            let turned = (monster.yaw - from_yaw).abs() > 0.02;
            if monster.position != from || turned {
                let entry = GridEntry {
                    id: *id,
                    is_player: false,
                    position: monster.position,
                    yaw: monster.yaw,
                    moved_tick: tick,
                };
                self.grid.update(from, entry);
            } else {
                monster.yaw = from_yaw;
            }
        }
        for (id, hp) in healed {
            self.tell(Audience::near(id), GameEvent::Health { id, hp, max_hp: hp });
        }
        for (monster, attack, player) in hits {
            self.bite(monster, attack, player);
        }
    }
}

impl Monster {
    /// One step towards `goal`, stopping `keep` metres from it, around
    /// obstacles if necessary.
    fn walk(&mut self, goal: Vec3, keep: f32, nav: &NavGrid, terrain: &mut Terrain) {
        let left = distance(self.position, goal) - keep;
        if left <= 0.0 {
            self.route.points.clear();
            return;
        }
        let radius = self.def.radius;
        let (next, left) = if terrain.collision.is_path_free(self.position, goal, radius) {
            self.route = Route::default();
            (goal, left)
        } else {
            self.follow_route(goal, nav, terrain);
            match self.route.points.last() {
                Some(point) => (*point, distance(self.position, *point)),
                // No way found, or at its end: go straight and slide.
                None => (goal, left),
            }
        };
        let Some(yaw) = facing(self.position, next) else {
            return;
        };
        let step = self.def.move_speed * TICK_DT;
        let share = (left / step).min(1.0);
        let before = self.position;
        let dir = [yaw.sin() * share, yaw.cos() * share];
        self.position =
            terrain
                .collision
                .step(self.position, dir, self.def.move_speed, radius, TICK_DT);
        if self.position != before {
            self.yaw = yaw;
        }
    }

    fn follow_route(&mut self, goal: Vec3, nav: &NavGrid, terrain: &mut Terrain) {
        let outdated = self
            .route
            .searched
            .is_none_or(|at| terrain.tick >= at + PATH_LIFETIME);
        if outdated && terrain.searches_left > 0 {
            terrain.searches_left -= 1;
            self.route.searched = Some(terrain.tick);
            self.route.points = terrain
                .paths
                .find(nav, terrain.collision, self.position, goal)
                .unwrap_or_default();
            self.route.points.reverse();
        }
        // Cut corners: skip way points while the one after is in reach.
        while let [.., after, _] = self.route.points[..] {
            if !terrain
                .collision
                .is_path_free(self.position, after, self.def.radius)
            {
                break;
            }
            self.route.points.pop();
        }
        if self
            .route
            .points
            .last()
            .is_some_and(|p| distance(self.position, *p) < 0.05)
        {
            self.route.points.pop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_attacker_wins_a_tie() {
        let data = GameData::load(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data")).unwrap();
        let mut monster = Monster {
            def: Arc::new(data.monsters["wolf"].clone()),
            position: Vec3::default(),
            hp: 40,
            state: State::Idle,
            yaw: 0.0,
            spawner: 0,
            home: Vec3::default(),
            next_attack: 0,
            damage: Vec::new(),
            route: Route::default(),
        };
        assert_eq!(monster.top_damager(), None);
        let (a, b) = (Uuid::from_u128(2), Uuid::from_u128(1));
        monster.record_damage(a, 5);
        monster.record_damage(b, 15);
        monster.record_damage(a, 10);
        assert_eq!(monster.top_damager(), Some(a));
        monster.record_damage(b, 1);
        assert_eq!(monster.top_damager(), Some(b));
    }

    #[test]
    fn paths_lead_around_obstacles() {
        let data = GameData::load(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data")).unwrap();
        let map = &data.maps["arena"];
        let collision = CollisionWorld::new(map);
        let nav = NavGrid::new(map, &collision, 0.5);
        let mut finder = PathFinder::default();
        let (from, to) = (Vec3::new(60.0, 0.0, 60.0), Vec3::new(60.0, 0.0, 54.0));
        for _ in 0..3 {
            let path = finder.find(&nav, &collision, from, to).unwrap();
            assert!(path
                .windows(2)
                .all(|w| collision.is_path_free(w[0], w[1], 0.5)));
            assert!(collision.is_path_free(from, path[0], 0.5) && path.len() < 30);
            assert!(distance(*path.last().unwrap(), to) < 1.5);
        }
        assert!(
            finder
                .find(&nav, &collision, from, Vec3::new(60.0, 0.0, 55.0))
                .is_none(),
            "inside the wall"
        );
    }
}
