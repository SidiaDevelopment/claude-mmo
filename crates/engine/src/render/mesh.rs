use std::borrow::Cow;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use glam::{Mat4, Vec3, Vec4};
use wgpu::util::DeviceExt;

use super::grass::{self, Grass, GrassPatch};
use super::stats::Memory;
use super::texture::{GpuTexture, Surface, Textures};
use crate::animation::{AnimatedModelData, Animator, Rig, SkinVertex};
use crate::{
    model_import, GrassPlant, GrassStyle, Material, MeshData, ModelError, Sway, SwayParts,
};

/// A mesh on the graphics device, ready to draw. Cloning is cheap and shares
/// the memory, which is freed when the last clone is dropped.
///
/// Draws of the same mesh within a frame are combined, so load a model once
/// and draw it many times instead of loading it many times.
#[derive(Debug, Clone)]
pub struct Mesh(Arc<GpuMesh>);

#[derive(Debug)]
struct GpuMesh {
    id: u64,
    vertices: wgpu::Buffer,
    /// Joint numbers and weights, for animated models.
    skin: Option<wgpu::Buffer>,
    indices: wgpu::Buffer,
    vertex_count: u64,
    /// One for each texture; those that change the shape (holes, displacement)
    /// last.
    parts: Vec<Part>,
    /// The same with everything else as one part: for passes that
    /// only want the shape.
    shape: Vec<Part>,
    bounds: (Vec3, Vec3),
    /// How far, in metres, displacement can move something out of the bounds.
    reach: f32,
    /// For each level of detail, the full one first, how far it is from the
    /// real shape; see [`import`].
    level_errors: Vec<f32>,
    /// And how many triangles it has.
    level_triangles: Vec<u64>,
    /// Of all buffers.
    bytes: u64,
    memory: Arc<Memory>,
    sway: Option<SwaySettings>,
    /// What counts the memory that this one shares, if another one does.
    original: Option<Mesh>,
}

#[derive(Debug, Clone, Copy)]
struct SwaySettings {
    /// See `sway.wgsl`; without the wind.
    matrix: Mat4,
    /// How far a vertex can get at most, in the unit of the model.
    reach: f32,
}

/// Triangles that are drawn with one texture.
#[derive(Debug, Clone)]
pub(super) struct Part {
    /// In full detail.
    pub indices: Range<u32>,
    /// The same triangles in each coarser level of detail of the mesh.
    coarser: Vec<Range<u32>>,
    pub texture: Arc<GpuTexture>,
    /// Moves in the wind.
    pub sways: bool,
}

impl Part {
    /// The triangles at a level of detail; 0 is the full one.
    pub fn at(&self, level: usize) -> Range<u32> {
        match level.checked_sub(1).and_then(|i| self.coarser.get(i)) {
            Some(range) => range.clone(),
            None => self.indices.clone(),
        }
    }
}

/// Copies meshes and their textures to the graphics device.
pub(super) struct Uploader {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pub meshes: Arc<Memory>,
    pub textures: Textures,
}

/// Puts meshes and grass on the graphics device from any thread; see [`Context::uploads`].
///
/// [`Context::uploads`]: crate::Context::uploads
#[derive(Clone)]
pub struct Uploads {
    uploader: Arc<Uploader>,
    /// Counts the memory of the grass.
    grass: Arc<Memory>,
}

impl Uploads {
    pub(super) fn new(uploader: Arc<Uploader>, grass: Arc<Memory>) -> Self {
        Self { uploader, grass }
    }

    /// As [`Context::create_grass`](crate::Context::create_grass).
    pub fn create_grass(&self, style: &GrassStyle) -> Result<Grass, ModelError> {
        grass::create_style(&self.grass, self.uploader.device(), style)
    }

    /// As [`Context::create_grass_patch`](crate::Context::create_grass_patch).
    pub fn create_grass_patch(
        &self,
        grass: &Grass,
        plants: &[GrassPlant],
    ) -> Result<GrassPatch, ModelError> {
        grass::create_patch(&self.grass, self.uploader.device(), grass, plants)
    }

    /// As [`Context::create_mesh`](crate::Context::create_mesh).
    pub fn create_mesh(&self, data: &MeshData) -> Result<Mesh, ModelError> {
        Mesh::upload(&self.uploader, data, None)
    }

    /// As [`Context::create_animated_model`](crate::Context::create_animated_model).
    pub fn create_animated_model(
        &self,
        data: &AnimatedModelData,
    ) -> Result<AnimatedModel, ModelError> {
        AnimatedModel::upload(&self.uploader, data)
    }
}

