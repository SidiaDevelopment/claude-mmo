//! What a metre costs at every place of a map.

use gamedata::{sin_cos_degrees, MapDef, Obstacle, People, Terrain};

/// Metres between two samples of the price.
const FINE: f64 = 0.125;
/// Radius of a player: never less room than that.
const BODY: f64 = 0.4;
/// The same with something for rounding: in gates and between things.
pub const LEAST: f64 = 0.5;
/// Metres from the middle of a person to a wall where nobody minds it.
const COMFORT: f64 = 1.15;
/// The same on bridges and piers, which are there to be walked on.
const RAILING: f64 = 0.7;
/// From the middle of a person to water.
const SHORE: f64 = 0.2;
/// How high above still water the waves come: there one walks only if one must.
const WASHED: f32 = 0.25;
/// What a metre beside the streets costs more than one on them.
const GRASS: f64 = 0.7;
/// A deck is where feet are this much higher than the ground that is drawn. Below floors of
/// houses that ground is a little lower as well.
const DECK: f32 = 0.08;
/// Around the place where players appear nobody else walks, in metres beyond its radius.
const GATHERING: f64 = 2.8;
const AVOIDED: f64 = 60.0;
/// The price where nobody can walk.
pub const CLOSED: f64 = 1e4;
/// Farther from something than this it does not matter any more.
const REACH: f64 = 1.75;

/// Something in the way.
pub struct Shape {
    center: [f64; 2],
    half: [f64; 2],
    /// Of a cylinder; its `half` is 0.
    radius: f64,
    /// Sine and cosine of its turn.
    turn: (f64, f64),
}

impl Shape {
    fn new(obstacle: &Obstacle) -> Self {
        match obstacle {
            Obstacle::Box {
                center,
                half_extents,
                rotation,
                ..
            } => {
                let (sin, cos) = sin_cos_degrees(*rotation);
                Self {
                    center: center.map(f64::from),
                    half: half_extents.map(f64::from),
                    radius: 0.0,
                    turn: (sin.into(), cos.into()),
                }
            }
            Obstacle::Cylinder { center, radius, .. } => Self {
                center: center.map(f64::from),
                half: [0.0; 2],
                radius: (*radius).into(),
                turn: (0.0, 1.0),
            },
        }
    }

    /// Metres from a place to its surface, 0 inside.
    pub fn distance(&self, at: [f64; 2]) -> f64 {
        let (sin, cos) = self.turn;
        let [x, z] = [0, 1].map(|i| at[i] - self.center[i]);
        let away = [x * cos - z * sin, x * sin + z * cos];
        let [x, z] = [0, 1].map(|i| (away[i].abs() - self.half[i]).max(0.0));
        ((x * x + z * z).sqrt() - self.radius).max(0.0)
    }

    fn reach(&self) -> f64 {
        let [x, z] = self.half;
        (x * x + z * z).sqrt() + self.radius
    }
}

/// All that people go around: also what players walk through.
pub fn shapes(map: &MapDef) -> impl Iterator<Item = Shape> + '_ {
    let all = map.obstacle.iter().chain(&map.scene.soft);
    all.map(Shape::new)
}

/// Samples over the map.
pub struct Field {
    min: [f64; 2],
    size: [usize; 2],
    /// Metres from the nearest thing, as far as it matters.
    room: Vec<f32>,
    price: Vec<f32>,
}

impl Field {
    pub fn new(map: &MapDef, people: &People) -> Self {
        let min = map.min.map(f64::from);
        // A few samples beyond: a map need not be a multiple of the step.
        let size = [0, 1].map(|i| {
            let metres = f64::from(map.max[i]) - min[i];
            (metres / FINE).ceil() as usize + 2
        });
        let mut field = Self {
            min,
            size,
            room: vec![9.0; size[0] * size[1]],
            price: Vec::new(),
        };
        field.keep_inside(map);
        for shape in shapes(map) {
            let reach = shape.reach() + REACH;
            let (low, high) = (
                [0, 1].map(|i| shape.center[i] - reach),
                [0, 1].map(|i| shape.center[i] + reach),
            );
            field.come_near(low, high, |at| shape.distance(at));
        }
        if let Some(terrain) = &map.terrain {
            field.keep_off_steep_ground(map, terrain);
        }
        field.prices(map, people);
        field
    }

    fn position(&self, i: usize, j: usize) -> [f64; 2] {
        [self.min[0] + i as f64 * FINE, self.min[1] + j as f64 * FINE]
    }

    /// Lowers the room in a rectangle to a distance.
    fn come_near(&mut self, low: [f64; 2], high: [f64; 2], distance: impl Fn([f64; 2]) -> f64) {
        let from = [0, 1].map(|i| ((low[i] - self.min[i]) / FINE).floor().max(0.0) as usize);
        let to = [0, 1].map(|i| {
            let last = ((high[i] - self.min[i]) / FINE).ceil().max(-1.0) + 1.0;
            (last as usize).min(self.size[i])
        });
        for j in from[1]..to[1] {
            for i in from[0]..to[0] {
                let away = distance(self.position(i, j)) as f32;
                if let Some(room) = self.room.get_mut(j * self.size[0] + i) {
                    *room = room.min(away);
                }
            }
        }
    }

