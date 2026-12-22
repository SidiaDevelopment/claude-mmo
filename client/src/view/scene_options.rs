//! Which of the costlier effects the scene is drawn with, besides those that
//! are [`engine::Effects`].

use engine::{Bloom, CloudQuality, Context, LocalLighting, ShadowQuality};

use super::clock::TimeOfDay;

/// How bright glowing surfaces are while glow is on, compared with a white
/// surface in the sun. From 4 on they get a glow around them.
const GLOWING: f32 = 5.0;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ShadowLevel {
    /// One map around the player; nothing far away has a shadow.
    Old,
    Low,
    #[default]
    Medium,
    High,
}

impl ShadowLevel {
    fn quality(self) -> ShadowQuality {
        match self {
            Self::Old => ShadowQuality::SINGLE,
            Self::Low => ShadowQuality::LOW,
            Self::Medium => ShadowQuality::MEDIUM,
            Self::High => ShadowQuality::HIGH,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SceneOptions {
    /// A calculated sky, which also lights the scene and colours the fog.
    pub sky: bool,
    /// Off: a flat layer. Need the calculated sky.
    pub clouds: CloudQuality,
    pub shadows: ShadowLevel,
    pub glow: bool,
    pub particles: bool,
    /// Needs the calculated sky.
    pub time: TimeOfDay,
    /// Length of a day of the day cycle.
    pub day_minutes: u32,
    /// From 0, the darkest, to 100.
    pub night_brightness: u32,
    /// How many lanterns throw shadows at the same time.
    pub light_shadows: u32,
}

impl Default for SceneOptions {
    fn default() -> Self {
        Self {
            sky: true,
            clouds: CloudQuality::Medium,
            shadows: ShadowLevel::default(),
            glow: true,
            particles: true,
            time: TimeOfDay::default(),
            day_minutes: 20,
            night_brightness: 60,
            light_shadows: 2,
        }
    }
}

impl SceneOptions {
    /// In minutes.
    pub const DAY: std::ops::RangeInclusive<u32> = 2..=120;
    pub const NIGHT_BRIGHTNESS: std::ops::RangeInclusive<u32> = 0..=100;
    pub const LIGHT_SHADOWS: [u32; 3] = [0, 2, 4];

    /// Without tone mapping the bright sky would be cut off to plain white, so
    /// the old one is shown then.
    pub fn calculated_sky(&self, ctx: &Context) -> bool {
        self.sky && ctx.effects().tone_mapping
    }

    /// What does not depend on the map. The engine only does something about it
    /// if it differs from the last frame.
    pub fn apply(&self, ctx: &mut Context) {
        ctx.set_shadow_quality(self.shadows.quality());
        ctx.set_local_lighting(LocalLighting {
            shadows: self.light_shadows,
            ..LocalLighting::default()
        });
        ctx.set_bloom(self.glow.then(Bloom::default));
        ctx.set_emissive_strength(if self.glow { GLOWING } else { 1.0 });
    }
}
