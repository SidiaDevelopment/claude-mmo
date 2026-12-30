//! How high the ground is, and what covers it.

use anyhow::Context;
use gamedata::map::painted::{pixel, Painted, Surface};
use gamedata::{Heightfield, Terrain, TerrainConfig};

use crate::maths::{curve, far, mix, noise, smooth, P};
use crate::plan::*;

/// Metres between two samples, and the rectangle that they cover: a little more than the
/// map, so that the ground goes on behind its edge as it was.
pub const CELL: f64 = 0.5;
pub const MIN: P = [-32.0, -32.0];
pub const MAX: P = [1568.0, 1600.0];
pub const RANGE: [f32; 2] = [-6.5, 60.0];
/// The water of a stream over its bed, too deep to wade, and the bank over the bed.
pub const DEPTH: f64 = 1.0;
const BANK: f64 = 1.9;
pub const SLOPE: f64 = 0.62;
/// The water over a ford, how far that is level along the river, and how it rises out of it.
const FORD: f64 = 0.22;
const FORD_WIDTH: P = [2.6, 7.5];
const FORD_SLOPE: f64 = 0.26;
/// Half of the road.
const ROAD: f64 = 1.8;

pub struct Grid {
    pub size: [usize; 2],
}

impl Grid {
    pub fn new() -> Self {
        Self {
            size: [0, 1].map(|i| ((MAX[i] - MIN[i]) / CELL) as usize + 1),
        }
    }

    pub fn at(&self, index: usize) -> P {
        let (i, j) = (index % self.size[0], index / self.size[0]);
        [MIN[0] + i as f64 * CELL, MIN[1] + j as f64 * CELL]
    }

    pub fn index(&self, at: P) -> usize {
        let place = [0, 1].map(|k| {
            let place = ((at[k] - MIN[k]) / CELL).round().max(0.0) as usize;
            place.min(self.size[k] - 1)
        });
        place[1] * self.size[0] + place[0]
    }

    fn len(&self) -> usize {
        self.size[0] * self.size[1]
    }

    /// Every sample so near to a place, with its distance.
    fn around(&self, at: P, reach: f64, mut each: impl FnMut(usize, P, f64)) {
        let [x, z] = [0, 1].map(|k| {
            let low = ((at[k] - reach - MIN[k]) / CELL).ceil().max(0.0) as usize;
            let high = ((at[k] + reach - MIN[k]) / CELL).floor().max(-1.0) + 1.0;
            low..(high as usize).min(self.size[k])
        });
        for j in z {
            for i in x.clone() {
                let index = j * self.size[0] + i;
                let place = self.at(index);
                let away = far(place, at);
                if away <= reach {
                    each(index, place, away);
                }
            }
        }
    }
}

/// The nearest point of lines: how far, and the value that it has there.
struct Near {
    away: Vec<f32>,
    value: Vec<f32>,
}

impl Near {
    fn new(grid: &Grid, line: &[P], values: &[f64], reach: f64) -> Self {
        let (mut away, mut value) = (vec![1e6f32; grid.len()], vec![0f32; grid.len()]);
        // Along the pieces, not only at their ends: else a slope would get steps.
        for (ends, v) in line.windows(2).zip(values.windows(2)) {
            let way = [ends[1][0] - ends[0][0], ends[1][1] - ends[0][1]];
            let length = way[0] * way[0] + way[1] * way[1];
            grid.around(ends[0], reach + 1.0, |index, at, _| {
                let part = (at[0] - ends[0][0]) * way[0] + (at[1] - ends[0][1]) * way[1];
                let part = (part / length.max(1e-9)).clamp(0.0, 1.0);
                let d = far(at, [ends[0][0] + way[0] * part, ends[0][1] + way[1] * part]);
                if (d as f32) < away[index] && d <= reach {
                    away[index] = d as f32;
                    value[index] = mix(v[0], v[1], part) as f32;
                }
            });
        }
        Self { away, value }
    }
}

pub struct River {
    pub line: Vec<P>,
    pub bed: Vec<f64>,
    pub width: f64,
}

