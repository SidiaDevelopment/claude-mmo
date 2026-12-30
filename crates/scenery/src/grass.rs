//! Draws the grass that [`super::turf`] lets grow: how much of it, how far, and
//! in which light.

use engine::{Color, Context, Grass, GrassPatch, GrassStyle, GrassView, ModelError, Vec2};
use gamedata::MapDef;

use super::atmosphere::SkyTuning;
use super::clock::WorldTime;
use super::ground::{self, Floor};
use super::layout::Layout;
use super::plan::Object;
use super::props::Textures;
use super::scene_options::SceneOptions;
use super::turf::{Sward, Turf, PLANT_RADIUS};
use crate::weather::Shown;
use assets::{Maker, Progress};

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
    /// `None` where no server has a time.
    pub world_time: Option<WorldTime>,
}

/// The grass of one map. The default has none, and none grows on it.
#[derive(Default)]
pub struct Field {
    /// By the corner of their square.
    patches: Vec<(Vec2, GrassPatch)>,
    /// The ground around the playable area.
    near: Option<Floor>,
    /// Middle and radius of what stands in the grass by the rules of the scenery.
    rooted: Vec<(Vec2, f32)>,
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

/// Where grass grows on a map, and what stands in it.
pub struct Roots {
    near: Option<Floor>,
    rooted: Vec<(Vec2, f32)>,
}

/// Some squares of a [`Field`] that have grown again.
pub struct Grown {
    squares: Vec<Vec2>,
    patches: Vec<(Vec2, GrassPatch)>,
    rooted: Vec<(Vec2, f32)>,
}

impl Roots {
    /// The objects of the scenery are these now. Where that makes a difference.
    pub fn root(&mut self, objects: &[Object]) -> Vec<(Vec2, Vec2)> {
        let rooted = super::turf::rooted(objects);
        let old = std::mem::replace(&mut self.rooted, rooted);
        let key = |(at, radius): &(Vec2, f32)| [at.x, at.y, *radius].map(f32::to_bits);
        let was: std::collections::HashSet<_> = old.iter().map(key).collect();
        let is: std::collections::HashSet<_> = self.rooted.iter().map(key).collect();
        let gone = old.iter().filter(|root| !is.contains(&key(root)));
        let new = self.rooted.iter().filter(|root| !was.contains(&key(root)));
        let differ = gone.chain(new);
        differ
            .map(|(at, radius)| (*at - *radius - 1.0, *at + *radius + 1.0))
            .collect()
    }

    /// What grows between these corners.
    pub fn grow(
        self,
        gpu: &dyn Maker,
        grass: &Grass,
        map: &MapDef,
        layout: &Layout,
        areas: &[(Vec2, Vec2)],
    ) -> Result<Grown, ModelError> {
        let mut grown = Grown {
            squares: Vec::new(),
            patches: Vec::new(),
            rooted: self.rooted,
        };
        let Some(near) = self.near.as_ref().filter(|_| !areas.is_empty()) else {
            return Ok(grown);
        };
        let turf = Turf::among(map, layout, near, grown.rooted.clone());
        grown.squares = turf.squares();
        grown.squares.retain(|corner| {
            areas.iter().any(|(low, high)| {
                corner.cmplt(*high).all() && (*corner + super::turf::SQUARE).cmpgt(*low).all()
            })
        });
        let swards = grow_all(&turf, &grown.squares);
        grown.patches = planted(gpu, grass, &swards)?;
        Ok(grown)
    }
}

/// The grass of a whole map before it is on the graphics card.
#[derive(Default)]
pub struct Sown {
    swards: Vec<(Vec2, Sward)>,
    near: Option<Floor>,
    rooted: Vec<(Vec2, f32)>,
}

impl Sown {
    pub fn new(map: &MapDef, layout: &Layout, floors: &[Floor], objects: &[Object]) -> Self {
        let Some(near) = floors.first() else {
            return Self::default();
        };
        let rooted = super::turf::rooted(objects);
        let turf = Turf::among(map, layout, near, rooted.clone());
        let swards = grow_all(&turf, &turf.squares());
        Self {
            swards,
            near: Some(near.clone()),
            rooted,
        }
    }
}

impl Field {
    pub fn new(gpu: &dyn Maker, grass: &Grass, sown: Sown) -> Result<Self, ModelError> {
        let patches = planted(gpu, grass, &sown.swards)?;
        let plants: usize = sown.swards.iter().map(|(_, s)| s.plants.len()).sum();
        tracing::info!(plants, patches = patches.len(), "planted the grass");
        Ok(Self {
            patches,
            near: sown.near,
            rooted: sown.rooted,
        })
    }

