//! Things that only make a place look lived in. The server knows nothing about
//! them and nobody can bump into them. So whatever looks solid stands directly
//! against something that does block (a house, a tree, a ruin, the wall around
//! the map), and out of the way of players; only plants grow anywhere.

use std::f32::consts::{FRAC_PI_2, PI};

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
                let radius = reach(prop).1 * self.scale;
                (land.lowest(self.at, radius), Vec2::ZERO)
            }
        };
        Mat4::from_translation(Vec3::new(self.at.x, height + self.lift, self.at.y))
            * land::sheared(slope)
            * Mat4::from_rotation_y(self.yaw)
            * Mat4::from_scale(Vec3::splat(self.scale))
    }
}

/// What a solid thing stands against: a straight piece of wall.
#[derive(Clone, Copy)]
struct Wall {
    middle: Vec2,
    /// Where the +X of a model points whose front looks away from the wall.
    along: Vec2,
    out: Vec2,
    half: f32,
}

impl Wall {
    fn new(middle: Vec2, out: Vec2, half: f32) -> Self {
        Self {
            middle,
            along: Vec2::new(out.y, -out.x),
            out,
            half,
        }
    }

    /// Yaw of a model whose front looks away from the wall.
    fn yaw(&self) -> f32 {
        self.out.x.atan2(self.out.y)
    }
}

/// How far a solid thing reaches from its middle: to the wall behind it, and
/// to the farthest side.
pub fn reach(prop: Prop) -> (f32, f32) {
    match prop {
        Prop::MarketStall => (0.86, 1.45),
        Prop::Barrel => (0.36, 0.36),
        Prop::Crate => (0.42, 0.5),
        Prop::HayBale => (0.60, 0.8),
        Prop::LampPost => (0.23, 0.25),
        Prop::Signpost => (0.24, 0.3),
        Prop::Rock => (0.72, 0.85),
        Prop::RockFlat => (0.80, 1.1),
        Prop::RockTall => (0.65, 0.8),
        Prop::Bush => (0.65, 0.85),
        _ => (0.5, 0.5),
    }
}

struct Decorator<'a> {
    layout: &'a Layout,
    random: Scatter,
    placed: Vec<Placed>,
}

impl Decorator<'_> {
    /// Puts something against a wall, `t` metres along it, turned by `turn`.
    /// Leaves it out if it would be in the way there or stand in another thing.
    fn against(&mut self, wall: &Wall, t: f32, prop: Prop, turn: f32, scale: f32) -> bool {
        let (back, side) = reach(prop);
        if t.abs() > wall.half {
            return false;
        }
        let at = wall.middle + wall.along * t + wall.out * (back * scale + 0.04);
        let crowded = |p: &Placed| {
            let apart = (reach(p.prop).1 * p.scale + side * scale) * 0.8;
            p.at.distance(at) < apart
        };
        let free =
            self.layout.is_out_of_the_way(at, side * scale) && !self.placed.iter().any(crowded);
        if free {
            let light = self.random.range(0.92, 1.05);
            self.placed.push(Placed {
                prop,
                at,
                lift: 0.0,
                yaw: wall.yaw() + turn,
                scale,
                light,
            });
        }
        free
    }

    /// Puts something on top of what was placed last.
    fn on_top(&mut self, prop: Prop, shift: Vec2, lift: f32, turn: f32, scale: f32) {
        if let Some(below) = self.placed.last().copied() {
            self.placed.push(Placed {
                prop,
                at: below.at + shift,
                lift,
                yaw: below.yaw + turn,
                scale,
                light: 1.0,
            });
        }
    }

    fn barrels(&mut self, wall: &Wall, t: f32) {
        let turns = [0, 1, 2].map(|_| self.random.angle());
        self.against(wall, t, Prop::Barrel, turns[0], 1.0);
        self.against(wall, t + 0.78, Prop::Barrel, turns[1], 0.94);
        let crate_turn = self.random.range(-0.25, 0.25);
        if self.against(wall, t - 0.95, Prop::Crate, crate_turn, 1.0) {
            self.on_top(Prop::Crate, Vec2::ZERO, 0.80, 0.5, 0.7);
        }
    }

    fn crates(&mut self, wall: &Wall, t: f32) {
        let turn = self.random.range(-0.2, 0.2);
        self.against(wall, t, Prop::Crate, turn, 1.1);
        self.against(wall, t + 1.0, Prop::Crate, -turn, 0.85);
        let round = self.random.angle();
        self.against(wall, t - 0.95, Prop::Barrel, round, 1.0);
    }

    /// Two bales side by side and one on top.
    fn hay(&mut self, wall: &Wall, t: f32) {
        // Rolled along the wall.
        let left = self.against(wall, t - 0.67, Prop::HayBale, FRAC_PI_2, 1.0);
        if self.against(wall, t + 0.67, Prop::HayBale, FRAC_PI_2, 1.0) && left {
            self.on_top(Prop::HayBale, wall.along * -0.67, 1.13, 0.0, 0.98);
        }
    }

    fn bush(&mut self, wall: &Wall, t: f32) {
        let (turn, scale) = (self.random.angle(), self.random.range(0.7, 1.05));
        self.against(wall, t, Prop::Bush, turn, scale);
    }

    fn rock(&mut self, wall: &Wall, t: f32, scale: f32) {
        let prop = any_rock(&mut self.random);
        let turn = self.random.angle();
        self.against(wall, t, prop, turn, scale);
    }
}