pub struct Ground {
    pub grid: Grid,
    /// Where one walks and what is drawn: they differ only on bridges.
    pub walked: Vec<f32>,
    pub drawn: Vec<f32>,
    pub cover: Vec<[u8; 3]>,
    pub rivers: Vec<River>,
    /// The height of the water of [`LAKES`].
    pub levels: Vec<f64>,
    /// Metres from the middle of a road and from the edge of water, up to about 14.
    pub to_road: Vec<f32>,
    pub to_water: Vec<f32>,
    /// The road at each of [`BRIDGES`].
    pub decks: Vec<f64>,
}

/// The land without anything that people or water did to it.
fn wild(seed: u64, at: P) -> f64 {
    let bent = [
        at[0] + 30.0 * noise(seed + 9, at, 170.0),
        at[1] + 30.0 * noise(seed + 10, at, 170.0),
    ];
    let mut height = 11.0
        + 8.0 * noise(seed, bent, 310.0)
        + 3.4 * noise(seed + 1, bent, 120.0)
        + 1.1 * noise(seed + 2, at, 45.0)
        + 0.16 * noise(seed + 3, at, 9.0);
    for (line, high, wide) in RIDGES {
        let away = line.windows(2).map(|ends| to_piece(at, ends[0], ends[1]));
        let away = away.fold(f64::INFINITY, f64::min) + 14.0 * noise(seed + 4, at, 90.0);
        let form = (-(away / wide) * (away / wide)).exp();
        height += high * form * (0.86 + 0.32 * noise(seed + 5, at, 70.0));
    }
    // It never gets as low as the sea.
    if height < 4.0 {
        height = 4.0 * (0.35 + 0.65 * (height / 4.0 - 1.0).exp());
    }
    height * smooth(0.0, 190.0, COAST - at[1])
}

fn to_piece(at: P, a: P, b: P) -> f64 {
    let along = [b[0] - a[0], b[1] - a[1]];
    let part = (at[0] - a[0]) * along[0] + (at[1] - a[1]) * along[1];
    let part = (part / (along[0] * along[0] + along[1] * along[1])).clamp(0.0, 1.0);
    far(at, [a[0] + along[0] * part, a[1] + along[1] * part])
}

/// How a bridge rises over its ends: that of stone is an arch.
fn arch(along: f64, stone: bool) -> f64 {
    if stone {
        0.7 * (1.0 - (along / 6.0).powi(2)).max(0.0)
    } else {
        0.0
    }
}

