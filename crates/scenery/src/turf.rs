//! Where grass grows on a map and how it looks there: every plant follows from
//! the map file, so it is the same on every client. Drawing it is up to
//! [`super::grass`].

mod length;

use engine::{Color, GrassPlant, Vec2, Vec3};
use gamedata::{MapDef, Obstacle};

use super::dressing;
use super::ground::{self, Floor, BLOCK};
use super::layout::Layout;
use super::plan::{Object, Role};
use super::Scatter;
use length::{Site, Wildness, BESIDE};

/// The grass is made and drawn in squares of this many metres.
pub const SQUARE: f32 = 8.0;
/// Plants along one side of a square: 100 for each square metre.
const PLANTS: u32 = 80;
/// How far outside the playable area it grows, ever thinner.
const BEYOND: f32 = 42.0;
/// Metres from something that blocks which no character's middle reaches,
/// and how much taller the grass may be there.
const UNREACHED: f32 = 0.4;
const TALLER: f32 = 0.12;
/// Blades stand up to this far from the middle of a plant.
pub const PLANT_RADIUS: f32 = 0.05;

/// The grass on one square, on one of the two grounds.
pub struct Sward {
    /// Index of the ground.
    #[cfg_attr(not(test), allow(dead_code))]
    pub floor: usize,
    pub plants: Vec<GrassPlant>,
}

/// Something in the way of players, or only of the people of the map.
struct Solid<'a> {
    obstacle: &'a Obstacle,
    middle: Vec2,
    radius: f32,
    soft: bool,
}

/// What matters on one square.
struct Near<'a> {
    things: Vec<(Vec2, f32)>,
    solids: Vec<&'a Solid<'a>>,
}

impl Near<'_> {
    /// Metres to the next of the solids, or many if none is near.
    fn to_solid(&self, at: Vec2, soft: bool) -> f32 {
        let solids = self.solids.iter().filter(|solid| solid.soft == soft);
        let distances = solids.map(|solid| dressing::distance_to(solid.obstacle, at));
        distances.fold(f32::INFINITY, f32::min)
    }
}

/// How grass grows at a place.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Growth {
    /// Part of all possible plants.
    share: f32,
    /// Metres.
    height: f32,
    /// Factor.
    width: f32,
    tint: Color,
    dry: f32,
}

pub struct Turf<'a> {
    map: &'a MapDef,
    layout: &'a Layout,
    near: &'a Floor,
    wildness: Wildness,
    /// Of a map on which one walks far out of where people live.
    wide: bool,
    /// Middle and radius of what stands around without being an obstacle.
    things: Vec<(Vec2, f32)>,
    /// The things of the map, each with a circle around it.
    solids: Vec<Solid<'a>>,
    /// Middle and radius of where many feet have been.
    trodden: Vec<(Vec2, f32)>,
}

impl<'a> Turf<'a> {
    #[cfg(test)]
    fn new(map: &'a MapDef, layout: &'a Layout, near: &'a Floor, objects: &[Object]) -> Self {
        Self::among(map, layout, near, rooted(objects))
    }

    /// `near`: the ground around the playable area; the other one lies around it.
    /// `things`: see [`rooted`].
    pub fn among(
        map: &'a MapDef,
        layout: &'a Layout,
        near: &'a Floor,
        things: Vec<(Vec2, f32)>,
    ) -> Self {
        Self {
            map,
            layout,
            near,
            wildness: Wildness::of(map.safe),
            wide: super::is_large(map),
            things,
            solids: solids(map),
            trodden: trodden(map),
        }
    }

    /// The corners of the squares in a larger one, on which something may grow.
    pub fn squares_on(&self, (corner, side): (Vec2, f32)) -> Vec<Vec2> {
        let count = (side / SQUARE).round() as i32;
        let all = (0..count).flat_map(|x| (0..count).map(move |z| (x, z)));
        let all = all.map(|(x, z)| corner + Vec2::new(x as f32, z as f32) * SQUARE);
        let (min, max) = (Vec2::from(self.map.min), Vec2::from(self.map.max));
        all.filter(|at| at.cmplt(max + BEYOND).all() && (*at + SQUARE).cmpgt(min - BEYOND).all())
            .collect()
    }