fn any_rock(random: &mut Scatter) -> Prop {
    match (random.unit() * 3.0) as u32 {
        0 => Prop::Rock,
        1 => Prop::RockFlat,
        _ => Prop::RockTall,
    }
}

/// Everything that looks solid.
pub fn solid(map: &MapDef, layout: &Layout) -> Vec<Placed> {
    let mut d = Decorator {
        layout,
        random: layout.random(1),
        placed: Vec::new(),
    };
    if map.safe {
        market(&mut d, map);
        around_houses(&mut d);
        along_the_town_wall(&mut d, map);
    }
    for obstacle in &map.obstacle {
        match obstacle {
            Obstacle::Box {
                center,
                half_extents,
                ..
            } if !map.safe => around_ruin(&mut d, (*center).into(), (*half_extents).into()),
            Obstacle::Cylinder {
                center,
                radius,
                height,
            } if *height >= 2.0 => {
                let from = d.random.angle();
                for (i, scale) in [0.75, 0.5].into_iter().enumerate() {
                    let out = Vec2::from_angle(from + i as f32 * 2.3);
                    let bark = Vec2::from(*center) + out * *radius;
                    d.rock(&Wall::new(bark, out, 0.1), 0.0, scale);
                }
            }
            _ => {}
        }
    }
    d.placed
}

/// Front, right side, left side and back of a house.
fn house_walls(house: &super::layout::House) -> [Wall; 4] {
    let half = house.half_as_built();
    [
        (Vec2::Y, half.y, half.x),
        (Vec2::X, half.x, half.y),
        (Vec2::NEG_X, half.x, half.y),
        (Vec2::NEG_Y, half.y, half.x),
    ]
    .map(|(out, distance, half)| {
        let out = house.turned(out);
        Wall::new(house.center + out * distance, out, half)
    })
}

/// One stall, beside a merchant if there is one, otherwise near the square.
fn market(d: &mut Decorator, map: &MapDef) {
    let wanted = map.npc.first().map_or(map.spawn, |n| n.position);
    let wanted = Vec2::from(wanted);
    let mut places = Vec::new();
    for house in &d.layout.houses {
        for wall in house_walls(house).into_iter().skip(1) {
            for i in -8..=8 {
                let t = i as f32 / 8.0 * (wall.half - 1.4);
                let at = wall.middle + wall.along * t + wall.out;
                places.push((at.distance(wanted), wall, t));
            }
        }
    }
    places.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (_, wall, t) in places {
        // Low enough to fit under the eaves.
        if d.against(&wall, t, Prop::MarketStall, 0.0, 0.88) {
            let side = if t > 0.0 { -1.0 } else { 1.0 };
            d.against(&wall, t + side * 1.75, Prop::Crate, 0.2, 0.95);
            d.against(&wall, t - side * 1.75, Prop::Barrel, 1.0, 1.0);
            return;
        }
    }
}

fn around_houses(d: &mut Decorator) {
    let layout = d.layout;
    for (i, house) in layout.houses.iter().enumerate() {
        let [front, right, left, back] = house_walls(house);
        // A lamp at one corner of the front, green at the other.
        let lamp_side = if house.door_offset() < 0.0 { 1.0 } else { -1.0 };
        let turn = if lamp_side > 0.0 { 0.0 } else { PI };
        d.against(
            &front,
            lamp_side * (front.half - 0.3),
            Prop::LampPost,
            turn,
            0.8,
        );
        d.bush(&front, -lamp_side * (front.half - 0.6));
        // Not the same behind every house.
        let sides = if i % 2 == 0 {
            [right, left, back]
        } else {
            [left, back, right]
        };
        let t = d.random.range(-0.4, 0.4);
        d.hay(&sides[0], sides[0].half * 0.35 + t);
        d.barrels(&sides[1], sides[1].half * 0.3 + t);
        d.crates(&sides[2], sides[2].half * -0.45 + t);
        for wall in &sides {
            for end in [-1.0, 1.0] {
                if d.random.unit() < 0.7 {
                    d.bush(wall, end * (wall.half - 0.6));
                }
            }
        }
    }
}

