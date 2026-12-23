//! What the game says about rain, wet ground and lightning: [`Weather`].
//! `render/rain.rs` draws the rain and the bolts; the light of a flash and the wet
//! look are in the shaders of the scene. `WEATHER.md` describes how to use it.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use glam::{Mat4, Vec2, Vec3};

use crate::{Color, Light, MeshData, ModelError};

/// How many drops there are at most.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RainQuality {
    /// None are drawn. The ground still gets wet.
    Off,
    Low,
    #[default]
    Medium,
    High,
}

/// The weather near the camera, for the game to set in every frame with
/// [`Context::set_weather`](crate::Context::set_weather). Clouds, wind, fog and the
/// light of the sky are set as always; this is what they do not know of.
#[derive(Debug, Clone, Default)]
pub struct Weather {
    /// From 0 (none) to 1 (a cloudburst).
    pub rain: f32,
    pub quality: RainQuality,
    /// Where the wind carries the drops, along X and Z in metres per second.
    pub wind: Vec2,
    /// How wet everything is that lies below the sky, from 0 to 1. Needs a
    /// calculated sky.
    pub wetness: f32,
    /// From 0 to 1: how pale and blue dark tones get by day, as they do at night
    /// (see [`NightLook`](crate::NightLook)). Needs a calculated sky.
    pub gloom: f32,
    /// What keeps the rain off. Keep one for each map.
    pub cover: Option<Arc<RainCover>>,
    /// While a flash lasts, for as many frames as it does.
    pub lightning: Option<Lightning>,
    /// Rain that is seen below the clouds somewhere else, while it comes or goes.
    /// Needs a calculated sky.
    pub distant: Option<DistantRain>,
    /// In place of [`Water::sea_state`](crate::Water::sea_state), for all water that is
    /// set after this: the sea of a map and the boats on it follow the weather without
    /// knowing of it. May change slowly.
    pub sea_state: Option<f32>,
    /// Seconds. `None`: [`Context::elapsed`](crate::Context::elapsed). The same
    /// time gives the same drops.
    pub time: Option<f64>,
}

/// Grey shafts of rain on the horizon.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DistantRain {
    /// Where it is from here, along X and Z.
    pub to: Vec2,
    pub metres: f32,
    /// 0 to 1.
    pub amount: f32,
}

/// One flash of lightning, as bright as it is at this moment. Its light comes on
/// top of all other, with the clouds around it lit from inside. Needs a calculated
/// sky.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lightning {
    /// Where it strikes the ground.
    pub place: Vec3,
    /// 0 to 1; at 1 a night gets about as bright as a day.
    pub light: f32,
    /// Of all of its light. Usually [`Lightning::WHITE`].
    pub color: Color,
    /// A bolt is seen between the clouds and the ground; the same number is always
    /// the same shape.
    pub bolt: Option<u32>,
    /// How bright that is, from 0 to 1. It may flicker, unlike `light`, which fills
    /// the whole picture.
    pub channel: f32,
    /// And its branches, compared with it.
    pub branches: f32,
}

/// Of a flash of strength 1, compared with a white surface in the sun: what comes
/// straight from the bolt, and what comes from everywhere above.
const DIRECT: f32 = 1.3;
const AROUND: f32 = 0.5;
/// Height of the middle of what shines, and the sine of the lowest angle that its
/// light comes from: shadows would have no end.
const MIDDLE: f32 = 700.0;
const LOWEST: f32 = 0.42;
/// Where bolts begin, in metres.
const CLOUDS: f32 = 1250.0;

