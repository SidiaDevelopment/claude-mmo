//! What grows and lies around a map without being a thing of it: flowers and bushes, the
//! fence along its edge, rocks between the trees beyond. The server knows nothing about
//! it, and nobody can bump into it.

use std::f32::consts::PI;

use engine::glam::Vec3Swizzles;
use engine::{Mat4, Vec2, Vec3};
use gamedata::{MapDef, Obstacle};

use super::land::{self, Land};
use super::layout::Layout;
use super::props::Prop;
use super::raycast::unturned;
use super::Scatter;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    pub prop: Prop,
    pub at: Vec2,
    /// Above the ground, for what stands on something else.
    pub lift: f32,
    pub yaw: f32,
    pub scale: f32,
    /// Brightness.
    pub light: f32,
}

impl Placed {
    /// Plants and fences follow the slope of the ground. Everything else stands
    /// upright, so deep that no side of it hangs in the air.
    pub fn transform(&self, land: &Land) -> Mat4 {
        let (height, slope) = match self.prop {
            Prop::Fence
            | Prop::Bush
            | Prop::GrassTuft
            | Prop::GrassTall
            | Prop::FlowersRed
            | Prop::FlowersBlue => (land.height(self.at), land.gradient(self.at)),
            // The trunk, not the crown.
            Prop::Conifer | Prop::Broadleaf | Prop::Oak => {
                (land.lowest(self.at, 0.3 * self.scale), Vec2::ZERO)
            }
            prop => {
                let radius = reach(prop) * self.scale;
                (land.lowest(self.at, radius), Vec2::ZERO)
            }
        };
        Mat4::from_translation(Vec3::new(self.at.x, height + self.lift, self.at.y))
            * land::sheared(slope)
            * Mat4::from_rotation_y(self.yaw)
            * Mat4::from_scale(Vec3::splat(self.scale))
    }
}

/// An inner side of the edge of a map.
struct Side {
    middle: Vec2,
    along: Vec2,
    /// Into the map.
    inwards: Vec2,
    half: f32,
}

/// How far a rock or a bush reaches from its middle.
pub fn reach(prop: Prop) -> f32 {
    match prop {
        Prop::Rock => 0.85,
        Prop::RockFlat => 1.1,
        Prop::RockTall => 0.8,
        Prop::Bush => 0.85,
        _ => 0.5,
    }
}

fn any_rock(random: &mut Scatter) -> Prop {
    match (random.unit() * 3.0) as u32 {
        0 => Prop::Rock,
        1 => Prop::RockFlat,
        _ => Prop::RockTall,
    }
}

/// The inner sides of the edges of the map.
fn edges(map: &MapDef) -> [Side; 4] {
    let (min, max) = (Vec2::from(map.min), Vec2::from(map.max));
    let (middle, half) = ((min + max) * 0.5, (max - min) * 0.5);
    [
        (Vec2::Y, half.y, half.x),
        (Vec2::NEG_Y, half.y, half.x),
        (Vec2::X, half.x, half.y),
        (Vec2::NEG_X, half.x, half.y),
    ]
    .map(|(inwards, distance, half)| Side {
        middle: middle - inwards * distance,
        along: Vec2::new(inwards.y, -inwards.x),
        inwards,
        half,
    })
}

/// Fence posts and boards around a map, just outside of it.
pub fn fence(map: &MapDef, layout: &Layout) -> Vec<Placed> {
    /// Length of a section, and how far its pickets stand out behind it.
    const SECTION: f32 = 2.0;
    const BEHIND: f32 = 0.09;
    let mut random = layout.random(2);
    let mut fence = Vec::new();
    for edge in edges(map) {
        let count = (edge.half * 2.0 / SECTION).round().max(1.0) as u32;
        let step = edge.half * 2.0 / count as f32;
        for i in 0..count {
            let t = -edge.half + (i as f32 + 0.5) * step;
            fence.push(Placed {
                prop: Prop::Fence,
                at: edge.middle + edge.along * t - edge.inwards * BEHIND,
                lift: random.range(-0.05, 0.0),
                // Pickets look outwards, so nothing reaches into the map.
                yaw: edge.inwards.x.atan2(edge.inwards.y) + PI,
                scale: step / SECTION,
                light: random.range(0.88, 1.05),
            });
        }
    }
    fence
}

