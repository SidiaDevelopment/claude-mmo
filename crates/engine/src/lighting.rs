//! What lights a place, and which lighting effects are switched on.

use glam::Vec3;

use crate::Color;

/// The scene's one directional light plus ambient light.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Light {
    /// Direction the light travels in (from the sun towards the scene). Any
    /// length except zero.
    pub direction: Vec3,
    pub color: Color,
    /// Light that reaches every surface, also those facing away. Only used
    /// while [`Effects::sky_light`] is off; [`Atmosphere`] has the colours that
    /// are used otherwise.
    pub ambient: Color,
}

impl Default for Light {
    fn default() -> Self {
        Self {
            direction: Vec3::new(-0.5, -1.0, -0.6),
            color: Color::linear(1.0, 0.95, 0.85).scaled(0.9),
            ambient: Color::linear(0.30, 0.34, 0.42),
        }
    }
}

/// The lighting effects, each of which can be switched at any time: for the
/// player's options. All are on by default. Set them with
/// [`Context::set_effects`](crate::Context::set_effects); shadows have their
/// own switch, [`Context::set_shadows`](crate::Context::set_shadows).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Effects {
    /// Surfaces are lit by the sky from above and by the ground from below,
    /// instead of by one ambient colour from everywhere. Costs nothing.
    pub sky_light: bool,
    /// Corners, and where things stand on each other, get less ambient light.
    pub ambient_occlusion: AmbientOcclusion,
    /// Bright light rolls off like on film instead of being cut off. Costs
    /// next to nothing.
    pub tone_mapping: bool,
    /// The distance fades into the colour of the horizon. Costs next to
    /// nothing.
    pub fog: bool,
    /// Light maps and ambient cubes replace the ambient light where the game
    /// has them; see [`Color::lit_by`]. Costs next to nothing.
    pub baked_light: bool,
    /// Bumps, shine and height of materials that have a
    /// [`Detail`](crate::Detail).
    pub surface_detail: SurfaceDetail,
}

impl Effects {
    pub const ALL: Self = Self {
        sky_light: true,
        ambient_occlusion: AmbientOcclusion::High,
        tone_mapping: true,
        fog: true,
        baked_light: true,
        surface_detail: SurfaceDetail::Displacement,
    };
    pub const NONE: Self = Self {
        sky_light: false,
        ambient_occlusion: AmbientOcclusion::Off,
        tone_mapping: false,
        fog: false,
        baked_light: false,
        surface_detail: SurfaceDetail::Off,
    };
}

impl Default for Effects {
    fn default() -> Self {
        Self::ALL
    }
}

/// How much of a [`Detail`](crate::Detail) is shown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SurfaceDetail {
    /// Only colours: everything is matte and smooth.
    Off,
    /// Bumps and shine in the light.
    NormalMaps,
    /// Also moves ground that has a [`Displacement`](crate::Displacement).
    #[default]
    Displacement,
}

/// Quality of the ambient occlusion.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AmbientOcclusion {
    Off,
    /// Fewer samples. Both are calculated at half the resolution.
    Low,
    #[default]
    High,
}

/// What the air and the sky of a place are like: for the game to set for each
/// scene with [`Context::set_atmosphere`](crate::Context::set_atmosphere).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Atmosphere {
    /// Light from straight above.
    pub sky_light: Color,
    /// Light that the ground throws back up.
    pub ground_light: Color,
    /// Colour of the distance. With fog the sky has this colour at the horizon
    /// and changes to [`Context::set_sky_color`](crate::Context::set_sky_color)
    /// further up, so that the world ends without an edge. Both appear exactly
    /// as given: neither tone mapping nor exposure changes them.
    pub fog_color: Color,
    /// Metres from the camera to where the fog begins.
    pub fog_start: f32,
    /// Metres from the camera to where nothing but fog can be seen.
    pub fog_end: f32,
    /// Brightness of everything but sky and fog, a factor on all light. Only
    /// used by the tone mapping.
    pub exposure: f32,
    /// Strength of the ambient occlusion on surfaces with a light map, from 0
    /// to 1. The light map already contains the shade of everything large.
    pub lightmap_occlusion: f32,
}

impl Default for Atmosphere {
    fn default() -> Self {
        Self {
            sky_light: Color::linear(0.40, 0.48, 0.62),
            ground_light: Color::linear(0.20, 0.20, 0.13),
            fog_color: Color::hex(0x8fc2ec),
            fog_start: 40.0,
            fog_end: 190.0,
            exposure: 1.0,
            lightmap_occlusion: 0.5,
        }
    }
}
