//! Textures of meshes on the graphics device, with smaller versions
//! (mipmaps) for surfaces that are far away.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Weak};

use bytemuck::{Pod, Zeroable};
use wgpu::util::{DeviceExt, TextureDataOrder};

use super::detail::{pack, Last, LinearColor};
use super::stats::Memory;
use crate::color::{linear_to_srgb, srgb_to_linear};
use crate::{Detail, Material, TextureData};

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
    /// Only a colour.
    Solid,
    /// The same with holes.
    Masked,
    /// Has a [`Material::detail`].
    Detailed,
    DetailedMasked,
    /// Has [`Material::layers`], with or without detail.
    Layered,
    /// The same, and [`Material::displacement`].
    Displaced,
}

impl Surface {
    pub const ALL: [Self; 6] = [
        Self::Solid,
        Self::Detailed,
        Self::Layered,
        Self::Displaced,
        Self::Masked,
        Self::DetailedMasked,
    ];

    pub fn is_masked(self) -> bool {
        matches!(self, Self::Masked | Self::DetailedMasked)
    }

    /// Whether the shape is that of the mesh, so that shadows do not need the
    /// material.
    pub fn has_plain_shape(self) -> bool {
        !self.is_masked() && self != Self::Displaced
    }

    /// Needs what only meshes without a skeleton have.
    pub fn is_ground(self) -> bool {
        matches!(self, Self::Layered | Self::Displaced)
    }
}

/// The textures of a material on the graphics device, ready to be bound.
#[derive(Debug)]
pub(super) struct GpuTexture {
    pub id: u64,
    pub bind_group: wgpu::BindGroup,
    pub surface: Surface,
    /// How far, in metres, the surface can get from the mesh.
    pub reach: f32,
    pictures: Vec<Arc<Picture>>,
}

impl GpuTexture {
    pub fn picture_ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.pictures.iter().map(|p| p.id)
    }
}

/// A texture on the graphics device.
#[derive(Debug)]
struct Picture {
    id: u64,
    size: (u32, u32),
    view: wgpu::TextureView,
    bytes: u64,
    memory: Arc<Memory>,
}

impl Drop for Picture {
    fn drop(&mut self) {
        self.memory.remove(self.bytes);
    }
}

/// What the shader has to know about the layers of a ground. Each has a number
/// for the first texture and the two layers.
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct GroundSettings {
    /// Scale and relief of the first layer and of the second one.
    layers: [f32; 4],
    /// Height from black to white in metres; 1 if there is any detail.
    metres: [f32; 4],
    /// The height that stays where the mesh is.
    level: [f32; 4],
    /// The smaller version of the detail that a vertex reads.
    mip: [f32; 4],
    /// Distance at which the displacement begins to fade, 1 / (end - start);
    /// [`Material::cliff`] or 0.
    fade: [f32; 4],
}