impl Ground {
    pub fn new(seed: u64, town: &Painted, town_walked: &Heightfield) -> Self {
        let grid = Grid::new();
        let old = |field: &Heightfield, at: P| {
            f64::from(field.height_at((at[0] - TOWN[0]) as f32, (at[1] - TOWN[1]) as f32))
        };
        let mut land: Vec<f32> = (0..grid.len())
            .map(|index| {
                let at = grid.at(index);
                if at[1] >= COAST {
                    // The same plain beach as to both sides of the harbour.
                    let x = if from_town(at) == 0.0 {
                        at[0]
                    } else {
                        TOWN_MIN[0]
                    };
                    return old(&town.ground, [x, at[1]]) as f32;
                }
                let edge = |by: f64| {
                    let edge = [0, 1].map(|i| (at[i] + by).clamp(TOWN_MIN[i], TOWN_MAX[i]));
                    old(&town.ground, edge)
                };
                let out = from_town(at);
                let t = smooth(0.0, 120.0, out);
                if t <= 0.0 {
                    return edge(0.0) as f32;
                }
                // The farther away, the less is left of the terraces at the edge.
                let wide = (out * 0.6).min((COAST - at[1]) * 0.8);
                let edges = (-6..=6).map(|i| edge(f64::from(i) / 6.0 * wide));
                mix(edges.sum::<f64>() / 13.0, wild(seed, at), t) as f32
            })
            .collect();
        // Nothing below changes the town.
        let free = |at: P| smooth(0.0, 20.0, from_town(at));

        let mut levels = Vec::new();
        for (middle, half) in LAKES {
            let ring = (0..48).map(|i| {
                let (sin, cos) = (f64::from(i) / 48.0 * std::f64::consts::TAU).sin_cos();
                let at = [
                    middle[0] + half[0] * 1.3 * cos,
                    middle[1] + half[1] * 1.3 * sin,
                ];
                f64::from(land[grid.index(at)])
            });
            levels.push(ring.fold(f64::INFINITY, f64::min) - 0.4);
        }
        let mut rivers = Vec::new();
        for (points, width, lake) in RIVERS {
            let line = curve(points);
            let mut lowest = f64::INFINITY;
            let bed = line.iter().map(|at| {
                lowest = lowest.min(f64::from(land[grid.index(*at)]) - BANK);
                lowest.max(levels[*lake] - DEPTH)
            });
            let bed = even(&bed.collect::<Vec<_>>(), 12);
            let near = Near::new(&grid, &line, &bed, 48.0);
            for (index, height) in land.iter_mut().enumerate() {
                let away = f64::from(near.away[index]);
                if away < 48.0 {
                    let bank = f64::from(near.value[index]) + BANK;
                    let t = smooth(8.0, 46.0, away);
                    *height = mix(bank, f64::from(*height), t) as f32;
                }
            }
            rivers.push((
                River {
                    line,
                    bed,
                    width: *width,
                },
                near,
            ));
        }
        let shore = |r: f64, level: f64| level + (r * r - 1.0) * 1.2;
        for ((middle, half), level) in LAKES.iter().zip(&levels) {
            grid.around(*middle, half[0].max(half[1]) * 2.1, |index, at, _| {
                let r = ((at[0] - middle[0]) / half[0]).hypot((at[1] - middle[1]) / half[1]);
                let height = f64::from(land[index]);
                land[index] = if r < 1.15 {
                    shore(r, *level)
                } else {
                    mix(shore(1.15, *level), height, smooth(1.15, 2.05, r))
                } as f32;
            });
        }
        for place in PLACES {
            let level = f64::from(land[grid.index(place.at)]);
            grid.around(place.at, place.radius + 26.0, |index, _, away| {
                let t = 0.93 * (1.0 - smooth(place.radius, place.radius + 26.0, away));
                land[index] = mix(f64::from(land[index]), level, t) as f32;
            });
        }

        let mut decks = Vec::new();
        for (at, _) in BRIDGES {
            let bed = rivers
                .iter()
                .flat_map(|(river, _)| river.line.iter().zip(&river.bed));
            let bed = bed.min_by(|a, b| far(*a.0, *at).total_cmp(&far(*b.0, *at)));
            decks.push(bed.map_or(0.0, |(_, bed)| bed + BANK));
        }
        let mut to_road = vec![14f32; grid.len()];
        let mut paved = vec![-4f32; grid.len()];
        let (mut sum, mut weights) = (vec![0f32; grid.len()], vec![0f32; grid.len()]);
        for (number, line) in roads().into_iter().enumerate() {
            let mut height: Vec<f64> = line
                .iter()
                .map(|at| f64::from(land[grid.index(*at)]))
                .collect();
            height = even(&even(&height, 12), 8);
            for ((bridge, _), deck) in BRIDGES.iter().zip(&decks) {
                for (at, height) in line.iter().zip(&mut height) {
                    let t = smooth(9.0, 34.0, far(*at, *bridge));
                    *height = mix(*deck, *height, t);
                }
            }
            let near = Near::new(&grid, &line, &height, 14.0);
            // The first metres before the gate are cobbled as in the town.
            let cobbled = Near::new(&grid, &line[..line.len().min(60)], &[0.0; 60], 6.0);
            for index in 0..grid.len() {
                let away = near.away[index];
                if away > 14.0 {
                    continue;
                }
                to_road[index] = to_road[index].min(away);
                if number == 0 {
                    paved[index] = paved[index].max(2.0 - cobbled.away[index].min(6.0));
                }
                let weight = (1.0 - smooth(ROAD + 0.6, 13.0, f64::from(away))) as f32;
                sum[index] += weight * weight * near.value[index];
                weights[index] += weight * weight;
            }
        }
        for index in 0..grid.len() {
            if weights[index] > 1e-6 {
                let t = f64::from(weights[index].sqrt().min(1.0)) * free(grid.at(index));
                let road = f64::from(sum[index] / weights[index]);
                land[index] = mix(f64::from(land[index]), road, t) as f32;
            }
        }

        // The channels last: whatever is there, the water gets through.
        let mut to_water = vec![14f32; grid.len()];
        for (river, near) in &rivers {
            for index in 0..grid.len() {
                let side = f64::from(near.away[index]) - river.width / 2.0;
                if side < 14.0 {
                    let bed = f64::from(near.value[index]) + side.max(0.0) * SLOPE;
                    land[index] = land[index].min(bed as f32);
                    // Up to where the water meets the bank.
                    let dry = (side - DEPTH / SLOPE).max(0.0);
                    to_water[index] = to_water[index].min(dry as f32);
                }
            }
        }
        for ford in fords() {
            let (river, near) = &rivers[ford.river];
            grid.around(ford.at, 24.0, |index, at, _| {
                let off = [at[0] - ford.at[0], at[1] - ford.at[1]];
                let along = (off[0] * ford.way[0] + off[1] * ford.way[1]).abs();
                let side = (f64::from(near.away[index]) - river.width / 2.0).max(0.0);
                let level = f64::from(near.value[index]) + DEPTH - FORD;
                let height = level + side * FORD_SLOPE;
                let old = f64::from(land[index]);
                // Beyond this the bank is higher than the way out of the water: it is cut.
                if near.away[index] < 48.0 && (height < old || side < 2.4) {
                    let t = 1.0 - smooth(FORD_WIDTH[0], FORD_WIDTH[1], along);
                    land[index] = mix(old, height, t) as f32;
                }
            });
        }
        for (middle, half) in LAKES {
            grid.around(*middle, half[0].max(half[1]) + 16.0, |index, at, _| {
                let r = ((at[0] - middle[0]) / half[0]).hypot((at[1] - middle[1]) / half[1]);
                let away = ((r - 1.03) * half[0].min(half[1])).max(0.0);
                to_water[index] = to_water[index].min(away as f32);
            });
        }

        let mut ground = Self {
            walked: Vec::new(),
            drawn: land,
            cover: Vec::new(),
            rivers: rivers.into_iter().map(|(river, _)| river).collect(),
            levels,
            to_road,
            to_water,
            decks,
            grid,
        };
        ground.paint(seed, &paved, town);
        ground.walk(town_walked);
        ground
    }

