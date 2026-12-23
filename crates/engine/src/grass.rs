//! Grass made of real blades, in main memory: what the game says about it.
//! `GRASS.md` describes how to use it.

use bytemuck::{Pod, Zeroable};
use glam::{Vec2, Vec3};

use crate::{AmbientCube, Color, LightmapRect, ModelError};

/// Bodies that can push grass aside at the same time.
pub const GRASS_PUSHERS: usize = 16;

/// What the blades of a kind of grass look like. Turn it into something usable
/// with [`Context::create_grass`](crate::Context::create_grass).
#[derive(Debug, Clone, PartialEq)]
pub struct GrassStyle {
    /// Blades that stand together as one [`GrassPlant`], from 1 to 64.
    pub blades: u32,
    /// Metres from the middle of the plant within which they stand.
    pub radius: f32,
    /// Colour at the ground...
    pub root: Color,
    /// ...and at the top.
    pub tip: Color,
    /// Colour of the top of a blade that has turned to straw: see
    /// [`GrassPlant::dry`].
    pub dry: Color,
    /// Colour of the ground texture under the grass, seen from far away. The
    /// blades take it on towards the end of the grass, so that it cannot be
    /// seen where that is.
    pub ground: Color,
    /// How far a blade leans over on its own: 0 stands upright, 1 lies down.
    pub bend: f32,
}

impl Default for GrassStyle {
    fn default() -> Self {
        Self {
            blades: 1,
            radius: 0.0,
            root: Color::linear(0.035, 0.08, 0.015),
            tip: Color::linear(0.16, 0.30, 0.06),
            dry: Color::linear(0.34, 0.32, 0.12),
            ground: Color::linear(0.09, 0.18, 0.04),
            bend: 0.35,
        }
    }
}

/// The largest part of a [`GrassPlant::slope`]; about 42 degrees.
const STEEPEST: f32 = 0.9;

/// One blade of grass, or several if [`GrassStyle::blades`] says so.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GrassPlant {
    pub position: Vec3,
    /// Around the vertical axis, in radians.
    pub rotation: f32,
    /// By how much the ground there rises along X and Z in a metre, each
    /// up to 0.9. The blades still grow upwards; their roots and their
    /// light follow the ground.
    pub slope: Vec2,
    /// Of the tallest blade, in metres.
    pub height: f32,
    /// At the bottom of a blade, in metres.
    pub width: f32,
    /// Multiplies all colours of the style; components up to 2.
    pub tint: Color,
    /// How far its tips have turned to straw, from 0 to 1.
    pub dry: f32,
}

/// Which place in the light map belongs to a place in the world, for ground whose
/// light map coordinates are a linear function of X and Z:
/// `rect.offset + (at_origin + x * per_x + z * per_z) * rect.scale`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GroundLightmap {
    /// [`Vertex::lightmap_uv`](crate::Vertex::lightmap_uv) of the ground at the
    /// origin of the world.
    pub at_origin: Vec2,
    /// How much it changes for each metre.
    pub per_x: Vec2,
    pub per_z: Vec2,
    /// What the ground is drawn with.
    pub rect: LightmapRect,
}

/// Where a patch gets its ambient light. The first that is there counts: the
/// light map (if one is set), the cube, the sky of the
/// [`Atmosphere`](crate::Atmosphere).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GrassLight {
    pub lightmap: Option<GroundLightmap>,
    pub cube: Option<AmbientCube>,
}

/// How far grass is drawn. Distances are in metres from the camera.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GrassView {
    /// Up to here all blades are drawn, and from here on fewer and wider ones.
    pub full: f32,
    /// Here the blades begin to get shorter...
    pub fade_start: f32,
    /// ...and here nothing is left of them. Patches beyond cost nothing.
    pub fade_end: f32,
    /// Blades cast shadows. Costs a lot and is hardly seen.
    pub shadows: bool,
    /// Blades count for the ambient occlusion of what is behind them.
    pub occlusion: bool,
}

impl Default for GrassView {
    fn default() -> Self {
        Self {
            full: 12.0,
            fade_start: 35.0,
            fade_end: 55.0,
            shadows: false,
            occlusion: false,
        }
    }
}

