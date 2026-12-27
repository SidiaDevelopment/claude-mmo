//! The import step of a mesh: what happens to it between its file and the
//! graphics device. Vertices that are the same become one, triangles and
//! vertices are put into the order the graphics device likes, and a mesh with
//! many triangles gets coarser copies of its triangles for when it is far away.
//!
//! The first part changes nothing that can be seen. Needs no graphics device.

use std::collections::HashMap;
use std::ops::Range;

use glam::Vec3;
use meshopt::{SimplifyOptions, SimplifyVertex, VertexDataAdapter};

use crate::animation::{AnimatedModelData, SkinVertex};
use crate::mesh_data::{MeshData, Vertex};
use crate::Material;

/// A mesh with fewer triangles gets no coarser levels: there is nothing to win.
pub(crate) const LEVEL_FLOOR: usize = 600;

/// For each coarser level the part of the triangles that it aims at, and how
/// far it may get from the real shape, as a part of the radius of the bounds.
/// The limit comes first: a level that cannot keep it stays finer.
const LEVELS: [(f32, f32); 3] = [(0.5, 0.01), (0.25, 0.03), (0.125, 0.08)];

/// A level that does not save at least this part of the triangles of the one
/// before it is left out.
const LEAST_GAIN: f32 = 0.15;

/// A level is used where it is at most this far, in pixels, from the real
/// shape.
const MOST_ERROR_PIXELS: f32 = 1.0;

/// How much normals, colour and glow count against the shape when triangles
/// are taken away; as meshoptimizer wants them. Without them a level could
/// keep the shape and lose a painted edge.
const ATTRIBUTE_WEIGHTS: [f32; 8] = [0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 1.0];

/// How much the triangle order may lose of the vertex cache to draw fewer
/// pixels twice; the value meshoptimizer suggests.
const OVERDRAW_THRESHOLD: f32 = 1.05;

/// One set of triangles of a mesh.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Level {
    /// Where the triangles of each part are in [`Imported::indices`].
    pub parts: Vec<Range<u32>>,
    /// How far it is from the real shape at most, as a part of the radius of
    /// the bounds. 0 for the full detail.
    pub error: f32,
}

impl Level {
    pub fn triangles(&self) -> u64 {
        self.parts
            .iter()
            .map(|p| u64::from(p.end - p.start))
            .sum::<u64>()
            / 3
    }
}

/// A mesh as it goes to the graphics device.
#[derive(Debug, Clone)]
pub(crate) struct Imported {
    pub vertices: Vec<Vertex>,
    /// One for each vertex, if the mesh has a skeleton.
    pub skin: Option<Vec<SkinVertex>>,
    /// The full detail first, then the coarser levels one after the other.
    pub indices: Vec<u32>,
    /// The full detail first. All have the same parts in the same order, each
    /// level in one piece.
    pub levels: Vec<Level>,
}

/// `parts` lie one after the other and cover all of `indices`; each is put in
/// order by itself. `levels`: whether the mesh may get coarser levels.
///
/// What comes out is kept in the import cache, if there is one: for the town
/// it takes seconds to make and milliseconds to read.
pub(crate) fn import(
    vertices: &[Vertex],
    skin: Option<&[SkinVertex]>,
    indices: &[u32],
    parts: &[Range<u32>],
    levels: bool,
    source: Option<&std::path::Path>,
) -> Imported {
    let Some(cache) = crate::import::cache() else {
        return make(vertices, skin, indices, parts, levels);
    };
    let key = key_of(vertices, skin, indices, parts, levels);
    if let Some(source) = source {
        crate::import::came_from(&cache, &name_of(key), source);
    }
    if let Some(kept) = kept(&cache, key, parts.len()) {
        return kept;
    }
    let made = make(vertices, skin, indices, parts, levels);
    keep(&cache, key, &made);
    made
}

/// Changes with what [`make`] does and with the layout of a kept mesh.
pub(crate) const VERSION: u32 = 1;
pub(crate) const MAGIC: &[u8; 4] = b"MMOM";

fn key_of(
    vertices: &[Vertex],
    skin: Option<&[SkinVertex]>,
    indices: &[u32],
    parts: &[Range<u32>],
    levels: bool,
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let skin: Option<&[u8]> = skin.map(bytemuck::cast_slice);
    let vertices: &[u8] = bytemuck::cast_slice(vertices);
    (VERSION, vertices, skin, indices, parts, levels).hash(&mut hasher);
    hasher.finish()
}

/// Where a mesh is kept, from the folder of the import.
fn name_of(key: u64) -> String {
    format!("meshes/{key:016x}.mesh")
}

fn file_of(cache: &std::path::Path, key: u64) -> std::path::PathBuf {
    cache.join(name_of(key))
}

/// A mesh that was imported before. `None` also if the file is not whole.
fn kept(cache: &std::path::Path, key: u64, parts: usize) -> Option<Imported> {
    crate::import::kept_file(cache, &name_of(key), |bytes| read_kept(&bytes, parts))
}

