//! Which of the costlier effects the scene is drawn with, besides those that
//! are [`engine::Effects`].

use engine::{
    Bloom, CloudQuality, Context, Lighting, LocalLighting, RainQuality, ShadowQuality, WaterQuality,
};

use super::clock::TimeOfDay;
use crate::weather::{Choice, Flashes};

/// How bright glowing surfaces are while glow is on, compared with a white
/// surface in the sun. From 4 on they get a glow around them.
const GLOWING: f32 = 5.0;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ShadowLevel {
    /// Everything that stands still is worked out once, and the lanterns too
    /// ([`SceneOptions::has_baked_lanterns`]). A trial.
    Baked,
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
            Self::Baked => ShadowQuality::BAKED,
            Self::Old => ShadowQuality::SINGLE,
            Self::Low => ShadowQuality::LOW,
            Self::Medium => ShadowQuality::MEDIUM,
            Self::High => ShadowQuality::HIGH,
        }
    }
}

/// How large the pictures on models are. Counts from the next start: what is
/// loaded stays as it is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TextureLevel {
    #[default]
    Full,
    Half,
    Quarter,
}

impl TextureLevel {
    /// How many of the largest versions of a picture are left out.
    pub fn skip(self) -> u32 {
        match self {
            Self::Full => 0,
            Self::Half => 1,
            Self::Quarter => 2,
        }
    }
}

/// How far one sees. All distances that this is about go together.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ViewDistance {
    /// As it was made at first.
    Near,
    #[default]
    Normal,
    Far,
}

impl ViewDistance {
    fn pick(self, near: f32, normal: f32, far: f32) -> f32 {
        match self {
            Self::Near => near,
            Self::Normal => normal,
            Self::Far => far,
        }
    }

    /// Factor on where fog begins and ends.
    pub fn fog(self) -> f32 {
        self.pick(1.0, 1.6, 2.25)
    }

    /// Factor on how far shadows of the sun reach. At the first level they reach
    /// farther than one can see.
    fn shadows(self) -> f32 {
        self.pick(1.0, 1.25, 1.5)
    }

    /// Factor on how far grass, flowers and bushes are drawn: they cost most.
    pub fn plants(self) -> f32 {
        self.pick(1.0, 1.3, 1.6)
    }

