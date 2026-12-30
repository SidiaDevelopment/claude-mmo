//! All of a large map as one sees it from high above: its ground in coarse squares that are
//! coloured as on the [chart](crate::chart), with roofs, trees, paths and water. It is for
//! an editor, which looks at places of which [`Scenery`] has built nothing: farther away
//! than its pieces reach, or where they are still on their way.

use std::collections::{BTreeSet, HashMap};
use std::sync::mpsc::{channel, Receiver, TryRecvError};

use engine::{Color, Context, Mat4, Mesh, MeshData, ModelError, Uploads, Vec2, Vec3, Vertex};
use gamedata::MapDef;

use crate::chart::Drawing;
use crate::coast::Coast;
use crate::ground::{self, two_triangles};
use crate::layout::Layout;
use crate::parallel::side_by_side;
use crate::scene::streamed::{between, corner_of, At, BEYOND, SIDE};
use crate::scene::Scenery;

/// Metres between two vertices on the map, and where nobody gets to.
const STEP: f32 = 2.5;
const STEP_BEYOND: f32 = 20.0;
/// What the land around the map fades into, so that it has no edge: about the sky behind it.
const HAZE: Vec3 = Vec3::new(217.0, 233.0, 240.0);
/// So many metres from the map that begins and is done.
const FADES: (f32, f32) = (90.0, BEYOND - 40.0);
/// How deep the edges hang down.
const HEM: f32 = 4.0;
/// So many squares along x and z are drawn at once where nothing is built.
const TOGETHER: i32 = 4;
/// So far a thing reaches over the ground at most.
const REACH: f32 = 30.0;

/// None: there is only sea.
type Made = Vec<(At, Option<Large>)>;

/// Some squares, together and one by one.
struct Large {
    all: Mesh,
    squares: Vec<(At, Mesh)>,
}

fn large_at((x, z): At) -> At {
    (x.div_euclid(TOGETHER), z.div_euclid(TOGETHER))
}

#[derive(Default)]
pub struct Afar {
    squares: HashMap<At, Large>,
    making: Option<Receiver<Made>>,
    /// What has to be made again after that, by the places of the large ones.
    late: BTreeSet<At>,
}

impl Afar {
    /// Begins to make all of it on a thread.
    pub fn new(uploads: Uploads, map: &MapDef) -> Self {
        let (min, max) = (Vec2::from(map.min) - BEYOND, Vec2::from(map.max) + BEYOND);
        let mut afar = Self::default();
        afar.change([(min, max - 0.1)]);
        afar.go_on(uploads, map);
        afar
    }

    /// The map was changed between these corners.
    pub fn change(&mut self, areas: impl IntoIterator<Item = (Vec2, Vec2)>) {
        for (low, high) in areas {
            self.late.extend(between(low, high).map(large_at));
        }
    }

    pub fn is_busy(&self) -> bool {
        self.making.is_some() || !self.late.is_empty()
    }