    fn paint(&mut self, seed: u64, paved: &[f32], town: &Painted) {
        let [columns, rows] = self.grid.size;
        let mut trodden = vec![-4f32; self.grid.len()];
        for place in PLACES {
            let radius = match place.kind {
                Kind::Camp | Kind::Fort | Kind::Den | Kind::Quarry => place.radius * 0.72,
                Kind::Ruins | Kind::Stones | Kind::Chapel => place.radius * 0.42,
                Kind::Inn | Kind::Hamlet | Kind::Fishers => place.radius * 0.4,
                Kind::Farm | Kind::Mill => 6.0,
            };
            self.grid.around(place.at, radius + 8.0, |index, at, away| {
                let depth = radius - away + 2.6 * noise(seed + 20, at, 5.0);
                trodden[index] = trodden[index].max(depth as f32);
            });
        }
        self.cover = (0..self.grid.len())
            .map(|index| {
                let at = self.grid.at(index);
                let ragged = 0.55 * noise(seed + 21, at, 3.5) + 0.35 * noise(seed + 22, at, 11.0);
                let road = ROAD - 0.2 - f64::from(self.to_road[index]) + ragged;
                let bank = 0.5 - f64::from(self.to_water[index]) + ragged;
                // Earth and stones show where it is steep.
                let (i, j) = (index % columns, index / columns);
                // At the edge of the picture there is a neighbour on one side only.
                let rise = |place: usize, count: usize, step: usize| {
                    let before = place.min(1);
                    let after = (count - 1 - place).min(1);
                    let [low, high] = [index - before * step, index + after * step];
                    let rise = f64::from(self.drawn[high] - self.drawn[low]);
                    rise / ((before + after) as f64 * CELL)
                };
                let slope = rise(i, columns, 1).hypot(rise(j, rows, columns));
                let steep = (slope - 0.62) * 7.0 + ragged;
                let earth = road.max(bank).max(steep).max(f64::from(trodden[index]));
                let cobbles = f64::from(paved[index]);
                let [mut a, mut b, mut c] = pixel(
                    cobbles as f32,
                    earth.clamp(-4.0, 3.9) as f32,
                    self.to_water[index].min(4.0),
                );
                if from_town(at) == 0.0 {
                    let old = town_pixel(town, at);
                    // Only the road before the gate goes on into the picture of the town.
                    if at[1] < TOWN_MIN[1] + 9.0 {
                        (a, b, c) = (a.max(old[0]), b.max(old[1]), c.min(old[2]));
                    } else {
                        [a, b, c] = old;
                    }
                }
                [a, b, c]
            })
            .collect();
    }