/// The inner sides of the edges of the map.
fn edges(map: &MapDef) -> [Wall; 4] {
    let (min, max) = (Vec2::from(map.min), Vec2::from(map.max));
    let (middle, half) = ((min + max) * 0.5, (max - min) * 0.5);
    [
        (Vec2::Y, half.y, half.x),
        (Vec2::NEG_Y, half.y, half.x),
        (Vec2::X, half.x, half.y),
        (Vec2::NEG_X, half.x, half.y),
    ]
    .map(|(out, distance, half)| Wall::new(middle - out * distance, out, half))
}

fn along_the_town_wall(d: &mut Decorator, map: &MapDef) {
    let edges = edges(map);
    // Whoever comes out of a portal or looks for one sees light and a sign.
    for portal in &map.portal {
        let portal = Vec2::from(portal.center);
        let nearest = edges.iter().min_by(|a, b| {
            let away = |w: &Wall| (portal - w.middle).dot(w.out);
            away(a).total_cmp(&away(b))
        });
        if let Some(wall) = nearest {
            let t = (portal - wall.middle).dot(wall.along);
            d.against(wall, t - 3.2, Prop::LampPost, 0.0, 1.0);
            d.against(wall, t + 3.2, Prop::LampPost, PI, 1.0);
            d.against(wall, t + 5.2, Prop::Signpost, 0.0, 1.0);
        }
    }
    for wall in &edges {
        let mut t = -wall.half + d.random.range(1.5, 4.0);
        while t < wall.half - 1.5 {
            match (d.random.unit() * 9.0) as u32 {
                0 => d.barrels(wall, t),
                1 => d.crates(wall, t),
                2 => d.hay(wall, t),
                3 => {
                    d.against(wall, t, Prop::LampPost, 0.0, 1.0);
                }
                4 | 5 => {
                    let scale = d.random.range(0.7, 1.1);
                    d.rock(wall, t, scale);
                }
                _ => {
                    d.bush(wall, t);
                    let step = d.random.range(1.1, 1.6);
                    d.bush(wall, t + step);
                }
            }
            t += d.random.range(4.0, 8.0);
        }
    }
}

/// Fallen stones, green, and what somebody has left behind.
fn around_ruin(d: &mut Decorator, center: Vec2, half: Vec2) {
    let walls = [
        (Vec2::Y, half.y, half.x),
        (Vec2::X, half.x, half.y),
        (Vec2::NEG_Y, half.y, half.x),
        (Vec2::NEG_X, half.x, half.y),
    ];
    for (i, (out, distance, half)) in walls.into_iter().enumerate() {
        let wall = Wall::new(center + out * distance, out, half);
        if half > 1.5 {
            if i % 2 == 0 {
                let t = d.random.range(-0.4, 0.4) * half;
                d.crates(&wall, t);
            }
            let t = d.random.range(-0.9, 0.9) * half;
            d.rock(&wall, t, 0.7);
        }
        for end in [-0.8, 0.85] {
            if d.random.unit() < 0.6 {
                d.bush(&wall, end * half);
            } else {
                d.rock(&wall, end * half, 0.5);
            }
        }
    }
}

