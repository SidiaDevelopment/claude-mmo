//! Where waves hit something: rocks, posts, hulls. For each such [`WaterObstacle`] it
//! remembers when crests came, from which the shader draws foam that goes with them,
//! and throws up spray. All of it follows from the waves and fixed steps of time, so
//! everybody sees the same splash at the same moment, whenever they came.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec2, Vec3, Vec4};

use super::waves::smoothstep;
use super::{Sea, Water, WaterQuality, Waves};
use crate::particles::{ParticleSprite, ParticleStyle, ParticleSystem};
use crate::{Color, MeshData};

/// Seconds between two looks at the sea.
const STEP: f64 = 0.25;
/// Foam that is this many steps old is still drawn...
const OLDEST: usize = 14;
/// ...and is what is left of crests of so many steps before that.
const FADES: usize = 14;
/// Seconds after which a third of the foam is left.
const LASTS: f32 = 1.5;
/// How many the shader knows at once: those next to the camera. More would not fit
/// into the 16 KB that every graphics card allows, nor into the numbers of the cells.
pub(crate) const MOST: usize = 250;
/// Of the map that says which of them are near a place.
pub(crate) const CELLS: usize = 128;
pub(crate) const CELL: f32 = 2.0;
/// Metres around an obstacle in which there can be foam of it, also behind it.
const AROUND: f32 = 1.3;
const BEHIND: f32 = 3.2;
/// And up and down with the waves, for telling whether that is in view.
const HIGH: f32 = 3.0;
/// Spray further away is not worth its particles.
const SPRAY_FAR: f32 = 90.0;
/// No splash lasts longer, in seconds.
const SPRAY_LASTS: f64 = 2.5;
/// Hulls at one time that keep their inside dry.
pub(crate) const HULLS: usize = 4;

/// Something that stands in the water, or floats on it, as seen from above at the
/// height of the calm surface: a line with round ends. The waves do not change
/// because of it; there is only foam and spray where they hit it. For
/// [`Water::obstacles`] and [`Context::water_obstacle`](crate::Context::water_obstacle).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WaterObstacle {
    /// Middle on the map, X and Z.
    pub center: Vec2,
    /// From the middle to where the round end begins; zero is a circle.
    pub half: Vec2,
    /// Half of its width.
    pub radius: f32,
    /// How much foam there is around it, 0 to 1.
    pub foam: f32,
    /// How much spray is thrown up: 1 for a steep rock, 0 for a post.
    pub spray: f32,
}

