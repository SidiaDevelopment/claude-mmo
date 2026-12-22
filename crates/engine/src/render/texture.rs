//! Textures of meshes on the graphics device, with smaller versions
//! (mipmaps) for surfaces that are far away.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Weak};

use wgpu::util::{DeviceExt, TextureDataOrder};

use super::stats::Memory;
use crate::color::{linear_to_srgb, srgb_to_linear};
use crate::{Material, TextureData};

/// Keeps ground that is seen at a flat angle sharp.
const ANISOTROPY: u16 = 16;
/// In the uploaded texture, less alpha than this is a hole, whatever the
/// material says. The shader has the same number.
const CUTOFF: f32 = 0.5;
/// How many [`Material::layers`] the shader has textures for.
const LAYERS: usize = 2;

/// What the shader has to do with a material.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Surface {
    Solid,
    /// Has holes.
    Masked,
    /// Has [`Material::layers`].
    Layered,
}

/// The textures of a material on the graphics device, ready to be bound.
#[derive(Debug)]
pub(super) struct GpuTexture {
    pub id: u64,
    pub bind_group: wgpu::BindGroup,
    pub surface: Surface,
    bytes: u64,
    memory: Arc<Memory>,
}

impl Drop for GpuTexture {
    fn drop(&mut self) {
        self.memory.remove(self.bytes);
    }
}

/// Uploads textures. Models that use the same picture share it.
pub(super) struct Textures {
    pub layout: wgpu::BindGroupLayout,
    /// For [`Surface::Layered`].
    pub layered_layout: wgpu::BindGroupLayout,
    pub memory: Arc<Memory>,
    /// For meshes without a texture, so that they need no shader of their own.
    pub white: Arc<GpuTexture>,
    sampler: wgpu::Sampler,
    /// By a hash of the contents.
    known: RefCell<HashMap<u64, Weak<GpuTexture>>>,
}

impl Textures {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let picture = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let entries = [
            picture(0),
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
            picture(2),
            picture(3),
            wgpu::BindGroupLayoutEntry {
                binding: 4,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
        ];
        let layout = |label, entries| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries,
            })
        };
        let layered_layout = layout("layered material", &entries);
        let layout = layout("material", &entries[..2]);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("material"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: ANISOTROPY,
            ..Default::default()
        });
        // Not one of the game's textures, so it is not counted.
        let white = Mips {
            size: (1, 1),
            count: 1,
            pixels: vec![255; 4],
        };
        let white = GpuTexture::new(
            device,
            &layout,
            &sampler,
            &[create(device, queue, &white)],
            None,
            Surface::Solid,
            Arc::default(),
        );
        Self {
            layout,
            layered_layout,
            memory: Arc::default(),
            white: Arc::new(white),
            sampler,
            known: RefCell::default(),
        }
    }

    /// `None` if the device cannot hold it. `layers`: whether they can be
    /// drawn; otherwise only the first texture is used.
    pub fn upload(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        material: &Material,
        layers: bool,
    ) -> Option<Arc<GpuTexture>> {
        let cutoff = material.alpha_cutoff.filter(|c| *c > 0.0);
        let layers = if layers && cutoff.is_none() {
            &material.layers[..material.layers.len().min(LAYERS)]
        } else {
            &[]
        };
        let pictures = std::iter::once(&material.texture).chain(layers.iter().map(|l| &l.texture));
        let limit = device.limits().max_texture_dimension_2d;
        let mut hasher = DefaultHasher::new();
        cutoff.map(f32::to_bits).hash(&mut hasher);
        for picture in pictures.clone() {
            let (width, height) = picture.size();
            if width.max(height) > limit {
                tracing::warn!(
                    width,
                    height,
                    limit,
                    "a texture is too large; drawing without it"
                );
                return None;
            }
            (width, height).hash(&mut hasher);
            picture.pixels().hash(&mut hasher);
        }
        // Scale and relief of each. A missing layer never covers anything.
        let mut settings = [1.0, 0.0, 1.0, 0.0];
        for (i, layer) in layers.iter().enumerate() {
            settings[i * 2] = layer.scale;
            settings[i * 2 + 1] = layer.relief.max(0.0);
        }
        settings.map(f32::to_bits).hash(&mut hasher);
        let mut known = self.known.borrow_mut();
        known.retain(|_, texture| texture.strong_count() > 0);
        let entry = known.entry(hasher.finish()).or_default();
        if let Some(texture) = entry.upgrade() {
            return Some(texture);
        }
        let views: Vec<_> = pictures
            .map(|picture| create(device, queue, &Mips::new(picture, cutoff)))
            .collect();
        let (surface, layout) = match (cutoff, layers) {
            (Some(_), _) => (Surface::Masked, &self.layout),
            (None, []) => (Surface::Solid, &self.layout),
            (None, _) => (Surface::Layered, &self.layered_layout),
        };
        let texture = Arc::new(GpuTexture::new(
            device,
            layout,
            &self.sampler,
            &views,
            (surface == Surface::Layered).then_some(settings),
            surface,
            self.memory.clone(),
        ));
        *entry = Arc::downgrade(&texture);
        Some(texture)
    }
}

