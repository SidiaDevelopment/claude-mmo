//! Movement and collision shared by the core, the game client and the bots.
//!
//! Everything is a circle moving on the ground plane (`x`, `z`) among boxes
//! and cylinders. Heights play no part in it: results have the height of the
//! ground there, which is `GROUND_Y` on a map without a height file. Ground
//! that is too steep or too deep under water is a wall. The core and the client
//! must call [`CollisionWorld::step`] with the same arguments to get the same
//! result, which is what makes client prediction work.
//!
//! ```
//! # let map: gamedata::MapDef = gamedata::MapDef {
//! #     id: gamedata::ids::MapId(1), key: "m".into(), name: "M".into(),
//! #     min: [-10.0; 2], max: [10.0; 2], spawn: [0.0; 2], spawn_radius: 1.0,
//! #     obstacle: vec![], spawner: vec![], safe: false, portal: vec![], npc: vec![],
//! #     area: vec![], object: vec![], terrain: None, scene: Default::default() };
//! use collision::CollisionWorld;
//! use protocol::{Vec3, TICK_DT};
//!
//! let world = CollisionWorld::new(&map);
//! let next = world.step(Vec3::new(0.0, 0.0, 0.0), [1.0, 0.0], 6.0, 0.4, TICK_DT);
//! assert!((next.x - 0.3).abs() < 1e-5);
//! ```

pub mod path;
mod terrain;
pub mod ways;
mod world;

pub use world::{CollisionWorld, Touch};

use protocol::Vec3;

/// Height of the ground on maps without a height file.
pub const GROUND_Y: f32 = 0.0;

/// Distance between two positions on the ground plane, ignoring height.
pub fn distance(a: Vec3, b: Vec3) -> f32 {
    distance_squared(a, b).sqrt()
}

/// Square of [`distance`]; cheaper for comparisons against `range * range`.
pub fn distance_squared(a: Vec3, b: Vec3) -> f32 {
    let (dx, dz) = (a.x - b.x, a.z - b.z);
    dx * dx + dz * dz
}