impl WaterObstacle {
    /// Cuts a model at the height of the water: each part of it that stands on its
    /// own there is an obstacle, such as every post of a pier. `transform`: what the
    /// model is drawn with. Things thinner than a hand are left out.
    pub fn from_mesh(
        mesh: &MeshData,
        transform: Mat4,
        level: f32,
        foam: f32,
        spray: f32,
    ) -> Vec<Self> {
        /// Parts have to be this thick to matter, and are looked at this far above
        /// and below the surface.
        const THIN: f32 = 0.07;
        const BAND: f32 = 0.12;
        let world: Vec<Vec3> = mesh
            .vertices
            .iter()
            .map(|v| transform.transform_point3(Vec3::from(v.position)))
            .collect();
        // Vertices at the same place belong together, whatever their normals are.
        let mut names: HashMap<[i32; 3], usize> = HashMap::new();
        let mut parents: Vec<usize> = Vec::new();
        fn root(parents: &mut [usize], mut i: usize) -> usize {
            while parents[i] != i {
                parents[i] = parents[parents[i]];
                i = parents[i];
            }
            i
        }
        let mut found: Vec<(usize, Vec2)> = Vec::new();
        for corners in mesh.indices.as_chunks::<3>().0 {
            let at = corners.map(|i| world.get(i as usize).copied());
            let [Some(a), Some(b), Some(c)] = at else {
                continue;
            };
            let (low, high) = (a.min(b).min(c).y - level, a.max(b).max(c).y - level);
            if !(low <= BAND && high >= -BAND) {
                continue;
            }
            let ids = [a, b, c].map(|p| {
                let key = (p * 500.0).round().to_array().map(|v| v as i32);
                *names.entry(key).or_insert_with(|| {
                    parents.push(parents.len());
                    parents.len() - 1
                })
            });
            let first = root(&mut parents, ids[0]);
            for id in &ids[1..] {
                let other = root(&mut parents, *id);
                parents[other] = first;
            }
            for height in [-BAND, 0.0, BAND] {
                for (p, q) in [(a, b), (b, c), (c, a)] {
                    let (up, down) = (p.y - level - height, q.y - level - height);
                    if (up < 0.0) != (down < 0.0) {
                        let at = p.lerp(q, up / (up - down));
                        found.push((ids[0], Vec2::new(at.x, at.z)));
                    }
                }
            }
        }
        let mut parts: HashMap<usize, Vec<Vec2>> = HashMap::new();
        for (id, at) in found {
            parts.entry(root(&mut parents, id)).or_default().push(at);
        }
        let around = |points: &Vec<Vec2>| Self::around(points, foam, spray);
        let mut all: Vec<Self> = parts.values().filter_map(around).collect();
        all.retain(|o| o.radius >= THIN);
        // In an order that does not depend on the map above.
        all.sort_by(|a, b| {
            let (a, b) = (a.center, b.center);
            a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y))
        });
        all
    }

    /// The outline of a boat, for [`Context::water_obstacle`](crate::Context::water_obstacle).
    /// `rim`: from [`boat_rim`](crate::boat_rim).
    pub fn from_rim(rim: &[Vec3], foam: f32) -> Option<Self> {
        let points: Vec<Vec2> = rim.iter().map(|p| Vec2::new(p.x, p.z)).collect();
        let mut hull = Self::around(&points, foam, 0.0)?;
        // At the water line it is narrower than at its rim.
        hull.radius *= 0.92;
        Some(hull)
    }

    fn around(points: &[Vec2], foam: f32, spray: f32) -> Option<Self> {
        if points.len() < 3 {
            return None;
        }
        // The turn in which the box around it is the smallest.
        let boxed = |turn: usize| {
            let along = Vec2::from_angle(turn as f32 * std::f32::consts::PI / 24.0);
            let (mut low, mut high) = (Vec2::INFINITY, Vec2::NEG_INFINITY);
            for point in points {
                let at = Vec2::new(point.dot(along), point.dot(along.perp()));
                (low, high) = (low.min(at), high.max(at));
            }
            (along, low, high)
        };
        let area = |b: &(Vec2, Vec2, Vec2)| ((b.2 - b.1).x + 0.05) * ((b.2 - b.1).y + 0.05);
        let (along, low, high) = (0..12)
            .map(boxed)
            .min_by(|a, b| area(a).total_cmp(&area(b)))?;
        let (middle, half) = ((low + high) * 0.5, (high - low) * 0.5);
        let (way, long, radius) = if half.x > half.y {
            (along, half.x, half.y)
        } else {
            (along.perp(), half.y, half.x)
        };
        Some(Self {
            center: along * middle.x + along.perp() * middle.y,
            half: way * (long - radius),
            radius,
            foam,
            spray,
        })
    }

    fn is_finite(&self) -> bool {
        self.center.is_finite()
            && self.half.is_finite()
            && (0.0..1000.0).contains(&self.radius)
            && self.foam.is_finite()
            && self.spray.is_finite()
    }

    /// The same, moved with a model that floats.
    fn moved(&self, transform: Mat4) -> Self {
        let flat = |v: Vec3| Vec2::new(v.x, v.z);
        let upright = |v: Vec2| Vec3::new(v.x, 0.0, v.y);
        Self {
            center: flat(transform.transform_point3(upright(self.center))),
            half: flat(transform.transform_vector3(upright(self.half))),
            ..*self
        }
    }
}