    /// The corners of all squares on which something may grow.
    pub fn squares(&self) -> Vec<Vec2> {
        // Side by side with the blocks of the near ground.
        let from = self.near.corner;
        let first = ((Vec2::from(self.map.min) - BEYOND - from) / SQUARE).floor();
        let last = ((Vec2::from(self.map.max) + BEYOND - from) / SQUARE).ceil();
        let along_z = move |x| (first.y as i32..last.y as i32).map(move |z| (x, z));
        let all = (first.x as i32..last.x as i32).flat_map(along_z);
        all.map(|(x, z)| from + Vec2::new(x as f32, z as f32) * SQUARE)
            .collect()
    }

    /// Those that matter on the square with this corner.
    fn near(&self, corner: Vec2) -> Near<'_> {
        let middle = corner + SQUARE / 2.0;
        let mut things = self.things.clone();
        let reaches = |at: Vec2, radius| at.distance(middle) < SQUARE * 0.71 + radius + BESIDE;
        things.retain(|(at, radius)| reaches(*at, *radius));
        let solids = self.solids.iter();
        let solids = solids.filter(|solid| reaches(solid.middle, solid.radius));
        Near {
            things,
            solids: solids.collect(),
        }
    }

    pub fn grow(&self, corner: Vec2) -> Vec<Sward> {
        const STEP: f32 = SQUARE / PLANTS as f32;
        let near = self.near(corner);
        // Close numbers must not give similar plants.
        let salt = (corner.x as i32 as u32)
            .wrapping_mul(0x9e37_79b1)
            .rotate_left(13)
            ^ (corner.y as i32 as u32).wrapping_mul(0x85eb_ca77);
        let mut random = self.layout.random(salt | 1);
        let shades = Shades::new(self.layout, corner);
        let mut swards = [0, 1].map(|floor| Sward {
            floor,
            plants: Vec::new(),
        });
        for i in 0..PLANTS * PLANTS {
            let place = Vec2::new((i % PLANTS) as f32, (i / PLANTS) as f32);
            let at = corner + (place + Vec2::new(random.unit(), random.unit())) * STEP;
            let Some(growth) = self.growth(at, &near, &shades) else {
                continue;
            };
            if random.unit() < growth.share {
                let floor = usize::from(!self.near.contains(at));
                let land = &self.layout.land;
                let (root, slope) = (land.on(at), land.gradient(at));
                swards[floor]
                    .plants
                    .push(plant(root, slope, &growth, &mut random));
            }
        }
        let grown = swards.into_iter().filter(|s| !s.plants.is_empty());
        grown.collect()
    }

    fn growth(&self, at: Vec2, near: &Near, shades: &Shades) -> Option<Growth> {
        let outside = (Vec2::from(self.map.min) - at)
            .max(at - Vec2::from(self.map.max))
            .max_element();
        // Not to the last centimetre: there the sand begins.
        if self.layout.coast.is_some_and(|c| at.y > c.edge - 0.05) {
            return None;
        }
        if outside > BEYOND {
            return None;
        }
        // Between cobbles a few blades still find a place;
        // dirt has none.
        let (square, path) = self.layout.depths(at);
        let on_way = smooth(-0.95, 0.35, square).max(smooth(-1.05, 0.12, path));
        let in_portal = |p: &gamedata::Portal| Vec2::from(p.center).distance(at) < p.radius;
        if on_way >= 1.0 || self.map.portal.iter().any(in_portal) {
            return None;
        }
        // Thinner towards bare earth, and none in the water.
        let bare = smooth(-0.3, 0.25, self.layout.land.bare(at));
        if bare >= 1.0 || self.layout.land.is_under_water(at) {
            return None;
        }
        // Where the ground is painted, that says how close it comes to things.
        let soft = near.to_solid(at, true);
        let (blocked, soft) = match self.layout.free(at) {
            Some(_) if soft.min(near.to_solid(at, false)) < 0.0 => return None,
            Some(free) => (free, f32::INFINITY),
            None => (near.to_solid(at, false), soft),
        };
        // Behind the wall nobody mows.
        let border = outside;
        let outside = self.layout.outside(at).max(outside);
        let things = near
            .things
            .iter()
            .map(|(p, radius)| p.distance(at) - radius);
        let free = things.fold(blocked.min(soft), f32::min);
        if free < PLANT_RADIUS {
            return None;
        }

        let tread = |(middle, radius): &(Vec2, f32)| 1.0 - middle.distance(at) / radius;
        let trodden = self.trodden.iter().map(tread).fold(0.0, f32::max);
        let site = Site {
            square,
            path,
            free: free.min(outside.abs()),
            outside,
            trodden: smooth(0.0, 0.6, trodden),
        };
        let noise = |size, salt| self.layout.noise(at, size, salt);
        // Tufts of an arm's length, each a little higher in its middle.
        let fine = smooth(0.15, 0.85, noise(0.9, 43));
        let length = self.wildness.length(self.layout, at, &site, fine);
        let walked = if self.wide { border } else { outside };
        let reachable = smooth(0.0, UNREACHED, blocked.min(-walked));
        let highest = self.wildness.highest + (1.0 - reachable) * TALLER;

        // Seen from afar only, and between trees.
        let far = 1.0 - 0.6 * smooth(1.0, 16.0, outside) - 0.4 * smooth(16.0, BEYOND, walked);
        // Lawn is a fresher green.
        let warm = noise(7.0, 44) * 0.35 - 0.28 + 0.34 * length.long;
        let light = 0.66 + noise(3.2, 45) * 0.2 + fine * 0.16 + 0.34 * length.long;
        Some(Growth {
            share: length.share * far * (1.0 - on_way) * (1.0 - bare),
            height: length.height.min(highest),
            width: length.width,
            tint: tinted(shades.at(at), light, warm),
            dry: length.dry,
        })
    }
}

