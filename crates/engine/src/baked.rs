//! Light that was calculated beforehand: light maps for what never moves and
//! ambient cubes for the rest. `LIGHTMAPS.md` describes both for whoever makes
//! them.

use std::fmt;
use std::path::Path;

use glam::{Vec2, Vec3};
use image::codecs::hdr::HdrDecoder;
use image::ImageDecoder;

use crate::{Color, ModelError};

/// A light map in main memory. Turn it into something usable with
/// [`Context::create_lightmap`](crate::Context::create_lightmap).
#[derive(Clone, PartialEq)]
pub struct LightmapData {
    size: (u32, u32),
    /// See [`pack`].
    texels: Vec<u32>,
}

impl LightmapData {
    /// `light`: linear RGB, rows from the top. 1 shows a surface in its own
    /// colour; more is allowed. What is negative or not a number becomes 0.
    pub fn new(width: u32, height: u32, light: &[[f32; 3]]) -> Result<Self, ModelError> {
        let expected = u64::from(width) * u64::from(height);
        if expected == 0 || light.len() as u64 != expected {
            return Err(ModelError::InvalidMesh(format!(
                "a light map of {width}x{height} has {} pixels",
                light.len()
            )));
        }
        Ok(Self {
            size: (width, height),
            texels: light.iter().map(|rgb| pack(*rgb)).collect(),
        })
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub(crate) fn texels(&self) -> &[u32] {
        &self.texels
    }
}

impl fmt::Debug for LightmapData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "LightmapData({}x{})", self.size.0, self.size.1)
    }
}

/// Reads a light map from a Radiance file (`.hdr`). Needs no window or graphics
/// device, so it can run on any thread.
pub fn load_lightmap(path: impl AsRef<Path>) -> Result<LightmapData, ModelError> {
    /// Larger than any graphics device takes; a broken file must not ask for
    /// all of the memory.
    const LARGEST: u32 = 16384;

    let path = path.as_ref();
    let error = |reason: String| ModelError::Lightmap {
        path: path.to_owned(),
        reason,
    };
    let bytes = std::fs::read(path).map_err(|e| error(e.to_string()))?;
    let decoder = HdrDecoder::new(&bytes[..]).map_err(|e| error(e.to_string()))?;
    let (width, height) = decoder.dimensions();
    if width.max(height) > LARGEST {
        return Err(error(format!("{width}x{height} pixels are too many")));
    }
    let mut light = vec![[0.0f32; 3]; width as usize * height as usize];
    decoder
        .read_image(bytemuck::cast_slice_mut(&mut light))
        .map_err(|e| error(e.to_string()))?;
    LightmapData::new(width, height, &light).map_err(|e| error(e.to_string()))
}

/// Where an object's [`Vertex::lightmap_uv`](crate::Vertex::lightmap_uv) lies in
/// the light map: at `offset + lightmap_uv * scale`, in parts of its width and
/// height from the top left corner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightmapRect {
    pub offset: Vec2,
    pub scale: Vec2,
}

impl LightmapRect {
    /// The whole light map.
    pub const FULL: Self = Self {
        offset: Vec2::ZERO,
        scale: Vec2::ONE,
    };
}

/// The ambient light at one place, for something without a light map: what a
/// white surface there receives when it faces in each of six directions.
/// Rounded to about 0.3 %.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct AmbientCube([u32; 6]);

impl AmbientCube {
    /// For surfaces that face +X, -X, +Y (up), -Y, +Z, -Z in the world.
    pub fn new(facing: [Color; 6]) -> Self {
        Self(facing.map(|c| pack([c.r, c.g, c.b])))
    }

    /// The six colours, in the order of [`new`](Self::new).
    pub fn colors(&self) -> [Color; 6] {
        self.0.map(|packed| {
            let [r, g, b] = unpack(packed);
            Color::linear(r, g, b)
        })
    }

    pub(crate) fn packed(self) -> [u32; 6] {
        self.0
    }

    /// What a surface with this normal receives; the shader does the same.
    pub fn facing(&self, normal: Vec3) -> Color {
        let colors = self.colors();
        let normal = normal.normalize_or_zero().to_array();
        let mut sum = Vec3::ZERO;
        for (axis, n) in normal.into_iter().enumerate() {
            let color = colors[axis * 2 + usize::from(n < 0.0)];
            sum += Vec3::new(color.r, color.g, color.b) * n * n;
        }
        Color::linear(sum.x, sum.y, sum.z)
    }
}

impl fmt::Debug for AmbientCube {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("AmbientCube").field(&self.colors()).finish()
    }
}

/// Where the ambient light of something drawn comes from.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum AmbientLight {
    /// The sky and the ground of the [`Atmosphere`](crate::Atmosphere).
    #[default]
    Scene,
    /// The light map set with
    /// [`Context::set_lightmap`](crate::Context::set_lightmap).
    Lightmap(LightmapRect),
    Cube(AmbientCube),
}

impl From<LightmapRect> for AmbientLight {
    fn from(rect: LightmapRect) -> Self {
        Self::Lightmap(rect)
    }
}

impl From<AmbientCube> for AmbientLight {
    fn from(cube: AmbientCube) -> Self {
        Self::Cube(cube)
    }
}

/// How something is drawn: its tint and its ambient light. A plain [`Color`] is
/// enough where there is no baked light; [`Color::lit_by`] adds it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Appearance {
    pub tint: Color,
    pub ambient: AmbientLight,
}

