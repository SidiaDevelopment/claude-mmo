//! Drawing the world: scenery, characters, name plates, and what the mouse
//! points at. Reads [`crate::game::World`], never changes it.

pub mod actors;
mod animation;
pub mod atmosphere;
pub mod backdrop;
mod beyond;
pub mod camera;
pub mod clock;
pub mod coast;
mod cobbles;
mod dressing;
mod fading;
mod forest;
pub mod fresh_water;
pub mod grass;
mod ground;
mod lamps;
pub mod land;
pub mod layout;
pub mod nameplates;
mod painted;
pub mod picking;
mod plan;
pub mod props;
mod rain_cover;
pub mod raycast;
pub mod scene_options;
pub mod scenery;
pub mod settled;
mod shore;
mod smoke;
mod sparks;
mod spell_light;
mod surface;
pub mod things;
pub mod townsfolk;
mod turf;
pub mod vfx;
pub mod weather;

use std::f32::consts::TAU;

/// Repeatable pseudo-random numbers for decoration (xorshift).
pub struct Scatter(u32);

impl Scatter {
    /// 0..1
    fn unit(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / (1u32 << 24) as f32
    }

    fn range(&mut self, from: f32, to: f32) -> f32 {
        from + (to - from) * self.unit()
    }

    fn angle(&mut self) -> f32 {
        self.unit() * TAU
    }
}