/// The plants of a map.
#[derive(Debug, Default, PartialEq)]
pub struct Plants {
    /// Flowers and bushes.
    pub green: Vec<Placed>,
    /// Single tufts, for a ground without grass of its own.
    pub tufts: Vec<Placed>,
}

/// Plants, everywhere but on stones, on paths and in walls. `beyond`: how far
/// outside the playable area they grow as well.
pub fn plants(map: &MapDef, layout: &Layout, beyond: f32) -> Plants {
    let (min, max) = (Vec2::from(map.min), Vec2::from(map.max));
    let size = max - min + 2.0 * beyond;
    scattered(map, layout, beyond, (min - beyond, size), layout.random(3))
}

/// The same for a square of a large map: its corner, and its side in metres. It is the same
/// whenever it is made, whatever is around it.
pub fn plants_on(map: &MapDef, layout: &Layout, beyond: f32, square: (Vec2, f32)) -> Plants {
    let (corner, side) = square;
    let random = layout.random_at(3, corner);
    scattered(map, layout, beyond, (corner, Vec2::splat(side)), random)
}

fn scattered(
    map: &MapDef,
    layout: &Layout,
    beyond: f32,
    (from, size): (Vec2, Vec2),
    mut random: Scatter,
) -> Plants {
    /// One try for each square of this many metres.
    const STEP: f32 = 1.45;
    let (min, max) = (Vec2::from(map.min), Vec2::from(map.max));
    let count = (size / STEP).ceil();
    let mut plants = Plants::default();
    for ix in 0..count.x as u32 {
        for iz in 0..count.y as u32 {
            let jitter = Vec2::new(random.unit(), random.unit());
            let at = from + (Vec2::new(ix as f32, iz as f32) + jitter) * STEP;
            // Always the same amount of numbers, so that a change at one place
            // does not move everything behind it.
            let [chance, what, size, light] = [0; 4].map(|_| random.unit());
            let yaw = random.angle();
            let outside = (min - at).max(at - max).max_element();
            let thick = layout.noise(at, 9.0, 31);
            let near_path = layout.on_way(at);
            if near_path > -0.15 || outside > beyond || !is_open(map, layout, at) {
                continue;
            }
            // In patches, a little more beside the paths.
            let density = 0.12 + 0.95 * thick * thick + 0.15 * (1.0 + near_path).max(0.0);
            let fading = 1.0 - 0.6 * (outside / beyond).clamp(0.0, 1.0);
            if chance > density * fading {
                continue;
            }
            let flowery = layout.noise(at, 12.0, 32);
            let red = layout.noise(at, 16.0, 33) > 0.5;
            let (prop, scale) = if what < (flowery - 0.45) * 1.1 {
                let flower = if red {
                    Prop::FlowersRed
                } else {
                    Prop::FlowersBlue
                };
                (flower, 0.65 + 0.35 * size)
            } else if outside > 0.8 && what > 0.90 {
                (Prop::Bush, 0.6 + 0.9 * size)
            } else if what > 0.975 {
                // Knee-high: one walks through it.
                (Prop::Bush, 0.34 + 0.12 * size)
            } else if what > 0.74 {
                (Prop::GrassTall, 0.55 + 0.35 * size)
            } else {
                (Prop::GrassTuft, 0.7 + 0.5 * size)
            };
            // Gardens in a town have their own flowers.
            if layout.settled.has_outline()
                && !matches!(prop, Prop::GrassTuft | Prop::GrassTall)
                && layout.outside(at) < 1.5
            {
                continue;
            }
            let list = match prop {
                Prop::GrassTuft | Prop::GrassTall => &mut plants.tufts,
                _ => &mut plants.green,
            };
            list.push(Placed {
                prop,
                at,
                lift: 0.0,
                yaw,
                scale,
                // Lighter than the model, or they are dark spots on the grass.
                light: 1.15 + 0.3 * light,
            });
        }
    }
    plants
}