    /// Takes what is finished, and lets a thread make what is late.
    pub fn go_on(&mut self, uploads: Uploads, map: &MapDef) {
        if let Some(making) = &self.making {
            match making.try_recv() {
                Ok(made) => {
                    for (at, mesh) in made {
                        match mesh {
                            Some(mesh) => self.squares.insert(at, mesh),
                            None => self.squares.remove(&at),
                        };
                    }
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {}
            }
            self.making = None;
        }
        if self.late.is_empty() {
            return;
        }
        let all: Vec<At> = std::mem::take(&mut self.late).into_iter().collect();
        let map = map.clone();
        let (give, making) = channel();
        std::thread::spawn(move || {
            // Nobody may want it any more.
            let _ = give.send(make(&uploads, &map, &all));
        });
        self.making = Some(making);
    }

    /// Everything, or with a scenery only what that has no ground for. Call it after the
    /// scenery was drawn, which sets the light.
    pub fn draw(&self, ctx: &mut Context, near: Option<&Scenery>) {
        let is_laid = |at: At| {
            let middle = corner_of(at) + SIDE * 0.5;
            near.is_some_and(|scenery| scenery.is_laid(middle))
        };
        for large in self.squares.values() {
            if !large.squares.iter().any(|(at, _)| is_laid(*at)) {
                ctx.draw(&large.all, Mat4::IDENTITY, Color::WHITE);
                continue;
            }
            for (_, mesh) in large.squares.iter().filter(|(at, _)| !is_laid(*at)) {
                ctx.draw(mesh, Mat4::IDENTITY, Color::WHITE);
            }
        }
    }
}

fn make(uploads: &Uploads, map: &MapDef, all: &[At]) -> Made {
    let land = Coast::land(map);
    let layout = Layout::of(&land);
    let wanted: BTreeSet<At> = all.iter().copied().collect();
    let is_near = |at: Vec2| {
        wanted.len() > 50
            || between(at - REACH, at + REACH).any(|at| wanted.contains(&large_at(at)))
    };
    let drawing = Drawing::new(map, &layout, is_near);
    let mut marks: HashMap<At, Vec<usize>> = HashMap::new();
    for (i, (low, high)) in drawing.areas().enumerate() {
        for at in between(low - STEP, high + STEP) {
            marks.entry(at).or_default().push(i);
        }
    }
    let made = side_by_side(all, |at| {
        let mut all = MeshData::default();
        let mut squares = Vec::new();
        let first = (at.0 * TOGETHER, at.1 * TOGETHER);
        for (x, z) in (0..TOGETHER).flat_map(|x| (0..TOGETHER).map(move |z| (x, z))) {
            let at = (first.0 + x, first.1 + z);
            let marks = marks.get(&at).map_or(&[][..], Vec::as_slice);
            let Some(mesh) = square(map, &layout, &drawing, marks, at) else {
                continue;
            };
            squares.push((at, uploads.create_mesh(&mesh)?));
            let before = all.vertices.len() as u32;
            all.indices.extend(mesh.indices.iter().map(|i| before + i));
            all.vertices.extend(mesh.vertices);
        }
        if squares.is_empty() {
            return Ok(None);
        }
        let all = uploads.create_mesh(&all)?;
        Ok::<_, ModelError>(Some(Large { all, squares }))
    });
    match made {
        Ok(made) => all.iter().copied().zip(made).collect(),
        Err(error) => {
            tracing::error!(%error, "the map cannot be shown from afar");
            Vec::new()
        }
    }
}

/// How much of the land is lost in the haze there, from 0 on the map to 1.
fn hazy(map: &MapDef, at: Vec2) -> f32 {
    let nearest = at.clamp(map.min.into(), map.max.into());
    let part = (at.distance(nearest) - FADES.0) / (FADES.1 - FADES.0);
    let part = part.clamp(0.0, 1.0);
    part * part * (3.0 - 2.0 * part)
}

fn square(
    map: &MapDef,
    layout: &Layout,
    drawing: &Drawing,
    marks: &[usize],
    at: At,
) -> Option<MeshData> {
    let corner = corner_of(at);
    let end = layout.coast.map_or(f32::INFINITY, |coast| coast.edge);
    let deep = SIDE.min(end - corner.y);
    if deep <= 0.0 {
        return None;
    }
    let is_outside =
        (corner + SIDE).cmple(map.min.into()).any() || corner.cmpge(map.max.into()).any();
    let step = if is_outside { STEP_BEYOND } else { STEP };
    let (columns, rows) = ((SIDE / step) as u32, (deep / step).ceil() as u32);
    let mut mesh = MeshData::default();
    for iz in 0..=rows {
        for ix in 0..=columns {
            let off = Vec2::new(ix as f32, iz as f32) * step;
            let at = corner + off.min(Vec2::new(SIDE, deep));
            let color = Vec3::from(drawing.color(at, step, marks));
            let [r, g, b] = color.lerp(HAZE, hazy(map, at)).to_array();
            let color = Color::srgb(r / 255.0, g / 255.0, b / 255.0);
            let mut vertex = Vertex {
                position: [at.x, 0.0, at.y],
                normal: Vec3::Y.to_array(),
                color: [color.r, color.g, color.b, 1.0],
                tangent: ground::TANGENT,
                ..Vertex::default()
            };
            layout.land.raise(&mut vertex);
            mesh.vertices.push(vertex);
            if ix < columns && iz < rows {
                let a = iz * (columns + 1) + ix;
                let quad = two_triangles(a, a + 1, a + columns + 1, a + columns + 2);
                mesh.indices.extend(quad);
            }
        }
    }
    ground::hem(&mut mesh, (corner, SIDE), HEM);
    Some(mesh)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::streamed::piece_at;
    use crate::testing;

    #[test]
    fn a_square_from_afar_lies_on_the_ground_and_shows_what_stands_there() {
        let data = testing::data();
        let map = &data.maps["town"];
        let layout = Layout::of(map);
        let drawing = Drawing::new(map, &layout, |_| true);
        let all: Vec<usize> = (0..drawing.areas().count()).collect();
        let house = map
            .scene
            .things
            .iter()
            .find(|t| t.component.name == "tavern");
        let at = piece_at(Vec2::new(house.unwrap().at[0], house.unwrap().at[2]));
        let empty = square(map, &layout, &drawing, &[], at).unwrap();
        let built = square(map, &layout, &drawing, &all, at).unwrap();
        assert_eq!(empty.vertices.len(), built.vertices.len());
        let pairs = || empty.vertices.iter().zip(&built.vertices);
        assert!(pairs().any(|(a, b)| a.color != b.color));
        assert!(pairs().all(|(a, b)| a.position == b.position));
        // The edges hang down, the rest is the ground itself.
        let on_ground = built.vertices.iter().filter(|vertex| {
            let [x, y, z] = vertex.position;
            (layout.land.height(Vec2::new(x, z)) - y).abs() < 1e-3
        });
        assert_eq!(on_ground.count(), 17 * 17);
    }
}
