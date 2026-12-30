//! Where cobbles, paths and grass are on a map: painted, or else worked out from its
//! portals. Everything follows from the files of the map, so it is the same on every client.

use std::sync::Arc;

use engine::Vec2;
use gamedata::MapDef;

use super::coast::Coast;
use super::land::Land;
use super::painted::PaintedLand;
use super::plan::{Object, Role};
use super::settled::Settled;
use super::Scatter;

/// How much less painted edges wander: kerbs and walls lie along them.
const PAINTED: f32 = 0.2;
/// Half the width of a path.
const PATH: f32 = 1.9;
/// How far the edges of paths wander.
const WANDER: f32 = 1.35;

struct Path {
    from: Vec2,
    to: Vec2,
}

impl Path {
    /// Metres from its edge, positive on it.
    fn depth(&self, at: Vec2) -> f32 {
        PATH - nearest_on(self.from, self.to, at).distance(at)
    }
}

pub struct Layout {
    seed: u32,
    pub land: Land,
    /// Only of a map that is not painted.
    paths: Vec<Path>,
    /// Where the land ends, if it does.
    pub coast: Option<Coast>,
    pub settled: Settled,
    pub painted: Option<Arc<PaintedLand>>,
}

impl Layout {
    pub fn of(map: &MapDef) -> Self {
        let painted = PaintedLand::of(map);
        let spawn = Vec2::from(map.spawn);
        // From each portal over the middle to the other end of the map.
        let portals = map.portal.iter().filter(|_| painted.is_none());
        let paths = portals.map(|portal| {
            let from = Vec2::from(portal.center);
            let to = to_the_border(map, spawn, spawn - from);
            Path { from, to }
        });
        Self {
            seed: map.scene.look.seed,
            land: painted.clone().map_or_else(|| Land::of(map), Land::painted),
            paths: paths.collect(),
            coast: Coast::of(map),
            settled: Settled::of(map),
            painted,
        }
    }

    /// Repeatable random numbers for one kind of thing on this map.
    pub fn random(&self, salt: u32) -> Scatter {
        Scatter((self.seed ^ salt.wrapping_mul(0x9e37_79b9)).max(1))
    }

    /// The same for a square of the map alone, by its corner.
    pub fn random_at(&self, salt: u32, corner: Vec2) -> Scatter {
        // Close numbers must not give similar plants.
        let place = (corner.x as i32 as u32)
            .wrapping_mul(0x9e37_79b1)
            .rotate_left(13)
            ^ (corner.y as i32 as u32).wrapping_mul(0x85eb_ca77);
        self.random(salt ^ place)
    }

    /// Metres inside the cobbles and inside bare earth, below 0 outside of them.
    pub fn depths(&self, at: Vec2) -> (f32, f32) {
        let moved = self.wander(at);
        if let Some(painted) = &self.painted {
            return painted.depths(at + (moved - at) * PAINTED);
        }
        let depths = self.paths.iter().map(|p| p.depth(moved));
        (f32::NEG_INFINITY, depths.fold(f32::NEG_INFINITY, f32::max))
    }

    /// Whether something planned is really there: not in the sea.
    pub fn keeps(&self, object: &Object) -> bool {
        // Nor does anything grow on bare earth or under water.
        let grows = matches!(object.role, Role::Plant | Role::Forest);
        if grows && (self.land.bare(object.at) > 0.0 || self.land.is_under_water(object.at)) {
            return false;
        }
        let Some(coast) = self.coast else {
            return true;
        };
        // How close the middle of it may come to the edge.
        let room = match object.role {
            Role::Forest => 1.5,
            Role::Beyond => 1.3 * object.scale,
            Role::Plant => 0.3,
            _ => 0.0,
        };
        object.at.y <= coast.edge - room
    }

    /// Metres to the next thing in which nothing grows, as it was painted.
    pub fn free(&self, at: Vec2) -> Option<f32> {
        self.painted.as_ref().map(|painted| painted.free(at))
    }

    /// Metres outside of where people live or walk, below 0 inside.
    pub fn outside(&self, at: Vec2) -> f32 {
        self.settled.outside(at)
    }

    /// The larger of [`Self::depths`].
    pub fn on_way(&self, at: Vec2) -> f32 {
        let (cobbles, earth) = self.depths(at);
        cobbles.max(earth)
    }

