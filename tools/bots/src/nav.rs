//! Predicting this player's own movement, and steering around obstacles.

use std::collections::VecDeque;

use collision::{distance, CollisionWorld};
use gamedata::PlayerConfig;
use protocol::{MoveAck, MoveInput, Vec3, MAX_INPUTS_PER_DATAGRAM, TICK_DT};

/// Unacknowledged inputs kept; more than a second of round trip.
const MAX_UNACKED: usize = 200;

/// Client-side prediction as in docs/architecture.md, section 7: inputs apply
/// at once; each acknowledgement resets to the server's position and replays
/// the inputs after it.
#[derive(Debug)]
pub struct Motion {
    pub position: Vec3,
    next_seq: u32,
    /// Inputs not acknowledged yet, with the position predicted after each.
    unacked: VecDeque<(MoveInput, Vec3)>,
    recent: VecDeque<MoveInput>,
    speed: f32,
    radius: f32,
    /// Distance between predicted and acknowledged position, for each
    /// acknowledged step of walking. Standing still is easy to predict.
    pub errors: Vec<f32>,
}

impl Motion {
    pub fn new(position: Vec3, next_seq: u32, player: &PlayerConfig) -> Self {
        Self {
            position,
            next_seq,
            unacked: VecDeque::new(),
            recent: VecDeque::new(),
            speed: player.move_speed,
            radius: player.radius,
            errors: Vec::new(),
        }
    }

    /// Predicts one tick of walking and returns the inputs to send.
    pub fn step(&mut self, world: &CollisionWorld, dir: [f32; 2], yaw: f32) -> &[MoveInput] {
        let input = MoveInput {
            seq: self.next_seq,
            dir,
            yaw,
        };
        self.next_seq = self.next_seq.wrapping_add(1);
        self.position = world.step(self.position, dir, self.speed, self.radius, TICK_DT);
        if self.unacked.len() == MAX_UNACKED {
            self.unacked.pop_front();
        }
        self.unacked.push_back((input, self.position));
        if self.recent.len() == MAX_INPUTS_PER_DATAGRAM {
            self.recent.pop_front();
        }
        self.recent.push_back(input);
        self.recent.make_contiguous()
    }

    pub fn acknowledge(&mut self, world: &CollisionWorld, ack: MoveAck) {
        let mut predicted = None;
        while let Some((input, after)) = self.unacked.front() {
            let ahead = input.seq.wrapping_sub(ack.input_seq);
            if ahead != 0 && ahead <= u32::MAX / 2 {
                break;
            }
            if ahead == 0 {
                predicted = Some((*after, input.dir != [0.0, 0.0]));
            }
            self.unacked.pop_front();
        }
        let Some((predicted, walking)) = predicted else {
            return;
        };
        let error = distance(predicted, ack.position);
        if walking {
            self.errors.push(error);
        }
        if error > 0.0 {
            self.position = ack.position;
            for (input, after) in &mut self.unacked {
                self.position =
                    world.step(self.position, input.dir, self.speed, self.radius, TICK_DT);
                *after = self.position;
            }
        }
    }

    /// The server moved the player (respawn). Inputs under way were meant for
    /// the old place and say nothing about the prediction.
    pub fn teleport(&mut self, position: Vec3) {
        self.position = position;
        self.unacked.clear();
    }

    /// The same while the server holds the player: dead, or frozen in a
    /// portal. It may already have been moved although the news is still on
    /// its way, so the distance says nothing about the prediction.
    pub fn acknowledge_held(&mut self, world: &CollisionWorld, ack: MoveAck) {
        let judged = self.errors.len();
        self.acknowledge(world, ack);
        self.errors.truncate(judged);
    }

    /// How many steps of walking the server has not confirmed yet.
    pub fn steps_under_way(&self) -> usize {
        let walking = |(input, _): &&(MoveInput, Vec3)| input.dir != [0.0, 0.0];
        self.unacked.iter().filter(walking).count()
    }

    /// Sequence number of the last input made.
    pub fn last_seq(&self) -> u32 {
        self.next_seq.wrapping_sub(1)
    }

    /// Whether the server acknowledges an input that was never made. That is
    /// a late datagram from the map before this one: input numbers start
    /// again after a portal.
    pub fn is_stale(&self, ack: MoveAck) -> bool {
        let ahead = ack.input_seq.wrapping_sub(self.last_seq());
        ahead != 0 && ahead <= u32::MAX / 2
    }

    pub fn radius(&self) -> f32 {
        self.radius
    }