/// The wind in the grass of a scene.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wind {
    /// Where it blows to: X and Z, any length.
    pub direction: Vec2,
    /// 0 is calm, 1 a storm.
    pub strength: f32,
    /// How fast the gusts and the blades move; 1 is natural. The blades jump
    /// when this changes, so choose it for a scene.
    pub speed: f32,
    /// Seconds. `None`: [`Context::elapsed`](crate::Context::elapsed). The same
    /// time always gives the same picture.
    pub time: Option<f64>,
}

impl Default for Wind {
    fn default() -> Self {
        Self {
            direction: Vec2::new(1.0, 0.35),
            strength: 0.35,
            speed: 1.0,
            time: None,
        }
    }
}

/// A [`GrassPlant`] as the graphics device gets it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Pod, Zeroable)]
#[repr(C)]
pub(crate) struct PackedPlant {
    /// Position in the box of the patch, and [`turn_and_slope`].
    pub place: [u16; 4],
    /// Height and width as parts of the largest ones, and two random numbers.
    pub form: [u8; 4],
    /// Square root of half the tint, and how dry the tips are.
    pub tint: [u8; 4],
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PackedPatch {
    pub origin: Vec3,
    pub size: Vec3,
    pub height: f32,
    pub width: f32,
    /// In random order, so that the first half is the same patch with half the
    /// plants.
    pub plants: Vec<PackedPlant>,
}

impl PackedPatch {
    pub fn new(plants: &[GrassPlant]) -> Result<Self, ModelError> {
        let usable = |p: &GrassPlant| {
            let Color { r, g, b, .. } = p.tint;
            let numbers = [p.rotation, p.slope.x, p.slope.y, r, g, b, p.dry];
            p.position.is_finite()
                && numbers.iter().all(|n| n.is_finite())
                && [p.height, p.width]
                    .iter()
                    .all(|n| n.is_finite() && *n >= 0.0)
        };
        if plants.is_empty() || u32::try_from(plants.len()).is_err() || !plants.iter().all(usable) {
            return Err(ModelError::InvalidMesh(
                "a grass patch needs plants, with finite numbers and no negative sizes".into(),
            ));
        }
        let (mut low, mut high) = (Vec3::MAX, Vec3::MIN);
        let (mut height, mut width) = (0.0f32, 0.0f32);
        for plant in plants {
            low = low.min(plant.position);
            high = high.max(plant.position);
            height = height.max(plant.height);
            width = width.max(plant.width);
        }
        let size = high - low;
        let mut random = Random(0x9E37_79B9_7F4A_7C15 ^ plants.len() as u64);
        let part = |value: f32, of: f32| if of > 0.0 { value / of } else { 0.0 };
        let mut packed: Vec<_> = plants
            .iter()
            .map(|plant| {
                let at = plant.position - low;
                let place = [part(at.x, size.x), part(at.y, size.y), part(at.z, size.z)];
                let [x, y, z] = place.map(|p| (p * 65535.0).round() as u16);
                let noise = random.next();
                let Color { r, g, b, .. } = plant.tint;
                let [r, g, b] =
                    [r, g, b].map(|c| ((c * 0.5).clamp(0.0, 1.0).sqrt() * 255.0).round() as u8);
                PackedPlant {
                    place: [x, y, z, turn_and_slope(plant)],
                    form: [
                        (part(plant.height, height) * 255.0).round() as u8,
                        (part(plant.width, width) * 255.0).round() as u8,
                        noise as u8,
                        (noise >> 8) as u8,
                    ],
                    tint: [r, g, b, (plant.dry.clamp(0.0, 1.0) * 255.0).round() as u8],
                }
            })
            .collect();
        for last in (1..packed.len()).rev() {
            packed.swap(last, (random.next() % (last as u64 + 1)) as usize);
        }
        Ok(Self {
            origin: low,
            size,
            height,
            width,
            plants: packed,
        })
    }
}

/// 15 bits for the rotation on level ground. On a slope the highest bit is set,
/// and then come 5 bits each for the rotation and the slope along X and Z.
fn turn_and_slope(plant: &GrassPlant) -> u16 {
    let turn = (plant.rotation / std::f32::consts::TAU).rem_euclid(1.0);
    let steps = |count: f32| (turn * count) as u16 % count as u16;
    let slope = (plant.slope / STEEPEST).clamp(Vec2::NEG_ONE, Vec2::ONE);
    let [x, z] = slope.to_array().map(|s| (s * 15.0).round() as i32 + 15);
    if (x, z) == (15, 15) {
        return steps(32768.0);
    }
    0x8000 | steps(32.0) << 10 | (x as u16) << 5 | z as u16
}

/// xorshift64*: always the same sequence, so that a field looks the same every
/// time.
pub(crate) struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 16
    }

    /// From 0 to 1.
    pub fn part(&mut self) -> f32 {
        (self.next() & 0xFFFF) as f32 / 65535.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plant(x: f32, z: f32) -> GrassPlant {
        GrassPlant {
            position: Vec3::new(x, 0.1 * x, z),
            rotation: -1.0,
            slope: Vec2::ZERO,
            height: 0.6 + 0.1 * x,
            width: 0.01,
            tint: Color::WHITE,
            dry: 0.2,
        }
    }

    #[test]
    fn plants_keep_their_place_and_size() {
        assert_eq!(size_of::<PackedPlant>(), 16);
        let plants = [plant(-3.0, 5.0), plant(1.0, 9.0), plant(0.5, 6.0)];
        let patch = PackedPatch::new(&plants).unwrap();
        assert_eq!((patch.origin.x, patch.size.x), (-3.0, 4.0));
        for original in plants {
            let near = |p: &&PackedPlant| {
                let part = |i: usize| f32::from(p.place[i]) / 65535.0;
                let at = patch.origin + Vec3::new(part(0), part(1), part(2)) * patch.size;
                at.distance(original.position) < 1e-3
            };
            let packed = patch.plants.iter().find(near).expect("it is there");
            let height = f32::from(packed.form[0]) / 255.0 * patch.height;
            assert!((height - original.height).abs() < 2e-3);
            let tint = (f32::from(packed.tint[0]) / 255.0).powi(2) * 2.0;
            assert!((tint - 1.0).abs() < 0.01);
            assert_eq!(packed.tint[3], 51);
        }
    }

    #[test]
    fn a_slope_is_kept_beside_the_rotation() {
        let packed = |rotation: f32, slope: Vec2| {
            turn_and_slope(&GrassPlant {
                rotation,
                slope,
                ..plant(0.0, 0.0)
            })
        };
        assert_eq!(packed(0.0, Vec2::ZERO), 0);
        assert_eq!(packed(std::f32::consts::PI, Vec2::ZERO), 0x4000);
        assert_eq!(packed(-1e-9, Vec2::ZERO) & 0x8000, 0);
        for slope in [Vec2::new(0.3, -0.62), Vec2::new(0.9, 0.0)] {
            let bits = packed(std::f32::consts::PI, slope);
            assert_eq!(bits >> 10, 0b11_0000);
            // As in `slope_of` in the shader.
            let part = |bits: u16| (f32::from(bits & 31) - 15.0) / 15.0 * STEEPEST;
            let kept = Vec2::new(part(bits >> 5), part(bits));
            assert!((kept - slope).abs().max_element() < 0.031, "{kept}");
        }
        assert_eq!(packed(1.0, Vec2::splat(9.0)), packed(1.0, Vec2::splat(0.9)));
    }

    #[test]
    fn a_part_of_a_patch_is_spread_over_all_of_it() {
        let plants: Vec<_> = (0..10_000)
            .map(|i| GrassPlant {
                height: 0.3,
                ..plant((i % 100) as f32, (i / 100) as f32)
            })
            .collect();
        let patch = PackedPatch::new(&plants).unwrap();
        assert_eq!(patch, PackedPatch::new(&plants).unwrap(), "always the same");
        let mut quarters = [0; 4];
        for p in &patch.plants[..2000] {
            quarters[usize::from(p.place[0] > 32767) + 2 * usize::from(p.place[2] > 32767)] += 1;
        }
        assert!(
            quarters.iter().all(|n| (420..580).contains(n)),
            "{quarters:?}"
        );
    }

    #[test]
    fn useless_plants_are_refused() {
        assert!(PackedPatch::new(&[]).is_err());
        let broken = GrassPlant {
            height: f32::NAN,
            ..plant(0.0, 0.0)
        };
        assert!(PackedPatch::new(&[broken]).is_err());
        // All at one place is fine.
        let one = PackedPatch::new(&[plant(1.0, 1.0); 3]).unwrap();
        assert_eq!(one.plants[0].place[..3], [0; 3]);
    }
}