/// Uploads textures. Pictures and materials that are the same are shared.
pub(super) struct Textures {
    /// For [`Surface::Solid`] and [`Surface::Masked`].
    layout: wgpu::BindGroupLayout,
    detailed_layout: wgpu::BindGroupLayout,
    ground_layout: wgpu::BindGroupLayout,
    pub memory: Arc<Memory>,
    /// For meshes without a texture, so that they need no shader of their own.
    pub white: Arc<GpuTexture>,
    /// For layers that have no detail, or do not exist.
    flat: Arc<Picture>,
    sampler: wgpu::Sampler,
    /// Both by a hash of the contents.
    known: RefCell<HashMap<u64, Weak<GpuTexture>>>,
    pictures: RefCell<HashMap<u64, Weak<Picture>>>,
}
impl Textures {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        // Displacement reads heights for each vertex.
        let both = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let picture = |binding, visibility| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let only_colors = wgpu::ShaderStages::FRAGMENT;
        let entries = [
            picture(0, only_colors),
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: both,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
            picture(2, both),
            picture(3, only_colors),
            picture(4, only_colors),
            picture(5, both),
            picture(6, both),
            wgpu::BindGroupLayoutEntry {
                binding: 7,
                visibility: both,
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
        // Not of the game, so these are not counted.
        let one_pixel = |pixel: [u8; 4], format| {
            let mips = Mips {
                size: (1, 1),
                count: 1,
                pixels: pixel.to_vec(),
            };
            Arc::new(Picture::new(device, queue, &mips, format, Arc::default()))
        };
        let white = one_pixel([255; 4], COLORS);
        let flat = one_pixel([128, 128, 255, 0], NUMBERS);
        let plain_layout = layout("material", &entries[..2]);
        let white = bind(
            device,
            &plain_layout,
            &sampler,
            Surface::Solid,
            vec![white],
            None,
        );
        Self {
            layout: plain_layout,
            detailed_layout: layout("detailed material", &entries[..3]),
            ground_layout: layout("ground", &entries),
            memory: Arc::default(),
            white: Arc::new(white),
            flat,
            sampler,
            known: RefCell::default(),
            pictures: RefCell::default(),
        }
    }

    pub fn layout(&self, surface: Surface) -> &wgpu::BindGroupLayout {
        match surface {
            Surface::Solid | Surface::Masked => &self.layout,
            Surface::Detailed | Surface::DetailedMasked => &self.detailed_layout,
            Surface::Layered | Surface::Displaced => &self.ground_layout,
        }
    }

    /// `None` if the device cannot hold it. `skinned`: only the first texture
    /// and its detail are used.
    pub fn upload(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        material: &Material,
        skinned: bool,
    ) -> Option<Arc<GpuTexture>> {
        let cutoff = material.alpha_cutoff.filter(|c| *c > 0.0);
        let layers = &material.layers[..material.layers.len().min(LAYERS)];
        let displacement = material.displacement.filter(|_| !skinned);
        let ground = !skinned && cutoff.is_none() && (!layers.is_empty() || displacement.is_some());
        let layers = if ground { layers } else { &[] };
        let matte = Detail::default();
        let detailed = material.detail != matte || layers.iter().any(|layer| layer.detail != matte);
        let surface = match (cutoff.is_some(), detailed) {
            _ if ground && displacement.is_some() => Surface::Displaced,
            _ if ground => Surface::Layered,
            (true, false) => Surface::Masked,
            (true, true) => Surface::DetailedMasked,
            (false, false) => Surface::Solid,
            (false, true) => Surface::Detailed,
        };

        let limit = device.limits().max_texture_dimension_2d;
        let details = std::iter::once(&material.detail).chain(layers.iter().map(|l| &l.detail));
        let colors = std::iter::once(&material.texture).chain(layers.iter().map(|l| &l.texture));
        for picture in colors.clone().chain(details.flat_map(maps)) {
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
        }

        // In the order of the bindings.
        let color = |texture: &Arc<TextureData>| {
            let key = hash(|h| (0u8, texture.content_hash(), cutoff.map(f32::to_bits)).hash(h));
            self.picture(device, queue, key, COLORS, || Mips::new(texture, cutoff))
        };
        let detail = |detail: &Detail, color: Option<&Arc<TextureData>>| {
            if !detailed {
                return self.flat.clone();
            }
            let last = if ground {
                // Only read if there is no height map.
                let color = color.filter(|_| detail.height.is_none());
                Last::Height(color.map(|c| LinearColor(c.clone())))
            } else {
                Last::Metallic
            };
            let key = hash(|h| {
                (1u8, ground, detail.roughness.to_bits()).hash(h);
                detail.metallic.to_bits().hash(h);
                detail.normal.as_ref().map(|n| n.scale.to_bits()).hash(h);
                let optional = [
                    detail.normal.as_ref().map(|n| &n.texture),
                    detail.metallic_roughness.as_ref(),
                    detail.height.as_ref().map(|m| &m.texture),
                    color.filter(|_| detail.height.is_none()),
                ];
                optional
                    .map(|texture| texture.map(|t| t.content_hash()))
                    .hash(h);
            });
            self.picture(device, queue, key, NUMBERS, || pack(detail, &last))
        };
        let mut pictures = vec![color(&material.texture)];
        if detailed || ground {
            pictures.push(detail(&material.detail, None));
        }
        let mut settings = None;
        let mut reach = 0.0;
        if ground {
            let layer = |i: usize| layers.get(i);
            // A missing layer never covers anything.
            let colors = |i| layer(i).map_or(pictures[0].clone(), |l| color(&l.texture));
            let more = [colors(0), colors(1)];
            let details = |i| {
                layer(i).map_or(self.flat.clone(), |l| {
                    detail(&l.detail, (l.relief > 0.0).then_some(&l.texture))
                })
            };
            let details = [details(0), details(1)];
            pictures.extend(more);
            pictures.extend(details);

            let scale = |i| layer(i).map_or(1.0, |l| l.scale);
            let relief = |i| layer(i).map_or(0.0, |l| l.relief.max(0.0));
            let heights = [
                Some(&material.detail),
                layer(0).map(|l| &l.detail),
                layer(1).map(|l| &l.detail),
            ];
            let heights = heights.map(|d| d.and_then(|d| d.height.as_ref()));
            let [a, b, c] = heights.map(|h| h.map_or(0.0, |h| h.metres));
            let [la, lb, lc] = heights.map(|h| h.map_or(0.0, |h| h.level.clamp(0.0, 1.0)));
            let fade =
                displacement.map_or((0.0, 1.0, 1.0), |d| (d.fade_start, d.fade_end, d.spacing));
            // One pixel of the smaller version for each vertex.
            let mip = |i: usize, scale: f32| {
                let (width, height) = pictures[i].size;
                (fade.2 * scale * width.max(height) as f32).max(1.0).log2()
            };
            // Without a second layer nothing would read it.
            let cliff = material
                .cliff
                .filter(|_| layers.len() == LAYERS)
                .unwrap_or(0.0);
            settings = Some(GroundSettings {
                layers: [scale(0), relief(0), scale(1), relief(1)],
                metres: [a, b, c, f32::from(u8::from(detailed))],
                level: [la, lb, lc, 0.0],
                mip: [mip(1, 1.0), mip(4, scale(0)), mip(5, scale(1)), 0.0],
                fade: [fade.0, 1.0 / (fade.1 - fade.0).max(1e-3), cliff, 0.0],
            });
            if displacement.is_some() {
                reach = a.abs().max(b.abs()).max(c.abs());
            }
        }

        let key = hash(|h| {
            (surface as u8).hash(h);
            pictures.iter().for_each(|p| p.id.hash(h));
            settings.as_ref().map(bytemuck::bytes_of).hash(h);
        });
        let mut known = self.known.borrow_mut();
        known.retain(|_, texture| texture.strong_count() > 0);
        let entry = known.entry(key).or_default();
        if let Some(texture) = entry.upgrade() {
            return Some(texture);
        }
        let layout = self.layout(surface);
        let mut texture = bind(device, layout, &self.sampler, surface, pictures, settings);
        texture.reach = reach;
        let texture = Arc::new(texture);
        *entry = Arc::downgrade(&texture);
        Some(texture)
    }

    /// The picture with this key, made only if there is none yet.
    fn picture(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        key: u64,
        format: wgpu::TextureFormat,
        make: impl FnOnce() -> Mips,
    ) -> Arc<Picture> {
        let mut pictures = self.pictures.borrow_mut();
        pictures.retain(|_, picture| picture.strong_count() > 0);
        let entry = pictures.entry(key).or_default();
        entry.upgrade().unwrap_or_else(|| {
            let memory = self.memory.clone();
            let new = Arc::new(Picture::new(device, queue, &make(), format, memory));
            *entry = Arc::downgrade(&new);
            new
        })
    }
}

/// The device turns sRGB into linear light when it reads it.
const COLORS: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const NUMBERS: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

fn hash(write: impl FnOnce(&mut DefaultHasher)) -> u64 {
    let mut hasher = DefaultHasher::new();
    write(&mut hasher);
    hasher.finish()
}

fn maps(detail: &Detail) -> impl Iterator<Item = &Arc<TextureData>> {
    let normal = detail.normal.as_ref().map(|n| &n.texture);
    let height = detail.height.as_ref().map(|h| &h.texture);
    normal
        .into_iter()
        .chain(&detail.metallic_roughness)
        .chain(height)
}

/// `pictures` in the order of the bindings, `settings` after them.
fn bind(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    surface: Surface,
    pictures: Vec<Arc<Picture>>,
    settings: Option<GroundSettings>,
) -> GpuTexture {
    static NEXT_ID: AtomicU64 = AtomicU64::new(0);
    let settings = settings.map(|settings| {
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("ground"),
            contents: bytemuck::bytes_of(&settings),
            usage: wgpu::BufferUsages::UNIFORM,
        })
    });
    let mut entries = vec![wgpu::BindGroupEntry {
        binding: 1,
        resource: wgpu::BindingResource::Sampler(sampler),
    }];
    let free = [0, 2, 3, 4, 5, 6];
    entries.extend(free.into_iter().zip(&pictures).map(|(binding, picture)| {
        wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::TextureView(&picture.view),
        }
    }));
    if let Some(settings) = &settings {
        entries.push(wgpu::BindGroupEntry {
            binding: 7,
            resource: settings.as_entire_binding(),
        });
    }
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("material"),
        layout,
        entries: &entries,
    });
    GpuTexture {
        id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
        bind_group,
        surface,
        reach: 0.0,
        pictures,
    }
}