/// An obstacle for the shader, `Obstacle` in `water.wgsl`.
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
#[repr(C)]
pub(crate) struct ObstacleRecord {
    /// Middle, and from there to where the round end begins.
    shape: [f32; 4],
    /// Where waves go to, radius, foam.
    way: [f32; 4],
    /// How much foam a crest made here now, half a second ago, and so on.
    foam: [[f32; 4]; 2],
}

/// Everything about one obstacle that does not change with the waves.
#[derive(Debug, Clone, Copy)]
struct Fixed {
    shape: WaterObstacle,
    /// Where waves go to.
    way: Vec2,
    along: f32,
    across: f32,
    /// The side that is hit: where they come from, but away from the stones next to it.
    out: Vec2,
    /// A place on that side.
    front: Vec2,
    /// 0 behind others or on land, 1 in the open.
    exposed: f32,
}

impl Fixed {
    fn new(shape: WaterObstacle, waves: &Waves) -> Self {
        let coast = waves.coast(shape.center);
        let open = waves.direction();
        // Close to the shore waves have turned towards it.
        let turned = (-coast.slowness).normalize_or(open);
        let way = open
            .lerp(turned, 1.0 - smoothstep(2.5, 6.0, coast.depth))
            .normalize_or(open);
        let along = shape.half.dot(way).abs() + shape.radius;
        Self {
            shape,
            way,
            along,
            across: shape.half.dot(way.perp()).abs() + shape.radius,
            out: -way,
            front: shape.center - way * along,
            exposed: 1.0,
        }
    }

    /// How far a place is from it; negative inside.
    fn distance(&self, at: Vec2) -> f32 {
        let (away, half) = (at - self.shape.center, self.shape.half);
        let part = (away.dot(half) / half.length_squared().max(1e-6)).clamp(-1.0, 1.0);
        away.distance(half * part) - self.shape.radius
    }

    /// Finds the side that is hit, and how hard, among all the others.
    fn stands_among(&mut self, others: &[Self]) {
        let mut crowd = Vec2::ZERO;
        for other in others {
            let away = self.shape.center - other.shape.center;
            let distance = away.length();
            if distance > 0.01 && distance < 2.5 {
                crowd += away / (distance * distance);
            }
        }
        self.out = (-self.way + crowd.clamp_length_max(1.2)).normalize_or(-self.way);
        let reach = self.shape.half.dot(self.out).abs() + self.shape.radius;
        self.front = self.shape.center + self.out * reach;
        // Waves run along a wall as well, but not into what is behind it.
        self.exposed = smoothstep(-0.3, 0.6, -self.out.dot(self.way));
        for other in others {
            let away = self.shape.center - other.shape.center;
            if away.length() < 0.01 {
                continue;
            }
            // In the middle of a heap nothing can be thrown up.
            self.exposed *= smoothstep(-0.25, 0.0, other.distance(self.front));
            // Behind a larger one there are smaller waves.
            let (behind, beside) = (away.dot(self.way), away.dot(self.way.perp()).abs());
            let gap = behind - self.along - other.along;
            if gap > 0.0 && gap < 4.0 {
                let covered = (other.across + self.across - beside) / (2.0 * self.across);
                self.exposed *= 1.0 - 0.7 * covered.clamp(0.0, 1.0);
            }
        }
    }

    /// Height of the surface in front of it.
    fn height(&self, sea: &Sea) -> f32 {
        sea.swell_height(self.front)
    }
}

/// How fast the water rose from one step to the next, in metres in a second.
fn rise(before: f32, now: f32) -> f32 {
    ((now - before) / STEP as f32).max(0.0)
}

/// How much foam that makes, 0 to 1.
fn foam_of(rise: f32) -> f32 {
    smoothstep(0.02, 0.30, rise)
}

