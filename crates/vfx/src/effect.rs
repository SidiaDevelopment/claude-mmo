//! What a `.vfx` file says, after it has been read and found sound. `VFX.md`
//! describes the file; `parse.rs` reads it.

use std::collections::BTreeSet;

use engine::{EffectBlend, ParticleStyle};

use crate::curve::Curve;
use crate::read::Problems;

/// One effect: layers on a line of time.
#[derive(Debug, Clone, PartialEq)]
pub struct Effect {
    pub description: String,
    /// Seconds.
    pub length: f64,
    /// Begins again at its end until it is stopped.
    pub looping: bool,
    /// Seconds over which surfaces, lights, shake and the darkening go out when
    /// it is stopped.
    pub fade_out: f64,
    /// The points it expects besides `origin`, which always exists.
    pub points: Vec<String>,
    /// What of it can be set from outside, as the file declares it.
    pub variables: Vec<crate::Variable>,
    /// In the order of the file, which is the order they are drawn in.
    pub layers: Vec<Layer>,
}

impl Effect {
    /// Reads the text of a file. `pictures`: the names that exist, to check
    /// those the effect uses against; `None` checks nothing. Without errors
    /// there is an effect; warnings say what was put right.
    pub fn parse(text: &str, pictures: Option<&BTreeSet<String>>) -> (Option<Effect>, Problems) {
        crate::parse::parse(text, pictures, &crate::Settings::new())
    }

    /// The same with some of its variables set to something else than the
    /// file says.
    pub fn parse_with(
        text: &str,
        pictures: Option<&BTreeSet<String>>,
        settings: &crate::Settings,
    ) -> (Option<Effect>, Problems) {
        crate::parse::parse(text, pictures, settings)
    }

    /// The pictures its layers name.
    pub fn pictures(&self) -> BTreeSet<&str> {
        let looks = self.layers.iter().filter_map(|layer| match &layer.kind {
            LayerKind::Surface(surface) => Some(&surface.look),
            LayerKind::Ribbon(ribbon) => Some(&ribbon.look),
            _ => None,
        });
        looks
            .flat_map(|look| [look.picture.as_deref(), look.mask.as_deref()])
            .flatten()
            .collect()
    }

    /// The sounds its layers name: files of `sounds` beside the folder of
    /// the effects, without `.wav`.
    pub fn sounds(&self) -> BTreeSet<&str> {
        let sounds = self.layers.iter().filter_map(|layer| match &layer.kind {
            LayerKind::Sound(sound) => Some(sound.sound.as_str()),
            _ => None,
        });
        sounds.collect()
    }

    /// The name of a point by its number: 0 is `origin`, then [`Self::points`].
    pub fn point_name(&self, point: usize) -> &str {
        match point.checked_sub(1).and_then(|i| self.points.get(i)) {
            Some(name) => name,
            None => "origin",
        }
    }

    /// Seconds for which something that began lives on by itself: the longest
    /// life of a particle or the longest trail.
    pub(crate) fn memory(&self) -> f64 {
        let of = |layer: &Layer| match &layer.kind {
            LayerKind::Particles(particles) => f64::from(engine::longest_life(&particles.style)),
            LayerKind::Ribbon(ribbon) => ribbon.trail,
            _ => 0.0,
        };
        self.layers.iter().map(of).fold(0.0, f64::max)
    }
}

/// One thing that the effect shows for a part of its time.
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub name: String,
    /// Seconds after the effect begins.
    pub start: f64,
    /// Seconds.
    pub length: f64,
    /// `false`: read and checked, but not played.
    pub enabled: bool,
    pub kind: LayerKind,
}

/// More kinds may come.
// An effect has a handful of layers: their size does not matter.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum LayerKind {
    Particles(ParticlesLayer),
    Surface(SurfaceLayer),
    Ribbon(RibbonLayer),
    Light(LightLayer),
    Shake(ShakeLayer),
    Dim(DimLayer),
    Flash(FlashLayer),
    Plume(PlumeLayer),
    Sound(SoundLayer),
}

