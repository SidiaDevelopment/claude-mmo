//! The models of the things of a map: what is drawn of them, and what their marks say.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use assets::{Maker, Progress, Reader};
use engine::{Color, Mark, Mesh, MeshData, ModelError, Sway, Vec3};

use super::super::lamps;
use super::super::rain_cover;

/// How far the light of a window lies in front of its glass.
const BEFORE_GLASS: f32 = 0.012;
/// Glass is this close to the mark of its window, in metres.
const OF_WINDOW: f32 = 1.5;
/// What is at least this large each way keeps the rain off what is below it.
const ROOF: Vec3 = Vec3::new(1.1, 1.0, 1.1);

/// A model as it comes from its file.
struct Parsed {
    shape: MeshData,
    marks: Vec<Mark>,
}

pub struct ThingModel {
    pub mesh: Mesh,
    /// Its lanterns' glass and its fires.
    pub glass: Option<Mesh>,
    /// The light behind its windows.
    pub panes: Option<Mesh>,
    pub marks: Vec<Mark>,
    /// Smallest and largest corner.
    pub bounds: (Vec3, Vec3),
    /// Its shape, if it is a roof.
    pub shelter: Option<Arc<MeshData>>,
    /// The same of those that were asked for.
    pub shape: Option<MeshData>,
    pub sways: bool,
}

impl ThingModel {
    /// The places of the marks that begin like this, in the model.
    pub fn marked<'a>(&'a self, begin: &'a str) -> impl Iterator<Item = Vec3> + 'a {
        let marks = self.marks.iter();
        marks
            .filter(move |m| m.name.starts_with(begin))
            .map(Mark::position)
    }
}

/// A model to be loaded.
#[derive(Clone, Copy)]
pub struct Wanted<'a> {
    /// Path under the assets.
    pub model: &'a Arc<str>,
    pub sway: Option<Sway>,
    /// Whether its shape is needed as well.
    pub shape: bool,
}

type Key = (Arc<str>, Option<[u32; 3]>);

/// The models of the things of all maps that stand somewhere now. One is gone with the
/// last scenery that has it, and is read again by the next that needs it.
#[derive(Default)]
pub struct Models {
    known: Mutex<HashMap<Key, Weak<ThingModel>>>,
    /// The shapes of all are kept, for whoever has to find what is under the mouse.
    pub shapes: bool,
}

impl Models {
    /// In the order of `wanted`. What is not known yet is loaded. `files` notes all of
    /// them: they are in use for as long as it is there.
    pub fn get(
        &self,
        gpu: &dyn Maker,
        files: &Reader,
        wanted: &[Wanted],
    ) -> Result<Vec<Arc<ThingModel>>, ModelError> {
        let key = |wanted: &Wanted| {
            let sway = wanted
                .sway
                .map(|s| [s.strength, s.flutter, s.root.unwrap_or(0.0)]);
            let sway = sway.map(|numbers| numbers.map(f32::to_bits));
            (wanted.model.clone(), sway)
        };
        let wanted = wanted.iter().map(|wanted| Wanted {
            shape: wanted.shape || self.shapes,
            ..*wanted
        });
        let wanted: Vec<Wanted> = wanted.collect();
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        known.retain(|_, model| model.strong_count() > 0);
        let mut found: Vec<Option<Arc<ThingModel>>> = Vec::new();
        for wanted in &wanted {
            files.uses(wanted.model);
            let model = known.get(&key(wanted)).and_then(Weak::upgrade);
            found.push(model.filter(|model| !wanted.shape || model.shape.is_some()));
        }
        let missing = wanted
            .iter()
            .zip(&found)
            .filter(|(_, model)| model.is_none());
        let missing: Vec<Wanted> = missing.map(|(wanted, _)| *wanted).collect();
        // Another thread may load for seconds, and waits for the window while it does. The
        // window must never wait for that thread here.
        drop(known);
        let loaded = load(gpu, files, &missing)?;
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        let mut loaded = loaded.into_iter().zip(&missing);
        let all = found.into_iter().filter_map(|model| {
            model.or_else(|| {
                let (model, wanted) = loaded.next()?;
                let model = Arc::new(model);
                known.insert(key(wanted), Arc::downgrade(&model));
                Some(model)
            })
        });
        Ok(all.collect())
    }

    /// Reads all of them again when they are needed next.
    pub fn forget(&self) {
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        known.clear();
    }

    /// Reads those again whose files are `stale`, when they are needed next. Returns
    /// whether there is one.
    pub fn forget_files(&self, stale: impl Fn(&str) -> bool) -> bool {
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        let before = known.len();
        known.retain(|(model, _), _| !stale(model));
        known.len() < before
    }
}

