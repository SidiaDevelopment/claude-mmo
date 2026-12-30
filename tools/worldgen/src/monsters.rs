//! Where monsters are: a few wolves before the gate for a first fight, then nothing worse
//! than boars for a while, bandits only far away; few near where people live; and groups on
//! both sides of every line between two areas.

use gamedata::map::file::Spawner;
use gamedata::map::inland::Inland;
use gamedata::Terrain;

use crate::ground::Ground;
use crate::maths::{far, noise, Chance, P};
use crate::plan::*;

/// Monsters stay at least so far from the town, in metres.
const FROM_TOWN: f64 = 120.0;
/// But for these: where somebody new gets the first kills, so far from the gate, and how
/// many small packs of the weakest kind there are.
const FIRST: P = [68.0, 150.0];
const FIRST_PACKS: usize = 7;
/// So far from the gate there are only wolves, and up to here no bandits.
const ONLY_WOLVES: f64 = 270.0;
const NO_BANDITS: f64 = 480.0;
/// Metres between two groups that are not at a line, near the town and far from it.
const ROOM: P = [80.0, 74.0];

/// Which cells one can walk to from the spawn, not counting what stands there.
pub struct Reach {
    open: Vec<bool>,
    columns: usize,
    min: [f32; 2],
    cell: f32,
}

impl Reach {
    pub fn new(terrain: &Terrain, inland: &Inland, spawn: [f32; 2]) -> Self {
        let heights = terrain.heights();
        let [columns, rows] = terrain.cells();
        let (min, _) = heights.bounds();
        let cell = heights.position(1, 0)[0] - min[0];
        let mut reach = Self {
            open: vec![false; columns * rows],
            columns,
            min,
            cell,
        };
        let inside = |i: usize, j: usize| {
            let at = heights.position(i, j).map(f64::from);
            at.iter().all(|v| (0.0..SIDE).contains(v))
        };
        let mut next = vec![reach.index(spawn)];
        while let Some(index) = next.pop() {
            let (i, j) = (index % columns, index / columns);
            let is_open =
                |i, j| terrain.is_cell_walkable(i, j) && !inland.is_cell_too_deep(terrain, i, j);
            if reach.open[index] || !inside(i, j) || !is_open(i, j) {
                continue;
            }
            reach.open[index] = true;
            next.extend([index - 1, index + 1, index - columns, index + columns]);
        }
        reach
    }

    fn index(&self, at: [f32; 2]) -> usize {
        let [i, j] = [0, 1].map(|k| ((at[k] - self.min[k]) / self.cell) as usize);
        j * self.columns + i
    }

    pub fn contains(&self, at: P) -> bool {
        self.open[self.index(at.map(|v| v as f32))]
    }

    /// The part of a circle that can be reached.
    pub fn share(&self, at: P, radius: f64) -> f64 {
        let points = (0..64).map(|i| {
            let (sin, cos) = (f64::from(i) * 2.4).sin_cos();
            let away = radius * (f64::from(i) / 64.0).sqrt();
            [at[0] + sin * away, at[1] + cos * away]
        });
        let inside = |p: &P| p.iter().all(|v| (1.0..SIDE - 1.0).contains(v));
        points.filter(|p| inside(p) && self.contains(*p)).count() as f64 / 64.0
    }
}

/// Metres to the nearest line between two areas.
fn to_line(at: P) -> f64 {
    let lines = at.map(|v| (v - 512.0).abs().min((v - 1024.0).abs()));
    lines[0].min(lines[1])
}

struct Herds<'a> {
    ground: &'a Ground,
    reach: &'a Reach,
    all: Vec<Spawner>,
    seed: u64,
}

impl Herds<'_> {
    fn add(&mut self, monster: &str, at: P, radius: f64, count: u32) {
        self.all.push(Spawner {
            monster: monster.into(),
            at: at.map(|v| (v * 10.0).round() as f32 / 10.0),
            radius: radius as f32,
            count,
        });
    }

    fn fits(&self, at: P, radius: f64, room: f64) -> bool {
        from_town(at) > FROM_TOWN && self.is_free(at, radius, room)
    }

    /// The same without looking at how far the town is.
    fn is_free(&self, at: P, radius: f64, room: f64) -> bool {
        let lived_in = PLACES.iter().filter(|p| p.kind.is_lived_in());
        let from_people = lived_in
            .map(|p| far(p.at, at) - p.radius)
            .fold(f64::INFINITY, f64::min);
        let from_others = self
            .all
            .iter()
            .map(|s| far(s.at.map(f64::from), at) - f64::from(s.radius));
        to_line(at) > radius
            && from_people > radius + 14.0
            && at[1] < COAST - 25.0
            && from_others.fold(f64::INFINITY, f64::min) > radius + room
            && self.near(&self.ground.to_road, at) > (radius + 1.0).min(13.0)
            && self.near(&self.ground.to_water, at) > 5.0
            && self.reach.contains(at)
            && self.reach.share(at, radius) > 0.75
    }

    fn near(&self, field: &[f32], at: P) -> f64 {
        f64::from(field[self.ground.grid.index(at)])
    }

    /// Wolves in the woods and the hills, boars in the meadows; the farther from the gate, the
    /// worse.
    fn kind(&self, at: P, chance: &mut Chance) -> &'static str {
        let wild = noise(self.seed + 30, at, 230.0) + (self.ground.height(at) - 13.0) / 14.0;
        let sort = chance.next();
        let away = far(at, GATE);
        if away > NO_BANDITS && sort < 0.10 + 0.12 * (away / 1700.0) {
            "bandit"
        } else if away < ONLY_WOLVES {
            "wolf"
        } else if wild > 0.1 {
            "wolf"
        } else {
            "boar"
        }
    }
}