pub(crate) fn part(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

impl Lightning {
    /// With a little blue, as eyes remember it.
    pub const WHITE: Color = Color::linear(0.80, 0.88, 1.0);

    fn color(&self) -> Vec3 {
        let Color { r, g, b, .. } = self.color;
        Vec3::new(part(r), part(g), part(b))
    }

    /// To the clouds that it lights, seen from a place.
    pub(crate) fn direction_from(&self, eye: Vec3) -> Vec3 {
        (self.place + Vec3::Y * MIDDLE - eye).normalize_or(Vec3::Y)
    }

    /// Light from the whole sky, which does not get to where the sky is hidden.
    pub(crate) fn around(&self) -> Vec3 {
        self.color() * AROUND * part(self.light)
    }

    /// Its straight light.
    fn light_at(&self, eye: Vec3, usual: &Light) -> Light {
        let to = self.direction_from(eye);
        let to = to.with_y(to.y.max(LOWEST)).normalize_or(Vec3::Y);
        let color = self.color() * DIRECT * part(self.light);
        Light {
            direction: -to,
            color: Color::linear(color.x, color.y, color.z),
            ..*usual
        }
    }
}

impl Weather {
    /// The light that throws shadows: there is only one, so a flash takes the place
    /// of a sun or moon that is weaker.
    pub(crate) fn main_light(&self, eye: Vec3, usual: &Light) -> Light {
        let Some(flash) = self.lightning.filter(|l| part(l.light) > 0.0) else {
            return *usual;
        };
        let light = flash.light_at(eye, usual);
        let strength = |l: &Light| l.color.r.max(l.color.g).max(l.color.b);
        if strength(&light) > strength(usual) {
            light
        } else {
            *usual
        }
    }
}

/// How high the highest thing is at each place of a map: ground, roofs, a pier.
/// There the rain ends, and splashes.
#[derive(Debug)]
pub struct RainCover {
    corner: Vec2,
    cell: f32,
    size: (usize, usize),
    /// And whether water stands there, from 0 to 1: drops make rings.
    heights: Vec<[f32; 2]>,
    /// Of the ground around it.
    elsewhere: f32,
    id: u64,
}

impl RainCover {
    /// So many cells along X and Z from `corner` on, `cell` metres wide. The ground
    /// is at `ground` until something else is added.
    pub fn new(
        corner: Vec2,
        cell: f32,
        size: (usize, usize),
        ground: f32,
    ) -> Result<Self, ModelError> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let sides = 1..=4096;
        let usable = corner.is_finite() && cell.is_finite() && cell > 0.0 && ground.is_finite();
        if !usable || !sides.contains(&size.0) || !sides.contains(&size.1) {
            return Err(ModelError::InvalidMesh("a rain cover of no size".into()));
        }
        Ok(Self {
            corner,
            cell,
            size,
            heights: vec![[ground, 0.0]; size.0 * size.1],
            elsewhere: ground,
            id: NEXT.fetch_add(1, Ordering::Relaxed),
        })
    }

    /// Sets the ground: a function of X and Z.
    pub fn with_ground(self, height: impl Fn(f32, f32) -> f32) -> Self {
        self.with(0, height)
    }

    /// Sets where the ground is hard or water, from 0 to 1. Elsewhere there are no
    /// rings, as on grass and sand. All that is [added](Self::add) later is hard.
    pub fn with_hard_ground(self, hard: impl Fn(f32, f32) -> f32) -> Self {
        self.with(1, |x, z| hard(x, z).clamp(0.0, 1.0))
    }

    fn with(mut self, number: usize, height: impl Fn(f32, f32) -> f32) -> Self {
        for (i, cell) in self.heights.iter_mut().enumerate() {
            let place = Vec2::new((i % self.size.0) as f32, (i / self.size.0) as f32) + 0.5;
            let at = self.corner + place * self.cell;
            let height = height(at.x, at.y);
            if height.is_finite() {
                cell[number] = height;
            }
        }
        self
    }

    /// Something that keeps the rain off: where it is higher than what is there.
    pub fn add(&mut self, mesh: &MeshData, place: Mat4) {
        for triangle in mesh.indices.as_chunks::<3>().0 {
            let corners = triangle.map(|i| {
                let vertex = mesh.vertices.get(i as usize);
                let at = Vec3::from(vertex.map_or([0.0; 3], |v| v.position));
                let world = place.transform_point3(at);
                let on_map = (Vec2::new(world.x, world.z) - self.corner) / self.cell - 0.5;
                on_map.extend(world.y)
            });
            self.raise(corners);
        }
    }

    /// `corners`: in cells, and the height.
    fn raise(&mut self, [a, b, c]: [Vec3; 3]) {
        let area = (b - a).truncate().perp_dot((c - a).truncate());
        if !area.is_finite() || area.abs() < 1e-9 {
            return;
        }
        let last = Vec2::new((self.size.0 - 1) as f32, (self.size.1 - 1) as f32);
        let low = a.min(b).min(c).truncate().ceil().max(Vec2::ZERO);
        let high = a.max(b).max(c).truncate().floor().min(last);
        let mut z = low.y;
        while z <= high.y {
            let mut x = low.x;
            while x <= high.x {
                let at = Vec2::new(x, z);
                let share =
                    |p: Vec3, q: Vec3| (p.truncate() - at).perp_dot(q.truncate() - at) / area;
                let (first, second) = (share(b, c), share(c, a));
                let third = 1.0 - first - second;
                if first >= -1e-4 && second >= -1e-4 && third >= -1e-4 {
                    let height = a.z * first + b.z * second + c.z * third;
                    let cell = &mut self.heights[z as usize * self.size.0 + x as usize];
                    if height > cell[0] {
                        *cell = [height, 1.0];
                    }
                }
                x += 1.0;
            }
            z += 1.0;
        }
    }

    /// The highest thing at a place.
    pub fn height_at(&self, x: f32, z: f32) -> f32 {
        let place = ((Vec2::new(x, z) - self.corner) / self.cell).floor();
        let inside = place.x >= 0.0
            && place.y >= 0.0
            && place.x < self.size.0 as f32
            && place.y < self.size.1 as f32;
        if inside {
            self.heights[place.y as usize * self.size.0 + place.x as usize][0]
        } else {
            self.elsewhere
        }
    }

    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    pub(crate) fn size(&self) -> (u32, u32) {
        (self.size.0 as u32, self.size.1 as u32)
    }

    pub(crate) fn heights(&self) -> &[[f32; 2]] {
        &self.heights
    }

    /// Corner, 1 / size of a cell, and the ground elsewhere.
    pub(crate) fn place(&self) -> [f32; 4] {
        [
            self.corner.x,
            self.corner.y,
            1.0 / self.cell,
            self.elsewhere,
        ]
    }
}

