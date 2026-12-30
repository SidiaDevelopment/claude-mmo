//! Brushes for the ground: what lies on it, where grass grows, and how high it is.
//!
//! A stroke is worked out from the pictures as they were when it began, so that going over
//! the same place twice within a stroke paints it once. Only shaping adds up, for as long as
//! the button is held.

use std::collections::HashMap;

use gamedata::map::painted::{depth_of, of_depth, of_free, REACH};
use gamedata::map::pictures::Pictures;
use gamedata::Heightfield;

use super::shapes::Place;

/// What a brush does to the surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paint {
    Cobbles,
    Earth,
    Grass,
    /// Nothing grows, whatever lies there.
    Bare,
    Grow,
}

/// What a brush does to the height.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Raise,
    Lower,
    Smooth,
    Flatten,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Paint,
    Shape,
}

impl Paint {
    pub const ALL: [(Self, &'static str, &'static str); 5] = [
        (Self::Cobbles, "Cobbles", "Paved with stones"),
        (Self::Earth, "Earth", "Trodden earth, like a path"),
        (Self::Grass, "Grass", "Takes stones and earth away"),
        (
            Self::Bare,
            "No grass",
            "Nothing grows there, as under a thing",
        ),
        (
            Self::Grow,
            "Grass grows",
            "Also close to things, up to where they stand",
        ),
    ];
}

impl Shape {
    pub const ALL: [(Self, &'static str, &'static str); 4] = [
        (Self::Raise, "Raise", "With Shift it lowers"),
        (Self::Lower, "Lower", "With Shift it raises"),
        (Self::Smooth, "Smooth", "Evens out bumps and steps"),
        (
            Self::Flatten,
            "Flatten",
            "All to one height: that where the stroke begins, or a fixed one",
        ),
    ];

    /// With Shift.
    pub fn turned(self) -> Self {
        match self {
            Self::Raise => Self::Lower,
            Self::Lower => Self::Raise,
            other => other,
        }
    }
}

/// How a brush is set.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tip {
    /// Metres from its middle to its edge.
    pub radius: f32,
    /// 0 to 1.
    pub strength: f32,
    /// 0: a sharp edge, 1: it fades from the middle on.
    pub softness: f32,
}

pub const RADIUS: std::ops::RangeInclusive<f32> = 0.25..=30.0;

pub struct Brushes {
    /// None: the mouse chooses and moves things.
    pub mode: Option<Mode>,
    pub paint: Paint,
    pub shape: Shape,
    pub painting: Tip,
    pub shaping: Tip,
    /// To flatten to; None: the height where the stroke begins.
    pub level: Option<f32>,
}

impl Default for Brushes {
    fn default() -> Self {
        Self {
            mode: None,
            paint: Paint::Cobbles,
            shape: Shape::Raise,
            painting: Tip {
                radius: 1.5,
                strength: 1.0,
                softness: 0.0,
            },
            shaping: Tip {
                radius: 4.0,
                strength: 0.4,
                softness: 0.8,
            },
            level: None,
        }
    }
}

impl Brushes {
    /// That of the mode that is on.
    pub fn tip(&mut self) -> Option<&mut Tip> {
        match self.mode? {
            Mode::Paint => Some(&mut self.painting),
            Mode::Shape => Some(&mut self.shaping),
        }
    }

    /// A step larger or smaller.
    pub fn resize(&mut self, larger: bool) {
        if let Some(tip) = self.tip() {
            let factor: f32 = if larger { 1.25 } else { 0.8 };
            let radius = (tip.radius * factor * 20.0).round() / 20.0;
            tip.radius = radius.clamp(*RADIUS.start(), *RADIUS.end());
        }
    }
}

/// So far outside of a stroke nobody sees a difference: edges have ended there.
const EDGE: f32 = 1.25;
/// The same for grass, which is shorter near things.
const MEADOW: f32 = 1.5;
/// Metres in a second at full strength.
const RISE: f32 = 4.0;
/// How quickly it becomes smooth or flat at full strength: a part of the way in a second.
const SETTLE: f32 = 9.0;
/// Where feet are more than this above the drawn ground there is a deck, which belongs to
/// a thing: a floor is lower.
const DECK: f32 = 0.1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Work {
    Paint(Paint),
    /// With the height to flatten to.
    Shape(Shape, f32),
}

