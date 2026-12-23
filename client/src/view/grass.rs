//! Draws the grass that [`super::turf`] lets grow: how much of it, how far, and
//! in which light.

use engine::{
    AmbientLight, Color, Context, Grass, GrassLight, GrassPatch, GrassStyle, GrassView, ModelError,
};
use gamedata::MapDef;

use super::atmosphere::SkyTuning;
use super::ground::{self, Floor};
use super::layout::Layout;
use super::plan::Object;
use super::props::Textures;
use super::scene_options::SceneOptions;
use super::turf::{Sward, Turf, PLANT_RADIUS};
use crate::weather::Shown;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GrassLevel {
    /// Single tufts on the textured ground.
    Off,
    Low,
    Medium,
    #[default]
    High,
}

impl GrassLevel {
    /// Which part of all plants is drawn, and how far. `None`: no blades.
    fn view(self, farther: f32) -> Option<(f32, GrassView)> {
        let (density, full, fade_start, fade_end) = match self {
            Self::Off => return None,
            Self::Low => (0.35, 9.0, 18.0, 30.0),
            Self::Medium => (0.65, 11.0, 27.0, 42.0),
            Self::High => (1.0, 12.0, 35.0, 55.0),
        };
        let view = GrassView {
            full,
            fade_start: fade_start * farther,
            fade_end: fade_end * farther,
            ..GrassView::default()
        };
        Some((density, view))
    }
}

/// How the grass, and with it the rest of the scenery, is to be drawn now.
#[derive(Debug, Clone, Copy, Default)]
pub struct GrassOptions {
    pub level: GrassLevel,
    /// Where the wind and the clouds stand still, in seconds. A script sets it,
    /// so that its pictures are the same every time.
    pub wind_time: Option<f64>,
    pub scene: SceneOptions,
    pub sky: SkyTuning,
    pub weather: Shown,
}

/// The grass of one map.
pub struct Field {
    patches: Vec<GrassPatch>,
}

/// The one kind of grass, in the colours of the ground texture.
pub fn style(textures: &Textures) -> GrassStyle {
    let ground = ground::mean_color(&textures.grass);
    GrassStyle {
        blades: 3,
        radius: PLANT_RADIUS,
        root: ground.scaled(0.5),
        tip: ground.scaled(1.95),
        // Straw: as light, but the green is gone out of it.
        dry: Color::linear(ground.g * 2.3, ground.g * 2.3, ground.g * 0.95),
        ground,
        bend: 0.4,
    }
}

impl Field {
    /// `ambient`: how each of the grounds is lit.
    pub fn new(
        ctx: &Context,
        grass: &Grass,
        map: &MapDef,
        floors: &[Floor],
        objects: &[Object],
        ambient: &[AmbientLight],
    ) -> Result<Self, ModelError> {
        let start = std::time::Instant::now();
        let Some(near) = floors.first() else {
            return Ok(Self {
                patches: Vec::new(),
            });
        };
        let layout = Layout::new(map);
        let swards = grow_all(&Turf::new(map, &layout, near, objects));
        let grown = start.elapsed();
        let lights: Vec<GrassLight> = floors
            .iter()
            .zip(ambient)
            .map(|(floor, ambient)| GrassLight {
                lightmap: match ambient {
                    AmbientLight::Lightmap(rect) => Some(floor.lightmap(*rect)),
                    _ => None,
                },
                cube: None,
            })
            .collect();
        let patches: Vec<GrassPatch> = swards
            .iter()
            .map(|s| {
                let light = lights.get(s.floor).copied().unwrap_or_default();
                ctx.create_grass_patch(grass, &s.plants, &light)
            })
            .collect::<Result<_, _>>()?;
        let plants: usize = swards.iter().map(|s| s.plants.len()).sum();
        tracing::info!(map = map.key, plants, patches = patches.len(), ?grown, took = ?start.elapsed(), "planted the grass");
        Ok(Self { patches })
    }

    /// Whether there is grass at this level; otherwise something else has to
    /// make the ground look like a meadow.
    pub fn draw(&self, ctx: &mut Context, options: &GrassOptions) -> bool {
        let farther = options.scene.view.plants();
        let Some((density, view)) = options.level.view(farther) else {
            return false;
        };
        ctx.set_grass_view(view);
        for patch in &self.patches {
            ctx.draw_grass(patch, density);
        }
        true
    }
}

/// On all processor cores: there are millions of plants.
fn grow_all(turf: &Turf) -> Vec<Sward> {
    let squares = turf.squares();
    let threads = std::thread::available_parallelism().map_or(4, usize::from);
    // Many small shares: some squares are nearly empty.
    let next = std::sync::atomic::AtomicUsize::new(0);
    let work = || {
        let mut grown = Vec::new();
        loop {
            let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let Some(square) = squares.get(index) else {
                return grown;
            };
            grown.push((index, turf.grow(*square)));
        }
    };
    let mut grown = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..threads).map(|_| scope.spawn(work)).collect();
        let finished = threads.into_iter().map(std::thread::ScopedJoinHandle::join);
        // A panic goes on here.
        finished
            .flat_map(|r| r.unwrap_or_else(|panic| std::panic::resume_unwind(panic)))
            .collect::<Vec<_>>()
    });
    grown.sort_unstable_by_key(|(index, _)| *index);
    grown.into_iter().flat_map(|(_, swards)| swards).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_level_has_more_than_the_one_before() {
        let views = [GrassLevel::Low, GrassLevel::Medium, GrassLevel::High].map(|l| l.view(1.0));
        assert!(GrassLevel::Off.view(1.0).is_none());
        for pair in views.windows(2) {
            let ((less, near), (more, far)) = (pair[0].unwrap(), pair[1].unwrap());
            assert!(less < more && near.full <= far.full);
            assert!(near.fade_end < far.fade_end && far.fade_start < far.fade_end);
        }
    }
}