/// Rocks outside the playable area, between the trees.
pub fn rocks_beyond(map: &MapDef, layout: &Layout, beyond: f32) -> Vec<Placed> {
    let mut random = layout.random(4);
    let (min, max) = (Vec2::from(map.min), Vec2::from(map.max));
    let mut rocks = Vec::new();
    for _ in 0..160 {
        let at = Vec2::new(
            random.range(min.x - beyond, max.x + beyond),
            random.range(min.y - beyond, max.y + beyond),
        );
        let prop = any_rock(&mut random);
        let (yaw, scale) = (random.angle(), random.range(0.6, 1.9));
        let light = random.range(0.85, 1.05);
        let outside = (min - at).max(at - max).max_element();
        // Clear of the wall itself.
        if outside > 1.0 + 1.3 * scale && layout.on_way(at) < -1.3 * scale {
            rocks.push(Placed {
                prop,
                at,
                lift: -0.08 * scale,
                yaw,
                scale,
                light,
            });
        }
    }
    rocks
}

/// Not in a thing, nor in the fence around the map.
fn is_open(map: &MapDef, layout: &Layout, at: Vec2) -> bool {
    const SPACE: f32 = 0.25;
    if is_in_a_thing(map, at) {
        return false;
    }
    if let Some(free) = layout.free(at) {
        return free > SPACE;
    }
    let outside = (Vec2::from(map.min) - at)
        .max(at - Vec2::from(map.max))
        .max_element();
    let in_fence = outside > -0.2 && outside < 1.1;
    let in_portal = |p: &gamedata::Portal| Vec2::from(p.center).distance(at) < p.radius;
    !in_fence
        && !map.portal.iter().any(in_portal)
        && map.obstacle.iter().all(|o| distance_to(o, at) > SPACE)
}

/// Also in one that only the people of the map go around.
fn is_in_a_thing(map: &MapDef, at: Vec2) -> bool {
    let mut all = map.obstacle.iter().chain(&map.scene.soft);
    all.any(|o| distance_to(o, at) <= 0.0)
}

/// Metres from a point to an obstacle, 0 or less inside.
pub fn distance_to(obstacle: &Obstacle, at: Vec2) -> f32 {
    match obstacle {
        Obstacle::Box {
            center,
            half_extents,
            rotation,
            ..
        } => {
            let away = at - Vec2::from(*center);
            let away = unturned(Vec3::new(away.x, 0.0, away.y), *rotation).xz();
            let d = away.abs() - Vec2::from(*half_extents);
            d.max(Vec2::ZERO).length() + d.max_element().min(0.0)
        }
        Obstacle::Cylinder { center, radius, .. } => at.distance(Vec2::from(*center)) - radius,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;

    #[test]
    fn the_same_on_every_client() {
        let data = testing::data();
        for map in &data.maps {
            let all = || {
                let layout = Layout::of(map);
                let mut all = fence(map, &layout);
                let plants = plants(map, &layout, 20.0);
                all.extend(plants.green.into_iter().chain(plants.tufts));
                all.extend(rocks_beyond(map, &layout, 40.0));
                all
            };
            assert_eq!(all(), all());
        }
    }

    #[test]
    fn only_small_plants_grow_where_players_walk() {
        let data = testing::data();
        for map in &data.maps {
            let layout = Layout::of(map);
            let plants = plants(map, &layout, 20.0);
            for p in plants.green.into_iter().chain(plants.tufts) {
                let (min, max) = (Vec2::from(map.min), Vec2::from(map.max));
                let inside = (p.at - min).min(max - p.at).min_element() > 0.0;
                assert!(!inside || p.prop != Prop::Bush || p.scale < 0.5, "{p:?}");
                assert!(!is_in_a_thing(map, p.at), "{p:?}");
            }
            for p in rocks_beyond(map, &layout, 40.0) {
                let (min, max) = (Vec2::from(map.min), Vec2::from(map.max));
                assert!((p.at - min).min(max - p.at).min_element() < 0.0, "{p:?}");
            }
        }
    }
}