pub struct Stroke {
    pub tag: u64,
    pub work: Work,
    tip: Tip,
    /// The heights that a picture can hold.
    range: [f32; 2],
    start: Pictures,
    /// As it is now.
    pub now: Pictures,
    /// Where the brush was last.
    last: Option<Place>,
    /// Metres from each place to the stroke.
    away: Squares<f32>,
    /// The heights without the steps of the pictures, or slow changes would get lost in
    /// them.
    heights: Squares<Height>,
}

#[derive(Clone, Copy)]
struct Height {
    walked: f32,
    drawn: f32,
}

/// Something for each place that a stroke has come to: the others take no room and no time,
/// however large the map is.
struct Squares<T>(HashMap<[usize; 2], Vec<T>>);

/// Places along each side of a square.
const SIDE: usize = 32;

impl<T: Copy> Squares<T> {
    fn new() -> Self {
        Self(HashMap::new())
    }

    fn get(&self, [i, j]: [usize; 2]) -> Option<T> {
        let square = self.0.get(&[i / SIDE, j / SIDE])?;
        square.get(j % SIDE * SIDE + i % SIDE).copied()
    }

    /// `first`: what a place has that was not come to yet.
    fn at(&mut self, [i, j]: [usize; 2], first: impl Fn([usize; 2]) -> T) -> &mut T {
        let square = [i / SIDE, j / SIDE];
        let places = self.0.entry(square).or_insert_with(|| {
            let of = |k: usize| [square[0] * SIDE + k % SIDE, square[1] * SIDE + k / SIDE];
            (0..SIDE * SIDE).map(|k| first(of(k))).collect()
        });
        &mut places[j % SIDE * SIDE + i % SIDE]
    }
}

/// 0 to 1 without corners.
fn smooth(part: f32) -> f32 {
    let part = part.clamp(0.0, 1.0);
    part * part * (3.0 - 2.0 * part)
}

fn distance(a: Place, b: Place) -> f32 {
    let (x, z) = (a[0] - b[0], a[1] - b[1]);
    (x * x + z * z).sqrt()
}

/// From a place to the nearest of a line.
fn to_line(at: Place, from: Place, to: Place) -> f32 {
    let (dx, dz) = (to[0] - from[0], to[1] - from[1]);
    let along = (at[0] - from[0]) * dx + (at[1] - from[1]) * dz;
    let part = (along / (dx * dx + dz * dz).max(1e-9)).clamp(0.0, 1.0);
    distance(at, [from[0] + part * dx, from[1] + part * dz])
}

/// The columns and rows of a grid around a line.
fn cells(grid: &Heightfield, from: Place, to: Place, far: f32) -> [std::ops::Range<usize>; 2] {
    let (min, _) = grid.bounds();
    let next = grid.position(1, 1);
    [0, 1].map(|i| {
        let cell = next[i] - min[i];
        let place = |v: f32| ((v - min[i]) / cell).clamp(0.0, grid.size()[i] as f32);
        let low = place(from[i].min(to[i]) - far).floor() as usize;
        let high = place(from[i].max(to[i]) + far).ceil() as usize;
        low..(high + 1).min(grid.size()[i])
    })
}

impl Tip {
    /// How much a place feels of it when its height is changed, by how far away it is.
    fn weight(&self, away: f32) -> f32 {
        let soft = (self.radius * self.softness).max(1e-3);
        smooth((self.radius - away) / soft)
    }