    /// A smooth pattern over the map, 0..1, with spots of about `size` metres.
    pub fn noise(&self, at: Vec2, size: f32, salt: u32) -> f32 {
        value_noise(at / size, self.seed ^ salt.wrapping_mul(0x85eb_ca6b))
    }

    /// Moves a point a little, differently everywhere: straight edges bend.
    fn wander(&self, at: Vec2) -> Vec2 {
        let shift = |salt| {
            let wide = self.noise(at, 6.0, salt) - 0.5;
            let fine = self.noise(at, 1.3, salt + 1) - 0.5;
            wide * 1.5 + fine * 0.5
        };
        at + Vec2::new(shift(11), shift(13)) * WANDER
    }
}

/// What lies on the ground of a map that is not painted: metres inside cobbles, inside bare
/// earth, and to the next thing, for whoever paints it like that.
pub fn cover(map: &MapDef) -> impl Fn([f32; 2]) -> [f32; 3] {
    let layout = Layout::of(map);
    move |at| {
        let at = Vec2::from(at);
        let (cobbles, path) = layout.depths(at);
        // Rock faces are earth by themselves here, but not on painted ground.
        let earth = path.max((layout.land.bare(at) - 0.5) * 2.0);
        [cobbles, earth, gamedata::map::painted::REACH].map(|v| v.max(-4.0))
    }
}

fn to_the_border(map: &MapDef, from: Vec2, direction: Vec2) -> Vec2 {
    let direction = direction.normalize_or(Vec2::NEG_Y);
    let (min, max) = (Vec2::from(map.min), Vec2::from(map.max));
    let along = |from: f32, d: f32, min: f32, max: f32| {
        if d.abs() < 1e-4 {
            f32::INFINITY
        } else {
            ((if d > 0.0 { max } else { min }) - from) / d
        }
    };
    let x = along(from.x, direction.x, min.x, max.x);
    let z = along(from.y, direction.y, min.y, max.y);
    // And on through the fence.
    from + direction * (x.min(z).max(0.0) + 45.0)
}

fn nearest_on(from: Vec2, to: Vec2, at: Vec2) -> Vec2 {
    let along = to - from;
    let part = (at - from).dot(along) / along.length_squared().max(1e-6);
    from + along * part.clamp(0.0, 1.0)
}

fn value_noise(at: Vec2, seed: u32) -> f32 {
    let corner = at.floor();
    let part = at - corner;
    let smooth = part * part * (Vec2::splat(3.0) - 2.0 * part);
    let value = |dx: i32, dz: i32| {
        let (x, z) = (corner.x as i32 + dx, corner.y as i32 + dz);
        let mut h =
            seed ^ (x as u32).wrapping_mul(0x27d4_eb2d) ^ (z as u32).wrapping_mul(0x1656_67b1);
        h = (h ^ (h >> 15)).wrapping_mul(0x85eb_ca6b);
        h = (h ^ (h >> 13)).wrapping_mul(0xc2b2_ae35);
        ((h ^ (h >> 16)) >> 8) as f32 / (1u32 << 24) as f32
    };
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    mix(
        mix(value(0, 0), value(1, 0), smooth.x),
        mix(value(0, 1), value(1, 1), smooth.x),
        smooth.y,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;

    #[test]
    fn a_path_leads_from_the_portal_through_the_meadow() {
        let data = testing::data();
        let map = &data.maps["meadow"];
        let layout = Layout::of(map);
        let from = Vec2::from(map.portal[0].center);
        for i in 0..=20 {
            let at = from.lerp(Vec2::new(0.0, -64.0), i as f32 / 20.0);
            assert!(layout.on_way(at) > 0.0, "{at}");
        }
        assert!(layout.on_way(Vec2::new(30.0, 30.0)) < -2.0);
        assert_eq!(layout.depths(from).0, f32::NEG_INFINITY, "no cobbles");
    }

    #[test]
    fn a_painted_map_has_its_streets_where_they_were_painted() {
        let layout = Layout::of(&testing::data().maps["town"]);
        assert!(layout.depths(Vec2::new(2.0, -7.5)).0 > 1.0);
        assert!(layout.on_way(Vec2::new(50.0, -100.0)) < 0.0);
    }

    #[test]
    fn maps_with_different_seeds_look_different() {
        let data = testing::data();
        let first = |key: &str| Layout::of(&data.maps[key]).random(1).unit();
        assert_ne!(first("town"), first("meadow"));
        assert_eq!(first("town"), first("town"));
    }
}