fn read_kept(bytes: &[u8], parts: usize) -> Option<Imported> {
    let mut rest = bytes;
    let mut take = |len: usize| {
        let (part, after) = rest.split_at_checked(len)?;
        rest = after;
        Some(part)
    };
    fn number<'a>(take: &mut impl FnMut(usize) -> Option<&'a [u8]>) -> Option<u32> {
        Some(u32::from_le_bytes(take(4)?.try_into().ok()?))
    }
    if take(4)? != MAGIC || number(&mut take)? != VERSION {
        return None;
    }
    let vertex_count = number(&mut take)? as usize;
    let skinned = number(&mut take)? != 0;
    let index_count = number(&mut take)? as usize;
    let level_count = number(&mut take)? as usize;
    let vertices = take(vertex_count.checked_mul(size_of::<Vertex>())?)?;
    let vertices: Vec<Vertex> = bytemuck::pod_collect_to_vec(vertices);
    let skin = if skinned {
        let skin = take(vertex_count.checked_mul(size_of::<SkinVertex>())?)?;
        Some(bytemuck::pod_collect_to_vec(skin))
    } else {
        None
    };
    let indices: Vec<u32> = bytemuck::pod_collect_to_vec(take(index_count.checked_mul(4)?)?);
    if indices.iter().any(|i| *i as usize >= vertex_count) {
        return None;
    }
    let mut levels = Vec::new();
    for _ in 0..level_count {
        let error = f32::from_le_bytes(take(4)?.try_into().ok()?);
        let mut ranges = Vec::new();
        for _ in 0..parts {
            let (start, end) = (number(&mut take)?, number(&mut take)?);
            if start > end || end as usize > index_count {
                return None;
            }
            ranges.push(start..end);
        }
        levels.push(Level {
            parts: ranges,
            error,
        });
    }
    (!levels.is_empty() && rest.is_empty()).then_some(Imported {
        vertices,
        skin,
        indices,
        levels,
    })
}

/// Keeps an imported mesh. If that fails it is made again next time.
fn keep(cache: &std::path::Path, key: u64, mesh: &Imported) {
    if !crate::import::writes() {
        return;
    }
    let mut bytes = Vec::new();
    bytes.extend(MAGIC);
    let counts = [
        VERSION,
        mesh.vertices.len() as u32,
        u32::from(mesh.skin.is_some()),
        mesh.indices.len() as u32,
        mesh.levels.len() as u32,
    ];
    bytes.extend(counts.iter().flat_map(|n| n.to_le_bytes()));
    bytes.extend(bytemuck::cast_slice::<_, u8>(&mesh.vertices));
    if let Some(skin) = &mesh.skin {
        bytes.extend(bytemuck::cast_slice::<_, u8>(skin));
    }
    bytes.extend(bytemuck::cast_slice::<_, u8>(&mesh.indices));
    for level in &mesh.levels {
        bytes.extend(level.error.to_le_bytes());
        for part in &level.parts {
            bytes.extend(part.start.to_le_bytes());
            bytes.extend(part.end.to_le_bytes());
        }
    }
    let file = file_of(cache, key);
    // Written beside it first: another program may read at the same time.
    let new = file.with_extension(format!("{}.new", std::process::id()));
    let written = file
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&new, bytes))
        .and_then(|()| std::fs::rename(&new, &file));
    if written.is_err() {
        let _ = std::fs::remove_file(new);
    }
}

fn make(
    vertices: &[Vertex],
    skin: Option<&[SkinVertex]>,
    indices: &[u32],
    parts: &[Range<u32>],
    levels: bool,
) -> Imported {
    let mut indices = indices.to_vec();
    let same = first_of_the_same(vertices, skin);
    for index in &mut indices {
        *index = same[*index as usize];
    }
    if !vertices.is_empty() {
        let positions = adapter(vertices);
        for part in parts {
            order_triangles(
                &mut indices[part.start as usize..part.end as usize],
                &positions,
            );
        }
    }
    // Vertices in the order in which the triangles ask for them; those that no
    // triangle uses are left out.
    let mut new = vec![u32::MAX; vertices.len()];
    let mut order = Vec::new();
    for index in &mut indices {
        let place = &mut new[*index as usize];
        if *place == u32::MAX {
            *place = order.len() as u32;
            order.push(*index as usize);
        }
        *index = *place;
    }
    let mut imported = Imported {
        vertices: order.iter().map(|i| vertices[*i]).collect(),
        skin: skin.map(|skin| order.iter().map(|i| skin[*i]).collect()),
        indices,
        levels: vec![Level {
            parts: parts.to_vec(),
            error: 0.0,
        }],
    };
    if levels {
        add_levels(&mut imported);
    }
    imported
}

