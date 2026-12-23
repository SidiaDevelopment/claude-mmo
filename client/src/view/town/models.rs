//! The models of a designed town: what is drawn of them, and what their marks say.

use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use engine::{
    load_gltf_marks, load_gltf_sharing, Color, Context, Mark, Mesh, MeshData, ModelError, Pictures,
    Sway, Vec3,
};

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

pub struct TownModel {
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

impl TownModel {
    /// The places of the marks that begin like this, in the model.
    pub fn marked<'a>(&'a self, begin: &'a str) -> impl Iterator<Item = Vec3> + 'a {
        let marks = self.marks.iter();
        marks
            .filter(move |m| m.name.starts_with(begin))
            .map(Mark::position)
    }
}

/// Loads models in the order of their names, on all processor cores. `shapes`: of which
/// the shape is needed as well.
pub fn load(
    ctx: &Context,
    folder: &Path,
    pictures: &Pictures,
    models: &[(&str, Option<Sway>)],
    shapes: &HashSet<&str>,
) -> Result<Vec<TownModel>, ModelError> {
    let parsed = parse_all(folder, pictures, models)?;
    let models = parsed.into_iter().zip(models);
    let upload = |(Parsed { mut shape, marks }, (name, sway)): (Parsed, &(_, Option<Sway>))| {
        let bounds = shape.bounds().unwrap_or_default();
        let size = bounds.1 - bounds.0;
        let is_roof = sway.is_none() && size.cmpge(ROOF).all();
        let shelter = is_roof.then(|| Arc::new(rain_cover::shape(&shape)));
        let kept = shapes.contains(name).then(|| rain_cover::shape(&shape));
        let glass = lamps::split_glass(&mut shape);
        let windows: Vec<Vec3> = marks
            .iter()
            .filter(|m| m.name.starts_with("window"))
            .map(Mark::position)
            .collect();
        let panes = panes(&shape, &windows);
        let mesh = ctx.create_mesh(&shape)?;
        let create = |mesh: Option<MeshData>| mesh.map(|m| ctx.create_mesh(&m)).transpose();
        Ok(TownModel {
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

fn parse_all(
    folder: &Path,
    pictures: &Pictures,
    models: &[(&str, Option<Sway>)],
) -> Result<Vec<Parsed>, ModelError> {
    let next = AtomicUsize::new(0);
    let done = Mutex::new(Vec::new());
    let work = || loop {
        let index = next.fetch_add(1, Ordering::Relaxed);
        let Some((name, _)) = models.get(index) else {
            return;
        };
        let parsed = parse(&folder.join(format!("{name}.gltf")), pictures);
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

fn parse(file: &Path, pictures: &Pictures) -> Result<Parsed, ModelError> {
    Ok(Parsed {
        shape: load_gltf_sharing(file, pictures)?,
        marks: load_gltf_marks(file)?,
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
    use super::super::Design;
    use super::*;
    use crate::game::testing;

    /// Every model that the design names is there, whole, and has a mark for each of
    /// its lanterns.
    #[test]
    fn all_models_of_the_town_can_be_loaded() {
        let assets = testing::assets();
        let town = Design::load(&assets.join("maps/town")).unwrap();
        let names: Vec<_> = town
            .sways
            .keys()
            .map(|name| (name.as_str(), None))
            .collect();
        assert!(names.len() > 200);
        let folder = assets.join("models");
        let parsed = parse_all(&folder, &Pictures::default(), &names).unwrap();
        for (model, (name, _)) in parsed.iter().zip(&names) {
            model.shape.validate().unwrap();
            let windows: Vec<Vec3> = model
                .marks
                .iter()
                .filter(|m| m.name.starts_with("window"))
                .map(Mark::position)
                .collect();
            let panes = panes(&model.shape, &windows);
            assert_eq!(panes.is_some(), !windows.is_empty(), "windows of {name}");
        }
    }
}
