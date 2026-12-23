//! Where the square, the paths and the houses of a map are. Everything is
//! derived from the map file, so it is the same on every client.

use std::sync::Arc;

use engine::Vec2;
use gamedata::{MapDef, Obstacle};

use super::coast::Coast;
use super::land::Land;
use super::plan::{Object, Role};
use super::props::Prop;
use super::town::Design;
use super::Scatter;

/// How much less the edges of a designed town wander: kerbs and walls lie along them.
const DESIGNED: f32 = 0.2;
/// The square of a town around the place where characters appear.
const SQUARE: f32 = 11.0;
/// Half the width of a main path and of the one to a house door.
const PATH: f32 = 1.9;
const TRACK: f32 = 0.85;
/// And of the one to the sea.
const WAY: f32 = 1.45;
/// How far the edges of paths and square wander.
const WANDER: f32 = 1.35;

/// A house model stretched to the size of an obstacle.
#[derive(Debug, Clone, PartialEq)]
pub struct House {
    pub model: Prop,
    pub center: Vec2,
    pub half: Vec2,
    pub height: f32,
    /// 0 to 3 quarter turns; at 0 the front faces +Z.
    pub turns: u8,
}

impl House {
    /// Direction the front faces.
    pub fn front(&self) -> Vec2 {
        self.turned(Vec2::Y)
    }

    /// From the model's axes (x, z) to the world's.
    pub fn turned(&self, v: Vec2) -> Vec2 {
        match self.turns {
            0 => v,
            1 => Vec2::new(v.y, -v.x),
            2 => -v,
            _ => Vec2::new(-v.y, v.x),
        }
    }

    /// Half width of the front and half depth behind it.
    pub fn half_as_built(&self) -> Vec2 {
        if self.turns.is_multiple_of(2) {
            self.half
        } else {
            Vec2::new(self.half.y, self.half.x)
        }
    }

    /// Where the door is on the front, in the model's axes.
    pub fn door_offset(&self) -> f32 {
        match self.model {
            Prop::HouseStone => -1.75 * self.half_as_built().x / HOUSE_HALF.x,
            _ => 0.0,
        }
    }

    pub fn door(&self) -> Vec2 {
        let local = Vec2::new(self.door_offset(), self.half_as_built().y);
        self.center + self.turned(local)
    }
}

/// Half width and depth of the walls of every house model.
pub const HOUSE_HALF: Vec2 = Vec2::new(5.0, 4.0);

struct Path {
    from: Vec2,
    to: Vec2,
    half_width: f32,
}

impl Path {
    /// Metres from its edge, positive on it.
    fn depth(&self, at: Vec2) -> f32 {
        self.half_width - nearest_on(self.from, self.to, at).distance(at)
    }
}

pub struct Layout {
    seed: u32,
    pub land: Land,
    square: Option<Vec2>,
    paths: Vec<Path>,
    /// The path to the opening in the wall. Placing things pays no attention to
    /// it, or all of them would move; what is
    /// in its way is left out instead.
    way: Option<Path>,
    /// Where the land ends, if it does.
    pub coast: Option<&'static Coast>,
    pub houses: Vec<House>,
    /// Of a town that was drawn by hand. Then paths, square and houses above are empty:
    /// all of them come from it.
    pub design: Option<Arc<Design>>,
    /// Places that must stay clear of anything solid, with their radius.
    clear: Vec<(Vec2, f32)>,
}

impl Layout {
    /// Of a map without a design.
    pub fn new(map: &MapDef) -> Self {
        Self::of(map, None)
    }