fn adapter(vertices: &[Vertex]) -> VertexDataAdapter<'_> {
    VertexDataAdapter::new(bytemuck::cast_slice(vertices), size_of::<Vertex>(), 0)
        .expect("a vertex begins with its position")
}

/// For each vertex the first one that is the same in everything.
fn first_of_the_same(vertices: &[Vertex], skin: Option<&[SkinVertex]>) -> Vec<u32> {
    let mut seen: HashMap<(&[u8], &[u8]), u32> = HashMap::with_capacity(vertices.len());
    let key = |i: usize| {
        let skin: &[u8] = skin.map_or(&[], |skin| bytemuck::bytes_of(&skin[i]));
        (bytemuck::bytes_of(&vertices[i]), skin)
    };
    (0..vertices.len())
        .map(|i| *seen.entry(key(i)).or_insert(i as u32))
        .collect()
}

/// Triangles that share vertices follow each other, and what is more likely to
/// hide something comes before it.
fn order_triangles(indices: &mut [u32], positions: &VertexDataAdapter<'_>) {
    if indices.is_empty() {
        return;
    }
    meshopt::optimize_vertex_cache_in_place(indices, positions.vertex_count);
    meshopt::optimize_overdraw_in_place(indices, positions, OVERDRAW_THRESHOLD);
}

/// Adds the coarser levels, if the mesh is worth it. Only triangles are taken
/// away; the vertices stay.
fn add_levels(mesh: &mut Imported) {
    let full = mesh.levels[0].clone();
    if (full.triangles() as usize) < LEVEL_FLOOR {
        return;
    }
    let Some(radius) = radius(&mesh.vertices).filter(|r| *r > 0.0) else {
        return;
    };
    let positions = adapter(&mesh.vertices);
    let number = |n: f32| if n.is_finite() { n } else { 0.0 };
    let attributes: Vec<f32> = mesh
        .vertices
        .iter()
        .flat_map(|v| {
            let [r, g, b, a] = v.color;
            let [x, y, z] = v.normal;
            [x, y, z, r, g, b, a, v.glow].map(number)
        })
        .collect();
    let locks = locks(&mesh.vertices, &mesh.indices, &full.parts);
    // Models are made of many small pieces with hard edges. Pieces that are
    // smaller than the error may go, and an edge between two faces may move
    // along itself.
    let options =
        SimplifyOptions::ErrorAbsolute | SimplifyOptions::Prune | SimplifyOptions::Permissive;
    let mut before = full.triangles();
    for (share, limit) in LEVELS {
        let first = mesh.indices.len();
        let mut level = Level {
            parts: Vec::new(),
            error: mesh.levels.last().map_or(0.0, |l| l.error),
        };
        let mut new = Vec::new();
        for part in &full.parts {
            let from = &mesh.indices[part.start as usize..part.end as usize];
            let target = (from.len() as f32 / 3.0 * share) as usize * 3;
            let mut error = 0.0;
            let mut coarse = meshopt::simplify_with_attributes_and_locks(
                from,
                &positions,
                &attributes,
                &ATTRIBUTE_WEIGHTS,
                ATTRIBUTE_WEIGHTS.len() * size_of::<f32>(),
                &locks,
                target,
                limit * radius,
                options,
                Some(&mut error),
            );
            order_triangles(&mut coarse, &positions);
            if error.is_finite() {
                level.error = level.error.max(error / radius);
            }
            let start = (first + new.len()) as u32;
            new.extend_from_slice(&coarse);
            level.parts.push(start..(first + new.len()) as u32);
        }
        let triangles = level.triangles();
        if triangles == 0 || triangles as f32 > before as f32 * (1.0 - LEAST_GAIN) {
            // A coarser one may still be worth it, with its wider limit.
            continue;
        }
        before = triangles;
        mesh.indices.extend_from_slice(&new);
        mesh.levels.push(level);
    }
}

/// Half the diagonal of the bounds, as the renderer measures a mesh.
fn radius(vertices: &[Vertex]) -> Option<f32> {
    let mut points = vertices.iter().map(|v| Vec3::from(v.position));
    let first = points.next()?;
    let (lo, hi) = points.fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p)));
    Some((hi - lo).length() * 0.5)
}