    pub fn step_length(&self) -> f32 {
        self.speed * TICK_DT
    }
}

/// Walks towards goals. Remembers on which side it is passing an obstacle, so
/// that it does not turn back and forth in front of it.
#[derive(Debug, Clone, Copy)]
pub struct Steering {
    side: f32,
}

impl Default for Steering {
    fn default() -> Self {
        Self { side: 1.0 }
    }
}

impl Steering {
    /// How far ahead obstacles are considered, metres.
    const LOOK_AHEAD: f32 = 3.0;

    /// The direction for the next tick; zero once within `near` of the goal.
    /// Walks around the circles in `avoid` (centre and radius) unless the
    /// goal or the player is in one.
    pub fn toward(
        &mut self,
        world: &CollisionWorld,
        motion: &Motion,
        avoid: &[(Vec3, f32)],
        goal: Vec3,
        near: f32,
    ) -> [f32; 2] {
        let from = motion.position;
        let left = distance(from, goal);
        if left <= near.max(0.02) {
            return [0.0, 0.0];
        }
        let straight = [(goal.x - from.x) / left, (goal.z - from.z) / left];
        let look = left.min(Self::LOOK_AHEAD);
        let free = |dir: [f32; 2]| {
            let to = Vec3::new(from.x + dir[0] * look, 0.0, from.z + dir[1] * look);
            let clear = avoid.iter().all(|(center, radius)| {
                distance(*center, goal) <= *radius
                    || distance(*center, from) <= *radius
                    || distance_to_path(*center, from, to) > *radius
            });
            clear && world.is_path_free(from, to, motion.radius())
        };
        let mut dir = straight;
        if !free(straight) {
            let turns =
                |side: f32| (1..=9).map(move |k| side * (k as f32) * std::f32::consts::PI / 12.0);
            let found = turns(self.side)
                .chain(turns(-self.side))
                .find(|angle| free(turned(straight, *angle)));
            if let Some(angle) = found {
                self.side = angle.signum();
                dir = turned(straight, angle);
            }
        }
        // Do not overshoot.
        let scale = (left / motion.step_length()).min(1.0);
        [dir[0] * scale, dir[1] * scale]
    }

    /// Tries the other way round, after getting stuck.
    pub fn turn_around(&mut self) {
        self.side = -self.side;
    }
}

fn distance_to_path(point: Vec3, from: Vec3, to: Vec3) -> f32 {
    let (dx, dz) = (to.x - from.x, to.z - from.z);
    let length_squared = dx * dx + dz * dz;
    if length_squared == 0.0 {
        return distance(point, from);
    }
    let along = ((point.x - from.x) * dx + (point.z - from.z) * dz) / length_squared;
    let along = along.clamp(0.0, 1.0);
    let nearest = Vec3::new(from.x + dx * along, 0.0, from.z + dz * along);
    distance(point, nearest)
}

