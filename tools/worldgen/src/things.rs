//! What stands on the land: the places where somebody lives or lived, and what grows.

use std::collections::HashMap;

use anyhow::Context;
use gamedata::ids::AssetId;
use gamedata::map::component::{Components, Solid};
use gamedata::map::file::{MapFile, Thing};
use gamedata::map::groups::Group;

use crate::ground::Ground;
use crate::maths::{far, noise, smooth, Chance, P};
use crate::plan::*;

const SQUARE: f64 = 8.0;

pub struct Builder<'a> {
    pub map: MapFile,
    ground: &'a Ground,
    /// Id and how far its solid shapes reach, by name.
    kinds: HashMap<String, (AssetId, f64)>,
    /// Where something stands, and how large it is, by squares of the ground.
    taken: HashMap<[i32; 2], Vec<(P, f64)>>,
    chance: Chance,
    seed: u64,
}

/// A place with its own axes: x to the right, z to the front.
#[derive(Clone, Copy)]
struct Frame {
    at: P,
    yaw: f64,
    group: u32,
}

impl Frame {
    fn point(&self, [x, z]: P) -> P {
        let (sin, cos) = self.yaw.to_radians().sin_cos();
        [
            self.at[0] + x * cos + z * sin,
            self.at[1] - x * sin + z * cos,
        ]
    }
}

fn tidy(v: f64, step: f64) -> f32 {
    ((v * step).round() / step) as f32
}

fn square(at: P) -> [i32; 2] {
    at.map(|v| (v / SQUARE).floor() as i32)
}

impl<'a> Builder<'a> {
    pub fn new(map: MapFile, components: &Components, ground: &'a Ground, seed: u64) -> Self {
        let reach = |solid: &Solid| {
            let [x, z] = solid.center().map(|v| f64::from(v).abs());
            match solid {
                Solid::Box { half, .. } => (x + f64::from(half[0])).hypot(z + f64::from(half[1])),
                Solid::Cylinder { radius, .. } => x.hypot(z) + f64::from(*radius),
            }
        };
        let kinds = components.iter().map(|c| {
            let size = c.solid.iter().map(reach).fold(0.0, f64::max);
            (c.name.clone(), (c.id, size))
        });
        Self {
            map,
            ground,
            kinds: kinds.collect(),
            taken: HashMap::new(),
            chance: Chance::new(seed + 77),
            seed,
        }
    }

    /// The number of the thing.
    fn put(&mut self, name: &str, at: P, yaw: f64, scale: f64, group: Option<u32>) -> usize {
        let Some((id, size)) = self.kinds.get(name).copied() else {
            panic!("there is no component {name}");
        };
        let mut thing = Thing::new(self.map.next, id, name, at.map(|v| tidy(v, 100.0)));
        self.map.next += 1;
        thing.yaw = tidy((yaw + 180.0).rem_euclid(360.0) - 180.0, 1.0);
        thing.scale = tidy(scale, 100.0);
        thing.group = group;
        self.map.things.push(thing);
        self.take(at, size * scale);
        self.map.things.len() - 1
    }

    fn take(&mut self, at: P, size: f64) {
        self.taken.entry(square(at)).or_default().push((at, size));
    }

    /// Whether nothing is within `room` of a place. Nothing large enough to matter reaches
    /// over more than two squares.
    fn is_open(&self, at: P, room: f64) -> bool {
        let [i, j] = square(at);
        (-2..=2).all(|di| {
            (-2..=2).all(|dj| {
                let near = self.taken.get(&[i + di, j + dj]);
                near.into_iter()
                    .flatten()
                    .all(|(other, size)| far(*other, at) >= room + size)
            })
        })
    }

    fn road(&self, at: P) -> f64 {
        f64::from(self.ground.to_road[self.ground.grid.index(at)])
    }

    fn water(&self, at: P) -> f64 {
        f64::from(self.ground.to_water[self.ground.grid.index(at)])
    }

    /// Puts it there unless a road, water or something else is in the way.
    fn try_put(&mut self, name: &str, frame: Frame, at: P, yaw: f64, scale: f64) -> bool {
        let size = self.kinds.get(name).map_or(0.0, |k| k.1) * scale;
        let place = frame.point(at);
        let clear = self.road(place) > (size + 1.8).min(13.5)
            && self.water(place) > (size * 0.7 + 0.5).min(13.0)
            && self.is_open(place, size * 0.8);
        if clear {
            self.put(name, place, frame.yaw + yaw, scale, Some(frame.group));
        }
        clear
    }