impl GpuTexture {
    /// `pictures` with their sizes in bytes. `layers`: scale and relief of two
    /// layers, if there are any.
    fn new(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        pictures: &[(wgpu::TextureView, u64)],
        layers: Option<[f32; 4]>,
        surface: Surface,
        memory: Arc<Memory>,
    ) -> Self {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        let picture = |binding: u32, index: usize| wgpu::BindGroupEntry {
            binding,
            // With only one layer, the other one is the ground itself.
            resource: wgpu::BindingResource::TextureView(
                &pictures.get(index).unwrap_or(&pictures[0]).0,
            ),
        };
        let mut entries = vec![
            picture(0, 0),
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ];
        let settings = layers.map(|settings| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("material layers"),
                contents: bytemuck::bytes_of(&settings),
                usage: wgpu::BufferUsages::UNIFORM,
            })
        });
        if let Some(settings) = &settings {
            entries.extend([
                picture(2, 1),
                picture(3, 2),
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: settings.as_entire_binding(),
                },
            ]);
        }
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("material"),
            layout,
            entries: &entries,
        });
        let bytes = pictures.iter().map(|(_, bytes)| bytes).sum();
        memory.add(bytes);
        Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            bind_group,
            surface,
            bytes,
            memory,
        }
    }
}

/// Returns the memory it takes as well.
fn create(device: &wgpu::Device, queue: &wgpu::Queue, mips: &Mips) -> (wgpu::TextureView, u64) {
    let texture = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some("material"),
            size: wgpu::Extent3d {
                width: mips.size.0,
                height: mips.size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: mips.count,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            // The device turns sRGB into linear light when it reads it.
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        },
        TextureDataOrder::MipMajor,
        &mips.pixels,
    );
    let view = texture.create_view(&Default::default());
    (view, mips.pixels.len() as u64)
}

/// A picture and its halved versions down to one pixel, one after the other.
struct Mips {
    size: (u32, u32),
    count: u32,
    pixels: Vec<u8>,
}

impl Mips {
    /// `cutoff`: the picture has holes, and this is where they begin.
    fn new(texture: &TextureData, cutoff: Option<f32>) -> Self {
        let size = texture.size();
        let mut level = texture.pixels().to_vec();
        if let Some(cutoff) = cutoff {
            for pixel in level.as_chunks_mut::<4>().0 {
                pixel[3] = move_cutoff(pixel[3], cutoff);
            }
        }
        let solid = solid_share(&level);
        let mut pixels = level.clone();
        let (mut width, mut height) = size;
        let mut count = 1;
        while width > 1 || height > 1 {
            level = halve(&level, (width, height), cutoff.is_some());
            (width, height) = ((width / 2).max(1), (height / 2).max(1));
            count += 1;
            let first = pixels.len();
            pixels.extend_from_slice(&level);
            // Averaging closes or opens holes: leaves would thin out with
            // distance. The alpha is changed so that as much stays solid.
            if cutoff.is_some() {
                let scale = scale_to_keep(&level, solid);
                for pixel in pixels[first..].as_chunks_mut::<4>().0 {
                    pixel[3] = (f32::from(pixel[3]) * scale).min(255.0) as u8;
                }
            }
        }
        Self {
            size,
            count,
            pixels,
        }
    }
}

