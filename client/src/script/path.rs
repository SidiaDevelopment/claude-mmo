//! Finds the way around obstacles for scripted walking: A* on a 1 m grid
//! (a finer one if that is too coarse for the gaps on the way), then straightened.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use collision::CollisionWorld;
use engine::{Vec2, Vec3};
use gamedata::{MapDef, Obstacle};

use crate::game::{ground_distance, to_glam, to_wire};

/// Extra space kept to obstacles, so that corners do not catch.
const MARGIN: f32 = 0.1;
/// Give up after looking at this many cells.
const MAX_CELLS: usize = 200_000;
/// Metres between the points of the grid, tried in this order.
const GRIDS: [f32; 3] = [1.0, 0.5, 0.25];
const REPLAN_SECONDS: f64 = 1.0;

/// Leads to a goal that may move.
#[derive(Default)]
pub struct Navigator {
    path: Vec<Vec3>,
    planned: Option<(Vec3, f64)>,
}

impl Navigator {
    /// Direction to walk in now, or `None` within `stop` of the goal.
    pub fn direction(
        &mut self,
        map: &MapDef,
        radius: f32,
        from: Vec3,
        goal: Vec3,
        stop: f32,
        now: f64,
    ) -> Option<[f32; 2]> {
        if ground_distance(from, goal) <= stop {
            return None;
        }
        let fresh = self.planned.is_some_and(|(planned_goal, time)| {
            ground_distance(planned_goal, goal) < 0.05 || now - time < REPLAN_SECONDS
        });
        if !fresh || self.path.is_empty() {
            let world = CollisionWorld::new(&without_portals(map, radius, from, goal));
            self.path = find_path(&world, radius, from, goal);
            self.planned = Some((goal, now));
        }
        while self.path.len() > 1 && ground_distance(from, self.path[0]) < 0.2 {
            self.path.remove(0);
        }
        let next = self.path.first().copied().unwrap_or(goal);
        let to = Vec2::new(next.x - from.x, next.z - from.z);
        // One step at full speed is 0.3 m; slow down not to overshoot.
        let speed = (to.length() / 0.3).min(1.0);
        let dir = to.normalize_or_zero() * speed;
        Some([dir.x, dir.y])
    }
}

/// The map with its portals closed: who passes through one on the way is
/// suddenly somewhere else. Open are those at the start and at the goal.
fn without_portals(map: &MapDef, radius: f32, from: Vec3, goal: Vec3) -> MapDef {
    let mut closed = map.clone();
    for portal in &map.portal {
        let center = Vec3::new(portal.center[0], 0.0, portal.center[1]);
        let reach = portal.radius + radius + 2.0 * MARGIN;
        if [from, goal]
            .iter()
            .all(|p| ground_distance(*p, center) > reach)
        {
            closed.obstacle.push(Obstacle::Cylinder {
                center: portal.center,
                radius: portal.radius,
                height: 1.0,
            });
        }
    }
    closed
}

/// Points to walk to one after the other, ending at the goal. Only the goal
/// if there is no way.
fn find_path(world: &CollisionWorld, radius: f32, from: Vec3, goal: Vec3) -> Vec<Vec3> {
    let radius = radius + MARGIN;
    if is_clear(world, radius, from, goal) {
        return vec![goal];
    }
    let found = (GRIDS.iter()).find_map(|grid| find_on(*grid, world, radius, from, goal));
    found.unwrap_or_else(|| vec![goal])
}

fn find_on(
    grid: f32,
    world: &CollisionWorld,
    radius: f32,
    from: Vec3,
    goal: Vec3,
) -> Option<Vec<Vec3>> {
    type Cell = (i32, i32);
    let cell = |p: Vec3| ((p.x / grid).round() as i32, (p.z / grid).round() as i32);
    let center = |c: Cell| Vec3::new(c.0 as f32 * grid, 0.0, c.1 as f32 * grid);
    let (start, end) = (cell(from), cell(goal));
    let estimate = |c: Cell| (ground_distance(center(c), center(end)) / grid * 1000.0) as u32;

    let mut open = BinaryHeap::from([Reverse((estimate(start), start))]);
    let mut best: HashMap<Cell, (u32, Cell)> = HashMap::from([(start, (0, start))]);
    let mut found = false;
    while let Some(Reverse((_, at))) = open.pop() {
        if at == end {
            found = true;
            break;
        }
        if best.len() > MAX_CELLS {
            break;
        }
        let cost = best[&at].0;
        for dx in -1..=1 {
            for dz in -1..=1 {
                let next = (at.0 + dx, at.1 + dz);
                if next == at {
                    continue;
                }
                let here = if at == start { from } else { center(at) };
                let there = if next == end { goal } else { center(next) };
                if !is_clear(world, radius, here, there) {
                    continue;
                }
                let new_cost = cost + if dx != 0 && dz != 0 { 1414 } else { 1000 };
                if best.get(&next).is_none_or(|(old, _)| new_cost < *old) {
                    best.insert(next, (new_cost, at));
                    open.push(Reverse((new_cost + estimate(next), next)));
                }
            }
        }
    }
    if !found {
        return None;
    }
    let mut cells = vec![goal];
    let mut at = best[&end].1;
    while at != start {
        cells.push(center(at));
        at = best[&at].1;
    }
    cells.reverse();

    // Skip points that can be passed in a straight line.
    let mut path = Vec::new();
    let mut here = from;
    let mut i = 0;
    while i < cells.len() {
        let straight = (i..cells.len()).rev();
        let last = straight
            .into_iter()
            .find(|j| is_clear(world, radius, here, cells[*j]))
            .unwrap_or(i);
        here = cells[last];
        path.push(here);
        i = last + 1;
    }
    Some(path)
}