    pub fn of(map: &MapDef, design: Option<Arc<Design>>) -> Self {
        let seed = seed(&map.key);
        let derived = design.is_none();
        let spawn = Vec2::from(map.spawn);
        let houses = if map.safe && derived {
            houses(map, spawn, seed)
        } else {
            Vec::new()
        };
        let mut paths = Vec::new();
        for portal in map.portal.iter().filter(|_| derived) {
            let from = Vec2::from(portal.center);
            // In the wild the path goes on to the other end of the map.
            let to = if map.safe {
                spawn
            } else {
                to_the_border(map, spawn, spawn - from)
            };
            paths.push(Path {
                from,
                to,
                half_width: PATH,
            });
        }
        for house in &houses {
            let from = house.door();
            let square = spawn + (from - spawn).normalize_or_zero() * (SQUARE - 1.0);
            let joins = paths.iter().filter(|p| p.half_width == PATH);
            let joins = joins.map(|p| nearest_on(p.from, p.to, from));
            let to = joins.chain([square]).min_by(|a, b| {
                let (a, b) = (a.distance(from), b.distance(from));
                a.total_cmp(&b)
            });
            let step = from + house.front() * 1.6;
            for (from, to) in [(from, step), (step, to.unwrap_or(square))] {
                paths.push(Path {
                    from,
                    to,
                    half_width: TRACK,
                });
            }
        }
        let coast = Coast::of(&map.key);
        let way = coast.filter(|_| derived).map(|coast| {
            let gate = coast.gate();
            Path {
                from: gate + Vec2::Y * 2.0,
                to: spawn + (gate - spawn).normalize_or_zero() * (SQUARE - 1.0),
                half_width: WAY,
            }
        });
        let mut clear = vec![(spawn, map.spawn_radius + 1.0)];
        clear.extend(map.npc.iter().map(|n| (Vec2::from(n.position), 1.6)));
        let portals = map.portal.iter();
        clear.extend(portals.map(|p| (Vec2::from(p.center), p.radius + 1.0)));
        Self {
            seed,
            land: design.clone().map_or_else(|| Land::of(map), Land::designed),
            square: (map.safe && derived).then_some(spawn),
            paths,
            way,
            coast,
            houses,
            design,
            clear,
        }
    }

    /// Repeatable random numbers for one kind of thing on this map.
    pub fn random(&self, salt: u32) -> Scatter {
        Scatter((self.seed ^ salt.wrapping_mul(0x9e37_79b9)).max(1))
    }

    /// Metres from the edge of the paved square, positive inside, and from the
    /// edge of the nearest path, positive on it.
    pub fn depths(&self, at: Vec2) -> (f32, f32) {
        if let Some(design) = &self.design {
            return design.depths(at + (self.wander(at) - at) * DESIGNED);
        }
        let at = self.wander(at);
        let square = self
            .square
            .map_or(f32::NEG_INFINITY, |middle| SQUARE - middle.distance(at));
        let paths = self.paths.iter().chain(&self.way);
        let depths = paths.map(|p| p.depth(at));
        (square, depths.fold(f32::NEG_INFINITY, f32::max))
    }

