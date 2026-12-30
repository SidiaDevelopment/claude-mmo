//! Draws a map: the ground, the things that stand on it and what they do, what grows,
//! streams and the sea, the sky, the light and the weather.
//!
//! The client puts people, monsters, name plates, effects and sounds on top; the editor
//! puts its handles there. Nothing in here knows of either: [`scene::Scenery`] is made of a
//! [`MapDef`](gamedata::MapDef) and drawn with [`grass::GrassOptions`].

mod adrift;
pub mod afar;
pub mod atmosphere;
mod beyond;
pub mod chart;
pub mod clock;
pub mod coast;
mod cobbles;
pub mod dressing;
mod forest;
pub mod fresh_water;
pub mod grass;
mod ground;
mod lamps;
pub mod land;
pub mod layout;
mod painted;
mod parallel;
mod plan;
pub mod props;
mod rain_cover;
pub mod raycast;
pub mod scene;
pub mod scene_options;
pub mod settled;
pub mod shore;
mod skies;
mod smoke;
mod surface;
#[cfg(test)]
mod testing;
pub mod things;
mod turf;
pub mod weather;

use std::f32::consts::TAU;

/// Metres along a side from which on a map is not built as a whole, but in pieces around
/// whoever looks at it: see [`scene::streamed`].
const LARGE: f32 = 400.0;

/// Whether only what is near somebody is built of a map.
pub fn is_large(map: &gamedata::MapDef) -> bool {
    let sides = [0, 1].map(|i| map.max[i] - map.min[i]);
    sides[0].max(sides[1]) > LARGE
}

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