/// A straight piece of a bolt: from, to, and how thick, below 0 for a branch.
pub(crate) type BoltPart = [[f32; 4]; 2];

/// Always the same bolt for the same number: one crooked line from the clouds to the
/// ground, and a few much thinner branches. They fork off it below the clouds, or they
/// would look like bolts of their own, go down beside it and end soon.
pub(crate) fn bolt(place: Vec3, shape: u32) -> Vec<BoltPart> {
    let mut random = Random(shape.wrapping_mul(0x9E37_79B9) | 1);
    let aside = Vec3::new(random.around(), 0.0, random.around()) * 260.0;
    let top = place.with_y(CLOUDS) + aside;
    let main = crooked(&mut random, top, place, 6);
    let mut parts = Vec::new();
    let mut add = |line: &[Vec3], from: f32, to: f32| {
        let last = (line.len() - 1).max(1) as f32;
        for (i, pair) in line.windows(2).enumerate() {
            let strength = |i: usize| from + (to - from) * i as f32 / last;
            parts.push([
                pair[0].extend(strength(i)).to_array(),
                pair[1].extend(strength(i + 1)).to_array(),
            ]);
        }
    };
    add(&main, 1.0, 0.8);
    let last = main.len() - 1;
    for i in 0..4 {
        // Spread over its length, from a third of the way down.
        let part = 0.34 + 0.13 * (i as f32 + random.unit());
        let at = ((part * last as f32) as usize).min(last - 1);
        let begin = main[at];
        // On from where the bolt is going, turned aside by 25 to 50 degrees.
        let on = (main[(at + 8).min(last)] - main[at.saturating_sub(4)]).normalize_or(Vec3::NEG_Y);
        let turn = Vec3::new(random.around(), 0.0, random.around()).normalize_or(Vec3::X);
        let out = (on + turn * (0.5 + 0.6 * random.unit())).normalize_or(on);
        let long = (begin.y * 0.45).min(60.0 + 170.0 * random.unit());
        let end = begin + out * long;
        let branch = crooked(&mut random, begin, end, 4);
        add(&branch, -0.42, -0.04);
        if random.unit() < 0.5 {
            let fork = branch[6 + (random.unit() * 4.0) as usize];
            let turn = Vec3::new(random.around(), -0.8, random.around());
            let end = fork + turn.normalize_or(Vec3::NEG_Y) * long * 0.4;
            add(&crooked(&mut random, fork, end, 3), -0.2, -0.02);
        }
    }
    parts
}

/// Halves a line again and again, and moves each middle aside.
fn crooked(random: &mut Random, from: Vec3, to: Vec3, times: u32) -> Vec<Vec3> {
    let mut line = vec![from, to];
    for _ in 0..times {
        let mut finer = Vec::with_capacity(line.len() * 2);
        for pair in line.windows(2) {
            let far = pair[0].distance(pair[1]) * 0.17;
            let aside = Vec3::new(random.around(), random.around() * 0.5, random.around());
            finer.extend([pair[0], (pair[0] + pair[1]) * 0.5 + aside * far]);
        }
        finer.push(to);
        line = finer;
    }
    line
}