/// Fence posts and boards around a map in the wild, just outside of it.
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
                at: edge.middle + edge.along * t - edge.out * BEHIND,
                lift: random.range(-0.05, 0.0),
                // Pickets look outwards, so nothing reaches into the map.
                yaw: edge.yaw() + PI,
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
    /// One try for each square of this many metres.
    const STEP: f32 = 1.45;
    let mut random = layout.random(3);
    let (min, max) = (Vec2::from(map.min), Vec2::from(map.max));
    let count = ((max - min + 2.0 * beyond) / STEP).ceil();
    let mut plants = Plants::default();
    for ix in 0..count.x as u32 {
        for iz in 0..count.y as u32 {
            let jitter = Vec2::new(random.unit(), random.unit());
            let at = min - beyond + (Vec2::new(ix as f32, iz as f32) + jitter) * STEP;
            // Always the same amount of numbers, so that a change at one place
            // does not move everything behind it.
            let [chance, what, size, light] = [0; 4].map(|_| random.unit());
            let yaw = random.angle();
            let outside = (min - at).max(at - max).max_element();
            let thick = layout.noise(at, 9.0, 31);
            let near_path = layout.on_way(at);
            let is_open = match layout.free(at) {
                Some(free) => free > 0.25,
                None => is_open(map, at),
            };
            if near_path > -0.15 || !is_open {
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
            // The gardens of a design have their own flowers.
            if layout.design.is_some()
                && !matches!(prop, Prop::GrassTuft | Prop::GrassTall)
                && layout.outside(map, at) < 1.5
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

/// Not in an obstacle nor in the wall around the map.
fn is_open(map: &MapDef, at: Vec2) -> bool {
    const SPACE: f32 = 0.25;
    let outside = (Vec2::from(map.min) - at)
        .max(at - Vec2::from(map.max))
        .max_element();
    let in_wall = outside > -0.2 && outside < 1.1;
    let in_portal = |p: &gamedata::Portal| Vec2::from(p.center).distance(at) < p.radius;
    !in_wall
        && !map.portal.iter().any(in_portal)
        && map.obstacle.iter().all(|o| distance_to(o, at) > SPACE)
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
    use crate::game::testing;

    /// Metres to the nearest thing that really blocks: obstacle or map edge.
    fn to_something_solid(map: &MapDef, at: Vec2) -> f32 {
        let (min, max) = (Vec2::from(map.min), Vec2::from(map.max));
        let edge = (at - min).min(max - at).min_element();
        let obstacles = map.obstacle.iter().map(|o| distance_to(o, at));
        obstacles.fold(edge, f32::min)
    }

    #[test]
    fn solid_things_stand_against_what_blocks_and_out_of_the_way() {
        let data = testing::lands();
        for map in data.maps.values() {
            let layout = testing::layout(map);
            let placed = solid(map, &layout);
            assert!(placed.len() > 10, "{}: {}", map.key, placed.len());
            for p in &placed {
                let (back, side) = reach(p.prop);
                let gap = to_something_solid(map, p.at) - back * p.scale;
                // What lies on top leans against what is below it.
                let allowed = if p.lift > 0.0 { 0.5 } else { 0.1 };
                assert!(gap < allowed, "{}: {p:?} stands {gap} m off", map.key);
                let side = if p.lift > 0.0 { 0.0 } else { side };
                let clear = layout.is_out_of_the_way(p.at, side * p.scale);
                assert!(clear, "{}: {p:?} is in the way", map.key);
            }
        }
    }

    #[test]
    fn a_town_has_a_market_beside_the_merchant() {
        let data = testing::lands();
        let map = &data.maps["town"];
        let placed = solid(map, &testing::layout(map));
        let stall = placed.iter().find(|p| p.prop == Prop::MarketStall);
        let merchant = Vec2::from(map.npc[0].position);
        assert!(stall.unwrap().at.distance(merchant) < 8.0, "{stall:?}");
        for prop in [Prop::LampPost, Prop::Signpost, Prop::HayBale, Prop::Barrel] {
            assert!(placed.iter().any(|p| p.prop == prop), "{prop:?}");
        }
    }

    #[test]
    fn the_same_on_every_client() {
        let data = testing::lands();
        for map in data.maps.values() {
            let all = || {
                let layout = testing::layout(map);
                let mut all = solid(map, &layout);
                all.extend(fence(map, &layout));
                let plants = plants(map, &layout, 20.0);
                all.extend(plants.green.into_iter().chain(plants.tufts));
                all.extend(rocks_beyond(map, &layout, 40.0));
                all
            };
            assert_eq!(all(), all());
        }
        let seeds = |key: &str| testing::layout(&data.maps[key]).random(1).0;
        assert_ne!(seeds("town"), seeds("meadow"));
    }

    #[test]
    fn only_small_plants_grow_where_players_walk() {
        let data = testing::lands();
        for map in data.maps.values() {
            let layout = testing::layout(map);
            let plants = plants(map, &layout, 20.0);
            for p in plants.green.into_iter().chain(plants.tufts) {
                let (min, max) = (Vec2::from(map.min), Vec2::from(map.max));
                let inside = (p.at - min).min(max - p.at).min_element() > 0.0;
                assert!(!inside || p.prop != Prop::Bush || p.scale < 0.5, "{p:?}");
                assert!(is_open(map, p.at));
            }
            for p in rocks_beyond(map, &layout, 40.0) {
                assert!(to_something_solid(map, p.at) < 0.0, "{p:?}");
            }
        }
    }
}