/// `warm`: towards straw, or below 0 towards a cold green.
fn tinted(color: Color, light: f32, warm: f32) -> Color {
    Color::linear(
        color.r * light * (1.0 + warm),
        color.g * light,
        color.b * light * (1.0 - warm),
    )
}

fn plant(position: Vec3, slope: Vec2, growth: &Growth, random: &mut Scatter) -> GrassPlant {
    GrassPlant {
        position,
        rotation: random.angle(),
        slope,
        height: growth.height * random.range(0.7, 1.0),
        width: growth.width * random.range(0.014, 0.021),
        tint: tinted(
            growth.tint,
            random.range(0.78, 1.22),
            random.range(-0.1, 0.1),
        ),
        dry: growth.dry * random.range(0.5, 1.0),
    }
}

/// The colours of the ground on one square, which the grass has as well: at its
/// far end nobody shall see where it stops.
struct Shades {
    corner: Vec2,
    blocks: [[Color; 4]; 4],
}

impl Shades {
    fn new(layout: &Layout, corner: Vec2) -> Self {
        let block = |i: u32| corner + Vec2::new((i % 2) as f32, (i / 2) as f32) * BLOCK;
        Self {
            corner,
            blocks: [0, 1, 2, 3].map(|i| ground::shades(layout, block(i))),
        }
    }

    fn at(&self, at: Vec2) -> Color {
        let place = (at - self.corner) / BLOCK;
        let block = place.floor().clamp(Vec2::ZERO, Vec2::ONE);
        let index = block.x as usize + 2 * block.y as usize;
        let [r, g, b, _] = ground::blend(&self.blocks[index], place - block);
        Color::linear(r, g, b)
    }
}