/// What must stay of each vertex when triangles are taken away.
///
/// Where two parts meet, the vertices stay where they are: each part is made
/// coarser by itself, and if these moved, the parts would come apart. Where
/// vertices at one place differ in more than the normal (the texture is cut
/// there, or the colour changes), the border between them stays a border.
fn locks(vertices: &[Vertex], indices: &[u32], parts: &[Range<u32>]) -> Vec<SimplifyVertex> {
    let place = |i: u32| vertices[i as usize].position.map(f32::to_bits);
    let paint = |i: u32| {
        let v = &vertices[i as usize];
        (v.uv, v.color, v.glow, v.layers).map_bits()
    };
    // The part that uses a place, or `None` once there is more than one; and
    // the same for what is painted there.
    type Paint = [u32; 9];
    let mut users: HashMap<[u32; 3], (Option<usize>, Option<Paint>)> = HashMap::new();
    for (number, part) in parts.iter().enumerate() {
        for index in &indices[part.start as usize..part.end as usize] {
            let new = (Some(number), Some(paint(*index)));
            let (part, painted) = users.entry(place(*index)).or_insert(new);
            if *part != new.0 {
                *part = None;
            }
            if *painted != new.1 {
                *painted = None;
            }
        }
    }
    (0..vertices.len() as u32)
        .map(|i| match users.get(&place(i)) {
            Some((None, _)) => SimplifyVertex::Lock,
            Some((_, None)) => SimplifyVertex::Protect,
            _ => SimplifyVertex::None,
        })
        .collect()
}

/// The bits of numbers, to compare them exactly.
trait Bits {
    fn map_bits(self) -> [u32; 9];
}

impl Bits for ([f32; 2], [f32; 4], f32, [f32; 2]) {
    fn map_bits(self) -> [u32; 9] {
        let (uv, color, glow, layers) = self;
        let all = [
            uv[0], uv[1], color[0], color[1], color[2], color[3], glow, layers[0], layers[1],
        ];
        all.map(f32::to_bits)
    }
}

/// How large the radius of a mesh's bounds is in the picture, in pixels.
/// `distance` is from the eye to the middle of the bounds, `height` that of the
/// picture in pixels.
pub(crate) fn radius_in_pixels(radius: f32, distance: f32, fov_y: f32, height: f32) -> f32 {
    let tan = (fov_y * 0.5).tan();
    if !(distance > radius && tan > 0.0) {
        // The eye is inside the bounds.
        return f32::INFINITY;
    }
    radius / (distance * tan) * height * 0.5
}

/// The level to draw a mesh with: the coarsest one that cannot be told from
/// the full detail at this size. `errors` are [`Level::error`] of all levels.
pub(crate) fn choose_level(errors: &[f32], radius_in_pixels: f32) -> usize {
    let fits = |error: &f32| error * radius_in_pixels <= MOST_ERROR_PIXELS;
    // A size that is not a number: full detail.
    errors.iter().rposition(fits).unwrap_or(0)
}

/// The parts that an import treats one by one, as the renderer forms them: the
/// triangles without a texture, then those of each material. Returns the
/// indices in the new order, the parts in them, and whether the mesh is ground,
/// which gets no coarser levels.
fn parts_of(mesh: &MeshData, skinned: bool) -> (Vec<u32>, Vec<Range<u32>>, bool) {
    let mut lists: Vec<(Option<&Material>, Vec<Range<u32>>)> = vec![(None, Vec::new())];
    let mut end = 0;
    for part in &mesh.textured {
        lists[0].1.push(end..part.indices.start);
        end = part.indices.end;
        match lists.iter_mut().find(|(m, _)| *m == Some(&part.material)) {
            Some((_, ranges)) => ranges.push(part.indices.clone()),
            None => lists.push((Some(&part.material), vec![part.indices.clone()])),
        }
    }
    lists[0].1.push(end..mesh.indices.len() as u32);
    let ground = |m: &Material| !skinned && (!m.layers.is_empty() || m.displacement.is_some());
    let is_ground = lists.iter().any(|(m, _)| m.is_some_and(ground));
    let mut indices = Vec::with_capacity(mesh.indices.len());
    let mut parts = Vec::new();
    for (_, ranges) in lists {
        let first = indices.len() as u32;
        for range in ranges {
            indices.extend_from_slice(&mesh.indices[range.start as usize..range.end as usize]);
        }
        if indices.len() as u32 > first {
            parts.push(first..indices.len() as u32);
        }
    }
    (indices, parts, is_ground)
}

/// What the import step makes of a mesh when it is uploaded, for tools that
/// want to show it. Needs no graphics device.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportStats {
    /// Vertices in the file.
    pub vertices_before: usize,
    /// Vertices on the graphics device: those that are the same in everything
    /// are one, and those that no triangle uses are gone.
    pub vertices_after: usize,
    pub triangles: usize,
    /// How often a vertex is worked out to draw the mesh once in full detail,
    /// by a graphics device that remembers the last 16: with the triangles in
    /// the order of the file...
    pub vertex_runs_before: usize,
    /// ...and in the order they are uploaded in.
    pub vertex_runs_after: usize,
    /// The triangles of each coarser level of detail, the finest first. Empty
    /// for a mesh that has none.
    pub level_triangles: Vec<usize>,
    /// How far each of them is from the real shape at most, as a part of the
    /// radius of the bounds.
    pub level_errors: Vec<f32>,
}

impl ImportStats {
    /// Of a mesh that [`Context::create_mesh`](crate::Context::create_mesh)
    /// takes. The mesh must be valid; see [`MeshData::validate`].
    pub fn of(mesh: &MeshData) -> Self {
        Self::measure(mesh, None)
    }