    /// How a place looks after a stroke that went by so far away.
    fn paint(&self, paint: Paint, old: [u8; 3], away: f32) -> [u8; 3] {
        let slope = 1.0 / (1.0 + 2.0 * self.softness);
        let inside = (self.radius - away) * slope;
        let mut new = old;
        if matches!(paint, Paint::Bare | Paint::Grow) {
            if away > self.radius + MEADOW {
                return old;
            }
            new[2] = if paint == Paint::Bare {
                let left = (1.0 - self.strength).max(-inside);
                old[2].min(of_free(left.max(0.0)))
            } else {
                let most = REACH * self.strength;
                old[2].max(of_free(inside.min(most).max(0.0)))
            };
            return new;
        }
        if inside < -EDGE {
            return old;
        }
        // With less strength there are gaps in it.
        let most = if self.strength >= 1.0 {
            REACH
        } else {
            1.8 * self.strength - 0.8
        };
        let put = inside.min(most);
        let on = |old: u8| of_depth(depth_of(old).max(put));
        let off = |old: u8| of_depth(depth_of(old).min(-put));
        match paint {
            Paint::Cobbles => new[0] = on(old[0]),
            Paint::Earth => {
                new[0] = off(old[0]);
                new[1] = on(old[1]);
            }
            _ => {
                new[0] = off(old[0]);
                new[1] = off(old[1]);
            }
        }
        new
    }
}

impl Stroke {
    /// None: the map has no picture for it. `range`: see [`Heightfield::from_png`].
    pub fn begin(
        tag: u64,
        work: Work,
        tip: Tip,
        start: &Pictures,
        range: [f32; 2],
    ) -> Option<Self> {
        let has_picture = match work {
            Work::Paint(_) => start.is_painted(),
            Work::Shape(..) => start.has_heights(),
        };
        has_picture.then(|| Self {
            tag,
            work,
            tip,
            range,
            start: start.clone(),
            now: start.clone(),
            last: None,
            away: Squares::new(),
            heights: Squares::new(),
        })
    }

    /// The height that the ground had when it began: the brush does not climb up what it
    /// has just raised.
    pub fn height(&self, x: f32, z: f32) -> f32 {
        self.start.height_at(x, z)
    }

    /// Goes on to a place. `seconds`: since the last time.
    pub fn go(&mut self, to: Place, seconds: f32) {
        let from = self.last.replace(to).unwrap_or(to);
        match self.work {
            Work::Paint(paint) => self.paint(paint, from, to),
            Work::Shape(shape, level) => {
                // Evenly along the way, however few pictures there were on it.
                let steps = (distance(from, to) / (self.tip.radius * 0.3))
                    .ceil()
                    .max(1.0);
                for i in 1..=(steps as usize).min(200) {
                    let part = i as f32 / steps;
                    let at = [0, 1].map(|k| from[k] + part * (to[k] - from[k]));
                    self.press(shape, level, at, seconds / steps);
                }
                self.write(from, to);
            }
        }
    }

    fn paint(&mut self, paint: Paint, from: Place, to: Place) {
        let Some(grid) = self.start.grid() else {
            return;
        };
        let far = self.tip.radius + EDGE * (1.0 + 2.0 * self.tip.softness);
        let [across, along] = cells(grid, from, to, far.max(self.tip.radius + MEADOW));
        for j in along {
            for i in across.clone() {
                let away = to_line(grid.position(i, j), from, to);
                let nearest = self.away.at([i, j], |_| f32::INFINITY);
                if away >= *nearest {
                    continue;
                }
                *nearest = away;
                if let Some(old) = self.start.pixel([i, j]) {
                    let new = self.tip.paint(paint, old, away);
                    if self.now.pixel([i, j]) != Some(new) {
                        self.now.set_pixel([i, j], new);
                    }
                }
            }
        }
    }

