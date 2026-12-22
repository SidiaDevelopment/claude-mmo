//! What the game can say about clouds with a thickness. `render/clouds.rs` draws
//! them.

use glam::Vec2;

/// How much work the clouds of a [`Cloudscape`] are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CloudQuality {
    /// The flat layer, as without a [`Cloudscape`].
    Off,
    /// Half of the resolution, few steps.
    Low,
    /// Two thirds of the resolution.
    #[default]
    Medium,
    /// The full resolution, more steps.
    High,
}

/// Clouds with a thickness that light shines into, instead of the flat layer of a
/// calculated [`Sky`](crate::Sky); for the game to set with
/// [`Context::set_cloudscape`](crate::Context::set_cloudscape). How much of the sky
/// they cover and how fast they move still comes from
/// [`Sky::clouds`](crate::Sky::clouds). `crates/engine/SKY.md` describes how to use
/// it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cloudscape {
    pub quality: CloudQuality,
    /// Height in the world, in metres, where the clouds begin. The camera has to
    /// stay below it.
    pub base: f32,
    /// Where the highest ones end; most stay lower.
    pub top: f32,
    /// How large everything about them is; 1: masses of one to three kilometres, in
    /// groups with blue between them. Smaller ones also throw smaller shadows. Goes
    /// well with other heights: at 0.5 a `top` that is lower.
    pub scale: f32,
    /// How thick the fog in them is: 1 is a normal cloud, 0.3 a thin veil.
    pub density: f32,
    /// How fast they change their shape while they move; 0: not at all.
    pub evolution: f32,
    /// How much of the light of the sun or moon is missing in the shadow of a
    /// thick cloud, from 0 to 1. 0: they throw none, at no cost.
    pub shadows: f32,
    /// Where they move to and how fast, along X and Z in metres per second.
    /// `None`: as fast as [`Clouds::velocity`](crate::Clouds::velocity) says, but
    /// where the [`Wind`](crate::Wind) in the grass blows to.
    pub velocity: Option<Vec2>,
}

impl Default for Cloudscape {
    fn default() -> Self {
        Self {
            quality: CloudQuality::Medium,
            base: 900.0,
            top: 3000.0,
            scale: 1.0,
            density: 1.0,
            evolution: 1.0,
            shadows: 0.95,
            velocity: None,
        }
    }
}