impl Picture {
    fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        mips: &Mips,
        format: wgpu::TextureFormat,
        memory: Arc<Memory>,
    ) -> Self {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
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
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            TextureDataOrder::MipMajor,
            &mips.pixels,
        );
        let bytes = mips.pixels.len() as u64;
        memory.add(bytes);
        Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            size: mips.size,
            view: texture.create_view(&Default::default()),
            bytes,
            memory,
        }
    }
}

/// A picture and its halved versions down to one pixel, one after the other.
pub(super) struct Mips {
    pub size: (u32, u32),
    pub count: u32,
    pub pixels: Vec<u8>,
}

impl Mips {
    /// `halve` makes the next level from one of the given size.
    pub fn build(
        size: (u32, u32),
        first: Vec<u8>,
        halve: impl Fn(&[u8], (u32, u32)) -> Vec<u8>,
    ) -> Self {
        let mut pixels = first.clone();
        let mut level = first;
        let (mut width, mut height) = size;
        let mut count = 1;
        while width > 1 || height > 1 {
            level = halve(&level, (width, height));
            (width, height) = ((width / 2).max(1), (height / 2).max(1));
            count += 1;
            pixels.extend_from_slice(&level);
        }
        Self {
            size,
            count,
            pixels,
        }
    }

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
pub(super) fn halve(pixels: &[u8], (width, height): (u32, u32), masked: bool) -> Vec<u8> {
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
            alpha_cutoff,
            ..Material::new(Arc::new(picture(4, 4, |x, _| [x as u8, 0, 0, 255])))
        };
        let upload = |m| textures.upload(&device, &queue, &m, false).unwrap();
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
            detail: Detail::default(),
        });
        let layered = upload(ground.clone());
        assert_eq!(layered.surface, Surface::Layered);
        assert_eq!(textures.memory.bytes(), one + (4 + 1) * 4);
        assert_eq!(upload(ground.clone()).id, layered.id);
        ground.layers[0].scale = 2.0;
        assert_ne!(upload(ground.clone()).id, layered.id);
        let without = textures.upload(&device, &queue, &ground, true).unwrap();
        assert_eq!(without.surface, Surface::Solid);
    }
}
