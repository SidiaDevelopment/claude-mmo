//! How high the ground of a map is, for everything that is drawn on it. The
//! heights are the same that the collision uses, so that feet, trees and grass
//! stand on what is seen. On a map without a height file everything is at 0.

use std::sync::Arc;

use engine::{Mat4, Vec2, Vec3, Vertex};
use gamedata::{MapDef, Terrain};

use super::town::Design;

/// Half the distance over which the slope is measured. The height file has a
/// value every half metre, and between two of them its slope jumps: light
/// falling on that would show the squares.
const SMOOTH: f32 = 0.5;
/// Slopes, as height per metre, between which grass gives way to earth. Up to
/// 0.84 (40 degrees) one can walk.
const BARE: (f32, f32) = (0.66, 0.90);
/// In a designed town people keep the banks between the terraces green; only what is
/// as steep as a wall is not.
const BARE_DESIGNED: (f32, f32) = (1.5, 2.1);

#[derive(Clone, Default)]
pub struct Land(Source);

#[derive(Clone, Default)]
enum Source {
    #[default]
    Flat,
    /// Where one walks.
    Map(Arc<Terrain>),
    /// What is drawn of a designed town. Only below bridges and piers it is lower than
    /// where one walks.
    Design(Arc<Design>),
}

impl Land {
    pub fn of(map: &MapDef) -> Self {
        Self(map.terrain.clone().map_or(Source::Flat, Source::Map))
    }

    pub fn designed(design: Arc<Design>) -> Self {
        Self(Source::Design(design))
    }

    pub fn is_flat(&self) -> bool {
        matches!(self.0, Source::Flat)
    }

    /// `at` is [x, z], here as everywhere.
    pub fn height(&self, at: Vec2) -> f32 {
        match &self.0 {
            Source::Flat => 0.0,
            Source::Map(land) => land.heights().height_at(at.x, at.y),
            Source::Design(design) => design.height(at),
        }
    }

    /// The lowest and the highest ground of the map.
    pub fn extent(&self) -> (f32, f32) {
        let heights = match &self.0 {
            Source::Flat => return (0.0, 0.0),
            Source::Map(land) => land.heights(),
            // Not the bottom of the sea.
            Source::Design(design) => return design.extent(|at| design.outside(at) < 0.0),
        };
        let [columns, rows] = heights.size();
        let all = (0..rows).flat_map(|j| (0..columns).map(move |i| heights.sample(i, j)));
        all.fold((f32::INFINITY, f32::NEG_INFINITY), |(low, high), h| {
            (low.min(h), high.max(h))
        })
    }

    /// The point on the ground there.
    pub fn on(&self, at: Vec2) -> Vec3 {
        Vec3::new(at.x, self.height(at), at.y)
    }

    /// By how much the ground rises along x and along z in a metre, measured
    /// over `reach` metres to each side.
    pub fn gradient_over(&self, at: Vec2, reach: f32) -> Vec2 {
        if self.is_flat() {
            return Vec2::ZERO;
        }
        let along = |step: Vec2| (self.height(at + step) - self.height(at - step)) / (2.0 * reach);
        Vec2::new(along(Vec2::X * reach), along(Vec2::Y * reach))
    }

    pub fn gradient(&self, at: Vec2) -> Vec2 {
        self.gradient_over(at, SMOOTH)
    }

    /// The plane that fits something round lying there: its slope, and by how
    /// much the ground at its edge is higher than it, at most.
    pub fn plane(&self, at: Vec2, radius: f32) -> (Vec2, f32) {
        if self.is_flat() {
            return (Vec2::ZERO, 0.0);
        }
        let slope = self.gradient_over(at, radius.max(0.1));
        let middle = self.height(at);
        let above = around().map(|way| {
            let off = way * radius;
            self.height(at + off) - middle - slope.dot(off)
        });
        // Beside a cliff it rather gets covered than hangs in the air.
        (slope, above.fold(0.0, f32::max).min(0.4))
    }