    /// Up to how many metres monsters have a plate.
    pub fn plates(self) -> f32 {
        self.pick(32.0, 50.0, 64.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SceneOptions {
    pub view: ViewDistance,
    /// A calculated sky, which also lights the scene and colours the fog.
    pub sky: bool,
    /// How well light from the sky and from sunlit surfaces follows what is around.
    pub lighting: Lighting,
    /// Off: a flat surface that stands still.
    pub water: WaterQuality,
    /// Off: a flat layer. Need the calculated sky.
    pub clouds: CloudQuality,
    pub shadows: ShadowLevel,
    /// Used from the next start on: [`Self::apply`] does nothing about it.
    pub textures: TextureLevel,
    pub glow: bool,
    pub particles: bool,
    /// Lanterns, fires and spells light smoke that has a body.
    pub smoke_lights: bool,
    /// Needs the calculated sky.
    pub time: TimeOfDay,
    /// Length of a day of the day cycle.
    pub day_minutes: u32,
    /// From 0, the darkest, to 100.
    pub night_brightness: u32,
    /// How many lanterns throw shadows at the same time. Choosing the lighting chooses
    /// this too, see [`Self::lamp_shadows`].
    pub light_shadows: u32,
    /// Instead of that: the light of the lanterns is worked out once for a map, and only read
    /// after that. Those that are carried or cast still shine as usual.
    pub baked_lanterns: bool,
    /// Needs the calculated sky.
    pub weather: Choice,
    pub lightning: Flashes,
    /// Off: no drops, but it still gets wet.
    pub rain: RainQuality,
    /// For each pixel: they smooth the edges.
    pub samples: u32,
    /// Size of the scene, in percent of each side of the window.
    pub render_scale: u32,
}

impl Default for SceneOptions {
    fn default() -> Self {
        Self {
            view: ViewDistance::default(),
            lighting: Lighting::Medium,
            water: WaterQuality::Medium,
            sky: true,
            clouds: CloudQuality::Medium,
            shadows: ShadowLevel::default(),
            textures: TextureLevel::default(),
            glow: true,
            particles: true,
            smoke_lights: false,
            time: TimeOfDay::default(),
            day_minutes: 20,
            night_brightness: 60,
            light_shadows: Self::lamp_shadows(Lighting::Medium),
            baked_lanterns: false,
            weather: Choice::Automatic,
            lightning: Flashes::Full,
            rain: RainQuality::Medium,
            samples: 4,
            render_scale: 100,
        }
    }
}

impl SceneOptions {
    /// In minutes.
    pub const DAY: std::ops::RangeInclusive<u32> = 2..=120;
    pub const NIGHT_BRIGHTNESS: std::ops::RangeInclusive<u32> = 0..=100;
    pub const LIGHT_SHADOWS: [u32; 6] = [0, 2, 4, 8, 16, 32];
    pub const SAMPLES: [u32; 3] = [1, 2, 4];
    pub const RENDER_SCALE: std::ops::RangeInclusive<u32> = 50..=100;

    /// How many lanterns throw shadows with this lighting. What has none shines through
    /// walls, a little.
    pub fn lamp_shadows(lighting: Lighting) -> u32 {
        match lighting {
            Lighting::Low => 4,
            Lighting::Medium | Lighting::High => 32,
        }
    }

    /// To be called when the player may have changed the options: `before` is what the
    /// lighting was.
    pub fn follow_lighting(&mut self, before: Lighting) {
        if self.lighting != before {
            self.light_shadows = Self::lamp_shadows(self.lighting);
        }
    }

    /// With baked shadows there are no others.
    pub fn has_baked_lanterns(&self) -> bool {
        self.baked_lanterns || self.shadows == ShadowLevel::Baked
    }

    /// Without tone mapping the bright sky would be cut off to plain white, so
    /// the old one is shown then.
    pub fn calculated_sky(&self, ctx: &Context) -> bool {
        self.sky && ctx.effects().tone_mapping
    }

    /// The size and the edges of the picture. Also to be called before anything is
    /// loaded: much is made for one number of samples.
    pub fn apply_resolution(&self, ctx: &mut Context) {
        ctx.set_samples(self.samples);
        ctx.set_render_scale(self.render_scale);
    }

    /// What does not depend on the map. The engine only does something about it
    /// if it differs from the last frame. Not the textures: a change in between
    /// would leave some pictures large and some small.
    pub fn apply(&self, ctx: &mut Context) {
        self.apply_resolution(ctx);
        let quality = self.shadows.quality();
        ctx.set_shadow_quality(ShadowQuality {
            distance: quality.distance * self.view.shadows(),
            ..quality
        });
        let baked = self.has_baked_lanterns();
        // Spells and portals are left.
        let shadows = self.light_shadows.min(if baked { 4 } else { u32::MAX });
        ctx.set_local_lighting(LocalLighting {
            shadows,
            still: baked,
            // All maps are kept: the more lanterns, the smaller each.
            shadow_resolution: match (shadows, self.lighting) {
                (0..=4, _) => 512,
                (5..=8, _) | (_, Lighting::High) => 384,
                _ => 256,
            },
            shadow_updates: match self.lighting {
                Lighting::Low => 8,
                Lighting::Medium => 12,
                Lighting::High => 16,
            },
            ..LocalLighting::default()
        });
        ctx.set_lighting(self.lighting);
        ctx.set_plume_lights(self.smoke_lights);
        ctx.set_bloom(self.glow.then(Bloom::default));
        ctx.set_emissive_strength(if self.glow { GLOWING } else { 1.0 });
    }
}