/// `heights`: one for each step, the newest first. `part`: how much of the next step
/// has passed.
fn record(fixed: &Fixed, heights: impl Fn(usize) -> f32, part: f32) -> ObstacleRecord {
    let mut hits = [0.0; OLDEST + FADES + 1];
    for (i, hit) in hits.iter_mut().enumerate() {
        *hit = foam_of(rise(heights(i + 1), heights(i)));
    }
    // What is left of the last crests, at each step. Always the same number of them, so
    // that it does not matter when one began to look.
    let left = |step: usize| {
        let fades = |i: usize| hits[step + i] * (-(i as f32) * STEP as f32 / LASTS).exp();
        (0..FADES).map(fades).fold(0.0, f32::max)
    };
    // The newest step is not shown before it is over, or foam would jump.
    let at = |i: usize| left(i + 1) + (left(i) - left(i + 1)) * part;
    let much = |i: usize| at(i * 2) * fixed.exposed.sqrt();
    let shape = &fixed.shape;
    ObstacleRecord {
        shape: [shape.center.x, shape.center.y, shape.half.x, shape.half.y],
        way: [
            fixed.way.x,
            fixed.way.y,
            shape.radius,
            shape.foam.clamp(0.0, 1.0),
        ],
        foam: [
            [much(0), much(1), much(2), much(3)],
            [much(4), much(5), much(6), 0.0],
        ],
    }
}

/// All of them at the moment that is drawn.
#[derive(Default)]
pub(crate) struct Contacts {
    /// Those that float, for this frame.
    pub moving: Vec<(WaterObstacle, Mat4)>,
    known: Option<Arc<[WaterObstacle]>>,
    direction: Vec2,
    fixed: Vec<Fixed>,
    /// Heights in front of each, the newest step last.
    heights: VecDeque<Vec<f32>>,
    /// Number of the newest step.
    step: i64,
    pub records: Vec<ObstacleRecord>,
    /// Corner of the map of cells.
    pub corner: Vec2,
    /// For each cell the numbers of up to four records, plus one.
    pub cells: Vec<[u8; 4]>,
    /// Middle, half line and radius of hulls whose inside stays dry.
    pub hulls: [[f32; 8]; HULLS],
}

