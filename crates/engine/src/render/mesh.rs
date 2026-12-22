use std::sync::Arc;

use glam::Vec3;
use wgpu::util::DeviceExt;

use crate::{MeshData, ModelError};

/// A mesh on the graphics device, ready to draw. Cloning is cheap and shares
/// the memory, which is freed when the last clone is dropped.
#[derive(Debug, Clone)]
pub struct Mesh(Arc<GpuMesh>);

#[derive(Debug)]
struct GpuMesh {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    index_count: u32,
    bounds: (Vec3, Vec3),
}

impl Mesh {
    /// Smallest and largest corner in the mesh's own space. `bounds().1.y` is
    /// the height of a model that stands on the origin.
    pub fn bounds(&self) -> (Vec3, Vec3) {
        self.0.bounds
    }

    pub(super) fn upload(device: &wgpu::Device, data: &MeshData) -> Result<Self, ModelError> {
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
        Ok(Self(Arc::new(GpuMesh {
            vertices: buffer("mesh vertices", vertices, wgpu::BufferUsages::VERTEX),
            indices: buffer("mesh indices", indices, wgpu::BufferUsages::INDEX),
            index_count: data.indices.len() as u32,
            bounds: data.bounds().unwrap_or_default(),
        })))
    }

    /// Draws instance number `instance` of the bound instance buffer.
    pub(super) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, instance: u32) {
        pass.set_vertex_buffer(0, self.0.vertices.slice(..));
        pass.set_index_buffer(self.0.indices.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..self.0.index_count, 0, instance..instance + 1);
    }
}