    /// Whether something planned is really there: not in the sea, nor in the
    /// opening of the wall and on the path to it.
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
        if object.at.y > coast.edge - room {
            return false;
        }
        let way = self.way.as_ref();
        let way = way.map_or(f32::NEG_INFINITY, |p| p.depth(self.wander(object.at)));
        match object.role {
            Role::Plant => way < -0.15,
            Role::Dressing => way < -0.35,
            _ => true,
        }
    }

    /// Metres to the next thing that a design has put there; `None` without one.
    pub fn free(&self, at: Vec2) -> Option<f32> {
        self.design.as_ref().map(|design| design.free(at))
    }

    /// Metres outside of where people live or walk, below 0 inside.
    pub fn outside(&self, map: &MapDef, at: Vec2) -> f32 {
        let (min, max) = (Vec2::from(map.min), Vec2::from(map.max));
        let of_map = (min - at).max(at - max).max_element();
        self.design.as_ref().map_or(of_map, |d| d.outside(at))
    }

    /// The larger of [`Self::depths`], without the path to the sea.
    pub fn on_way(&self, at: Vec2) -> f32 {
        if self.design.is_some() {
            let (square, path) = self.depths(at);
            return square.max(path);
        }
        let square = self.square;
        let at = self.wander(at);
        let square = square.map_or(f32::NEG_INFINITY, |middle| SQUARE - middle.distance(at));
        let depths = self.paths.iter().map(|p| p.depth(at));
        depths.fold(square, f32::max)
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

    /// Whether something solid with this radius is in nobody's way: not on the
    /// square or a path, nor near spawn, portals and NPCs.
    pub fn is_out_of_the_way(&self, at: Vec2, radius: f32) -> bool {
        self.on_way(at) < -radius && self.clear.iter().all(|(p, r)| p.distance(at) > r + radius)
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

/// Each house obstacle with a model and a direction. Neighbours in the map
/// file get different models, and all three are used before one comes again.
fn houses(map: &MapDef, spawn: Vec2, seed: u32) -> Vec<House> {
    const MODELS: [Prop; 3] = [Prop::HouseStone, Prop::House, Prop::HouseThatched];
    let boxes = map.obstacle.iter().filter_map(|o| match o {
        Obstacle::Box {
            center,
            half_extents,
            height,
            ..
        } => Some((Vec2::from(*center), Vec2::from(*half_extents), *height)),
        Obstacle::Cylinder { .. } => None,
    });
    let house = |(i, (center, half, height)): (usize, (Vec2, Vec2, f32))| {
        let mut house = House {
            model: MODELS[(seed as usize % 3 + i) % 3],
            center,
            half,
            height,
            turns: 0,
        };
        let towards = (spawn - center).normalize_or(Vec2::Y);
        // Facing the square is good, being squeezed out of shape is bad.
        let quality = |turns: u8| {
            let house = House {
                turns,
                ..house.clone()
            };
            let scale = house.half_as_built() / HOUSE_HALF;
            let squeezed = (scale.x / scale.y).ln().abs();
            house.front().dot(towards) - 3.0 * squeezed
        };
        let best = (0..4u8).max_by(|a, b| quality(*a).total_cmp(&quality(*b)));
        house.turns = best.unwrap_or(0);
        house
    };
    boxes.enumerate().map(house).collect()
}

/// The same number for the same map on every machine (FNV-1a).
fn seed(key: &str) -> u32 {
    key.bytes().fold(0x811c_9dc5, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    })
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
    use crate::game::testing;

    #[test]
    fn all_house_models_are_used_and_face_the_square() {
        let data = testing::lands();
        let map = &data.maps["town"];
        let layout = testing::layout(map);
        assert_eq!(layout.houses, testing::layout(map).houses);
        for model in [Prop::House, Prop::HouseStone, Prop::HouseThatched] {
            assert!(layout.houses.iter().any(|h| h.model == model), "{model:?}");
        }
        for house in &layout.houses {
            let to_square = Vec2::from(map.spawn) - house.center;
            assert!(house.front().dot(to_square) > 0.0, "{house:?}");
            assert!(layout.on_way(house.door() + house.front()) > -0.9);
        }
    }

    #[test]
    fn a_turned_house_keeps_its_footprint() {
        for turns in 0..4 {
            let house = House {
                model: Prop::House,
                center: Vec2::ZERO,
                half: Vec2::new(6.0, 4.0),
                height: 5.0,
                turns,
            };
            let corner = house.turned(house.half_as_built()).abs();
            assert!((corner - house.half).length() < 1e-5, "{turns}: {corner}");
        }
    }

    #[test]
    fn paths_lead_to_the_portals_and_nothing_solid_stands_there() {
        let data = testing::lands();
        for map in data.maps.values() {
            let layout = testing::layout(map);
            let spawn = Vec2::from(map.spawn);
            for portal in &map.portal {
                let portal = Vec2::from(portal.center);
                for i in 0..=20 {
                    let at = spawn.lerp(portal, i as f32 / 20.0);
                    assert!(layout.on_way(at) > 0.0, "{at}");
                    assert!(!layout.is_out_of_the_way(at, 0.3));
                }
            }
            for npc in &map.npc {
                assert!(!layout.is_out_of_the_way(npc.position.into(), 0.3));
            }
        }
    }
}