impl Contacts {
    /// Call once in each frame, before the particles are. `eye`: where the camera is, and
    /// whether it sees anything of a sphere: foam elsewhere is not worked out.
    pub fn update(
        &mut self,
        water: Option<&Water>,
        wind: Vec2,
        clock: f64,
        (eye, seen): (Vec3, impl Fn(Vec3, f32) -> bool),
        particles: &mut ParticleSystem,
    ) {
        let moving = std::mem::take(&mut self.moving);
        self.records.clear();
        self.hulls = [[0.0; 8]; HULLS];
        let water = water.filter(|w| w.quality != WaterQuality::Off);
        let Some(water) = water.filter(|w| !w.obstacles.is_empty() || !moving.is_empty()) else {
            if self.known.take().is_some() {
                particles.clear_splashes();
            }
            return;
        };
        let time = water.time.unwrap_or(clock);
        let time = if time.is_finite() { time } else { 0.0 };
        let waves = water.waves(wind);
        let step = (time / STEP).floor() as i64;
        let part = (time / STEP - step as f64) as f32;
        particles.set_water_time(time);
        let new = self.known.as_ref().is_none_or(|known| {
            !Arc::ptr_eq(known, &water.obstacles) || self.direction != waves.direction()
        });
        if new {
            self.learn(water, &waves);
        }
        let needed = OLDEST + FADES + 2;
        let passed = step - self.step;
        let jumped = new || !(0..needed as i64).contains(&passed);
        let from = if jumped {
            self.heights.clear();
            particles.clear_splashes();
            step - needed as i64 + 1
        } else {
            self.step + 1
        };
        for step in from..=step {
            let sea = waves.at(step as f64 * STEP);
            let heights = self.fixed.iter().map(|f| f.height(&sea)).collect();
            self.heights.push_back(heights);
        }
        while self.heights.len() > needed {
            self.heights.pop_front();
        }
        self.step = step;
        if water.quality != WaterQuality::Low {
            // A peak is only known one step later.
            let recent = (SPRAY_LASTS / STEP) as i64;
            for peak in from.max(step - recent)..=step {
                self.splash(peak - 1, time, eye, &waves, particles);
            }
        }

        // Of many only the closest.
        let flat = Vec2::new(eye.x, eye.z);
        self.corner = ((flat / CELL).floor() - CELLS as f32 * 0.5) * CELL;
        let end = self.corner + CELLS as f32 * CELL;
        let near = |o: &WaterObstacle| {
            let middle = Vec3::new(o.center.x, waves.level(), o.center.y);
            o.center.cmpgt(self.corner).all()
                && o.center.cmplt(end).all()
                && o.foam > 0.0
                && seen(middle, o.half.length() + o.radius + BEHIND + HIGH)
        };
        let mut shown: Vec<(f32, ObstacleRecord)> = Vec::new();
        for (i, fixed) in self.fixed.iter().enumerate() {
            if near(&fixed.shape) {
                let last = self.heights.len() - 1;
                let heights = |back: usize| self.heights[last - back.min(last)][i];
                let distance = fixed.shape.center.distance(flat);
                shown.push((distance, record(fixed, heights, part)));
            }
        }
        // What moves is asked for its past at the place where it is now.
        let floats = moving.iter().filter(|m| m.0.is_finite() && m.1.is_finite());
        let floats: Vec<Fixed> = floats
            .map(|(shape, at)| Fixed::new(shape.moved(*at), &waves))
            .collect();
        if !floats.is_empty() {
            let past = || {
                let times = (0..needed as i64).map(|back| (step - back) as f64 * STEP);
                times.map(|time| waves.at(time)).collect::<Vec<Sea>>()
            };
            let seas = std::cell::LazyCell::new(past);
            for (i, float) in floats.iter().enumerate() {
                let WaterObstacle {
                    center,
                    half,
                    radius,
                    ..
                } = float.shape;
                if let Some(hull) = self.hulls.get_mut(i) {
                    *hull = [center.x, center.y, half.x, half.y, radius, 0.0, 0.0, 0.0];
                }
                if near(&float.shape) {
                    let heights: Vec<f32> = seas.iter().map(|sea| float.height(sea)).collect();
                    let record = record(float, |back| heights[back.min(needed - 1)], part);
                    shown.push((center.distance(flat), record));
                }
            }
        }
        shown.sort_by(|a, b| a.0.total_cmp(&b.0));
        shown.truncate(MOST);
        self.records.extend(shown.iter().map(|s| s.1));
        // Without any, nobody looks at the cells.
        if !self.records.is_empty() {
            self.sort_into_cells();
        }
    }

    fn learn(&mut self, water: &Water, waves: &Waves) {
        self.known = Some(water.obstacles.clone());
        self.direction = waves.direction();
        let finite = water.obstacles.iter().filter(|o| o.is_finite());
        let all: Vec<Fixed> = finite.map(|o| Fixed::new(*o, waves)).collect();
        self.fixed = all.clone();
        for fixed in &mut self.fixed {
            fixed.stands_among(&all);
        }
    }