impl Uploader {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        Self {
            device: device.clone(),
            queue: queue.clone(),
            meshes: Arc::default(),
            textures: Textures::new(device, queue),
        }
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    /// Sorts the triangles by texture. Returns the indices in their new order
    /// and what is where in them.
    fn parts(&self, data: &MeshData, skinned: bool) -> (Vec<u32>, Vec<Part>) {
        let upload = |m: &Material| self.textures.upload(&self.device, &self.queue, m, skinned);
        let mut lists: Vec<(Arc<GpuTexture>, Vec<Range<u32>>)> =
            vec![(self.textures.white.clone(), Vec::new())];
        // Uploading is only cheap the first time.
        let mut seen: Vec<(&Material, Arc<GpuTexture>)> = Vec::new();
        let mut end = 0;
        for part in &data.textured {
            lists[0].1.push(end..part.indices.start);
            end = part.indices.end;
            let same = |m: &Material| {
                Arc::ptr_eq(&m.texture, &part.material.texture)
                    && m.alpha_cutoff == part.material.alpha_cutoff
                    && m.layers == part.material.layers
                    && m.detail == part.material.detail
                    && m.displacement == part.material.displacement
                    && m.cliff == part.material.cliff
            };
            let texture = match seen.iter().find(|(m, _)| same(m)) {
                Some((_, texture)) => texture.clone(),
                None => {
                    let white = &self.textures.white;
                    let new = upload(&part.material).unwrap_or_else(|| white.clone());
                    seen.push((&part.material, new.clone()));
                    new
                }
            };
            match lists.iter_mut().find(|(t, _)| t.id == texture.id) {
                Some((_, ranges)) => ranges.push(part.indices.clone()),
                None => lists.push((texture, vec![part.indices.clone()])),
            }
        }
        lists[0].1.push(end..data.indices.len() as u32);
        lists.sort_by_key(|(texture, _)| !texture.surface.has_plain_shape());

        let mut indices = Vec::with_capacity(data.indices.len());
        let mut parts = Vec::new();
        for (texture, ranges) in lists {
            let first = indices.len() as u32;
            for range in ranges {
                indices.extend_from_slice(&data.indices[range.start as usize..range.end as usize]);
            }
            let end = indices.len() as u32;
            if end > first {
                parts.push(Part {
                    indices: first..end,
                    coarser: Vec::new(),
                    texture,
                    sways: false,
                });
            }
        }
        (indices, parts)
    }

    /// See [`GpuMesh::shape`].
    fn shape(&self, parts: &[Part]) -> Vec<Part> {
        let other = parts
            .iter()
            .position(|p| !p.texture.surface.has_plain_shape());
        let (plain, other) = parts.split_at(other.unwrap_or(parts.len()));
        // In every level the parts lie one after the other, as in the first.
        let plain = plain.first().zip(plain.last()).map(|(first, last)| Part {
            indices: 0..last.indices.end,
            coarser: (first.coarser.iter().zip(&last.coarser))
                .map(|(first, last)| first.start..last.end)
                .collect(),
            texture: self.textures.white.clone(),
            sways: false,
        });
        plain.into_iter().chain(other.iter().cloned()).collect()
    }
}

