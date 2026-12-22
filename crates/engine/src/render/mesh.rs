use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use glam::Vec3;
use wgpu::util::DeviceExt;

use super::stats::MeshMemory;
use crate::animation::{AnimatedModelData, Animator, Rig, SkinVertex};
use crate::{MeshData, ModelError};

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
    index_count: u32,
    vertex_count: u64,
    bounds: (Vec3, Vec3),
    /// Of all buffers.
    bytes: u64,
    memory: Arc<MeshMemory>,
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
        device: &wgpu::Device,
        memory: &Arc<MeshMemory>,
        data: &MeshData,
        skin: Option<&[SkinVertex]>,
    ) -> Result<Self, ModelError> {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);

        data.validate()?;
        let vertices: &[u8] = bytemuck::cast_slice(&data.vertices);
        let indices: &[u8] = bytemuck::cast_slice(&data.indices);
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
            index_count: data.indices.len() as u32,
            vertex_count: data.vertices.len() as u64,
            bytes,
            memory: memory.clone(),
            bounds: data.bounds().unwrap_or_default(),
        })))
    }

    pub(super) fn id(&self) -> u64 {
        self.0.id
    }

    pub(super) fn triangles(&self) -> u64 {
        u64::from(self.0.index_count) / 3
    }

    pub(super) fn vertices(&self) -> u64 {
        self.0.vertex_count
    }

    pub(super) fn is_skinned(&self) -> bool {
        self.0.skin.is_some()
    }

    /// Draws a range of the bound instance buffer.
    pub(super) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, instances: std::ops::Range<u32>) {
        pass.set_vertex_buffer(0, self.0.vertices.slice(..));
        if let Some(skin) = &self.0.skin {
            pass.set_vertex_buffer(2, skin.slice(..));
        }
        pass.set_index_buffer(self.0.indices.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..self.0.index_count, 0, instances);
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
        device: &wgpu::Device,
        memory: &Arc<MeshMemory>,
        data: &AnimatedModelData,
    ) -> Result<Self, ModelError> {
        Ok(Self {
            mesh: Mesh::upload(device, memory, &data.mesh, Some(&data.skin))?,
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