fn turned([x, z]: [f32; 2], angle: f32) -> [f32; 2] {
    let (sin, cos) = angle.sin_cos();
    [x * cos - z * sin, x * sin + z * cos]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use gamedata::{GameData, Heightfield, Terrain};

    fn meadow() -> (CollisionWorld, PlayerConfig) {
        let data = GameData::load(concat!(env!("CARGO_MANIFEST_DIR"), "/../../data")).unwrap();
        (CollisionWorld::new(&data.maps["meadow"]), data.game.player)
    }

    #[test]
    fn right_predictions_have_no_error_and_wrong_ones_are_corrected() {
        let (world, player) = meadow();
        let mut motion = Motion::new(Vec3::default(), 1, &player);
        for _ in 0..5 {
            motion.step(&world, [0.0, 1.0], 0.0);
        }
        // The server agrees about input 2, then ignored input 3.
        motion.acknowledge(
            &world,
            MoveAck {
                input_seq: 2,
                position: Vec3::new(0.0, 0.0, 0.6),
            },
        );
        assert!(motion.errors[0] < 1e-4, "{:?}", motion.errors);
        motion.acknowledge(
            &world,
            MoveAck {
                input_seq: 3,
                position: Vec3::new(0.0, 0.0, 0.6),
            },
        );
        assert!((motion.errors[1] - 0.3).abs() < 1e-4, "{:?}", motion.errors);
        assert!(
            (motion.position.z - 1.2).abs() < 1e-4,
            "{:?}",
            motion.position
        );
        // Old acknowledgements change nothing.
        motion.acknowledge(
            &world,
            MoveAck {
                input_seq: 1,
                position: Vec3::default(),
            },
        );
        assert_eq!(motion.errors.len(), 2);
        assert_eq!(motion.last_seq(), 5);
    }

    #[test]
    fn walks_around_portals_but_into_the_wanted_one() {
        let (world, player) = meadow();
        let portal = (Vec3::new(0.0, 0.0, 14.0), 2.5);
        for (goal, enters) in [
            (Vec3::new(0.0, 0.0, 25.0), false),
            (Vec3::new(0.0, 0.0, 14.0), true),
        ] {
            let mut motion = Motion::new(Vec3::new(0.0, 0.0, 6.0), 1, &player);
            let mut steering = Steering::default();
            let mut entered = false;
            for _ in 0..150 {
                let dir = steering.toward(&world, &motion, &[portal], goal, 0.05);
                motion.step(&world, dir, 0.0);
                entered |= distance(motion.position, portal.0) <= 2.0;
            }
            assert!(distance(motion.position, goal) < 0.1, "{motion:?}");
            assert_eq!(entered, enters);
        }
    }

    #[test]
    fn late_acknowledgements_of_the_old_map_are_recognised() {
        let (world, player) = meadow();
        let mut motion = Motion::new(Vec3::default(), 1, &player);
        let ack = |input_seq| MoveAck {
            input_seq,
            position: Vec3::default(),
        };
        assert!(!motion.is_stale(ack(0)) && motion.is_stale(ack(500)));
        motion.step(&world, [0.0, 0.0], 0.0);
        assert!(!motion.is_stale(ack(1)) && motion.is_stale(ack(2)));
    }

    #[test]
    fn repeats_only_the_newest_inputs() {
        let (world, player) = meadow();
        let mut motion = Motion::new(Vec3::default(), 1, &player);
        for _ in 0..9 {
            motion.step(&world, [0.0, 0.0], 0.0);
        }
        let seqs: Vec<u32> = motion
            .step(&world, [0.0, 0.0], 0.0)
            .iter()
            .map(|i| i.seq)
            .collect();
        assert_eq!(seqs, [7, 8, 9, 10]);
    }

    #[test]
    fn walks_around_steep_ground() {
        let data = GameData::load(concat!(env!("CARGO_MANIFEST_DIR"), "/../../data")).unwrap();
        // The meadow, flat but for a ridge across the way from x = -3 to 3.
        let ridge = |x: f32, z: f32| x.abs() <= 3.0 && (z + 30.0).abs() <= 1.0;
        let heights = (0..129 * 129)
            .map(|n| ((n % 129) as f32 - 64.0, (n / 129) as f32 - 64.0))
            .map(|(x, z)| if ridge(x, z) { 3.0 } else { 0.0 })
            .collect();
        let field = Heightfield::new([-64.0; 2], [64.0; 2], [129; 2], heights).unwrap();
        let mut map = data.maps["meadow"].clone();
        map.terrain = Some(Arc::new(Terrain::new(field, None, &data.game.terrain)));
        let world = CollisionWorld::new(&map);
        let goal = Vec3::new(0.0, 0.0, -36.0);
        let mut motion = Motion::new(Vec3::new(0.0, 0.0, -24.0), 1, &data.game.player);
        let mut steering = Steering::default();
        for _ in 0..120 {
            let dir = steering.toward(&world, &motion, &[], goal, 0.05);
            motion.step(&world, dir, 0.0);
            assert_eq!(motion.position.y, 0.0, "climbed");
        }
        assert!(distance(motion.position, goal) < 0.1, "{motion:?}");
    }

    #[test]
    fn finds_the_way_around_every_obstacle() {
        let (world, player) = meadow();
        // Straight through the obstacles of the map, both ways.
        for (a, b) in [
            ([2.0, -6.0], [14.0, -6.0]),
            ([-12.0, 5.0], [-12.0, 15.0]),
            ([-6.0, -20.0], [-6.0, -8.0]),
        ] {
            for (from, to) in [(a, b), (b, a)] {
                let (from, to) = (
                    Vec3::new(from[0], 0.0, from[1]),
                    Vec3::new(to[0], 0.0, to[1]),
                );
                let mut motion = Motion::new(from, 1, &player);
                let mut steering = Steering::default();
                let mut ticks = 0;
                while distance(motion.position, to) > 0.1 {
                    let dir = steering.toward(&world, &motion, &[], to, 0.05);
                    motion.step(&world, dir, 0.0);
                    ticks += 1;
                    assert!(
                        ticks < 200,
                        "stuck at {:?} on the way from {from:?} to {to:?}",
                        motion.position
                    );
                }
            }
        }
    }
}