    fn keep_inside(&mut self, map: &MapDef) {
        let (min, max) = (map.min.map(f64::from), map.max.map(f64::from));
        for j in 0..self.size[1] {
            for i in 0..self.size[0] {
                let at = self.position(i, j);
                let from_edge = [0, 1].map(|k| (at[k] - min[k]).min(max[k] - at[k]));
                let away = from_edge[0].min(from_edge[1]).max(0.0) as f32;
                if let Some(room) = self.room.get_mut(j * self.size[0] + i) {
                    *room = room.min(away);
                }
            }
        }
    }

    /// Cells that are too steep or too deep are as solid as walls, with the inner corners of
    /// the stairs that they make filled by half, as in `terrain.rs`.
    fn keep_off_steep_ground(&mut self, map: &MapDef, terrain: &Terrain) {
        let [columns, rows] = terrain.cells();
        let is_open = |i: usize, j: usize| i < columns && j < rows && map.is_cell_walkable(i, j);
        let open: Vec<bool> = (0..rows)
            .flat_map(|j| (0..columns).map(move |i| (i, j)))
            .map(|(i, j)| is_open(i, j))
            .collect();
        // Beyond the picture nothing is known; the map ends before.
        let open = |i: usize, j: usize| {
            i >= columns || j >= rows || open.get(j * columns + i).copied().unwrap_or(true)
        };
        let corner = |i: usize, j: usize| terrain.heights().position(i, j).map(f64::from);
        let near =
            |low: [f64; 2], high: [f64; 2]| (low.map(|v| v - REACH), high.map(|v| v + REACH));
        for j in 0..rows {
            for i in 0..columns {
                let (low, high) = (corner(i, j), corner(i + 1, j + 1));
                if !open(i, j) {
                    // Only what lies at the edge is the nearest to anything outside.
                    let around = [-1isize, 0, 1];
                    let at_edge = around.iter().any(|dj| {
                        around
                            .iter()
                            .any(|di| open(i.wrapping_add_signed(*di), j.wrapping_add_signed(*dj)))
                    });
                    let (from, to) = if at_edge {
                        near(low, high)
                    } else {
                        (low, high)
                    };
                    self.come_near(from, to, |at| {
                        let [x, z] = [0, 1].map(|k| (low[k] - at[k]).max(at[k] - high[k]).max(0.0));
                        (x * x + z * z).sqrt()
                    });
                    continue;
                }
                for left in [true, false] {
                    for above in [true, false] {
                        let beside = if left { i.wrapping_sub(1) } else { i + 1 };
                        let over = if above { j.wrapping_sub(1) } else { j + 1 };
                        if open(beside, j) || open(i, over) {
                            continue;
                        }
                        let (from, to) = near(low, high);
                        self.come_near(from, to, |at| {
                            let x = if left {
                                at[0] - low[0]
                            } else {
                                high[0] - at[0]
                            };
                            let z = if above {
                                at[1] - low[1]
                            } else {
                                high[1] - at[1]
                            };
                            from_half(x, z, high[0] - low[0])
                        });
                    }
                }
            }
        }
    }

    fn prices(&mut self, map: &MapDef, people: &People) {
        let scene = &map.scene;
        let terrain = map.terrain.as_deref();
        let level = terrain.and_then(Terrain::water_level);
        let spawn = map.spawn.map(f64::from);
        let kept_free = f64::from(map.spawn_radius) + GATHERING;
        let shore = self.wet(map, people);
        let mut price = Vec::with_capacity(self.room.len());
        for (index, room) in self.room.iter_mut().enumerate() {
            let (i, j) = (index % self.size[0], index / self.size[0]);
            let at = [self.min[0] + i as f64 * FINE, self.min[1] + j as f64 * FINE];
            let place = at.map(|v| v as f32);
            let feet = terrain.map_or(0.0, |t| t.heights().height_at(place[0], place[1]));
            let is_deck = match &scene.painted {
                Some(painted) => feet > painted.ground.height_at(place[0], place[1]) + DECK,
                None => is_on_bridge(map, place),
            };
            if let Some(to_water) = shore.get(index) {
                // Closer to water than to a wall, for nobody bumps into it.
                *room = room.min(to_water + (BODY - SHORE) as f32);
            }
            let away = f64::from(*room);
            let street = match &scene.painted {
                Some(painted) if !is_deck => {
                    let (cobbles, earth) = painted.depths(place);
                    ((f64::from(cobbles.max(earth)) + 0.13) / 0.75).clamp(0.0, 1.0)
                }
                // Without a picture nothing is known of streets.
                _ => 1.0,
            };
            let comfort = if is_deck { RAILING } else { COMFORT };
            let tight = ((comfort - away) / (comfort - BODY)).clamp(0.0, 1.0);
            let mut cost = (1.0 + GRASS * (1.0 - street)) * (1.0 + 5.0 * tight * tight);
            if !is_deck && level.is_some_and(|level| feet < level + WASHED) {
                cost *= 4.0;
            }
            let from_spawn = [0, 1].map(|k| at[k] - spawn[k]);
            if from_spawn[0].powi(2) + from_spawn[1].powi(2) < kept_free * kept_free {
                cost *= AVOIDED;
            }
            if away < LEAST - 0.005 {
                cost = CLOSED;
            }
            price.push(cost as f32);
        }
        self.price = price;
    }