    /// Changes the heights around a place for a moment.
    fn press(&mut self, shape: Shape, level: f32, at: Place, seconds: f32) {
        let Some(grid) = self.start.grid() else {
            return;
        };
        let [columns, rows] = grid.size();
        let radius = self.tip.radius;
        let [across, along] = cells(grid, at, at, radius);
        // Of what is seen; without a picture of it that is where one walks.
        let start = |at: [usize; 2]| Height {
            walked: self.start.walked(at),
            drawn: self.start.drawn(at),
        };
        let seen = |at: [usize; 2]| self.heights.get(at).unwrap_or_else(|| start(at)).drawn;
        let cell = grid.position(1, 0)[0] - grid.position(0, 0)[0];
        let near = ((radius * 0.35 / cell).round() as isize).max(1);
        let around = |i: usize, j: usize| {
            let mut sum = 0.0;
            for (di, dj) in [
                (-1, 0),
                (1, 0),
                (0, -1),
                (0, 1),
                (-1, -1),
                (1, -1),
                (-1, 1),
                (1, 1),
            ] {
                for near in [near, (near + 1) / 2] {
                    let i = (i as isize + di * near).clamp(0, columns as isize - 1) as usize;
                    let j = (j as isize + dj * near).clamp(0, rows as isize - 1) as usize;
                    sum += seen([i, j]);
                }
            }
            sum / 16.0
        };
        let strength = self.tip.strength;
        let mut changes = Vec::new();
        for j in along {
            for i in across.clone() {
                let weight = self.tip.weight(distance(grid.position(i, j), at));
                if weight <= 0.0 {
                    continue;
                }
                let towards = |to: f32| {
                    let part = 1.0 - (-SETTLE * strength * weight * seconds).exp();
                    (to - seen([i, j])) * part
                };
                let by = match shape {
                    Shape::Raise => RISE * strength * weight * seconds,
                    Shape::Lower => -RISE * strength * weight * seconds,
                    Shape::Smooth => towards(around(i, j)),
                    Shape::Flatten => towards(level),
                };
                changes.push(([i, j], by));
            }
        }
        let [low, high] = self.range;
        for (at, by) in changes {
            let place = self.heights.at(at, start);
            let above = place.walked - place.drawn;
            let mut height = (place.drawn + by).clamp(low, high);
            if above > DECK {
                // The deck of a bridge stays, and the ground stays below it.
                height = height.min(place.walked - DECK - 0.01);
            } else {
                place.walked = (height + above).clamp(low, high);
            }
            place.drawn = height;
        }
    }