/// Loads models in this order, on all processor cores.
fn load(gpu: &dyn Maker, files: &Reader, models: &[Wanted]) -> Result<Vec<ThingModel>, ModelError> {
    let of = models.len();
    let tell = |done| {
        if of > 0 {
            gpu.tell(Progress {
                what: "Models",
                done,
                of,
            });
        }
    };
    tell(0);
    let parsed = parse_all(files, models)?;
    let models = parsed.into_iter().zip(models).enumerate();
    let upload = |(i, (Parsed { mut shape, marks }, wanted)): (usize, (Parsed, &Wanted))| {
        tell(i);
        let sway = &wanted.sway;
        let bounds = shape.bounds().unwrap_or_default();
        let size = bounds.1 - bounds.0;
        let is_roof = sway.is_none() && size.cmpge(ROOF).all();
        let shelter = is_roof.then(|| Arc::new(rain_cover::shape(&shape)));
        let kept = wanted.shape.then(|| rain_cover::shape(&shape));
        let glass = lamps::split_glass(&mut shape);
        let windows: Vec<Vec3> = marks
            .iter()
            .filter(|m| m.name.starts_with("window"))
            .map(Mark::position)
            .collect();
        let panes = panes(&shape, &windows);
        let mesh = gpu.create_mesh(&shape)?;
        let create = |mesh: Option<MeshData>| mesh.map(|m| gpu.create_mesh(&m)).transpose();
        Ok(ThingModel {
            mesh: match sway {
                Some(sway) => mesh.swaying(*sway),
                None => mesh,
            },
            glass: create(glass)?,
            panes: create(panes)?,
            marks,
            bounds,
            shelter,
            shape: kept,
            sways: sway.is_some(),
        })
    };
    models.map(upload).collect()
}

fn parse_all(files: &Reader, models: &[Wanted]) -> Result<Vec<Parsed>, ModelError> {
    let next = AtomicUsize::new(0);
    let done = Mutex::new(Vec::new());
    let work = || loop {
        let index = next.fetch_add(1, Ordering::Relaxed);
        let Some(wanted) = models.get(index) else {
            return;
        };
        let parsed = parse(files, wanted.model);
        let mut done = done.lock().unwrap_or_else(PoisonError::into_inner);
        done.push((index, parsed));
    };
    let threads = std::thread::available_parallelism().map_or(4, usize::from);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(work);
        }
    });
    let mut done = done.into_inner().unwrap_or_else(PoisonError::into_inner);
    done.sort_unstable_by_key(|(index, _)| *index);
    done.into_iter().map(|(_, parsed)| parsed).collect()
}

fn parse(files: &Reader, file: &str) -> Result<Parsed, ModelError> {
    Ok(Parsed {
        shape: files.shape(file)?,
        marks: files.marks(file)?,
    })
}

/// The glass of the windows with a mark, as something that shines. In the models glass
/// has nothing but its colour: blue, which no wall and no frame is.
fn panes(model: &MeshData, windows: &[Vec3]) -> Option<MeshData> {
    let mut panes = MeshData::default();
    if windows.is_empty() {
        return None;
    }
    for triangle in model.indices.as_chunks::<3>().0 {
        let corners = triangle.map(|i| model.vertices[i as usize]);
        let [a, b, c] = corners.map(|v| Vec3::from(v.position));
        let across = (b - a).cross(c - a);
        let middle = (a + b + c) / 3.0;
        let large = across.length() > 0.12;
        let outwards = across.normalize_or_zero();
        let is_glass = |v: &engine::Vertex| {
            let [r, g, b, _] = v.color;
            r < 0.62 * b && g > 0.6 * b && g < 0.95 * b && b > 0.12
        };
        if !large
            || outwards.y.abs() > 0.5
            || !corners.iter().all(is_glass)
            || !windows.iter().any(|w| w.distance(middle) < OF_WINDOW)
        {
            continue;
        }
        let first = panes.vertices.len() as u32;
        panes.indices.extend([first, first + 1, first + 2]);
        panes.vertices.extend(corners.map(|v| engine::Vertex {
            position: (Vec3::from(v.position) + outwards * BEFORE_GLASS).to_array(),
            normal: v.normal,
            color: Color::WHITE.to_array(),
            glow: 1.0,
            ..Default::default()
        }));
    }
    (!panes.indices.is_empty()).then_some(panes)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::testing;

    /// Every model that a map names is there, whole, and has a mark for each of its
    /// lanterns.
    #[test]
    fn all_models_of_the_maps_can_be_loaded() {
        let data = testing::data();
        let things = data.maps.iter().flat_map(|map| &map.scene.things);
        let models: BTreeSet<&Arc<str>> = things.filter_map(|t| t.model.as_ref()).collect();
        assert!(models.len() > 200);
        let wanted = models.into_iter().map(|model| Wanted {
            model,
            sway: None,
            shape: false,
        });
        let wanted: Vec<Wanted> = wanted.collect();
        let parsed = parse_all(&testing::reader(), &wanted).unwrap();
        for (model, wanted) in parsed.iter().zip(&wanted) {
            model.shape.validate().unwrap();
            let windows: Vec<Vec3> = model
                .marks
                .iter()
                .filter(|m| m.name.starts_with("window"))
                .map(Mark::position)
                .collect();
            let panes = panes(&model.shape, &windows);
            assert_eq!(panes.is_some(), !windows.is_empty(), "{}", wanted.model);
        }
    }
}