    /// A row of pieces that are 2 m long, from a corner to the next.
    fn row(&mut self, name: &str, frame: Frame, from: P, to: P, gate: Option<usize>, gaps: f64) {
        let (from, to) = (frame.point(from), frame.point(to));
        let length = far(from, to);
        let pieces = (length / 2.0).round().max(1.0) as usize;
        let step = [0, 1].map(|k| (to[k] - from[k]) / pieces as f64);
        let yaw = (-step[1]).atan2(step[0]).to_degrees();
        for i in 0..pieces {
            let at = [0, 1].map(|k| from[k] + step[k] * i as f64);
            let middle = [0, 1].map(|k| at[k] + step[k] / 2.0);
            let open = gate == Some(i) || self.chance.next() < gaps;
            if open || self.road(middle) < 3.2 || self.water(middle) < 1.0 {
                continue;
            }
            let next = [0, 1].map(|k| at[k] + step[k]);
            let rise = self.ground.height(next) - self.ground.height(at);
            let (n, yaw_there) = (self.put(name, at, yaw, 1.0, Some(frame.group)), yaw);
            let thing = &mut self.map.things[n];
            thing.yaw = tidy(yaw_there, 10.0);
            thing.stretch = tidy(length / pieces as f64 / 2.0, 1000.0);
            thing.slope = tidy(rise / (length / pieces as f64), 1000.0);
            self.take(middle, 1.1);
        }
    }

    pub fn places(&mut self) {
        for place in PLACES {
            let group = self.map.free_group();
            self.map.groups.push(Group {
                n: group,
                within: None,
                name: Some(place.name.to_owned()),
            });
            let frame = Frame {
                at: place.at,
                yaw: place.yaw,
                group,
            };
            match place.kind {
                Kind::Farm => self.farm(frame),
                Kind::Hamlet => self.hamlet(frame),
                Kind::Fishers => self.fishers(frame),
                Kind::Ruins => self.ruins(frame, place.radius),
                Kind::Chapel => self.chapel(frame),
                Kind::Camp => self.camp(frame),
                Kind::Fort => self.fort(frame),
                Kind::Stones => self.stones(frame),
                Kind::Den => self.den(frame),
                Kind::Inn => self.inn(frame),
                Kind::Quarry => self.quarry(frame),
                Kind::Mill => self.mill(frame),
            }
        }
        for (at, stone) in BRIDGES {
            let name = if *stone {
                "bridge_stone"
            } else {
                "bridge_wood"
            };
            // It stands on its own deck; the model is as high as its ends.
            let n = self.put(name, *at, 0.0, 1.0, None);
            self.map.things[n].lift = if *stone { -0.7 } else { 0.0 };
            self.map.bridges.push(gamedata::map::file::Bridge {
                min: [(at[0] - 7.0) as f32, (at[1] - 1.7) as f32],
                max: [(at[0] + 7.0) as f32, (at[1] + 1.7) as f32],
            });
            self.take(*at, 8.0);
        }
        // Where roads meet, and along them.
        let roads = roads();
        let ends = roads
            .iter()
            .flat_map(|road| [road[0], road[road.len() - 1]]);
        let mut known: Vec<P> = Vec::new();
        for at in ends.collect::<Vec<_>>() {
            if known.iter().all(|k| far(*k, at) > 10.0) && from_town(at) > 5.0 {
                known.push(at);
                for angle in [40.0f64, 130.0, 220.0, 310.0] {
                    let (sin, cos) = angle.to_radians().sin_cos();
                    let place = [at[0] + sin * 5.0, at[1] + cos * 5.0];
                    if self.road(place) > 3.0 && self.is_open(place, 1.0) {
                        self.put("signpost", place, angle, 1.0, None);
                        break;
                    }
                }
            }
        }
        self.fords();
        for line in roads {
            let mut next = 45.0;
            for (i, ends) in line.windows(2).enumerate() {
                if (i as f64) < next {
                    continue;
                }
                next = i as f64 + self.chance.range(38.0, 95.0);
                // Their own stones stand at the fords.
                if fords().iter().any(|ford| far(ford.at, ends[0]) < 24.0) {
                    continue;
                }
                let way = [ends[1][0] - ends[0][0], ends[1][1] - ends[0][1]];
                let side = self.chance.one(&[-1.0, 1.0]) * self.chance.range(3.6, 4.8);
                let length = way[0].hypot(way[1]).max(1e-6);
                let at = [
                    ends[0][0] - way[1] / length * side,
                    ends[0][1] + way[0] / length * side,
                ];
                let yaw = (-way[1]).atan2(way[0]).to_degrees();
                let what = self.chance.one(&[
                    "wall_dry",
                    "wall_dry",
                    "fence_rail",
                    "fence_rail",
                    "rock_tall",
                    "bench_log",
                    "wheels_stacked",
                    "lamp_low",
                    "hay_wagon_empty",
                    "sledge_logs",
                    "firewood_low",
                ]);
                let pieces = if what.starts_with("wall") || what.starts_with("fence") {
                    5
                } else {
                    1
                };
                let group = (pieces > 1).then(|| self.map.free_group());
                for k in 0..pieces {
                    let by = f64::from(k) * 2.0 / length;
                    let at = [at[0] + way[0] * by, at[1] + way[1] * by];
                    let clear = self.road(at) > 3.0 && self.water(at) > 2.0;
                    let first = k == 0;
                    if clear && from_town(at) > 4.0 && (!first || self.is_open(at, 2.5)) {
                        self.put(what, at, yaw, 1.0, group);
                    } else {
                        break;
                    }
                }
            }
        }
    }