    /// The ground for feet: that of the town, and the decks of the bridges.
    fn walk(&mut self, town: &Heightfield) {
        self.walked = self.drawn.clone();
        for index in 0..self.walked.len() {
            let at = self.grid.at(index);
            if from_town(at) == 0.0 {
                let old = [(at[0] - TOWN[0]) as f32, (at[1] - TOWN[1]) as f32];
                self.walked[index] = town.height_at(old[0], old[1]);
            }
        }
        for ((middle, stone), deck) in BRIDGES.iter().zip(&self.decks) {
            self.grid.around(*middle, 9.0, |index, at, _| {
                let (along, across) = (at[0] - middle[0], at[1] - middle[1]);
                if along.abs() <= 7.0 && across.abs() <= 1.5 {
                    self.walked[index] = (deck + arch(along, *stone)) as f32;
                }
            });
        }
    }

    pub fn finish(&self) -> anyhow::Result<(Terrain, Painted)> {
        let field = |heights: &[f32]| {
            let [min, max] = [MIN, MAX].map(|v| v.map(|v| v as f32));
            // As the picture will have it.
            let mut field = Heightfield::new(min, max, self.grid.size, heights.to_vec())
                .map_err(anyhow::Error::msg)?;
            for (index, height) in heights.iter().enumerate() {
                field.set(index, *height, RANGE);
            }
            anyhow::Ok(field)
        };
        let terrain = Terrain::new(field(&self.walked)?, Some(-0.6), &TerrainConfig::default());
        let surface = Surface::of(self.grid.size, self.cover.clone());
        let ground = field(&self.drawn).context("the ground")?;
        Ok((terrain, Painted { ground, surface }))
    }

    pub fn height(&self, at: P) -> f64 {
        f64::from(self.drawn[self.grid.index(at)])
    }

    /// Metres up for each metre, over a few metres.
    pub fn slope(&self, at: P) -> f64 {
        let along = |x: f64, z: f64| {
            self.height([at[0] + x, at[1] + z]) - self.height([at[0] - x, at[1] - z])
        };
        along(1.5, 0.0).hypot(along(0.0, 1.5)) / 3.0
    }
}

fn town_pixel(town: &Painted, at: P) -> [u8; 3] {
    let (min, max) = town.ground.bounds();
    let size = town.surface.size();
    let [i, j] = [0, 1].map(|k| {
        let part = (at[k] - TOWN[k] - f64::from(min[k])) / f64::from(max[k] - min[k]);
        ((part * (size[k] - 1) as f64).round().max(0.0) as usize).min(size[k] - 1)
    });
    town.surface.pixels()[j * size[0] + i]
}

/// Each value the mean of those around it.
fn even(values: &[f64], reach: usize) -> Vec<f64> {
    let mean = |i: usize| {
        // The same number to both sides, so that the ends stay where they are.
        let reach = reach.min(i).min(values.len() - 1 - i);
        let around = &values[i - reach..=i + reach];
        around.iter().sum::<f64>() / around.len() as f64
    };
    (0..values.len()).map(mean).collect()
}