struct Random(u32);

impl Random {
    fn unit(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / (1u32 << 24) as f32
    }

    /// -1 to 1
    fn around(&mut self) -> f32 {
        self.unit() * 2.0 - 1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flash(light: f32) -> Weather {
        Weather {
            lightning: Some(Lightning {
                place: Vec3::new(900.0, 0.0, 0.0),
                light,
                color: Lightning::WHITE,
                bolt: None,
                channel: 0.0,
                branches: 0.0,
            }),
            ..Weather::default()
        }
    }

    #[test]
    fn a_flash_takes_the_place_of_a_weaker_sun_only() {
        let sun = Light::default();
        let dark = Light {
            color: Color::BLACK,
            ..sun
        };
        assert_eq!(Weather::default().main_light(Vec3::ZERO, &sun), sun);
        assert_eq!(flash(0.1).main_light(Vec3::ZERO, &sun), sun);
        assert_eq!(flash(f32::NAN).main_light(Vec3::ZERO, &dark), dark);
        let struck = flash(1.0).main_light(Vec3::ZERO, &dark);
        // From where it is, never along the ground.
        assert!(struck.direction.x < -0.5 && struck.direction.y < -0.3);
        assert!(struck.color.b > struck.color.r && struck.color.b < 2.0);
        let around = |light: f32| flash(light).lightning.unwrap().around();
        assert_eq!(around(7.0), around(1.0));
    }

    #[test]
    fn roofs_keep_the_rain_off() {
        let corner = Vec2::splat(-10.0);
        let cover = RainCover::new(corner, 0.5, (40, 40), 0.0).unwrap();
        let mut cover = cover.with_ground(|x, _| if x > 5.0 { -1.0 } else { 0.0 });
        cover.add(&MeshData::plane(4.0), Mat4::from_translation(Vec3::Y * 3.0));
        for (x, z, height) in [
            (0.0, 0.0, 3.0),
            (1.8, -1.8, 3.0),
            (2.6, 0.0, 0.0),
            (7.0, 0.0, -1.0),
            (50.0, 0.0, 0.0),
        ] {
            assert!((cover.height_at(x, z) - height).abs() < 1e-3, "{x} {z}");
        }
        let cover = cover.with_hard_ground(|x, _| x);
        assert_eq!(cover.heights()[0], [0.0, 0.0]);
        assert_eq!(cover.heights()[39], [-1.0, 1.0]);
        assert!(RainCover::new(corner, 0.0, (4, 4), 0.0).is_err());
        assert!(RainCover::new(corner, 1.0, (0, 4), 0.0).is_err());
    }

    #[test]
    fn a_bolt_goes_from_the_clouds_to_its_place() {
        let place = Vec3::new(300.0, 0.0, -800.0);
        let parts = bolt(place, 7);
        assert_eq!(parts, bolt(place, 7));
        assert_ne!(parts, bolt(place, 8));
        let end = |p: &[f32; 4]| Vec3::new(p[0], p[1], p[2]);
        assert_eq!(parts[0][0][1], CLOUDS);
        assert!(parts.iter().any(|p| end(&p[1]).distance(place) < 1e-2));
        for part in &parts {
            assert!(part.iter().flatten().all(|n| n.is_finite()));
            assert!(end(&part[0]).distance(end(&part[1])) < 200.0);
            assert!((-0.5..=1.0).contains(&part[0][3]));
        }
        // One bolt: all else begins on it, well below the clouds, and is much thinner.
        for shape in 0..60 {
            let parts = bolt(place, shape);
            let (branches, main): (Vec<&BoltPart>, Vec<&BoltPart>) =
                parts.iter().partition(|p| p[0][3] < 0.0);
            assert_eq!(main.len(), 64);
            let forks = branches.iter().filter(|p| p[0][3] == -0.42);
            for fork in forks.clone() {
                assert!(main
                    .iter()
                    .any(|p| p[0] == [fork[0][0], fork[0][1], fork[0][2], p[0][3]]));
                assert!(fork[0][1] < CLOUDS * 0.75);
            }
            assert_eq!(forks.count(), 4);
            assert!(branches.iter().all(|p| p[1][1] > 0.0 && p[1][3] <= 0.0));
        }
    }
}