    /// Of a model with a skeleton.
    pub fn of_animated(model: &AnimatedModelData) -> Self {
        Self::measure(&model.mesh, Some(&model.skin))
    }

    fn measure(mesh: &MeshData, skin: Option<&[SkinVertex]>) -> Self {
        let empty = Self {
            vertices_before: mesh.vertices.len(),
            vertices_after: mesh.vertices.len(),
            triangles: mesh.indices.len() / 3,
            vertex_runs_before: 0,
            vertex_runs_after: 0,
            level_triangles: Vec::new(),
            level_errors: Vec::new(),
        };
        let fits = skin.is_none_or(|skin| skin.len() == mesh.vertices.len());
        if mesh.validate().is_err() || !fits {
            return empty;
        }
        let (indices, parts, ground) = parts_of(mesh, skin.is_some());
        // Only looked at here: nothing is noted of it.
        let imported = import(&mesh.vertices, skin, &indices, &parts, !ground, None);
        let coarser = &imported.levels[1..];
        // Each part is a draw of its own.
        let runs = |indices: &[u32], vertices: usize| {
            let part = |part: &Range<u32>| {
                let indices = &indices[part.start as usize..part.end as usize];
                meshopt::analyze_vertex_cache(indices, vertices, 16, 0, 0).vertices_transformed
            };
            parts.iter().map(part).sum::<u32>() as usize
        };
        Self {
            vertex_runs_before: runs(&indices, mesh.vertices.len()),
            vertex_runs_after: runs(&imported.indices, imported.vertices.len()),
            vertices_after: imported.vertices.len(),
            level_triangles: coarser.iter().map(|l| l.triangles() as usize).collect(),
            level_errors: coarser.iter().map(|l| l.error).collect(),
            ..empty
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{TextureData, TexturedPart};

    #[test]
    fn an_imported_mesh_is_kept_and_read_as_it_was() {
        let cache = std::env::temp_dir().join(format!("mmo-meshes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache);
        let corner = |x: f32, z: f32| Vertex {
            position: [x, 0.0, z],
            normal: [0.0, 1.0, 0.0],
            ..Vertex::default()
        };
        let vertices = [
            corner(0.0, 0.0),
            corner(1.0, 0.0),
            corner(0.0, 1.0),
            corner(1.0, 1.0),
        ];
        let skin = [SkinVertex::rigid(0); 4];
        let (indices, parts) = ([0, 1, 2, 2, 1, 3], [0..3, 3..6]);
        let made = make(&vertices, Some(&skin), &indices, &parts, true);
        let key = key_of(&vertices, Some(&skin), &indices, &parts, true);
        assert!(kept(&cache, key, 2).is_none());
        keep(&cache, key, &made);
        let read = kept(&cache, key, 2).unwrap();
        assert_eq!(
            (&read.vertices, &read.skin, &read.indices, &read.levels),
            (&made.vertices, &made.skin, &made.indices, &made.levels)
        );
        // Another mesh has another key; a file that is cut off is not used.
        assert_ne!(key, key_of(&vertices, None, &indices, &parts, true));
        let file = file_of(&cache, key);
        let bytes = std::fs::read(&file).unwrap();
        std::fs::write(&file, &bytes[..bytes.len() - 3]).unwrap();
        assert!(kept(&cache, key, 2).is_none());
        std::fs::remove_dir_all(cache).unwrap();
    }

    /// The triangles of a part as their corners, whatever order they and the
    /// vertices are in.
    fn triangles(vertices: &[Vertex], indices: &[u32]) -> Vec<[[u32; 3]; 3]> {
        let corner = |i: &u32| vertices[*i as usize].position.map(f32::to_bits);
        let mut all: Vec<_> = indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|triangle| {
                let corners = triangle.each_ref().map(corner);
                // The same triangle may begin with any of its corners.
                let first = (0..3).min_by_key(|i| corners[*i]).unwrap();
                [0, 1, 2].map(|i| corners[(first + i) % 3])
            })
            .collect();
        all.sort_unstable();
        all
    }

    fn whole(mesh: &MeshData) -> Vec<Range<u32>> {
        std::iter::once(0..mesh.indices.len() as u32).collect()
    }

    /// A bumpy sheet of `cells` x `cells` squares, each with its own four
    /// vertices: plenty of them are the same.
    fn sheet(cells: u32) -> MeshData {
        let mut mesh = MeshData::default();
        let height = |x: u32, z: u32| ((x as f32 * 0.7).sin() + (z as f32 * 0.5).cos()) * 0.3;
        let at = |x: u32, z: u32| Vec3::new(x as f32, height(x, z), z as f32);
        for z in 0..cells {
            for x in 0..cells {
                mesh.push_quad([at(x, z + 1), at(x + 1, z + 1), at(x + 1, z), at(x, z)]);
            }
        }
        // Smooth, so that neighbours have the same corners.
        for v in &mut mesh.vertices {
            v.normal = [0.0, 1.0, 0.0];
        }
        mesh
    }

    #[test]
    fn the_same_triangles_come_out_with_no_more_vertices() {
        let meshes = [
            MeshData::cuboid(Vec3::ONE),
            MeshData::sphere(1.0, 24),
            MeshData::capsule(0.4, 1.8, 12),
            sheet(12),
        ];
        for mesh in meshes {
            let imported = import(
                &mesh.vertices,
                None,
                &mesh.indices,
                &whole(&mesh),
                false,
                None,
            );
            assert_eq!(imported.indices.len(), mesh.indices.len());
            assert_eq!(
                triangles(&imported.vertices, &imported.indices),
                triangles(&mesh.vertices, &mesh.indices)
            );
            assert!(imported.vertices.len() <= mesh.vertices.len());
            // Every vertex is one that was there, with everything it had.
            assert!(imported.vertices.iter().all(|v| mesh.vertices.contains(v)));
            assert_eq!(imported.levels.len(), 1);
        }
    }

    #[test]
    fn vertices_that_are_the_same_become_one_and_unused_ones_go() {
        let mut mesh = sheet(4);
        assert_eq!(mesh.vertices.len(), 64);
        mesh.vertices.push(Vertex::default());
        let imported = import(
            &mesh.vertices,
            None,
            &mesh.indices,
            &whole(&mesh),
            false,
            None,
        );
        assert_eq!(imported.vertices.len(), 25);
        // In the order of their first use.
        let mut seen = 0;
        for index in imported.indices {
            assert!(index <= seen);
            seen = seen.max(index + 1);
        }
    }

    #[test]
    fn a_vertex_that_differs_in_anything_stays() {
        let mut mesh = sheet(2);
        mesh.vertices[0].uv = [0.5, 0.5];
        mesh.vertices[5].glow = 1.0;
        let imported = import(
            &mesh.vertices,
            None,
            &mesh.indices,
            &whole(&mesh),
            false,
            None,
        );
        assert_eq!(imported.vertices.len(), 9 + 2);
    }

    #[test]
    fn each_part_keeps_its_triangles() {
        let mut mesh = MeshData::sphere(1.0, 16);
        let half = (mesh.indices.len() / 6 * 3) as u32;
        let end = mesh.indices.len() as u32;
        let other = MeshData::cuboid(Vec3::ONE);
        mesh.append(&other);
        let parts = [0..half, half..end, end..mesh.indices.len() as u32];
        let imported = import(&mesh.vertices, None, &mesh.indices, &parts, false, None);
        assert_eq!(imported.levels[0].parts, parts);
        for part in parts {
            let range = part.start as usize..part.end as usize;
            assert_eq!(
                triangles(&imported.vertices, &imported.indices[range.clone()]),
                triangles(&mesh.vertices, &mesh.indices[range])
            );
        }
    }

    #[test]
    fn joints_and_weights_stay_with_their_vertices() {
        let mesh = sheet(6);
        // Told apart by the place: the same place always has the same joint.
        let joint = |v: &Vertex| (v.position[0] as u16) * 16 + v.position[2] as u16;
        let skin: Vec<_> = mesh
            .vertices
            .iter()
            .map(|v| SkinVertex::rigid(joint(v)))
            .collect();
        let imported = import(
            &mesh.vertices,
            Some(&skin),
            &mesh.indices,
            &whole(&mesh),
            false,
            None,
        );
        let new = imported.skin.unwrap();
        assert_eq!(new.len(), imported.vertices.len());
        assert_eq!(imported.vertices.len(), 49);
        for (vertex, skin) in imported.vertices.iter().zip(new) {
            assert_eq!(skin, SkinVertex::rigid(joint(vertex)));
        }
        // With another joint a vertex is another vertex.
        let mut other = skin.clone();
        other[0] = SkinVertex::rigid(999);
        let imported = import(
            &mesh.vertices,
            Some(&other),
            &mesh.indices,
            &whole(&mesh),
            false,
            None,
        );
        assert_eq!(imported.vertices.len(), 50);
    }

    fn inside(bounds: (Vec3, Vec3), vertices: &[Vertex], indices: &[u32]) -> bool {
        indices.iter().all(|i| {
            let p = Vec3::from(vertices[*i as usize].position);
            p.cmpge(bounds.0).all() && p.cmple(bounds.1).all()
        })
    }

    #[test]
    fn a_large_mesh_gets_coarser_levels_inside_its_bounds() {
        let mesh = MeshData::sphere(2.0, 48);
        assert!(mesh.indices.len() / 3 >= LEVEL_FLOOR);
        let imported = import(
            &mesh.vertices,
            None,
            &mesh.indices,
            &whole(&mesh),
            true,
            None,
        );
        let levels = &imported.levels;
        assert!(levels.len() >= 3, "{} levels", levels.len());
        let bounds = mesh.bounds().unwrap();
        let mut end = 0;
        for pair in levels.windows(2) {
            assert!(pair[1].triangles() < pair[0].triangles());
            assert!(pair[1].error >= pair[0].error);
        }
        for (level, (_, limit)) in levels[1..].iter().zip(LEVELS) {
            assert!(level.error > 0.0 && level.error <= limit * 1.01);
        }
        for level in levels {
            for part in &level.parts {
                // One after the other, in whole triangles.
                assert_eq!(part.start, end);
                assert_eq!((part.end - part.start) % 3, 0);
                end = part.end;
                let indices = &imported.indices[part.start as usize..part.end as usize];
                assert!(inside(bounds, &imported.vertices, indices));
            }
        }
        assert_eq!(end as usize, imported.indices.len());
        // The full detail is still all there.
        let full = &imported.indices[..mesh.indices.len()];
        assert_eq!(
            triangles(&imported.vertices, full),
            triangles(&mesh.vertices, &mesh.indices)
        );
        assert!((levels[1].triangles() as f32) < mesh.indices.len() as f32 / 3.0 * 0.6);
    }

    #[test]
    fn a_small_mesh_gets_no_levels() {
        let mesh = MeshData::sphere(1.0, 12);
        assert!(mesh.indices.len() / 3 < LEVEL_FLOOR);
        let imported = import(
            &mesh.vertices,
            None,
            &mesh.indices,
            &whole(&mesh),
            true,
            None,
        );
        assert_eq!(imported.levels.len(), 1);
        assert_eq!(imported.indices.len(), mesh.indices.len());
    }

    #[test]
    fn what_cannot_get_coarser_gets_no_levels() {
        // Single squares that touch nothing: each edge is an outline, and each
        // is too large to be left out.
        let mut mesh = MeshData::default();
        for i in 0..343 {
            let at = Vec3::new((i % 7) as f32, (i / 7 % 7) as f32, (i / 49) as f32);
            let at = glam::Mat4::from_translation(at * Vec3::new(1.5, 1.0, 1.5));
            mesh.append(&MeshData::plane(1.0).transformed(at));
        }
        assert!(mesh.indices.len() / 3 >= LEVEL_FLOOR);
        let imported = import(
            &mesh.vertices,
            None,
            &mesh.indices,
            &whole(&mesh),
            true,
            None,
        );
        assert_eq!(imported.levels.len(), 1);
    }

    #[test]
    fn pieces_that_are_too_small_to_see_are_left_out() {
        // A large ball and a cloud of crumbs around it.
        let mut mesh = MeshData::sphere(10.0, 16);
        for i in 0..200 {
            let angle = i as f32 * 0.7;
            let at = Vec3::new(
                angle.cos() * 12.0,
                10.0 + (i % 7) as f32,
                angle.sin() * 12.0,
            );
            let crumb = MeshData::cuboid(Vec3::splat(0.02));
            mesh.append(&crumb.transformed(glam::Mat4::from_translation(at)));
        }
        let imported = import(
            &mesh.vertices,
            None,
            &mesh.indices,
            &whole(&mesh),
            true,
            None,
        );
        // An eighth of the triangles, and next to nothing has changed: it is
        // the crumbs that went, not the ball.
        let coarsest = imported.levels.last().unwrap();
        assert_eq!(imported.levels.len(), 4);
        assert!(coarsest.triangles() as usize <= mesh.indices.len() / 3 / 7);
        assert!(coarsest.error < 0.005, "{coarsest:?}");
    }

    #[test]
    fn parts_stay_together_where_they_meet() {
        // Two halves of a sheet, each a part.
        let mesh = sheet(24);
        let half = mesh.indices.len() as u32 / 2;
        let parts = [0..half, half..mesh.indices.len() as u32];
        let imported = import(&mesh.vertices, None, &mesh.indices, &parts, true, None);
        assert!(imported.levels.len() > 1);
        // The row of corners between them, z = 12, is in every level of both.
        let on_seam = |indices: &[u32]| {
            let mut xs: Vec<u32> = indices
                .iter()
                .map(|i| imported.vertices[*i as usize].position)
                .filter(|p| p[2] == 12.0)
                .map(|p| p[0] as u32)
                .collect();
            xs.sort_unstable();
            xs.dedup();
            xs
        };
        for level in &imported.levels {
            assert_eq!(level.parts.len(), 2);
            for part in &level.parts {
                let indices = &imported.indices[part.start as usize..part.end as usize];
                assert_eq!(on_seam(indices), (0..=24).collect::<Vec<_>>());
            }
        }
    }

    #[test]
    fn the_level_follows_the_size_in_the_picture() {
        let errors = [0.0, 0.004, 0.02, 0.05];
        // Radius in pixels at which each level is one pixel off: 250, 50, 20.
        assert_eq!(choose_level(&errors, 2000.0), 0);
        assert_eq!(choose_level(&errors, 251.0), 0);
        assert_eq!(choose_level(&errors, 249.0), 1);
        assert_eq!(choose_level(&errors, 51.0), 1);
        assert_eq!(choose_level(&errors, 49.0), 2);
        assert_eq!(choose_level(&errors, 19.0), 3);
        assert_eq!(choose_level(&errors, 0.0), 3);
        // Without levels, or without a size.
        assert_eq!(choose_level(&[0.0], 1.0), 0);
        assert_eq!(choose_level(&[], 1.0), 0);
        assert_eq!(choose_level(&errors, f32::INFINITY), 0);
        assert_eq!(choose_level(&errors, f32::NAN), 0);
    }

    #[test]
    fn the_size_in_the_picture_follows_distance_and_field_of_view() {
        let quarter = std::f32::consts::FRAC_PI_2;
        // At 90 degrees the picture is as high as twice the distance.
        assert!((radius_in_pixels(1.0, 10.0, quarter, 1000.0) - 50.0).abs() < 1e-3);
        assert!((radius_in_pixels(2.0, 10.0, quarter, 1000.0) - 100.0).abs() < 1e-3);
        assert!((radius_in_pixels(1.0, 20.0, quarter, 1000.0) - 25.0).abs() < 1e-3);
        assert!((radius_in_pixels(1.0, 10.0, quarter, 2000.0) - 100.0).abs() < 1e-3);
        // A narrow view makes everything larger.
        assert!(radius_in_pixels(1.0, 10.0, 0.5, 1000.0) > 150.0);
        // The eye is inside: as large as can be.
        assert_eq!(radius_in_pixels(5.0, 3.0, quarter, 1000.0), f32::INFINITY);
        assert_eq!(radius_in_pixels(5.0, 0.0, quarter, 1000.0), f32::INFINITY);
        assert_eq!(
            radius_in_pixels(1.0, f32::NAN, quarter, 1000.0),
            f32::INFINITY
        );
    }

    #[test]
    fn the_stats_say_what_an_import_does() {
        let mesh = MeshData::sphere(2.0, 48);
        let stats = ImportStats::of(&mesh);
        assert_eq!(stats.vertices_before, mesh.vertices.len());
        assert!(stats.vertices_after < stats.vertices_before);
        assert_eq!(stats.triangles, mesh.indices.len() / 3);
        assert!(stats.vertex_runs_after <= stats.vertex_runs_before);
        assert!(stats.vertex_runs_after >= stats.vertices_after);
        assert!(stats.level_triangles.len() >= 2);
        assert_eq!(stats.level_triangles.len(), stats.level_errors.len());
        assert!(stats.level_triangles[0] < stats.triangles);

        // Ground with layers stays as it is, but for the vertices.
        let texture = TextureData::white();
        let layer = crate::Layer {
            texture: texture.clone(),
            scale: 1.0,
            relief: 0.0,
            detail: crate::Detail::default(),
        };
        let ground = sheet(24).textured(Material {
            layers: vec![layer],
            ..Material::new(texture.clone())
        });
        let stats = ImportStats::of(&ground);
        assert!(stats.level_triangles.is_empty());
        assert_eq!(stats.vertices_after, 25 * 25);
        // The same sheet with a plain texture is not ground.
        let plain = sheet(24).textured(Material::new(texture.clone()));
        assert!(!ImportStats::of(&plain).level_triangles.is_empty());

        // A broken mesh is left alone.
        let mut broken = MeshData::cuboid(Vec3::ONE);
        broken.indices[0] = 99;
        assert_eq!(ImportStats::of(&broken).vertices_after, 24);
    }

    #[test]
    fn materials_become_parts() {
        let texture = TextureData::white();
        let mut mesh = MeshData::cuboid(Vec3::ONE);
        mesh.textured = vec![
            TexturedPart {
                indices: 6..12,
                material: Material::new(texture.clone()),
            },
            TexturedPart {
                indices: 18..24,
                material: Material {
                    alpha_cutoff: Some(0.5),
                    ..Material::new(texture.clone())
                },
            },
            TexturedPart {
                indices: 30..36,
                material: Material::new(texture),
            },
        ];
        let (indices, parts, ground) = parts_of(&mesh, false);
        assert!(!ground);
        assert_eq!(parts, [0..18, 18..30, 30..36]);
        let from = |ranges: &[Range<usize>]| {
            let all = ranges.iter().flat_map(|r| &mesh.indices[r.clone()]);
            all.copied().collect::<Vec<_>>()
        };
        assert_eq!(indices[..18], from(&[0..6, 12..18, 24..30]));
        assert_eq!(indices[18..30], from(&[6..12, 30..36]));
        assert_eq!(indices[30..], mesh.indices[18..24]);
    }
}
