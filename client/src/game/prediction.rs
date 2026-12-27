//! Prediction of the player's own movement.
//!
//! Every fixed step the wanted direction is applied at once with the same
//! collision step the server uses, and kept until the server acknowledges it.
//! Each acknowledgement resets to the server's position and replays what it
//! has not seen yet. If that changes the outcome, the difference is not shown
//! as a jump but fades out over a fraction of a second.

use std::collections::VecDeque;

use collision::CollisionWorld;
use engine::Vec3;
use protocol::{MoveAck, MoveInput, TICK_DT};

use super::{is_newer, to_glam, to_wire};

/// Unacknowledged steps after which the character stops: the server has been
/// silent for this many ticks (2.5 s) and everything predicted is a guess.
const MAX_PENDING: usize = 50;
/// Corrections longer than this (metres) are teleports and shown at once.
const SNAP_DISTANCE: f32 = 4.0;
/// How fast a correction fades: 1/e remains after 1 / this many seconds.
const SMOOTHING_RATE: f32 = 12.0;

pub struct Predictor {
    speed: f32,
    radius: f32,
    position: Vec3,
    /// Before the newest step; drawing interpolates between the two.
    previous: Vec3,
    /// What is still to be faded out: drawn minus predicted position.
    offset: Vec3,
    yaw: f32,
    next_seq: u32,
    pending: VecDeque<MoveInput>,
    last_ack_tick: Option<u32>,
    corrections: Corrections,
}

/// How often the server disagreed with the prediction, to judge a connection.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Corrections {
    pub acks: u32,
    /// Corrections of more than a centimetre.
    pub count: u32,
    /// Metres.
    pub largest: f32,
    /// The latest of more than a centimetre, in metres.
    pub last: f32,
}

impl Predictor {
    pub fn new(position: Vec3, yaw: f32, next_seq: u32, speed: f32, radius: f32) -> Self {
        Self {
            speed,
            radius,
            position,
            previous: position,
            offset: Vec3::ZERO,
            yaw,
            next_seq,
            pending: VecDeque::new(),
            last_ack_tick: None,
            corrections: Corrections::default(),
        }
    }

    /// Predicted position after the newest step.
    pub fn position(&self) -> Vec3 {
        self.position
    }

    pub fn corrections(&self) -> Corrections {
        self.corrections
    }

    /// Wanted facing, as sent to the server.
    pub fn yaw(&self) -> f32 {
        self.yaw
    }

    /// Where to draw the character, `alpha` of the way from the previous
    /// fixed step to the newest one.
    pub fn drawn_position(&self, alpha: f32) -> Vec3 {
        self.previous.lerp(self.position, alpha) + self.offset
    }

    /// One fixed step. `dir` is the wanted direction (x, z), length 0..=1.
    pub fn step(&mut self, world: &CollisionWorld, dir: [f32; 2], yaw: f32) {
        let stalled = self.pending.len() >= MAX_PENDING;
        if stalled {
            self.pending.pop_front();
        }
        let input = MoveInput {
            seq: self.next_seq,
            // Still sent while stalled: the server needs new inputs to answer.
            dir: if stalled { [0.0, 0.0] } else { dir },
            yaw,
        };
        self.next_seq = self.next_seq.wrapping_add(1);
        self.yaw = yaw;
        self.previous = self.position;
        self.position = self.apply(world, self.position, &input);
        self.pending.push_back(input);
    }

    /// The newest inputs, oldest first, for the next datagram.
    pub fn recent_inputs(&self) -> Vec<MoveInput> {
        let skip = self
            .pending
            .len()
            .saturating_sub(protocol::MAX_INPUTS_PER_DATAGRAM);
        self.pending.iter().skip(skip).copied().collect()
    }

    /// Applies the server's word on where we are. Stale and repeated
    /// acknowledgements are ignored.
    pub fn acknowledge(&mut self, world: &CollisionWorld, tick: u32, ack: &MoveAck) {
        if !ack.position.is_finite() || self.last_ack_tick.is_some_and(|last| !is_newer(tick, last))
        {
            return;
        }
        self.last_ack_tick = Some(tick);
        while self
            .pending
            .front()
            .is_some_and(|i| !is_newer(i.seq, ack.input_seq))
        {
            self.pending.pop_front();
        }
        if !is_newer(self.next_seq, ack.input_seq) {
            self.next_seq = ack.input_seq.wrapping_add(1);
        }

        let mut position = to_glam(ack.position);
        for input in &self.pending {
            position = self.apply(world, position, input);
        }
        let correction = position - self.position;
        self.position = position;
        self.previous += correction;
        self.offset -= correction;
        let size = correction.length();
        self.corrections.acks += 1;
        if size > 0.01 {
            self.corrections.count += 1;
            self.corrections.last = size;
        }
        self.corrections.largest = self.corrections.largest.max(size);
        if self.offset.length() > SNAP_DISTANCE {
            self.offset = Vec3::ZERO;
            self.previous = position;
        }
    }