/// Stretches alpha so that `cutoff` ends up at [`CUTOFF`].
fn move_cutoff(alpha: u8, cutoff: f32) -> u8 {
    let alpha = f32::from(alpha) / 255.0;
    let cutoff = cutoff.min(1.0);
    let moved = if alpha < cutoff {
        // Not quite the cutoff, or rounding would close the hole.
        (alpha / cutoff * CUTOFF).min(CUTOFF - 1.0 / 255.0)
    } else {
        CUTOFF + (alpha - cutoff) / (1.0 - cutoff).max(1e-3) * (1.0 - CUTOFF)
    };
    (moved * 255.0).round().min(255.0) as u8
}

/// How much of a picture is not a hole.
fn solid_share(pixels: &[u8]) -> f32 {
    let pixels = pixels.as_chunks::<4>().0;
    let solid = pixels.iter().filter(|p| f32::from(p[3]) >= CUTOFF * 255.0);
    solid.count() as f32 / pixels.len() as f32
}

/// The factor on alpha that makes this share of a picture solid.
fn scale_to_keep(pixels: &[u8], solid: f32) -> f32 {
    let pixels = pixels.as_chunks::<4>().0;
    let mut with_alpha = [0u32; 256];
    for pixel in pixels {
        with_alpha[usize::from(pixel[3])] += 1;
    }
    let wanted = solid * pixels.len() as f32;
    let mut found = 0;
    for alpha in (1..256).rev() {
        found += with_alpha[alpha];
        if found as f32 >= wanted {
            // The last few levels are too small to be exact.
            return (CUTOFF * 256.0 / alpha as f32).clamp(0.5, 4.0);
        }
    }
    1.0
}