fn is_clear(world: &CollisionWorld, radius: f32, from: Vec3, to: Vec3) -> bool {
    let steps = (ground_distance(from, to) / 0.25).ceil().max(1.0) as u32;
    // Not the start: we are there, even if it is a little too close.
    (1..=steps).all(|i| {
        let p = from.lerp(to, i as f32 / steps as f32);
        world.is_free(to_wire(p), radius)
    })
}

/// The nearest place where a character fits.
pub fn reachable(world: &CollisionWorld, radius: f32, goal: Vec3) -> Vec3 {
    world
        .nearest_free(to_wire(goal), radius + MARGIN)
        .map_or(goal, to_glam)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::testing;
    use protocol::TICK_DT;

    /// Walks like the runner does and returns the steps needed.
    fn walk(from: Vec3, goal: Vec3) -> usize {
        let data = testing::data();
        let map = &data.maps["meadow"];
        let world = CollisionWorld::new(map);
        let portal = &map.portal[0];
        let center = Vec3::new(portal.center[0], 0.0, portal.center[1]);
        let away = ground_distance(goal, center) > portal.radius + 1.0;
        let player = &data.game.player;
        let mut navigator = Navigator::default();
        let mut at = from;
        for n in 0..1000 {
            let now = n as f64 * f64::from(TICK_DT);
            match navigator.direction(map, player.radius, at, goal, 0.15, now) {
                None => return n,
                Some(dir) => {
                    let p = to_wire(at);
                    at = to_glam(world.step(p, dir, player.move_speed, player.radius, TICK_DT));
                    let through = ground_distance(at, center) < portal.radius;
                    assert!(!(away && through), "went through the portal");
                }
            }
        }
        panic!("stuck at {at}");
    }

    #[test]
    fn straight_and_around_the_house() {
        let straight = walk(Vec3::ZERO, Vec3::new(0.0, 0.0, 12.0));
        assert!(straight <= 42, "{straight}");
        // The box at (8, -6) is exactly between these.
        let around = walk(Vec3::new(3.0, 0.0, -6.0), Vec3::new(13.0, 0.0, -6.0));
        assert!((34..70).contains(&around), "{around}");
    }

    #[test]
    fn past_the_portal_not_through_it() {
        // It is at (0, 14).
        let steps = walk(Vec3::new(0.0, 0.0, 8.0), Vec3::new(0.0, 0.0, 22.0));
        assert!((47..70).contains(&steps), "{steps}");
    }

    #[test]
    fn through_the_whole_town() {
        let data = testing::data();
        let map = &data.maps["town"];
        let world = CollisionWorld::new(map);
        let at = |[x, z]: [f32; 2]| reachable(&world, 0.4, Vec3::new(x, 0.0, z));
        let places = [
            [2.0, -7.5],
            [30.0, 48.0],
            [-13.4, -33.0],
            [6.0, -106.0],
            [30.5, -58.0],
            [8.0, 66.0],
            [-39.0, -19.4],
            [45.5, -13.4],
        ];
        for from in places {
            for to in places.into_iter().filter(|to| *to != from) {
                let path = find_path(&world, 0.4, at(from), at(to));
                let mut here = at(from);
                for next in path {
                    assert!(is_clear(&world, 0.4, here, next), "from {from:?} to {to:?}");
                    here = next;
                }
                assert_eq!(here, at(to));
            }
        }
    }

    #[test]
    fn a_goal_inside_an_obstacle_is_moved_out() {
        let data = testing::data();
        let world = CollisionWorld::new(&data.maps["meadow"]);
        let goal = reachable(&world, 0.4, Vec3::new(8.0, 0.0, -6.0));
        assert!(world.is_free(to_wire(goal), 0.4));
    }
}