    /// Puts the heights into the pictures.
    fn write(&mut self, from: Place, to: Place) {
        let Some(grid) = self.start.grid() else {
            return;
        };
        let [across, along] = cells(grid, from, to, self.tip.radius);
        for j in along {
            for i in across.clone() {
                // Places that were not come to are as they were.
                if let Some(height) = self.heights.get([i, j]) {
                    self.now.set_walked([i, j], height.walked, self.range);
                    self.now.set_drawn([i, j], height.drawn, self.range);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gamedata::map::painted::{Painted, Surface};
    use gamedata::{Terrain, TerrainConfig};

    use super::*;

    const RANGE: [f32; 2] = [-10.0, 20.0];

    /// 20 m of grass at the height 0 with a deck a metre above it in one corner.
    fn yard() -> Pictures {
        let size = [81, 81];
        let field = |deck: f32| {
            let mut field =
                Heightfield::new([-10.0; 2], [10.0; 2], size, vec![0.0; 81 * 81]).unwrap();
            for index in 0..81 * 81 {
                let is_deck = index % 81 < 12 && index / 81 < 12;
                field.set(index, if is_deck { deck } else { 0.0 }, RANGE);
            }
            field
        };
        let rules = TerrainConfig::default();
        Pictures::new(
            Some(Arc::new(Terrain::new(field(1.0), None, &rules))),
            Some(Arc::new(Painted {
                ground: field(0.0),
                surface: Surface::of(size, vec![[0, 0, 255]; 81 * 81]),
            })),
        )
    }

    fn tip(radius: f32) -> Tip {
        Tip {
            radius,
            strength: 1.0,
            softness: 0.0,
        }
    }

    fn painted(work: Paint, tip: Tip, start: &Pictures, way: &[Place]) -> Pictures {
        let mut stroke = Stroke::begin(1, Work::Paint(work), tip, start, RANGE).unwrap();
        for at in way {
            stroke.go(*at, 0.02);
        }
        stroke.now
    }

    #[test]
    fn a_stroke_lays_a_path_of_its_width() {
        let start = yard();
        let way = [[-5.0, 0.0], [0.0, 0.0], [5.0, 0.0]];
        let path = painted(Paint::Earth, tip(1.5), &start, &way);
        let depth = |pictures: &Pictures, at| pictures.flat().painted.unwrap().depths(at);
        assert!((depth(&path, [0.0, 0.0]).1 - 1.5).abs() < 0.05);
        assert!(depth(&path, [2.0, 1.5]).1.abs() < 0.05);
        assert!(depth(&path, [2.0, 2.3]).1 < -0.7);
        // The same way back and forth, or with other steps, is the same path.
        let again = [[5.0, 0.0], [-5.0, 0.0], [5.0, 0.0]];
        let again = painted(Paint::Earth, tip(1.5), &start, &again);
        assert!(path.changes(&again).is_empty());
        // Stones over it, and grass over both.
        let paved = painted(Paint::Cobbles, tip(1.0), &path, &[[0.0, 0.0]]);
        assert!(depth(&paved, [0.0, 0.0]).0 > 0.9 && depth(&paved, [0.0, 0.0]).1 > 0.9);
        let earth = painted(Paint::Earth, tip(1.5), &paved, &[[0.0, 0.0]]);
        assert!(depth(&earth, [0.0, 0.0]).0 < -0.9);
        let grass = painted(Paint::Grass, tip(1.5), &paved, &[[0.0, 0.0]]);
        let (stones, earth) = depth(&grass, [0.0, 0.0]);
        assert!(stones < -0.9 && earth < -0.9);
        assert!(depth(&grass, [4.0, 0.0]).1 > 1.0);
        // Half of the strength covers less.
        let half = Tip {
            strength: 0.5,
            ..tip(1.5)
        };
        let thin = painted(Paint::Cobbles, half, &start, &[[0.0, 0.0]]);
        assert!(depth(&thin, [0.0, 0.0]).0.abs() < 0.2);
    }

    #[test]
    fn grass_is_kept_away_and_grows_again() {
        let start = yard();
        let free = |pictures: &Pictures, at| pictures.flat().painted.unwrap().free(at);
        let bare = painted(Paint::Bare, tip(1.0), &start, &[[0.0, 0.0]]);
        assert_eq!(free(&bare, [0.0, 0.5]), 0.0);
        assert!((free(&bare, [0.0, 2.0]) - 1.0).abs() < 0.05);
        assert!(free(&bare, [0.0, 4.0]) > 3.9);
        let again = painted(Paint::Grow, tip(2.0), &bare, &[[0.0, 0.0]]);
        assert!(free(&again, [0.0, 0.0]) > 1.9);
        let changes = start.changes(&bare);
        assert!(changes.cover.is_none() && changes.heights.is_none());
    }

    #[test]
    fn the_ground_is_raised_smoothed_and_made_flat() {
        let start = yard();
        let shaped = |shape, level, start: &Pictures, at, times| {
            let soft = Tip {
                softness: 1.0,
                ..tip(3.0)
            };
            let work = Work::Shape(shape, level);
            let mut stroke = Stroke::begin(1, work, soft, start, RANGE).unwrap();
            for _ in 0..times {
                stroke.go(at, 0.02);
            }
            stroke.now
        };
        let walk = |pictures: &Pictures, x, z| pictures.height_at(x, z);
        let hill = shaped(Shape::Raise, 0.0, &start, [3.0, 3.0], 50);
        let top = walk(&hill, 3.0, 3.0);
        assert!((top - RISE).abs() < 0.05, "{top}");
        assert!((0.5..top).contains(&walk(&hill, 4.5, 3.0)));
        assert!(walk(&hill, 6.1, 3.0).abs() < 1e-3);
        // Where one walks and what is drawn stay together.
        let drawn = hill.drawn_at(3.0, 3.0);
        assert!((drawn - top).abs() < 1e-3);
        let lower = walk(&shaped(Shape::Smooth, 0.0, &hill, [3.0, 3.0], 25), 3.0, 3.0);
        assert!(lower < top - 0.3, "{lower}");
        let flat = shaped(Shape::Flatten, 1.5, &hill, [3.0, 3.0], 200);
        assert!((walk(&flat, 3.0, 3.0) - 1.5).abs() < 0.01);
        // A deck stays where it is; the ground does not come up through it.
        let under = shaped(Shape::Raise, 0.0, &start, [-9.0, -9.0], 100);
        assert_eq!(walk(&under, -9.5, -9.5), walk(&start, -9.5, -9.5));
        let ground = under.drawn_at(-9.5, -9.5);
        assert!((0.8..0.95).contains(&ground), "{ground}");
        // Nothing gets higher than the picture can say.
        let most = shaped(Shape::Raise, 0.0, &start, [3.0, 3.0], 2000);
        assert_eq!(walk(&most, 3.0, 3.0), RANGE[1]);
    }
}