/// Middle and radius of where the objects of the scenery leave no room for grass.
pub fn rooted(objects: &[Object]) -> Vec<(Vec2, f32)> {
    objects.iter().filter_map(footprint).collect()
}

/// Where grass cannot grow because of a thing that is no obstacle.
fn footprint(object: &Object) -> Option<(Vec2, f32)> {
    let part = match object.role {
        // Stones are half in the ground; a blade in front of them looks right.
        Role::Beyond => 0.7,
        Role::Forest => return Some((object.at, 0.22 * object.scale)),
        // It grows through the boards of the fence, and other plants are as thin.
        Role::Fence | Role::Plant => return None,
    };
    let radius = dressing::reach(object.prop) * object.scale * part;
    Some((object.at, radius))
}

fn solids(map: &MapDef) -> Vec<Solid<'_>> {
    let hard = map.obstacle.iter().map(|o| (o, false));
    let soft = map.scene.soft.iter().map(|o| (o, true));
    fn solid((obstacle, soft): (&Obstacle, bool)) -> Solid<'_> {
        let (middle, radius) = match obstacle {
            Obstacle::Box {
                center,
                half_extents,
                ..
            } => (center, Vec2::from(*half_extents).length()),
            Obstacle::Cylinder { center, radius, .. } => (center, *radius),
        };
        Solid {
            obstacle,
            middle: (*middle).into(),
            radius,
            soft,
        }
    }
    hard.chain(soft).map(solid).collect()
}

fn trodden(map: &MapDef) -> Vec<(Vec2, f32)> {
    let mut places = vec![(Vec2::from(map.spawn), map.spawn_radius + 4.0)];
    places.extend(map.npc.iter().map(|n| (Vec2::from(n.position), 3.5)));
    let portals = map.portal.iter();
    places.extend(portals.map(|p| (Vec2::from(p.center), p.radius + 3.0)));
    for obstacle in &map.obstacle {
        // Everybody gets water at the well.
        if let Obstacle::Cylinder {
            center,
            radius,
            height,
        } = obstacle
        {
            if *height < 2.0 {
                places.push(((*center).into(), radius + 3.5));
            }
        }
    }
    places
}