pub fn spawners(seed: u64, ground: &Ground, reach: &Reach) -> Vec<Spawner> {
    let mut chance = Chance::new(seed + 500);
    let mut herds = Herds {
        ground,
        reach,
        all: Vec::new(),
        seed,
    };
    // Those who hold a place.
    for place in PLACES {
        let [x, z] = place.at;
        match place.kind {
            // One group for each side of a line, so that none begins in two areas.
            Kind::Camp if (x - 512.0).abs() < 1.0 || (x - 1024.0).abs() < 1.0 => {
                herds.add("bandit", [x - 8.0, z], 6.0, 3);
                herds.add("bandit", [x + 8.0, z], 6.0, 3);
            }
            Kind::Camp => herds.add("bandit", place.at, 9.0, 5),
            Kind::Quarry => herds.add("bandit", [x, z + 3.0], 10.0, 5),
            Kind::Den if place.name == "Greyfang's Den" => {
                herds.add("alpha_wolf", place.at, 4.0, 1);
                herds.add("wolf", [x - 24.0, z + 14.0], 9.0, 4);
                herds.add("wolf", [x + 25.0, z + 12.0], 9.0, 4);
            }
            _ => {}
        }
    }
    // Where four areas meet there is one group in each of them, 12 to 30 m from both lines.
    for (corner, kinds) in [
        ([512.0, 512.0], ["wolf", "boar", "wolf", "bandit"]),
        ([1024.0, 512.0], ["wolf", "wolf", "wolf", "wolf"]),
        // The road from the town passes here.
        ([512.0, 1024.0], ["boar", "wolf", "boar", "wolf"]),
        ([1024.0, 1024.0], ["bandit", "bandit", "bandit", "bandit"]),
    ] {
        for (monster, (dx, dz)) in kinds
            .iter()
            .zip([(-1., -1.), (1., -1.), (-1., 1.), (1., 1.)])
        {
            let tries = (0..60).map(|_| {
                let [a, b] = [0; 2].map(|_| chance.range(15.0, 30.0));
                [corner[0] + dx * a, corner[1] + dz * b]
            });
            let tries: Vec<P> = tries.collect();
            if let Some(at) = tries.into_iter().find(|at| herds.fits(*at, 8.0, 0.0)) {
                herds.add(monster, at, 8.0, 4);
            }
        }
    }
    // A leader in the hills of two far corners.
    for at in [[1300.0, 895.0], [1210.0, 75.0]] {
        if herds.fits(at, 5.0, 0.0) {
            herds.add("alpha_wolf", at, 5.0, 1);
        }
    }
    // Before the gate, one or two at a time: with their usual numbers and room they would come
    // three at once.
    let mut packs = 0;
    for _ in 0..4000 {
        let (sin, cos) = chance.range(0.0, std::f64::consts::TAU).sin_cos();
        let away = chance.range(FIRST[0], FIRST[1]);
        let at = [GATE[0] + sin * away, GATE[1] + cos * away];
        if packs < FIRST_PACKS && from_town(at) > 40.0 && herds.is_free(at, 11.0, 15.0) {
            herds.add("wolf", at, 11.0, 2);
            packs += 1;
        }
    }
    // Pairs along the lines.
    for upright in [true, false] {
        for line in [512.0, 1024.0] {
            let mut along = 60.0;
            while along < SIDE - 60.0 {
                for side in [-1.0, 1.0] {
                    let tries: Vec<P> = (0..40)
                        .map(|_| {
                            let off = line + side * chance.range(13.0, 32.0);
                            let on = along + chance.range(-24.0, 24.0);
                            if upright {
                                [off, on]
                            } else {
                                [on, off]
                            }
                        })
                        .collect();
                    if let Some(at) = tries.into_iter().find(|at| herds.fits(*at, 9.0, 6.0)) {
                        let monster = herds.kind(at, &mut chance);
                        herds.add(monster, at, 9.0, 4);
                    }
                }
                along += 82.0;
            }
        }
    }
    // And everywhere, more of them far from the town.
    for _ in 0..4000 {
        let at = [0; 2].map(|_| chance.range(20.0, SIDE - 20.0));
        let lonely = (from_town(at) / 700.0).min(1.0);
        let radius = chance.range(9.0, 13.0);
        if herds.fits(at, radius, ROOM[0] + (ROOM[1] - ROOM[0]) * lonely) {
            let monster = herds.kind(at, &mut chance);
            // Three wolves are enough for somebody who has only just left the gate.
            let count = match monster {
                "wolf" if far(at, GATE) < ONLY_WOLVES => 3,
                "wolf" => 5,
                _ => 4,
            };
            herds.add(monster, at, radius, count);
        }
    }
    herds.all
}