impl From<Color> for Appearance {
    fn from(tint: Color) -> Self {
        Self {
            tint,
            ambient: AmbientLight::Scene,
        }
    }
}

impl Color {
    /// This tint with baked light, for the draw functions of
    /// [`Context`](crate::Context).
    pub fn lit_by(self, light: impl Into<AmbientLight>) -> Appearance {
        Appearance {
            tint: self,
            ambient: light.into(),
        }
    }
}

const MANTISSA: i32 = 9;
const BIAS: i32 = 15;
/// (2^9 - 1) / 2^9 * 2^(31 - 15)
const BRIGHTEST: f32 = 65408.0;

/// Three numbers with 9 bits each and a common exponent of 5 bits: the graphics
/// device's `Rgb9e5Ufloat`.
pub(crate) fn pack(rgb: [f32; 3]) -> u32 {
    // Written like this, what is not a number becomes 0.
    let rgb = rgb.map(|c| if c > 0.0 { c.min(BRIGHTEST) } else { 0.0 });
    let largest = rgb[0].max(rgb[1]).max(rgb[2]);
    let power = |e: i32| (e as f32).exp2();
    // The exponent of the number itself, without the inexactness of `log2`.
    let floor_log2 = ((largest.to_bits() >> 23) as i32) - 127;
    let mut exponent = floor_log2.max(-BIAS - 1) + 1 + BIAS;
    if (largest / power(exponent - BIAS - MANTISSA)).round() >= power(MANTISSA) {
        exponent += 1;
    }
    let step = power(exponent - BIAS - MANTISSA);
    let [r, g, b] = rgb.map(|c| (c / step).round() as u32);
    r | g << 9 | b << 18 | (exponent as u32) << 27
}

fn unpack(packed: u32) -> [f32; 3] {
    let step = (((packed >> 27) as i32 - BIAS - MANTISSA) as f32).exp2();
    [0, 9, 18].map(|shift| ((packed >> shift) & 511) as f32 * step)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packing_keeps_colours() {
        for rgb in [
            [0.0; 3],
            [1.0, 0.5, 0.25],
            [0.999_9, 0.0, 0.3],
            [12.3, 700.0, 0.0],
            [1e-4, 2e-5, 0.0],
            [BRIGHTEST; 3],
        ] {
            let largest = rgb.into_iter().fold(0.0, f32::max);
            for (a, b) in unpack(pack(rgb)).into_iter().zip(rgb) {
                assert!((a - b).abs() <= largest / 500.0 + 1e-7, "{rgb:?}: {a}");
            }
        }
        // As the specification of the format has it.
        assert_eq!(pack([1.0, 0.0, 0.0]), 16 << 27 | 256);
        assert_eq!(unpack(pack([f32::NAN, -1.0, 2.0])), [0.0, 0.0, 2.0]);
        assert_eq!(unpack(pack([f32::INFINITY; 3])), [BRIGHTEST; 3]);
    }

    /// Written by Blender 5.2: red is x / 16, green y / 8 with y counted from
    /// the bottom, blue 0.5; the pixel at the bottom left is (5, 0.25, 0.1).
    #[test]
    fn a_file_of_blender_is_read_from_the_top() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/blender.hdr");
        let lightmap = load_lightmap(path).unwrap();
        assert_eq!(lightmap.size(), (16, 8));
        let near = |x: usize, y: usize, expected: [f32; 3]| {
            let found = unpack(lightmap.texels()[y * 16 + x]);
            let apart = found.iter().zip(expected).map(|(a, b)| (a - b).abs());
            assert!(apart.fold(0.0, f32::max) < 0.03, "{x}, {y}: {found:?}");
        };
        near(0, 7, [5.0, 0.25, 0.1]);
        near(0, 0, [0.0, 0.875, 0.5]);
        near(12, 0, [0.75, 0.875, 0.5]);
        near(12, 6, [0.75, 0.125, 0.5]);
    }

    #[test]
    fn broken_files_are_errors() {
        let dir = std::env::temp_dir().join(format!("engine-lightmap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("broken.hdr");
        let header = "#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n";
        for (what, contents) in [
            ("empty", String::new()),
            ("another format", "PNG".into()),
            ("no size", header.into()),
            ("no pixels", format!("{header}-Y 8 +X 16\n")),
            ("no width", format!("{header}-Y 8 +X 0\n")),
            ("huge", format!("{header}-Y 4000000000 +X 1\n")),
            ("large", format!("{header}-Y 20000 +X 20000\n")),
        ] {
            std::fs::write(&path, contents).unwrap();
            let result = load_lightmap(&path);
            assert!(matches!(result, Err(ModelError::Lightmap { .. })), "{what}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(load_lightmap(path).is_err());
        assert!(LightmapData::new(2, 2, &[[1.0; 3]; 3]).is_err());
    }

    #[test]
    fn a_cube_has_a_colour_for_each_direction() {
        let shades = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0].map(|c| Color::WHITE.scaled(c));
        let cube = AmbientCube::new(shades);
        let axes = [Vec3::X, Vec3::Y, Vec3::Z];
        let normals = axes.into_iter().flat_map(|axis| [axis, -axis]);
        for (normal, shade) in normals.zip(shades) {
            assert_eq!(cube.facing(normal), shade, "{normal}");
        }
        let between = cube.facing(Vec3::new(1.0, -1.0, 0.0)).r;
        assert!((between - 2.5).abs() < 1e-5);
    }
}
