use std::borrow::Cow;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use glam::Vec3;
use wgpu::util::DeviceExt;

use super::stats::Memory;
use super::texture::{GpuTexture, Textures};
use crate::animation::{AnimatedModelData, Animator, Rig, SkinVertex};
use crate::{Material, MeshData, ModelError};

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
    index_count: u32,
    /// One for each texture; those that change the shape (holes, displacement)
    /// last.
    parts: Vec<Part>,
    /// The same with everything else as one part: for passes that
    /// only want the shape.
    shape: Vec<Part>,
    bounds: (Vec3, Vec3),
    /// How far, in metres, displacement can move something out of the bounds.
    reach: f32,
    /// Of all buffers.
    bytes: u64,
    memory: Arc<Memory>,
}

/// Triangles that are drawn with one texture.
#[derive(Debug, Clone)]
pub(super) struct Part {
    pub indices: Range<u32>,
    pub texture: Arc<GpuTexture>,
}

/// Copies meshes and their textures to the graphics device.
pub(super) struct Uploader {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pub meshes: Arc<Memory>,
    pub textures: Textures,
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
                    texture,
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
        let plain = plain.last().map(|last| Part {
            indices: 0..last.indices.end,
            texture: self.textures.white.clone(),
        });
        plain.into_iter().chain(other.iter().cloned()).collect()
    }
}

impl Drop for GpuMesh {
    fn drop(&mut self) {
        self.memory.remove(self.bytes);
    }
}

impl Mesh {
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
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);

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
        let vertices: &[u8] = bytemuck::cast_slice(&data.vertices);
        let (indices, parts) = uploader.parts(data, skin.is_some());
        let indices: &[u8] = bytemuck::cast_slice(&indices);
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
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            vertices: buffer("mesh vertices", vertices, vertex),
            skin,
            indices: buffer("mesh indices", indices, wgpu::BufferUsages::INDEX),
            shape: uploader.shape(&parts),
            reach: parts.iter().fold(0.0, |r, p| p.texture.reach.max(r)),
            parts,
            index_count: data.indices.len() as u32,
            vertex_count: data.vertices.len() as u64,
            bytes,
            memory: memory.clone(),
            bounds: data.bounds().unwrap_or_default(),
        })))
    }

    pub(super) fn reach(&self) -> f32 {
        self.0.reach
    }

    pub(super) fn id(&self) -> u64 {
        self.0.id
    }

    pub(super) fn triangles(&self) -> u64 {
        u64::from(self.0.index_count) / 3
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