    /// Up to four for each cell, those that are closest.
    fn sort_into_cells(&mut self) {
        self.cells.clear();
        self.cells.resize(CELLS * CELLS, [0; 4]);
        let mut distances = HashMap::new();
        for (number, record) in (1u8..).zip(&self.records) {
            let [x, z, hx, hz] = record.shape;
            let (center, half) = (Vec2::new(x, z), Vec2::new(hx, hz).abs() + record.way[2]);
            let tail = Vec2::new(record.way[0], record.way[1]) * BEHIND;
            let low = (center - half - AROUND).min(center - half + tail);
            let high = (center + half + AROUND).max(center + half + tail);
            let cell = |at: Vec2| {
                ((at - self.corner) / CELL).clamp(Vec2::ZERO, Vec2::splat(CELLS as f32 - 1.0))
            };
            let (low, high) = (cell(low).as_uvec2(), cell(high).as_uvec2());
            for z in low.y..=high.y {
                for x in low.x..=high.x {
                    let i = z as usize * CELLS + x as usize;
                    let middle = self.corner + (Vec2::new(x as f32, z as f32) + 0.5) * CELL;
                    let away = middle.clamp(center - half, center + half).distance(middle);
                    let kept: &mut [f32; 4] = distances.entry(i).or_insert([f32::INFINITY; 4]);
                    if let Some(place) = kept.iter().position(|d| away < *d) {
                        kept[place..].rotate_right(1);
                        self.cells[i][place..].rotate_right(1);
                        kept[place] = away;
                        self.cells[i][place] = number;
                    }
                }
            }
        }
    }