    /// Metres from each sample to water that one could wade through; more than it matters
    /// where there is none.
    fn wet(&self, map: &MapDef, people: &People) -> Vec<f32> {
        let terrain = map.terrain.as_deref();
        let level = terrain.and_then(Terrain::water_level);
        let is_wet = |at: [f32; 2]| {
            let feet = || terrain.map_or(0.0, |t| t.heights().height_at(at[0], at[1]));
            people.is_in_water(at) || level.is_some_and(|level| feet() < level)
        };
        let [columns, rows] = self.size;
        let wet: Vec<bool> = (0..rows * columns)
            .map(|index| {
                is_wet(
                    self.position(index % columns, index / columns)
                        .map(|v| v as f32),
                )
            })
            .collect();
        let is = |i: usize, j: usize| {
            i < columns && j < rows && wet.get(j * columns + i).copied().unwrap_or_default()
        };
        let mut away: Vec<f32> = wet.iter().map(|wet| if *wet { 0.0 } else { 9.0 }).collect();
        let reach = (REACH / FINE).ceil() as isize;
        let disc: Vec<(isize, isize, f32)> = (-reach..=reach)
            .flat_map(|dj| (-reach..=reach).map(move |di| (di, dj)))
            .map(|(di, dj)| {
                (
                    di,
                    dj,
                    ((di * di + dj * dj) as f64).sqrt() as f32 * FINE as f32,
                )
            })
            .collect();
        for j in 0..rows {
            for i in 0..columns {
                let inner = is(i.wrapping_sub(1), j)
                    && is(i + 1, j)
                    && is(i, j.wrapping_sub(1))
                    && is(i, j + 1);
                if !is(i, j) || inner {
                    continue;
                }
                for (di, dj, distance) in &disc {
                    let (x, z) = (i.wrapping_add_signed(*di), j.wrapping_add_signed(*dj));
                    if x < columns {
                        if let Some(away) =
                            away.get_mut(z.saturating_mul(columns).saturating_add(x))
                        {
                            *away = away.min(*distance);
                        }
                    }
                }
            }
        }
        away
    }

    fn look(&self, values: &[f32], at: [f64; 2]) -> f64 {
        let place = [0, 1].map(|i| {
            let last = (self.size[i] - 1) as f64 - 0.001;
            let place = ((at[i] - self.min[i]) / FINE).clamp(0.0, last);
            (place as usize, place.fract())
        });
        let [(i, u), (j, v)] = place;
        let value = |i: usize, j: usize| {
            let value = values.get(j * self.size[0] + i).copied();
            f64::from(value.unwrap_or(CLOSED as f32))
        };
        (value(i, j) * (1.0 - u) + value(i + 1, j) * u) * (1.0 - v)
            + (value(i, j + 1) * (1.0 - u) + value(i + 1, j + 1) * u) * v
    }

    pub fn room(&self, at: [f64; 2]) -> f64 {
        self.look(&self.room, at)
    }

    pub fn price(&self, at: [f64; 2]) -> f64 {
        self.look(&self.price, at)
    }

    /// What a straight piece costs. Stops looking once it is more than `most`.
    pub fn cost(&self, from: [f64; 2], to: [f64; 2], most: f64) -> f64 {
        let long = super::line::distance(from, to);
        let pieces = ((long / FINE) as u32 + 1).max(2);
        let share = long / f64::from(pieces + 1);
        let mut cost = 0.0;
        for i in 0..=pieces {
            let part = f64::from(i) / f64::from(pieces);
            cost += share * self.price([0, 1].map(|k| from[k] + (to[k] - from[k]) * part));
            if cost > most {
                return f64::INFINITY;
            }
        }
        cost
    }
}

fn is_on_bridge(map: &MapDef, at: [f32; 2]) -> bool {
    let mut bridges = map.scene.bridges.iter();
    bridges.any(|b| (0..2).all(|i| at[i] > b.min[i] && at[i] < b.max[i]))
}

/// Metres from the triangle (0, 0), (size, 0), (0, size).
fn from_half(x: f64, z: f64, size: f64) -> f64 {
    if x.min(z) >= 0.0 && x + z <= size {
        return 0.0;
    }
    let within = |v: f64| v.clamp(0.0, size);
    let long = |x: f64, z: f64| (x * x + z * z).sqrt();
    // The nearest place on the long side.
    let t = within((x - z + size) / 2.0);
    let sides = long(x - within(x), z).min(long(x, z - within(z)));
    sides.min(long(x - t, z - size + t))
}