/// 0 up to `from`, 1 from `to` on, smooth in between.
pub fn smooth(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use engine::glam::Vec3Swizzles;

    use super::super::plan::Plan;
    use super::super::props::Textures;
    use super::*;
    use crate::testing;

    /// Where one knows how far it is to a path; a painted map has only a few metres of it.
    fn on_the_meadow(check: impl Fn(&Turf)) {
        on_each_map(|turf, _| {
            if turf.map.key == "meadow" {
                check(turf);
            }
        });
    }

    /// Calls `check` with the turf of each map.
    fn on_each_map(check: impl Fn(&Turf, &Plan)) {
        let data = testing::lands();
        let textures = Textures::load(&testing::reader()).unwrap();
        for map in &data.maps {
            let layout = Layout::of(map);
            let plan = Plan::new(map, &layout, &textures);
            check(
                &Turf::new(map, &layout, &plan.floors[0], &plan.objects),
                &plan,
            );
        }
    }

    /// Squares with something special: paths, houses, portals, walls.
    fn some_squares(turf: &Turf) -> Vec<Vec2> {
        let squares = turf.squares().into_iter().enumerate();
        let special = |at: Vec2| {
            let to = |p: Vec2| (at + SQUARE / 2.0).distance(p) < SQUARE;
            turf.map.obstacle.iter().any(|o| match o {
                Obstacle::Box { center, .. } | Obstacle::Cylinder { center, .. } => {
                    to((*center).into())
                }
            }) || turf.map.portal.iter().any(|p| to(p.center.into()))
        };
        let chosen = squares.filter(|(i, at)| i % 13 == 0 || special(*at));
        chosen.map(|(_, at)| at).collect()
    }

    #[test]
    fn it_grows_on_grass_and_in_nothing() {
        on_each_map(|turf, _| {
            let mut count = 0;
            for corner in some_squares(turf) {
                for plant in turf.grow(corner).iter().flat_map(|s| &s.plants) {
                    count += 1;
                    let at = Vec2::new(plant.position.x, plant.position.z);
                    let (square, path) = turf.layout.depths(at);
                    assert!(square < 0.35 && path < 0.12, "{at} is on a way");
                    let obstacles = turf.map.obstacle.iter();
                    let mut distances = obstacles.map(|o| dressing::distance_to(o, at));
                    assert!(distances.all(|d| d > 0.0), "{at} is in an obstacle");
                    let mut things = turf.things.iter();
                    assert!(things.all(|(p, r)| p.distance(at) > *r), "{at}");
                    let mut portals = turf.map.portal.iter();
                    let clear = portals.all(|p| at.distance(p.center.into()) >= p.radius);
                    assert!(clear, "{at} is in a portal");
                }
            }
            assert!(count > 50_000, "{}: {count}", turf.map.key);
        });
    }

    #[test]
    fn in_a_town_it_grows_where_the_ground_is_free() {
        let map = testing::lands().maps["town"].clone();
        let layout = Layout::of(&map);
        let textures = Textures::load(&testing::reader()).unwrap();
        let plan = Plan::new(&map, &layout, &textures);
        let turf = Turf::new(&map, &layout, &plan.floors[0], &plan.objects);
        let mut count = 0;
        for corner in turf.squares().into_iter().step_by(7) {
            for plant in turf.grow(corner).iter().flat_map(|s| &s.plants) {
                count += 1;
                let at = plant.position.xz();
                let (square, path) = layout.depths(at);
                assert!(square < 0.35 && path < 0.12, "{at} is on a street");
                assert!(layout.free(at).unwrap() > 0.0, "{at} is under something");
            }
        }
        assert!(count > 50_000, "{count}");
    }

    #[test]
    fn it_stays_low_where_players_walk() {
        on_each_map(|turf, _| {
            for corner in some_squares(turf) {
                for plant in turf.grow(corner).iter().flat_map(|s| &s.plants) {
                    let at = Vec2::new(plant.position.x, plant.position.z);
                    let (min, max) = (Vec2::from(turf.map.min), Vec2::from(turf.map.max));
                    let edge = (at - min).min(max - at).min_element();
                    let edge = edge.min(-turf.layout.outside(at));
                    let blocked = turf.layout.free(at).unwrap_or_else(|| {
                        let obstacles = turf.map.obstacle.iter();
                        let distances = obstacles.map(|o| dressing::distance_to(o, at));
                        distances.fold(f32::INFINITY, f32::min)
                    });
                    let reached = blocked.min(edge) >= UNREACHED;
                    let highest = turf.wildness.highest + if reached { 0.0 } else { TALLER };
                    assert!(plant.height <= highest + 1e-4, "{plant:?}");
                    assert!(plant.height > 0.03, "{plant:?}");
                }
            }
        });
    }

    fn everything<'a>(turf: &'a Turf) -> Near<'a> {
        Near {
            things: turf.things.clone(),
            solids: turf.solids.iter().collect(),
        }
    }

    /// Heights of what grows at every metre of the map, inside its edge, with
    /// how far it is to the next path and to anything else that matters.
    fn heights(turf: &Turf) -> Vec<(f32, f32, f32)> {
        let shades = Shades::new(turf.layout, Vec2::ZERO);
        let near = everything(turf);
        let (min, max) = (Vec2::from(turf.map.min), Vec2::from(turf.map.max));
        let (first, last) = ((min + 3.0).as_ivec2(), (max - 3.0).as_ivec2());
        let places = (first.x..last.x).flat_map(|x| (first.y..last.y).map(move |z| (x, z)));
        let measured = places.filter_map(|(x, z)| {
            let at = Vec2::new(x as f32, z as f32);
            let growth = turf.growth(at, &near, &shades)?;
            let (square, path) = turf.layout.depths(at);
            let obstacles = turf.map.obstacle.iter();
            let obstacles = obstacles.map(|o| dressing::distance_to(o, at));
            let things = turf.things.iter().map(|(p, r)| p.distance(at) - r);
            let feet = turf.trodden.iter().map(|(p, r)| p.distance(at) - r);
            let others = obstacles.chain(things).chain(feet);
            let others = others.fold(-10.0 - square, f32::min);
            Some((growth.height, -path, others))
        });
        measured.collect()
    }

    #[test]
    fn there_are_patches_of_lawn_and_of_tall_grass() {
        on_the_meadow(|turf| {
            let open = heights(turf).into_iter();
            let open = open.filter(|(_, path, others)| *path > 3.0 && *others > BESIDE);
            let mut open: Vec<f32> = open.map(|(height, ..)| height).collect();
            open.sort_by(f32::total_cmp);
            let part = |p: usize| open[open.len() * p / 100];
            let (short, tall) = (part(15), part(85));
            assert!(tall > 2.2 * short, "{}: {short} to {tall}", turf.map.key);
        });
    }

    #[test]
    fn it_is_taller_along_paths() {
        on_the_meadow(|turf| {
            let heights = heights(turf);
            let mean = |from: f32, to: f32| {
                let some = heights.iter();
                let some =
                    some.filter(|(_, path, others)| (from..to).contains(path) && *others > BESIDE);
                let (sum, count) = some.fold((0.0, 0), |(s, n), (h, ..)| (s + h, n + 1));
                assert!(count > 20, "{}: {count}", turf.map.key);
                sum / count as f32
            };
            let (beside, away) = (mean(0.9, 1.9), mean(4.0, 40.0));
            assert!(beside > 1.1 * away, "{}: {beside}, {away}", turf.map.key);
        });
    }

    #[test]
    fn squares_do_not_show() {
        // What a square leaves out because it is far away must not matter.
        on_each_map(|turf, _| {
            let shades = Shades::new(turf.layout, Vec2::ZERO);
            let everything = everything(turf);
            for corner in some_squares(turf) {
                let near = turf.near(corner);
                for i in 0..=8 {
                    let at = corner + Vec2::new(SQUARE, i as f32 / 8.0 * SQUARE);
                    let all = turf.growth(at, &everything, &shades);
                    assert_eq!(turf.growth(at, &near, &shades), all, "{at}");
                }
            }
        });
    }

    #[test]
    fn a_square_belongs_to_one_ground() {
        on_each_map(|turf, plan| {
            for corner in some_squares(turf) {
                for sward in turf.grow(corner) {
                    let near = |p: &GrassPlant| plan.floors[0].contains(p.position.xz());
                    assert!(sward.plants.iter().all(|p| near(p) == (sward.floor == 0)));
                }
            }
        });
    }

    #[test]
    fn the_same_on_every_client_and_nowhere_else() {
        on_each_map(|turf, _| {
            let squares = turf.squares();
            let grow = |i: usize| {
                let swards = turf.grow(squares[i]);
                swards
                    .into_iter()
                    .flat_map(|s| s.plants)
                    .collect::<Vec<_>>()
            };
            let grown = |i: &usize| grow(*i).len().min(grow(*i + 1).len()) > 500;
            let middle = (squares.len() / 2..squares.len() - 1).find(grown).unwrap();
            let (first, second) = (grow(middle), grow(middle + 1));
            assert!(first == grow(middle));
            let offset = |p: &GrassPlant, i: usize| p.position.xz() - squares[i];
            let same = first
                .iter()
                .zip(&second)
                .filter(|(a, b)| offset(a, middle).distance(offset(b, middle + 1)) < 1e-3);
            assert!(same.count() < 10);
        });
    }
}