    /// Throws up spray where a crest arrived at this step.
    fn splash(
        &self,
        step: i64,
        now: f64,
        eye: Vec3,
        waves: &Waves,
        particles: &mut ParticleSystem,
    ) {
        let back = (self.step - step) as usize;
        let Some(last) = self.heights.len().checked_sub(back + 1) else {
            return;
        };
        if last < 2 || last + 1 >= self.heights.len() {
            return;
        }
        for (i, fixed) in self.fixed.iter().enumerate() {
            let shape = &fixed.shape;
            let height = |step: usize| self.heights[step][i];
            let rises = [last - 1, last, last + 1].map(|s| rise(height(s - 1), height(s)));
            if shape.spray <= 0.0 || rises[1] <= rises[0] || rises[1] < rises[2] {
                continue;
            }
            // Only so much water can be thrown up as there is.
            let depth = waves.coast(fixed.front).depth + height(last);
            let power =
                rises[1] * shape.spray.min(2.0) * fixed.exposed * smoothstep(0.1, 0.5, depth);
            let from = Vec3::new(fixed.front.x, waves.level() + height(last), fixed.front.y);
            if power < 0.07 || from.distance(eye) > SPRAY_FAR {
                continue;
            }
            // Not all stones at once.
            let seed = (step as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (i as u64 + 1) << 20;
            let late = f64::from((seed >> 40) as u8) / 255.0 * STEP;
            let begin = (step + 1) as f64 * STEP + late;
            if now - begin > SPRAY_LASTS {
                continue;
            }
            let speed = 7.5 * power.powf(0.85);
            let width = fixed.across.min(2.5);
            // Wide along the front, thin across it; Z is away from the rock.
            let side = fixed.out.perp() * width * 0.75;
            let out = fixed.out * 0.12;
            let place = Mat4::from_cols(
                Vec4::new(side.x, 0.0, side.y, 0.0),
                Vec4::Y,
                Vec4::new(out.x, 0.0, out.y, 0.0),
                (from + Vec3::Y * 0.03).extend(1.0),
            );
            let much = (power * 2.2).min(1.0) * (0.4 + width);
            particles.splash(&drops(speed), place, (much * 260.0) as u32, begin, seed);
            particles.splash(
                &mist(speed, width),
                place,
                (much * 16.0) as u32 + 2,
                begin,
                seed ^ 1,
            );
        }
    }
}

/// `speed`: how fast the fastest are thrown up, in metres in a second.
fn drops(speed: f32) -> ParticleStyle {
    let white = |a| Color {
        r: 0.95,
        g: 0.98,
        b: 1.0,
        a,
    };
    ParticleStyle {
        sprite: ParticleSprite::Dot,
        life: 0.35..(0.3 + speed * 0.19),
        area: crate::particles::SpawnArea::Disc(1.0),
        direction: Vec3::new(0.0, 1.0, 0.22),
        spread: 24.0,
        speed: speed * 0.35..speed,
        gravity: 9.8,
        drag: 0.25,
        size: [0.055, 0.03],
        color: [white(1.0), white(0.9), white(0.0)],
        fade_in: 0.05,
        lit: 1.0,
        stretch: 0.045,
        softness: 0.03,
        ..ParticleStyle::default()
    }
}

/// The finest drops, that are only seen as a cloud.
fn mist(speed: f32, width: f32) -> ParticleStyle {
    let white = |a| Color {
        r: 0.78,
        g: 0.83,
        b: 0.86,
        a,
    };
    let size = 0.10 + 0.045 * speed + 0.04 * width;
    ParticleStyle {
        sprite: ParticleSprite::Smoke,
        life: 0.3..(0.42 + speed * 0.10),
        area: crate::particles::SpawnArea::Disc(0.9),
        direction: Vec3::new(0.0, 1.0, 0.1),
        spread: 22.0,
        speed: speed * 0.35..speed * 0.8,
        gravity: 7.5,
        drag: 1.0,
        turbulence: 0.06,
        size: [size, size * 1.9],
        color: [white(0.7), white(0.4), white(0.0)],
        fade_in: 0.12,
        lit: 1.0,
        spin: 0.8,
        softness: 0.18,
        ..ParticleStyle::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn water(obstacles: Vec<WaterObstacle>, time: f64) -> Water {
        Water {
            sea_state: 0.5,
            time: Some(time),
            direction: Some(Vec2::X),
            obstacles: obstacles.into(),
            ..Water::default()
        }
    }

    /// Everything is seen from there.
    const AROUND_ORIGIN: (Vec3, fn(Vec3, f32) -> bool) = (Vec3::Y, |_, _| true);

    fn rock(x: f32, z: f32) -> WaterObstacle {
        WaterObstacle {
            center: Vec2::new(x, z),
            half: Vec2::ZERO,
            radius: 1.0,
            foam: 1.0,
            spray: 1.0,
        }
    }

    #[test]
    fn a_model_is_cut_at_the_height_of_the_water() {
        let post = |x: f32| {
            let post = MeshData::cuboid(Vec3::new(0.3, 4.0, 0.3));
            post.transformed(Mat4::from_translation(Vec3::new(x, -3.0, 0.0)))
        };
        let mut pier = post(-2.0);
        pier.append(&post(2.0));
        let deck = MeshData::cuboid(Vec3::new(5.0, 0.2, 2.0));
        pier.append(&deck.transformed(Mat4::from_translation(Vec3::Y * 0.9)));
        let turned = Mat4::from_translation(Vec3::new(10.0, 0.0, 5.0));
        let found = WaterObstacle::from_mesh(&pier, turned, 0.0, 0.5, 0.0);
        assert_eq!(found.len(), 2, "{found:?}");
        for (post, x) in found.iter().zip([8.0, 12.0]) {
            assert!(post.center.distance(Vec2::new(x, 5.0)) < 0.01);
            assert!((post.radius - 0.15).abs() < 0.01 && post.half.length() < 0.01);
        }
    }

    #[test]
    fn a_long_thing_lies_as_it_is_turned() {
        let hull = MeshData::cuboid(Vec3::new(1.0, 1.0, 5.0));
        let yaw = 0.52f32;
        let place = Mat4::from_rotation_y(yaw) * Mat4::from_translation(Vec3::NEG_Y * 0.5);
        let found = WaterObstacle::from_mesh(&hull, place, 0.0, 1.0, 0.0);
        let [hull] = found[..] else {
            panic!("{found:?}")
        };
        let ahead = Vec2::new(yaw.sin(), yaw.cos());
        assert!(hull.half.normalize().dot(ahead).abs() > 0.99);
        assert!((hull.half.length() - 2.0).abs() < 0.1 && (hull.radius - 0.5).abs() < 0.05);
    }

    #[test]
    fn everybody_sees_the_same_whenever_they_came() {
        let obstacles: Arc<[WaterObstacle]> = vec![rock(3.0, 4.0), rock(-6.0, 1.0)].into();
        let look = |contacts: &mut Contacts, particles: &mut ParticleSystem, time: f64| {
            let mut water = water(Vec::new(), time);
            water.obstacles = obstacles.clone();
            contacts.update(Some(&water), Vec2::X, 0.0, AROUND_ORIGIN, particles);
            particles.update();
        };
        let (mut early, mut drops) = (Contacts::default(), ParticleSystem::default());
        // Somebody who looks on until drops are in the air.
        let mut now = 50.0;
        while now < 60.0 || drops.len() == 0 {
            now += 1.0 / 60.0;
            assert!(now < 90.0, "no spray at a moderate sea");
            look(&mut early, &mut drops, now);
        }
        let (mut late, mut others) = (Contacts::default(), ParticleSystem::default());
        look(&mut late, &mut others, now);
        assert_eq!(early.records, late.records);
        assert_eq!(early.cells, late.cells);
        assert_eq!(drops.len(), others.len());
        // A second look at the same moment adds nothing.
        look(&mut late, &mut others, now);
        assert_eq!(drops.len(), others.len());
    }

    #[test]
    fn foam_out_of_view_is_left_out_and_the_same_once_it_is_seen() {
        let obstacles: Arc<[WaterObstacle]> = vec![rock(3.0, 4.0), rock(-6.0, 1.0)].into();
        let look = |contacts: &mut Contacts, time: f64, from: f32| {
            let mut water = water(Vec::new(), time);
            water.obstacles = obstacles.clone();
            let seen = |at: Vec3, _: f32| at.x > from;
            let mut particles = ParticleSystem::default();
            contacts.update(Some(&water), Vec2::X, 0.0, (Vec3::Y, seen), &mut particles);
        };
        let (mut turning, mut always) = (Contacts::default(), Contacts::default());
        for i in 0..100 {
            let time = 50.0 + f64::from(i) * 0.05;
            look(&mut turning, time, if i < 50 { 100.0 } else { 0.0 });
            look(&mut always, time, -100.0);
            let all = &always.records;
            assert_eq!(all.len(), 2);
            if i < 50 {
                assert!(turning.records.is_empty());
            } else {
                assert_eq!(turning.records.len(), 1);
                assert!(all.contains(&turning.records[0]));
            }
        }
    }

    #[test]
    fn foam_comes_and_goes_with_the_waves() {
        let (mut contacts, mut particles) = (Contacts::default(), ParticleSystem::default());
        let obstacles: Arc<[WaterObstacle]> = vec![rock(3.0, 4.0)].into();
        let (mut least, mut most) = (1.0f32, 0.0f32);
        for i in 0..200 {
            let mut water = water(Vec::new(), f64::from(i) * 0.2);
            water.obstacles = obstacles.clone();
            contacts.update(Some(&water), Vec2::X, 0.0, AROUND_ORIGIN, &mut particles);
            let now = contacts.records[0].foam[0][0];
            (least, most) = (least.min(now), most.max(now));
        }
        assert!(least < 0.45 && most > 0.8, "{least} to {most}");
    }

    #[test]
    fn what_lies_behind_a_rock_gets_no_spray() {
        let water = water(vec![rock(0.0, 0.0), rock(3.0, 0.0)], 0.0);
        let (mut contacts, mut particles) = (Contacts::default(), ParticleSystem::default());
        contacts.update(Some(&water), Vec2::X, 0.0, AROUND_ORIGIN, &mut particles);
        assert_eq!(contacts.fixed[0].exposed, 1.0);
        assert!(contacts.fixed[1].exposed < 0.4);
    }
}