    /// The grass on a square of a large map: its corner and its side in metres. On this
    /// thread alone, for others work on other squares.
    pub fn on_square(
        gpu: &dyn Maker,
        grass: &Grass,
        turf: &Turf,
        square: (Vec2, f32),
    ) -> Result<Self, ModelError> {
        let mut patches = Vec::new();
        for corner in turf.squares_on(square) {
            for sward in turf.grow(corner) {
                let patch = gpu.create_grass_patch(grass, &sward.plants)?;
                patches.push((corner, patch));
            }
        }
        Ok(Self {
            patches,
            ..Self::default()
        })
    }

    /// Lets it grow again where something was changed between these corners.
    pub fn regrow(
        &mut self,
        gpu: &dyn Maker,
        grass: &Grass,
        map: &MapDef,
        layout: &Layout,
        areas: &[(Vec2, Vec2)],
    ) -> Result<(), ModelError> {
        let grown = self.roots().grow(gpu, grass, map, layout, areas)?;
        self.replace(grown);
        Ok(())
    }

    /// What it takes to let some of it grow again elsewhere.
    pub fn roots(&self) -> Roots {
        Roots {
            near: self.near.clone(),
            rooted: self.rooted.clone(),
        }
    }

    /// Puts what [`Roots::grow`] made in its place.
    pub fn replace(&mut self, grown: Grown) {
        let Grown {
            squares,
            patches,
            rooted,
        } = grown;
        self.patches.retain(|(corner, _)| !squares.contains(corner));
        self.patches.extend(patches);
        self.rooted = rooted;
    }

    /// Whether there is grass at this level; otherwise something else has to
    /// make the ground look like a meadow.
    pub fn draw(&self, ctx: &mut Context, options: &GrassOptions) -> bool {
        let Some(density) = begin(ctx, options) else {
            return false;
        };
        self.draw_all(ctx, density);
        true
    }

    /// `density`: from [`begin`].
    pub fn draw_all(&self, ctx: &mut Context, density: f32) {
        for (_, patch) in &self.patches {
            ctx.draw_grass(patch, density);
        }
    }
}

/// Says how far grass is drawn from now on. Returns which part of all plants, or `None` if
/// there is to be no grass.
pub fn begin(ctx: &mut Context, options: &GrassOptions) -> Option<f32> {
    let (density, view) = options.level.view(options.scene.view.plants())?;
    ctx.set_grass_view(view);
    Some(density)
}

/// Metres from the eye at which the last of it ends; 0 if there is none.
pub fn farthest(options: &GrassOptions) -> f32 {
    let view = options.level.view(options.scene.view.plants());
    view.map_or(0.0, |(_, view)| view.fade_end)
}

fn planted(
    gpu: &dyn Maker,
    grass: &Grass,
    swards: &[(Vec2, Sward)],
) -> Result<Vec<(Vec2, GrassPatch)>, ModelError> {
    let patches = swards.iter().enumerate();
    patches
        .map(|(done, (corner, sward))| {
            gpu.tell(Progress {
                what: "Grass",
                done,
                of: swards.len(),
            });
            Ok((*corner, gpu.create_grass_patch(grass, &sward.plants)?))
        })
        .collect()
}

/// On all processor cores: there are millions of plants.
fn grow_all(turf: &Turf, squares: &[Vec2]) -> Vec<(Vec2, Sward)> {
    let threads = std::thread::available_parallelism().map_or(4, usize::from);
    let threads = threads.min(squares.len());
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
    let grown = grown.into_iter();
    grown
        .flat_map(|(index, swards)| swards.into_iter().map(move |sward| (squares[index], sward)))
        .collect()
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
