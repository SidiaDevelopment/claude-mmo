//! Where a character is, in the fixed steps of the simulation.

use collision::CollisionWorld;
use engine::Vec3;
use protocol::TICK_DT;

pub fn to_glam(v: protocol::Vec3) -> Vec3 {
    Vec3::new(v.x, v.y, v.z)
}

pub fn to_wire(v: Vec3) -> protocol::Vec3 {
    protocol::Vec3::new(v.x, v.y, v.z)
}

/// Facing of somebody who moves in the direction (x, z); `None` while standing.
pub fn heading(dir: [f32; 2]) -> Option<f32> {
    (dir[0].hypot(dir[1]) > 1e-3).then(|| dir[0].atan2(dir[1]))
}

/// A character that walks with the collision step of the server.
#[derive(Debug, Clone)]
pub struct Steps {
    speed: f32,
    radius: f32,
    position: Vec3,
    /// Before the newest step; drawing interpolates between the two.
    previous: Vec3,
    yaw: f32,
}

impl Steps {
    pub fn new(position: Vec3, yaw: f32, speed: f32, radius: f32) -> Self {
        Self {
            speed,
            radius,
            position,
            previous: position,
            yaw,
        }
    }

    /// After the newest step.
    pub fn position(&self) -> Vec3 {
        self.position
    }

    /// Before it.
    pub fn previous(&self) -> Vec3 {
        self.previous
    }

    /// Wanted facing.
    pub fn yaw(&self) -> f32 {
        self.yaw
    }

    pub fn radius(&self) -> f32 {
        self.radius
    }

    /// `alpha` of the way from the previous step to the newest one.
    pub fn between(&self, alpha: f32) -> Vec3 {
        self.previous.lerp(self.position, alpha)
    }

    /// One fixed step. `dir` is the wanted direction (x, z), length 0..=1.
    pub fn step(&mut self, world: &CollisionWorld, dir: [f32; 2], yaw: f32) {
        self.yaw = yaw;
        self.previous = self.position;
        self.position = self.after(world, self.position, dir);
    }

    /// Where one step leads from another place.
    pub fn after(&self, world: &CollisionWorld, position: Vec3, dir: [f32; 2]) -> Vec3 {
        let position = to_wire(position);
        to_glam(world.step(position, dir, self.speed, self.radius, TICK_DT))
    }

    /// It is somewhere else than was thought, and has been before the newest step too.
    /// Returns by how much.
    pub fn correct(&mut self, position: Vec3) -> Vec3 {
        let correction = position - self.position;
        self.position = position;
        self.previous += correction;
        correction
    }

    /// Puts it somewhere else.
    pub fn put(&mut self, position: Vec3) {
        self.position = position;
        self.previous = position;
    }
}