/// Half as large, averaged as light and not as sRGB numbers, which would make
/// distant surfaces too dark. `masked`: holes do not lend their colour.
fn halve(pixels: &[u8], (width, height): (u32, u32), masked: bool) -> Vec<u8> {
    static LINEAR: LazyLock<[f32; 256]> =
        LazyLock::new(|| std::array::from_fn(|i| srgb_to_linear(i as f32 / 255.0)));
    /// Finer than the darkest steps of sRGB.
    const STEPS: usize = 1 << 14;
    static SRGB: LazyLock<Vec<u8>> = LazyLock::new(|| {
        let encode = |i| (linear_to_srgb(i as f32 / STEPS as f32) * 255.0).round() as u8;
        (0..=STEPS).map(encode).collect()
    });
    let (linear, srgb) = (&*LINEAR, &*SRGB);
    let pixels = pixels.as_chunks::<4>().0;
    let (w, h) = (width as usize, height as usize);
    let mut half = Vec::with_capacity(pixels.len() + 4);
    for y in 0..(h / 2).max(1) {
        let rows = [y * 2 * w, (y * 2 + 1).min(h - 1) * w];
        for x in 0..(w / 2).max(1) {
            let columns = [x * 2, (x * 2 + 1).min(w - 1)];
            let mut color = [0.0f32; 3];
            let (mut alpha, mut weights) = (0.0, 0.0);
            for at in rows
                .iter()
                .flat_map(|row| columns.map(|column| row + column))
            {
                let pixel = pixels[at];
                let a = f32::from(pixel[3]);
                let weight = if masked { a + 0.01 } else { 1.0 };
                for (sum, value) in color.iter_mut().zip(pixel) {
                    *sum += linear[usize::from(value)] * weight;
                }
                alpha += a;
                weights += weight;
            }
            let color = color.map(|c| srgb[((c / weights * STEPS as f32) as usize).min(STEPS)]);
            half.extend([color[0], color[1], color[2], (alpha / 4.0).round() as u8]);
        }
    }
    half
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(width: u32, height: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) -> TextureData {
        let pixels = (0..height).flat_map(|y| (0..width).map(move |x| (x, y)));
        let pixels = pixels.flat_map(|(x, y)| pixel(x, y)).collect();
        TextureData::new(width, height, pixels).unwrap()
    }

    #[test]
    fn smaller_versions_average_light() {
        // Not a power of two and not square.
        let checker = picture(6, 4, |x, y| {
            let c = if (x + y) % 2 == 0 { 255 } else { 0 };
            [c, c, c, 255]
        });
        let mips = Mips::new(&checker, None);
        // 6x4, 3x2, 1x1.
        assert_eq!((mips.count, mips.pixels.len()), (3, (24 + 6 + 1) * 4));
        // Half of the light is 188 in sRGB, not 128.
        for pixel in mips.pixels[24 * 4..].as_chunks::<4>().0 {
            assert!(pixel[0].abs_diff(188) <= 1, "{pixel:?}");
            assert_eq!(pixel[3], 255);
        }
        let plain = Mips::new(&picture(8, 8, |_, _| [90, 7, 200, 255]), None);
        for pixel in plain.pixels.as_chunks::<4>().0 {
            assert!(pixel
                .iter()
                .zip([90, 7, 200, 255])
                .all(|(a, b)| a.abs_diff(b) <= 1));
        }
    }

    #[test]
    fn leaves_neither_vanish_nor_darken_with_distance() {
        // Thin green stripes; the holes are black.
        let leaves = picture(64, 64, |x, _| {
            if x % 4 == 1 {
                [40, 200, 40, 255]
            } else {
                [0; 4]
            }
        });
        let mips = Mips::new(&leaves, Some(0.5));
        let mut at = 64 * 64 * 4;
        for side in [32, 16, 8] {
            let level = &mips.pixels[at..at + side * side * 4];
            assert!(solid_share(level) >= 0.25, "{side}");
            for pixel in level.as_chunks::<4>().0.iter().filter(|p| p[3] >= 128) {
                assert!(pixel[1] > 180, "{side}: {pixel:?}");
            }
            at += level.len();
        }
    }

    #[test]
    fn the_cutoff_is_moved_to_the_middle() {
        for cutoff in [0.1, 0.5, 0.9] {
            let at = (cutoff * 255.0) as u8;
            assert!(move_cutoff(at, cutoff) < 128, "{cutoff}");
            assert!(move_cutoff(at + 1, cutoff) >= 128, "{cutoff}");
            assert_eq!((move_cutoff(0, cutoff), move_cutoff(255, cutoff)), (0, 255));
        }
    }

    #[test]
    fn the_same_picture_is_uploaded_once() {
        let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let textures = Textures::new(&device, &queue);
        let material = |alpha_cutoff| Material {
            texture: Arc::new(picture(4, 4, |x, _| [x as u8, 0, 0, 255])),
            alpha_cutoff,
            layers: Vec::new(),
        };
        let upload = |m| textures.upload(&device, &queue, &m, true).unwrap();
        let (a, b, holes) = (
            upload(material(None)),
            upload(material(None)),
            upload(material(Some(0.5))),
        );
        assert_eq!(a.id, b.id);
        assert_eq!(
            (a.surface, holes.surface),
            (Surface::Solid, Surface::Masked)
        );
        assert_ne!(a.id, holes.id);
        let one = (16 + 4 + 1) * 4;
        assert_eq!(
            (textures.memory.count(), textures.memory.bytes()),
            (2, 2 * one)
        );
        drop((a, b, holes));
        assert_eq!((textures.memory.count(), textures.memory.bytes()), (0, 0));
        upload(material(None));

        // Ground with one more texture on it.
        let mut ground = material(None);
        ground.layers.push(crate::Layer {
            texture: Arc::new(picture(2, 2, |_, _| [9; 4])),
            scale: 1.5,
            relief: 0.5,
        });
        let layered = upload(ground.clone());
        assert_eq!(layered.surface, Surface::Layered);
        assert_eq!(textures.memory.bytes(), one + (4 + 1) * 4);
        assert_eq!(upload(ground.clone()).id, layered.id);
        ground.layers[0].scale = 2.0;
        assert_ne!(upload(ground.clone()).id, layered.id);
        let without = textures.upload(&device, &queue, &ground, false).unwrap();
        assert_eq!(without.surface, Surface::Solid);
    }
}