    /// The lowest ground under something round: standing at that height, no
    /// side of it is in the air.
    pub fn lowest(&self, at: Vec2, radius: f32) -> f32 {
        if self.is_flat() {
            return 0.0;
        }
        let around = around().map(|way| self.height(at + way * radius));
        around.fold(self.height(at), f32::min)
    }

    /// 0 where grass grows, 1 where there is only earth.
    pub fn bare(&self, at: Vec2) -> f32 {
        let (from, to) = match self.0 {
            Source::Design(_) => BARE_DESIGNED,
            _ => BARE,
        };
        (self.gradient(at).length() - from) / (to - from)
    }

    /// Whether calm water is above the ground there.
    pub fn is_under_water(&self, at: Vec2) -> bool {
        let Source::Map(land) = &self.0 else {
            return false;
        };
        let level = land.water_level();
        level.is_some_and(|level| self.height(at) < level)
    }

    /// Moves a vertex of flat ground to where the ground really is.
    pub fn raise(&self, vertex: &mut Vertex) {
        if !self.is_flat() {
            let at = Vec2::new(vertex.position[0], vertex.position[2]);
            raise(vertex, self.height(at), self.gradient(at));
        }
    }
}

fn around() -> impl Iterator<Item = Vec2> {
    (0..12).map(|i| Vec2::from_angle(i as f32 * std::f32::consts::TAU / 12.0))
}

/// See [`Land::raise`].
pub fn raise(vertex: &mut Vertex, height: f32, gradient: Vec2) {
    vertex.position[1] += height;
    vertex.normal = normal(gradient).to_array();
    // The textures run along x.
    let along = Vec3::new(1.0, gradient.x, 0.0).normalize();
    vertex.tangent = along.extend(1.0).to_array();
}

pub fn normal(gradient: Vec2) -> Vec3 {
    Vec3::new(-gradient.x, 1.0, -gradient.y).normalize()
}

/// Shifts everything up or down with the ground below it: what was level is
/// parallel to the slope, and what was upright stays upright.
pub fn sheared(gradient: Vec2) -> Mat4 {
    let mut shear = Mat4::IDENTITY;
    shear.x_axis.y = gradient.x;
    shear.z_axis.y = gradient.y;
    shear
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::testing;

    #[test]
    fn without_heights_everything_is_at_0() {
        let land = Land::of(&testing::lands().maps["town"]);
        assert!(land.is_flat());
        let at = Vec2::new(3.0, -40.0);
        assert_eq!(land.on(at), Vec3::new(3.0, 0.0, -40.0));
        assert_eq!((land.lowest(at, 2.0), land.gradient(at)), (0.0, Vec2::ZERO));
        assert!(land.bare(at) < 0.0 && !land.is_under_water(at));
        let mut vertex = Vertex::default();
        land.raise(&mut vertex);
        assert_eq!(vertex, Vertex::default());
    }

    #[test]
    fn the_ground_is_where_the_collision_has_it() {
        let map = &testing::lands().maps["meadow"];
        let land = Land::of(map);
        let collision = collision::CollisionWorld::new(map);
        for (x, z) in [(36.0, -30.0), (-28.3, 31.7), (0.2, -20.0)] {
            let at = Vec2::new(x, z);
            assert_eq!(land.height(at), collision.height_at(x, z));
            assert!(land.lowest(at, 1.0) <= land.height(at));
            // Something sheared follows the ground closely.
            let step = Vec2::new(0.3, -0.2);
            let moved = sheared(land.gradient(at)).transform_vector3(Vec3::new(0.3, 0.0, -0.2));
            assert!((land.height(at + step) - land.height(at) - moved.y).abs() < 0.03);
        }
    }

    #[test]
    fn only_the_bank_is_bare() {
        let land = Land::of(&testing::lands().maps["meadow"]);
        assert!(land.bare(Vec2::new(-15.6, -44.0)) > 1.0);
        for i in 0..64 * 64 {
            let at = Vec2::new((i % 64) as f32, (i / 64) as f32) * 2.0 - 63.0;
            let near = at.distance(Vec2::new(-15.6, -44.0)) < 12.0;
            assert!(near || land.bare(at) <= 0.05, "{at}");
        }
    }
}
