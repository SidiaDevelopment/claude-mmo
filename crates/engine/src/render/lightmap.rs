//! Light maps on the graphics device.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use wgpu::util::{DeviceExt, TextureDataOrder};

use super::stats::Memory;
use crate::{LightmapData, ModelError};

/// A light map on the graphics device; see
/// [`Context::set_lightmap`](crate::Context::set_lightmap). Cloning is cheap and
/// shares the memory, which is freed when the last clone is dropped.
#[derive(Debug, Clone)]
pub struct Lightmap(Arc<GpuLightmap>);

#[derive(Debug)]
struct GpuLightmap {
    id: u64,
    view: wgpu::TextureView,
    bytes: u64,
    memory: Arc<Memory>,
}

impl Drop for GpuLightmap {
    fn drop(&mut self) {
        self.memory.remove(self.bytes);
    }
}

impl Lightmap {
    pub(super) fn upload(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        data: &LightmapData,
        memory: Arc<Memory>,
    ) -> Result<Self, ModelError> {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        let (width, height) = data.size();
        let limit = device.limits().max_texture_dimension_2d;
        if width.max(height) > limit {
            return Err(ModelError::InvalidMesh(format!(
                "a light map of {width}x{height} pixels is larger than the graphics device \
                 allows ({limit})"
            )));
        }
        let texels: &[u8] = bytemuck::cast_slice(data.texels());
        let texture = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("light map"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                // Smaller versions would mix objects that are neighbours only
                // in the light map. Light changes slowly, so distant surfaces
                // do not flicker without them.
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgb9e5Ufloat,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            TextureDataOrder::MipMajor,
            texels,
        );
        let bytes = texels.len() as u64;
        memory.add(bytes);
        Ok(Self(Arc::new(GpuLightmap {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            view: texture.create_view(&Default::default()),
            bytes,
            memory,
        })))
    }

    pub(super) fn id(&self) -> u64 {
        self.0.id
    }

    pub(super) fn view(&self) -> &wgpu::TextureView {
        &self.0.view
    }
}