    /// The server put the character somewhere else (respawn).
    pub fn teleport(&mut self, position: Vec3) {
        self.position = position;
        self.previous = position;
        self.offset = Vec3::ZERO;
        self.pending.clear();
    }

    /// Fades out corrections. Call once per drawn frame.
    pub fn smooth(&mut self, dt: f32) {
        self.offset *= (-SMOOTHING_RATE * dt).exp();
        if self.offset.length_squared() < 1e-8 {
            self.offset = Vec3::ZERO;
        }
    }

    fn apply(&self, world: &CollisionWorld, position: Vec3, input: &MoveInput) -> Vec3 {
        to_glam(world.step(
            to_wire(position),
            input.dir,
            self.speed,
            self.radius,
            TICK_DT,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gamedata::{MapDef, Obstacle};

    const SPEED: f32 = 6.0;
    const RADIUS: f32 = 0.4;
    const EAST: [f32; 2] = [1.0, 0.0];

    fn world() -> CollisionWorld {
        CollisionWorld::new(&MapDef {
            id: protocol::MapId(1),
            key: "m".into(),
            name: "M".into(),
            min: [-50.0; 2],
            max: [50.0; 2],
            spawn: [0.0; 2],
            spawn_radius: 1.0,
            obstacle: vec![Obstacle::Box {
                center: [5.0, 0.0],
                half_extents: [1.0, 2.0],
                height: 2.0,
                rotation: 0.0,
            }],
            spawner: vec![],
            safe: false,
            npc: vec![],
            area: vec![],
            object: vec![],
            portal: vec![],
            terrain: None,
            scene: Default::default(),
        })
    }

    /// A server that applies each input once, like the core.
    struct Server {
        position: Vec3,
        last_seq: u32,
        tick: u32,
    }

    impl Server {
        fn new() -> Self {
            Self {
                position: Vec3::ZERO,
                last_seq: 0,
                tick: 0,
            }
        }

        fn receive(&mut self, world: &CollisionWorld, inputs: &[MoveInput]) {
            for i in inputs {
                if i.seq > self.last_seq {
                    self.last_seq = i.seq;
                    let p = to_wire(self.position);
                    self.position = to_glam(world.step(p, i.dir, SPEED, RADIUS, TICK_DT));
                }
            }
        }

        fn ack(&mut self) -> (u32, MoveAck) {
            self.tick += 1;
            let ack = MoveAck {
                input_seq: self.last_seq,
                position: to_wire(self.position),
            };
            (self.tick, ack)
        }
    }

    fn predictor() -> Predictor {
        Predictor::new(Vec3::ZERO, 0.0, 1, SPEED, RADIUS)
    }

    #[test]
    fn moves_at_once_and_an_agreeing_ack_changes_nothing() {
        let (world, mut server, mut me) = (world(), Server::new(), predictor());
        for _ in 0..3 {
            me.step(&world, EAST, 1.0);
        }
        assert!((me.position().x - 0.9).abs() < 1e-3);
        server.receive(&world, &me.recent_inputs()[..1]);
        let (tick, ack) = server.ack();
        let before = me.drawn_position(0.5);
        me.acknowledge(&world, tick, &ack);
        assert_eq!(me.recent_inputs().len(), 2);
        assert!((me.position().x - 0.9).abs() < 1e-3);
        assert!((me.drawn_position(0.5) - before).length() < 1e-4);
    }

    #[test]
    fn delay_and_loss_converge_to_the_server_even_along_an_obstacle() {
        let (world, mut server, mut me) = (world(), Server::new(), predictor());
        let mut to_server: VecDeque<Vec<MoveInput>> = VecDeque::new();
        let mut to_client: VecDeque<(u32, MoveAck)> = VecDeque::new();
        for n in 0..200u32 {
            let dir = match n {
                0..=60 => [0.9, 0.3],
                61..=120 => [0.2, -0.9],
                121..=160 => [-0.7, 0.7],
                _ => [0.0, 0.0],
            };
            me.step(&world, dir, 0.0);
            to_server.push_back(me.recent_inputs());
            if to_server.len() > 2 {
                let packet = to_server.pop_front().unwrap();
                // Two losses in a row now and then: covered by the repeats.
                if n % 17 > 1 {
                    server.receive(&world, &packet);
                }
            }
            to_client.push_back(server.ack());
            if to_client.len() > 2 {
                let (tick, ack) = to_client.pop_front().unwrap();
                if n % 13 != 0 {
                    let before = me.position();
                    me.acknowledge(&world, tick, &ack);
                    assert!(
                        (me.position() - before).length() < 1e-3,
                        "no input was lost, so nothing is corrected"
                    );
                }
            }
        }
        assert!((me.position() - server.position).length() < 1e-3);
        assert!(server.position.length() > 1.0);
    }

    #[test]
    fn inputs_that_never_arrive_are_corrected_smoothly() {
        let (world, mut server, mut me) = (world(), Server::new(), predictor());
        for _ in 0..8 {
            me.step(&world, EAST, 0.0);
        }
        // Only the last four of eight arrived: the server is 1.2 m behind.
        server.receive(&world, &me.recent_inputs());
        let drawn = me.drawn_position(1.0);
        let (tick, ack) = server.ack();
        me.acknowledge(&world, tick, &ack);
        assert!(me.corrections().count > 0 && me.corrections().largest > 0.01);
        assert!(me.corrections().last > 0.01);
        assert!((me.position() - server.position).length() < 1e-5);
        assert!(
            (me.drawn_position(1.0) - drawn).length() < 1e-4,
            "no visible jump at the moment of the correction"
        );
        for _ in 0..60 {
            me.smooth(1.0 / 60.0);
        }
        assert!((me.drawn_position(1.0) - server.position).length() < 1e-2);
    }

    #[test]
    fn stale_and_repeated_acks_are_ignored() {
        let (world, mut me) = (world(), predictor());
        for _ in 0..4 {
            me.step(&world, EAST, 0.0);
        }
        let ack = |seq, x| MoveAck {
            input_seq: seq,
            position: protocol::Vec3::new(x, 0.0, 0.0),
        };
        me.acknowledge(&world, 10, &ack(4, 1.2));
        me.acknowledge(&world, 9, &ack(1, 0.3));
        me.acknowledge(&world, 10, &ack(4, -7.0));
        assert!((me.position().x - 1.2).abs() < 1e-4);
        me.acknowledge(&world, 11, &ack(4, f32::NAN));
        assert!(me.position().is_finite());
    }

    #[test]
    fn a_far_correction_is_a_teleport() {
        let (world, mut me) = (world(), predictor());
        me.step(&world, EAST, 0.0);
        let ack = MoveAck {
            input_seq: 1,
            position: protocol::Vec3::new(-20.0, 0.0, 9.0),
        };
        me.acknowledge(&world, 1, &ack);
        let there = Vec3::new(-20.0, 0.0, 9.0);
        assert!((me.drawn_position(0.0) - there).length() < 1e-3);
    }

    #[test]
    fn a_silent_server_stops_the_character_and_an_ack_frees_it() {
        let (world, mut server, mut me) = (world(), Server::new(), predictor());
        for _ in 0..500 {
            me.step(&world, [0.0, 1.0], 0.0);
        }
        let limit = MAX_PENDING as f32 * SPEED * TICK_DT;
        assert!(me.position().z <= limit + 0.01, "{}", me.position());
        assert!(me.pending.len() <= MAX_PENDING);
        server.receive(&world, &me.recent_inputs());
        let (tick, ack) = server.ack();
        me.acknowledge(&world, tick, &ack);
        let before = me.position().z;
        me.step(&world, [0.0, 1.0], 0.0);
        assert!(me.position().z > before + 0.2);
    }

    #[test]
    fn teleport_forgets_old_inputs() {
        let (world, mut me) = (world(), predictor());
        me.step(&world, EAST, 0.0);
        me.teleport(Vec3::new(3.0, 0.0, 3.0));
        assert!(me.recent_inputs().is_empty());
        me.step(&world, [0.0, 0.0], 0.0);
        assert_eq!(me.recent_inputs()[0].seq, 2, "numbering continues");
    }
}