impl LayerKind {
    /// As the file says it.
    pub fn name(&self) -> &'static str {
        match self {
            LayerKind::Particles(_) => "particles",
            LayerKind::Surface(_) => "surface",
            LayerKind::Ribbon(_) => "ribbon",
            LayerKind::Light(_) => "light",
            LayerKind::Shake(_) => "shake",
            LayerKind::Dim(_) => "dim",
            LayerKind::Flash(_) => "flash",
            LayerKind::Plume(_) => "plume",
            LayerKind::Sound(_) => "sound",
        }
    }
}

/// Where a layer is.
#[derive(Debug, Clone, PartialEq)]
pub struct Placement {
    /// The number of the point: 0 is `origin`, then [`Effect::points`].
    pub at: usize,
    /// Metres from the point, along its own axes (those of the world if
    /// `upright`).
    pub offset: Curve<[f32; 3]>,
    /// Does not turn with the point: Y is up in the world.
    pub upright: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParticlesLayer {
    pub place: Placement,
    /// Degrees around X, Y and Z by which the emitter is turned.
    pub tilt: [f32; 3],
    /// Factor on the size of the area that particles begin in.
    pub area_scale: Curve<f32>,
    pub style: ParticleStyle,
    /// So many at the start of the layer...
    pub burst: Option<u32>,
    /// ...and again every so many seconds while it lasts.
    pub every: Option<f64>,
    /// Particles per second while the layer lasts.
    pub rate: Option<Curve<f32>>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Quad,
    Billboard,
    Beam,
    Ring {
        inner: Curve<f32>,
    },
    Sphere,
    Dome,
    Tube {
        top: Curve<f32>,
    },
    /// A picture laid on the ground and whatever else is in its box.
    Decal,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SurfaceLayer {
    pub place: Placement,
    pub shape: Shape,
    /// A beam that runs to another point, with an offset from it.
    pub to: Option<(usize, [f32; 3])>,
    /// Degrees around X, Y and Z.
    pub tilt: Curve<[f32; 3]>,
    /// Degrees around its own axis...
    pub turn: Curve<f32>,
    /// ...and more of them with every second.
    pub spin: f32,
    /// Metres: the radius.
    pub size: Curve<f32>,
    /// Factors on that along X, Y and Z.
    pub scale: Curve<[f32; 3]>,
    pub look: Look,
}

/// What a surface or a ribbon looks like: the engine's `EffectLook`, with
/// curves, and speeds for what scrolls.
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub picture: Option<String>,
    pub uv_scale: [f32; 2],
    pub uv_offset: [f32; 2],
    /// Pictures per second.
    pub uv_scroll: [f32; 2],
    pub mask: Option<String>,
    pub mask_scale: [f32; 2],
    pub mask_offset: [f32; 2],
    pub mask_scroll: [f32; 2],
    pub dissolve: Curve<f32>,
    pub dissolve_edge: Curve<f32>,
    pub dissolve_glow: Curve<f32>,
    pub color: Curve<[f32; 4]>,
    /// Factor on red, green and blue.
    pub brightness: Curve<f32>,
    pub alpha: Curve<f32>,
    pub blend: EffectBlend,
    pub rim: Curve<f32>,
    pub fade_u: Curve<[f32; 2]>,
    pub fade_v: Curve<[f32; 2]>,
    pub softness: f32,
    pub distort: Curve<f32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RibbonLayer {
    /// One side of the strip: a point and metres from it along its axes.
    pub from: (usize, [f32; 3]),
    /// The other side.
    pub to: (usize, [f32; 3]),
    /// The part of the line between the two that the strip covers.
    pub part: [f32; 2],
    /// Seconds of the way that it keeps.
    pub trail: f64,
    pub look: Look,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LightLayer {
    pub place: Placement,
    /// Its fourth number is not used.
    pub color: Curve<[f32; 4]>,
    pub intensity: Curve<f32>,
    /// Metres.
    pub radius: Curve<f32>,
    /// Metres: how large the thing is that shines.
    pub size: f32,
    /// How much darker it gets at most, 0 to 1...
    pub flicker: f32,
    /// ...and how often in a second, roughly.
    pub flicker_speed: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShakeLayer {
    pub place: Placement,
    /// Metres by which a camera at the point is moved at most.
    pub strength: Curve<f32>,
    /// Degrees by which it is turned at most.
    pub turn: Curve<f32>,
    /// Movements in a second, roughly.
    pub frequency: f32,
    /// Metres from the point beyond which nothing is felt.
    pub reach: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DimLayer {
    pub place: Placement,
    /// How much of the light of the world is taken away for a camera at the
    /// point: 0 none of it, 1 all.
    pub amount: Curve<f32>,
    /// Metres from the point beyond which nothing gets darker.
    pub reach: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FlashLayer {
    pub place: Placement,
    /// The colour that fills the picture, as the screen shows it at an amount
    /// of 1: red, green and blue from 0 to 1. Its fourth number is not used.
    pub color: Curve<[f32; 4]>,
    /// How much of the picture is the flash for a camera at the point: 0
    /// nothing, 1 all of it.
    pub amount: Curve<f32>,
    /// Metres from the point beyond which nothing is seen of it.
    pub reach: f32,
}

/// The outline of a cloud of smoke, in metres; the engine's `PlumeForm` with
/// curves.
// An effect has one or two of them: their size does not matter.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum PlumeShape {
    Ball {
        radius: Curve<f32>,
    },
    Mushroom {
        cap_height: Curve<f32>,
        cap_radius: Curve<f32>,
        cap_thickness: Curve<f32>,
        stem: Curve<f32>,
        foot: Curve<f32>,
        foot_thickness: Curve<f32>,
        collar_height: Curve<f32>,
        collar_radius: Curve<f32>,
    },
}

/// Smoke with a body; see the engine's `Plume`.
#[derive(Debug, Clone, PartialEq)]
pub struct PlumeLayer {
    pub place: Placement,
    /// Degrees around X, Y and Z.
    pub tilt: [f32; 3],
    /// Factor on every length of the form and of its lumps.
    pub size: Curve<f32>,
    pub shape: PlumeShape,
    /// Its fourth number is not used.
    pub color: Curve<[f32; 4]>,
    pub density: Curve<f32>,
    pub alpha: Curve<f32>,
    /// Metres that the lumps eat into the outline.
    pub rough: Curve<f32>,
    /// Metres: the size of the largest lumps.
    pub lumps: Curve<f32>,
    /// How much of it has fizzled out, 0 to 1.
    pub fizzle: Curve<f32>,
    /// Its fourth number is not used.
    pub fire: Curve<[f32; 4]>,
    pub heat: Curve<f32>,
    /// Turns that the cap has rolled...
    pub roll: Curve<f32>,
    /// ...and more of them with every second.
    pub roll_speed: f32,
    /// Metres that the smoke of stem and foot has risen...
    pub rise: Curve<f32>,
    /// ...and more of them with every second.
    pub rise_speed: f32,
}

/// Something that is heard.
#[derive(Debug, Clone, PartialEq)]
pub struct SoundLayer {
    pub place: Placement,
    /// The name of a file in `sounds`, without `.wav`.
    pub sound: String,
    /// 0 to 1 at the point. One that is played once takes the volume of its
    /// beginning.
    pub volume: Curve<f32>,
    /// Metres from the point beyond which nothing is heard.
    pub reach: f32,
    /// Goes on, again and again, for as long as the layer lasts; otherwise it
    /// is played once from the start of the layer to its own end.
    pub looping: bool,
}