fn next_id() -> u64 {
    static NEXT_ID: AtomicU64 = AtomicU64::new(0);
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

impl Drop for GpuMesh {
    fn drop(&mut self) {
        if self.original.is_none() {
            self.memory.remove(self.bytes);
        }
    }
}

/// Taken from the wind function in `wind.wgsl`: the furthest that it ever pushes.
const MOST_PUSH: f32 = 1.3;

impl Mesh {
    /// Nothing but ground that is moved by its height maps.
    pub(super) fn is_displaced(&self) -> bool {
        let mut parts = self.0.parts.iter();
        parts.all(|part| part.texture.surface == Surface::Displaced)
    }

    /// The same mesh, moving in the wind of [`Context::set_wind`]; see
    /// [`Sway`]. It shares all memory with this one, but the two are drawn
    /// separately. Its bounds stay those of calm air. Ground with
    /// [`Material::layers`] or [`Material::displacement`] never moves.
    ///
    /// [`Context::set_wind`]: crate::Context::set_wind
    #[must_use]
    pub fn swaying(&self, sway: Sway) -> Self {
        let old = &*self.0;
        let or = |value: f32, other: f32| if value.is_finite() { value } else { other };
        let (low, high) = (old.bounds.0.y, old.bounds.1.y);
        let root = sway.root.map_or(low, |root| or(root, low));
        let height = (high - root).max(1e-3);
        let strength = or(sway.strength, 0.0).clamp(0.0, 1.0);
        let flutter = or(sway.flutter, 0.0).max(0.0);
        let wanted = |part: &Part| {
            let surface = part.texture.surface;
            !surface.is_ground() && (sway.parts == SwayParts::All || surface.is_masked())
        };
        let changed = |parts: &[Part]| {
            let change = |part: &Part| Part {
                sways: wanted(part),
                ..part.clone()
            };
            parts.iter().map(change).collect::<Vec<_>>()
        };
        // In `shape`, plain ground is one part with everything else.
        let ground = old.parts.iter().any(|p| p.texture.surface.is_ground());
        let (parts, shape) = if ground {
            tracing::warn!("ground cannot sway; the mesh stays still");
            (old.parts.clone(), old.shape.clone())
        } else {
            (changed(&old.parts), changed(&old.shape))
        };
        let matrix = Mat4::from_cols(
            Vec4::ZERO,
            Vec4::ZERO,
            Vec4::new(
                root,
                1.0 / height,
                strength * height,
                or(sway.stiffness, 1.0).max(0.1),
            ),
            Vec4::new(
                flutter,
                or(sway.translucency, 0.0).max(0.0),
                // Through a good part of a crown.
                (old.bounds.1 - old.bounds.0).length() * 0.25,
                0.0,
            ),
        );
        let most = MOST_PUSH * strength * height;
        // Sideways, and down by leaning over.
        let reach = most + 0.5 * most * MOST_PUSH * strength + 3.0 * flutter;
        Self(Arc::new(GpuMesh {
            id: next_id(),
            vertices: old.vertices.clone(),
            skin: old.skin.clone(),
            indices: old.indices.clone(),
            vertex_count: old.vertex_count,
            sway: parts
                .iter()
                .any(|p| p.sways)
                .then_some(SwaySettings { matrix, reach }),
            parts,
            shape,
            bounds: old.bounds,
            reach: old.reach,
            level_errors: old.level_errors.clone(),
            level_triangles: old.level_triangles.clone(),
            bytes: old.bytes,
            memory: old.memory.clone(),
            original: Some(old.original.as_ref().unwrap_or(self).clone()),
        }))
    }

    /// What the shader needs, if anything of the mesh sways.
    pub(super) fn sway(&self) -> Option<Mat4> {
        self.0.sway.map(|sway| sway.matrix)
    }

    pub(super) fn sway_reach(&self) -> f32 {
        self.0.sway.map_or(0.0, |sway| sway.reach)
    }

    /// Smallest and largest corner in the mesh's own space. `bounds().1.y` is
    /// the height of a model that stands on the origin.
    pub fn bounds(&self) -> (Vec3, Vec3) {
        self.0.bounds
    }

    pub(super) fn upload(
        uploader: &Uploader,
        data: &MeshData,
        skin: Option<&[SkinVertex]>,
    ) -> Result<Self, ModelError> {
        let (device, memory) = (&uploader.device, &uploader.meshes);
        data.validate()?;
        let bumpy = |m: &Material| {
            let details = std::iter::once(&m.detail).chain(m.layers.iter().map(|l| &l.detail));
            details.into_iter().any(|d| d.normal.is_some())
        };
        let bumpy = data.textured.iter().filter(|p| bumpy(&p.material));
        let without = |i: &u32| data.vertices[*i as usize].tangent == [0.0; 4];
        let incomplete: Vec<Range<u32>> = bumpy
            .map(|part| part.indices.clone())
            .filter(|range| {
                data.indices[range.start as usize..range.end as usize]
                    .iter()
                    .any(without)
            })
            .collect();
        let mut data = Cow::Borrowed(data);
        if !incomplete.is_empty() {
            data.to_mut().add_tangents(incomplete.into_iter());
        }
        let data = &*data;
        if skin.is_some_and(|skin| skin.len() != data.vertices.len()) {
            return Err(ModelError::InvalidMesh(
                "the skin is not for these vertices".to_owned(),
            ));
        }
        let (indices, mut parts) = uploader.parts(data, skin.is_some());
        let ranges: Vec<_> = parts.iter().map(|p| p.indices.clone()).collect();
        // Ground is laid on by its vertices and may be moved by its height
        // maps: every triangle of it is needed.
        let ground = parts.iter().any(|p| p.texture.surface.is_ground());
        let imported = model_import::import(
            &data.vertices,
            skin,
            &indices,
            &ranges,
            !ground,
            data.source.as_deref(),
        );
        for level in &imported.levels[1..] {
            for (part, range) in parts.iter_mut().zip(&level.parts) {
                part.coarser.push(range.clone());
            }
        }
        let levels = imported.levels.iter();
        let level_errors = levels.clone().map(|l| l.error).collect();
        let level_triangles = levels.map(model_import::Level::triangles).collect();
        let vertex_count = imported.vertices.len() as u64;
        let skin = imported.skin.as_deref();
        let vertices: &[u8] = bytemuck::cast_slice(&imported.vertices);
        let indices: &[u8] = bytemuck::cast_slice(&imported.indices);
        let limit = device.limits().max_buffer_size;
        if vertices.len().max(indices.len()) as u64 > limit {
            return Err(ModelError::InvalidMesh(format!(
                "larger than the graphics device allows ({limit} bytes)"
            )));
        }
        let buffer = |label, contents, usage| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents,
                usage,
            })
        };
        let vertex = wgpu::BufferUsages::VERTEX;
        let skin = skin.map(|s| buffer("mesh skin", bytemuck::cast_slice(s), vertex));
        let skin_bytes = skin.as_ref().map_or(0, wgpu::Buffer::size);
        let bytes = (vertices.len() + indices.len()) as u64 + skin_bytes;
        memory.add(bytes);
        Ok(Self(Arc::new(GpuMesh {
            id: next_id(),
            vertices: buffer("mesh vertices", vertices, vertex),
            skin,
            indices: buffer("mesh indices", indices, wgpu::BufferUsages::INDEX),
            shape: uploader.shape(&parts),
            reach: parts.iter().fold(0.0, |r, p| p.texture.reach.max(r)),
            parts,
            level_errors,
            level_triangles,
            vertex_count,
            bytes,
            memory: memory.clone(),
            sway: None,
            original: None,
            bounds: data.bounds().unwrap_or_default(),
        })))
    }

    pub(super) fn reach(&self) -> f32 {
        self.0.reach
    }

    pub(super) fn id(&self) -> u64 {
        self.0.id
    }

    /// In full detail.
    #[cfg(test)]
    pub(super) fn triangles(&self) -> u64 {
        self.triangles_at(0)
    }

    /// At a level of detail; see [`level`](Self::level).
    pub(super) fn triangles_at(&self, level: usize) -> u64 {
        let levels = &self.0.level_triangles;
        levels.get(level).or(levels.first()).copied().unwrap_or(0)
    }

    /// How many levels of detail it has, with the full one.
    pub(super) fn levels(&self) -> usize {
        self.0.level_errors.len()
    }

    /// The level of detail to draw it with when the radius of its bounds is
    /// this many pixels in the picture: 0 is the full one.
    pub(super) fn level(&self, radius_in_pixels: f32) -> usize {
        model_import::choose_level(&self.0.level_errors, radius_in_pixels)
    }

    /// `shape_only`: without the difference between textures that only change
    /// the colour.
    pub(super) fn parts(&self, shape_only: bool) -> &[Part] {
        if shape_only {
            &self.0.shape
        } else {
            &self.0.parts
        }
    }

    pub(super) fn vertices(&self) -> u64 {
        self.0.vertex_count
    }

    pub(super) fn is_skinned(&self) -> bool {
        self.0.skin.is_some()
    }

    /// For [`Part::indices`].
    pub(super) fn bind(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_vertex_buffer(0, self.0.vertices.slice(..));
        if let Some(skin) = &self.0.skin {
            pass.set_vertex_buffer(2, skin.slice(..));
        }
        pass.set_index_buffer(self.0.indices.slice(..), wgpu::IndexFormat::Uint32);
    }
}

/// A model with a skeleton and animation clips on the graphics device. Load it
/// once with [`Context::load_animated_model`](crate::Context::load_animated_model)
/// and create an [`Animator`] for every character that uses it. Cloning is
/// cheap.
#[derive(Debug, Clone)]
pub struct AnimatedModel {
    mesh: Mesh,
    rig: Arc<Rig>,
}

impl AnimatedModel {
    pub(super) fn upload(
        uploader: &Uploader,
        data: &AnimatedModelData,
    ) -> Result<Self, ModelError> {
        Ok(Self {
            mesh: Mesh::upload(uploader, &data.mesh, Some(&data.skin))?,
            rig: data.rig.clone(),
        })
    }

    /// The skeleton and clips.
    pub fn rig(&self) -> &Arc<Rig> {
        &self.rig
    }

    /// A new, independent animation state for one character.
    pub fn animator(&self) -> Animator {
        Animator::new(&self.rig)
    }

    /// Smallest and largest corner in the pose the skeleton was bound in, for
    /// picking and nameplates.
    pub fn bounds(&self) -> (Vec3, Vec3) {
        self.mesh.bounds()
    }

    pub(crate) fn mesh(&self) -> &Mesh {
        &self.mesh
    }
}