    /// One sees from afar where a river can be crossed: tall stones on both banks, and flat
    /// ones in a row through the water beside the way.
    fn fords(&mut self) {
        for ford in fords() {
            let group = self.map.free_group();
            self.map.groups.push(Group {
                n: group,
                within: None,
                name: Some("Ford".into()),
            });
            let half = RIVERS[ford.river].1 / 2.0;
            let place = |along: f64, across: f64| {
                [
                    ford.at[0] + ford.way[0] * along + ford.way[1] * across,
                    ford.at[1] + ford.way[1] * along - ford.way[0] * across,
                ]
            };
            for (along, across) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let at = place(along * 3.4, across * (half + 4.2));
                let yaw = self.chance.range(0.0, 360.0);
                self.put("rock_tall", at, yaw, 1.15, Some(group));
            }
            let row = (half / 1.5).ceil() as i32;
            for i in -row..=row {
                for along in [-4.1, 4.1] {
                    let [a, b, yaw] = [0.25, 0.25, 180.0].map(|v| self.chance.range(-v, v));
                    let scale = self.chance.range(0.45, 0.65);
                    let at = place(along + a, f64::from(i) * 1.5 + b);
                    self.put("rock_flat", at, yaw, scale, Some(group));
                }
            }
        }
    }

    fn farm(&mut self, f: Frame) {
        let house = self.chance.one(&["house", "cottage", "house_thatched"]);
        self.try_put(house, f, [0.0, -9.0], 0.0, 1.0);
        self.try_put("barn", f, [15.0, -7.0], -90.0, 1.0);
        self.try_put("well", f, [-6.0, 0.0], 20.0, 1.0);
        self.try_put("chicken_coop", f, [-10.0, -7.0], 60.0, 1.0);
        self.try_put("chickens", f, [-8.0, -3.0], 0.0, 1.0);
        self.try_put("firewood_roofed", f, [-7.5, -12.0], 90.0, 1.0);
        self.try_put("hay_rick", f, [11.0, 1.0], 0.0, 1.0);
        self.try_put("hay_rick_small", f, [14.0, 2.5], 40.0, 1.0);
        self.try_put("hay_wagon", f, [6.0, 2.0], 70.0, 1.0);
        self.try_put("trough_wood", f, [9.0, -11.0], 0.0, 1.0);
        self.try_put("laundry", f, [-12.0, -1.0], 30.0, 1.0);
        let (low, high) = ([-15.0, 7.0], [15.0, 25.0]);
        let fence = self.chance.one(&["fence_rail", "fence_wattle", "wall_dry"]);
        self.row(fence, f, low, [high[0], low[1]], Some(7), 0.0);
        self.row(fence, f, [high[0], low[1]], high, None, 0.0);
        self.row(fence, f, high, [low[0], high[1]], None, 0.04);
        self.row(fence, f, [low[0], high[1]], low, None, 0.0);
        let crops = [
            "row_cabbages",
            "row_carrots",
            "row_beans",
            "row_pumpkins",
            "hay_sheaves",
        ];
        for line in 0..4 {
            let crop = self.chance.one(&crops);
            for i in 0..5 {
                let at = [-11.5 + f64::from(i) * 5.0, 10.0 + f64::from(line) * 4.0];
                self.try_put(crop, f, at, 0.0, 1.0);
            }
        }
        self.try_put("scarecrow", f, [12.5, 16.0], 180.0, 1.0);
        for i in 0..8 {
            let tree = self
                .chance
                .one(&["tree_apple", "tree_plum", "tree_apple_young"]);
            let at = [
                -22.0 - f64::from(i % 2) * 6.0,
                -8.0 + f64::from(i / 2) * 6.5,
            ];
            let yaw = self.chance.range(0.0, 360.0);
            self.try_put(tree, f, at, yaw, 1.0);
        }
        self.try_put("beehives", f, [-19.0, 20.0], 90.0, 1.0);
    }

    fn hamlet(&mut self, f: Frame) {
        let houses = [
            "cottage",
            "house_stone",
            "house_thatched",
            "cottage",
            "house_tall",
            "house",
            "stable",
        ];
        for (i, house) in houses.iter().enumerate() {
            let angle = i as f64 / houses.len() as f64 * 360.0;
            let (sin, cos) = angle.to_radians().sin_cos();
            let away = 18.0 + 2.5 * (i % 2) as f64;
            // The doors look to the middle.
            self.try_put(house, f, [sin * away, cos * away], angle + 180.0, 1.0);
        }
        self.try_put("well", f, [0.0, 0.0], 0.0, 1.0);
        for (name, at, yaw) in [
            ("market_stall", [7.0, 4.0], -120.0),
            ("bench", [-5.0, 3.0], 120.0),
            ("bench", [-4.0, -5.0], 40.0),
            ("hay_wagon", [6.0, -8.0], 30.0),
            ("barrels_a", [9.0, -3.0], 0.0),
            ("crates_a", [-9.0, -1.0], 90.0),
            ("lamp_low", [3.0, 5.0], 0.0),
            ("lamp_low", [-3.0, -7.0], 0.0),
            ("firewood", [-9.0, 7.0], 45.0),
            ("tub_flowers", [2.5, -3.0], 0.0),
            ("hand_cart_sacks", [-8.0, -8.0], 200.0),
            ("chickens", [4.0, 9.0], 0.0),
        ] {
            self.try_put(name, f, at, yaw, 1.0);
        }
        for i in 0..14 {
            let angle = f64::from(i) * 25.7 + 12.0;
            let (sin, cos) = angle.to_radians().sin_cos();
            let away = self.chance.range(26.0, 33.0);
            let tree = self
                .chance
                .one(&["tree", "tree_apple", "tree_oak", "bush", "hay_rick"]);
            self.try_put(tree, f, [sin * away, cos * away], angle, 1.0);
        }
    }

    fn fishers(&mut self, f: Frame) {
        for (i, x) in [-21.0, -7.0, 7.0, 21.0].into_iter().enumerate() {
            self.try_put("fisher_hut", f, [x, -14.0], (i % 3) as f64 * 5.0 - 5.0, 1.0);
        }
        for (name, at, yaw) in [
            ("smokehouse", [24.0, 2.0], -90.0),
            ("boathouse", [0.0, 20.0], 0.0),
            ("well", [-3.0, 0.0], 0.0),
            ("fish_rack", [8.0, 3.0], 20.0),
            ("fish_rack", [12.0, 5.0], 20.0),
            ("net_rack", [-12.0, 4.0], 90.0),
            ("net_rack", [-15.0, 8.0], 80.0),
            ("boat_upturned", [14.0, 14.0], 60.0),
            ("boat_trailer", [-14.0, 17.0], 10.0),
            ("lobster_pots", [6.0, -4.0], 0.0),
            ("crates_a", [-20.0, -6.0], 0.0),
            ("barrel", [16.0, -6.0], 0.0),
            ("lamp_low", [2.0, 6.0], 0.0),
        ] {
            self.try_put(name, f, at, yaw, 1.0);
        }
    }

    fn ruins(&mut self, f: Frame, radius: f64) {
        for i in 0..7 {
            let angle = f64::from(i) * 51.4;
            let (sin, cos) = angle.to_radians().sin_cos();
            let away = radius * self.chance.range(0.55, 0.85);
            let name = if i % 2 == 0 {
                "ruin_house"
            } else {
                "ruin_wall"
            };
            let yaw = self.chance.one(&[0.0, 90.0, 180.0, 15.0]);
            if self.try_put(name, f, [sin * away, cos * away], yaw, 1.0) {
                self.rubble(f, [sin * away, cos * away], 5.0, 4);
            }
        }
        self.try_put("statue", f, [0.0, 0.0], 30.0, 1.0);
        self.rubble(f, [0.0, 0.0], radius, 16);
    }

    fn rubble(&mut self, f: Frame, at: P, reach: f64, count: usize) {
        for _ in 0..count {
            let name = self.chance.one(&[
                "rock",
                "rock_flat",
                "rock_tall",
                "bush",
                "shrub_low",
                "crate",
                "barrel",
                "grass_tall",
                "ivy_small",
            ]);
            let name = if name == "ivy_small" {
                "shrub_round"
            } else {
                name
            };
            let (angle, away) = (
                self.chance.range(0.0, 360.0),
                self.chance.range(1.5, reach + 2.0),
            );
            let (sin, cos) = angle.to_radians().sin_cos();
            let scale = self.chance.range(0.5, 1.0);
            self.try_put(
                name,
                f,
                [at[0] + sin * away, at[1] + cos * away],
                angle,
                scale,
            );
        }
    }

    fn chapel(&mut self, f: Frame) {
        self.try_put("ruin_house", f, [0.0, -8.0], 0.0, 1.5);
        self.try_put("ruin_wall", f, [-8.0, -9.0], 90.0, 1.0);
        let stones = ["gravestone_round", "gravestone_cross", "gravestone_slab"];
        for i in 0..15 {
            let stone = self.chance.one(&stones);
            let lean = self.chance.range(-8.0, 8.0);
            let at = [-7.0 + f64::from(i % 5) * 3.4, 1.0 + f64::from(i / 5) * 3.6];
            self.try_put(stone, f, at, lean, 1.0);
        }
        let (low, high) = ([-12.0, -14.0], [12.0, 14.0]);
        self.row("wall_dry", f, low, [high[0], low[1]], None, 0.2);
        self.row("wall_dry", f, [high[0], low[1]], high, None, 0.2);
        self.row("wall_dry", f, high, [low[0], high[1]], Some(6), 0.2);
        self.row("wall_dry", f, [low[0], high[1]], low, None, 0.2);
        self.try_put("tree_oak", f, [9.0, -10.0], 0.0, 1.2);
        self.rubble(f, [0.0, -6.0], 6.0, 7);
    }

    fn camp(&mut self, f: Frame) {
        for (name, at, yaw) in [
            ("firewood_low", [0.0, 0.0], 30.0),
            ("bench_log", [0.0, 2.6], 0.0),
            ("bench_log", [2.6, -0.6], 80.0),
            ("bench_log", [-2.6, -0.6], -80.0),
            ("stall_cloth", [-6.5, -6.0], 40.0),
            ("market_stall", [6.0, -7.0], -40.0),
            ("crates_a", [8.5, -2.0], 90.0),
            ("crates_open", [-8.5, -1.0], 60.0),
            ("barrels_a", [4.0, 7.5], 0.0),
            ("sacks_stack", [-5.0, 6.5], 0.0),
            ("hand_cart", [9.0, 5.0], 130.0),
            ("firewood", [-9.5, 4.0], 90.0),
            ("banner_red", [2.5, -9.0], 0.0),
            ("chopping_block", [-7.0, 9.0], 0.0),
        ] {
            self.try_put(name, f, at, yaw, 1.0);
        }
    }

    fn fort(&mut self, f: Frame) {
        // Broken walls with a wide gap to every side: one can come from each of the areas.
        for (from, to) in [
            ([-20.0, -20.0], [-5.0, -20.0]),
            ([5.0, -20.0], [20.0, -20.0]),
        ] {
            for turn in [0.0, 90.0, 180.0, 270.0] {
                let side = Frame {
                    yaw: f.yaw + turn,
                    ..f
                };
                let step = [(to[0] - from[0]) / 2.0, 0.0];
                for i in 0..2 {
                    let at = [from[0] + step[0] * (f64::from(i) + 0.5), from[1]];
                    if self.chance.next() < 0.85 {
                        self.try_put("ruin_wall", side, at, 0.0, 0.9);
                    }
                }
            }
        }
        for at in [[-14.0, -14.0], [14.0, 13.0], [-13.0, 14.0]] {
            self.try_put("ruin_house", f, at, 45.0, 1.0);
        }
        self.camp(f);
        self.rubble(f, [0.0, 0.0], 22.0, 18);
    }

    fn stones(&mut self, f: Frame) {
        for i in 0..4 {
            let (sin, cos) = (45.0 + f64::from(i) * 90.0f64).to_radians().sin_cos();
            let at = [sin * 9.0, cos * 9.0];
            self.try_put("rock_tall", f, at, f64::from(i) * 70.0, 2.4);
        }
        for i in 0..14 {
            let angle = f64::from(i) * 25.7;
            let (sin, cos) = angle.to_radians().sin_cos();
            self.try_put("rock", f, [sin * 16.0, cos * 16.0], angle, 0.8);
        }
        self.try_put("rock_flat", f, [0.0, 0.0], 0.0, 1.3);
    }

    fn den(&mut self, f: Frame) {
        for i in 0..9 {
            // Open to the south, where the way in is.
            let angle = 60.0 + f64::from(i) * 30.0;
            let (sin, cos) = angle.to_radians().sin_cos();
            let away = self.chance.range(11.0, 14.0);
            let name = self.chance.one(&["rock_ledge", "rock_ledge", "rock_tall"]);
            let scale = self.chance.range(1.0, 1.5);
            self.try_put(name, f, [sin * away, cos * away], angle, scale);
        }
        self.rubble(f, [0.0, 0.0], 14.0, 10);
    }

    fn inn(&mut self, f: Frame) {
        for (name, at, yaw) in [
            ("tavern", [0.0, 9.0], 180.0),
            ("stable", [-15.0, 3.0], 90.0),
            ("well", [7.0, -4.0], 0.0),
            ("table_round", [-3.0, -2.0], 0.0),
            ("bench", [-5.5, -2.0], 90.0),
            ("hitching_rail", [-9.0, -6.0], 0.0),
            ("barrels_stack", [10.0, 2.0], 90.0),
            ("lamp_iron", [4.0, -7.0], 0.0),
            ("hay_wagon", [-9.0, 14.0], 20.0),
        ] {
            self.try_put(name, f, at, yaw, 1.0);
        }
    }

    fn quarry(&mut self, f: Frame) {
        for i in 0..12 {
            let angle = -100.0 + f64::from(i) * 18.0;
            let (sin, cos) = angle.to_radians().sin_cos();
            let away = self.chance.range(14.0, 21.0);
            let scale = self.chance.range(1.1, 1.8);
            self.try_put("rock_ledge", f, [sin * away, cos * away], angle, scale);
        }
        for (name, at, yaw) in [
            ("sledge", [0.0, 0.0], 20.0),
            ("crates_a", [-5.0, -4.0], 0.0),
            ("hand_cart", [5.0, -5.0], 60.0),
            ("ladder", [-8.0, 3.0], 0.0),
            ("wheels_stacked", [7.0, 2.0], 0.0),
            ("firewood_roofed", [-6.0, -9.0], 180.0),
        ] {
            self.try_put(name, f, at, yaw, 1.0);
        }
        self.rubble(f, [0.0, 4.0], 13.0, 14);
    }

    fn mill(&mut self, f: Frame) {
        if self.try_put("mill", f, [0.0, 0.0], -30.0, 1.0) {
            // As the sails hang on the mill of the town.
            let at = [f.at[0] - 1.675, f.at[1] + 2.901];
            let n = self.put("mill_sails", at, -30.0, 1.0, Some(f.group));
            let under = self.ground.height(f.at) - self.ground.height(at);
            self.map.things[n].lift = tidy(10.214 + under, 1000.0);
        }
        self.try_put("sacks_stack", f, [5.5, 2.0], 0.0, 1.0);
        self.try_put("hand_cart_sacks", f, [6.0, 6.0], 40.0, 1.0);
        self.try_put("wheelbarrow", f, [-6.0, 1.0], 80.0, 1.0);
    }

    /// Forests, clearings, meadows and rocks.
    pub fn nature(&mut self) {
        let seed = self.seed;
        let forest = |at: P| {
            let wide = noise(seed + 30, at, 230.0) + 0.45 * noise(seed + 31, at, 70.0);
            let clearing = smooth(0.25, 0.55, noise(seed + 32, at, 48.0));
            let edge = (0..2)
                .map(|k| at[k].min(SIDE - at[k]))
                .fold(f64::INFINITY, f64::min);
            let rim = 0.35 * (1.0 - smooth(10.0, 60.0, edge));
            smooth(0.05, 0.32, wide + rim) * (1.0 - 0.85 * clearing)
        };
        let step = 6.2;
        let count = ((SIDE + 40.0) / step) as i32;
        for j in 0..count {
            for i in 0..count {
                let spread = step * 0.42;
                let at = [i, j].map(|v| -20.0 + (f64::from(v) + 0.5) * step);
                let at = at.map(|v| v + self.chance.range(-spread, spread));
                let [kind, sort, size, turn] = [0; 4].map(|_| self.chance.next());
                // The town has its own plants, and nothing grows in the sand.
                if from_town(at) < 5.0 || at[1] > COAST - 9.0 {
                    continue;
                }
                let (road, water) = (self.road(at), self.water(at));
                if road < 4.6 || water < 1.6 {
                    continue;
                }
                let place = PLACES.iter().map(|p| far(p.at, at) - p.radius);
                let place = place.fold(f64::INFINITY, f64::min);
                if place < 0.0 {
                    continue;
                }
                let thick = forest(at) * smooth(0.0, 14.0, place + 4.0) * smooth(4.0, 9.0, road);
                let slope = self.ground.slope(at);
                let height = self.ground.height(at);
                let yaw = turn * 360.0;
                let name = if slope > 0.45 && kind < 0.10 + 0.5 * (slope - 0.45) {
                    self.chance
                        .one(&["rock_ledge", "rock_tall", "rock", "rock_flat"])
                } else if kind < 0.60 * thick && slope < 0.75 {
                    // Conifers in the hills, leaves in the valleys, mixed in between.
                    let dark = smooth(13.0, 24.0, height) * 0.85 + 0.3 * noise(seed + 33, at, 90.0);
                    if sort < dark {
                        "tree_conifer"
                    } else if sort < dark + (1.0 - dark) * 0.35 {
                        "tree_oak"
                    } else {
                        "tree"
                    }
                } else if kind < 0.60 * thick + 0.17 * thick + 0.028 {
                    self.chance
                        .one(&["bush", "shrub_low", "shrub_low", "shrub_round", "bush"])
                } else if kind > 0.988 {
                    self.chance.one(&["rock", "rock_flat", "rock_tall"])
                } else if kind > 0.984 {
                    self.chance
                        .one(&["tree", "tree_oak", "tree_oak", "tree_conifer"])
                } else if kind > 0.94 && thick < 0.3 && noise(seed + 34, at, 60.0) > 0.1 {
                    self.chance.one(&[
                        "flowers_red",
                        "flowers_blue",
                        "patch_poppy",
                        "patch_daisy",
                        "patch_bluebell",
                        "grass_tall",
                    ])
                } else if water < 6.0 && kind > 0.7 {
                    self.chance
                        .one(&["grass_tall", "grass_tall", "rock_flat", "shrub_low"])
                } else {
                    continue;
                };
                let scale = if name.starts_with("tree") {
                    0.8 + size * 0.6
                } else {
                    0.7 + size * 0.6
                };
                let reach = self.kinds.get(name).map_or(0.0, |k| k.1) * scale;
                if self.is_open(at, reach + 0.6) && road > reach + 3.0 {
                    self.put(name, at, yaw, scale, None);
                }
            }
        }
    }

    pub fn finish(self) -> anyhow::Result<MapFile> {
        self.map.things.last().context("nothing was built")?;
        Ok(self.map)
    }
}
