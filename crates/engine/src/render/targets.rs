use super::stats::texture_bytes;

/// The finished frame, holding gamma-encoded values: what egui expects to
/// blend with, and what a PNG file stores.
pub(super) const FRAME_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// The same memory seen by the final pass, which outputs linear values.
pub(super) const FRAME_SRGB_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// What the scene is drawn in: linear light that can be brighter than white.
pub(super) const SCENE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
pub(super) const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// The one multisample count every device must support.
pub(super) const SAMPLES: u32 = 4;

/// The textures a frame is drawn into.
pub(super) struct Targets {
    size: (u32, u32),
    frame: wgpu::Texture,
    frame_view: wgpu::TextureView,
    frame_srgb_view: wgpu::TextureView,
    color_msaa: wgpu::TextureView,
    depth: wgpu::TextureView,
    bytes: u64,
}

impl Targets {
    /// Textures in here.
    pub const COUNT: usize = 3;

    pub fn new(device: &wgpu::Device, size: (u32, u32)) -> Self {
        let texture = |label, format, sample_count, usage, view_formats: &[wgpu::TextureFormat]| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: size.0,
                    height: size.1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats,
            })
        };
        let attachment = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let frame = texture(
            "frame",
            FRAME_FORMAT,
            1,
            attachment | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
            &[FRAME_SRGB_FORMAT],
        );
        let frame_srgb_view = frame.create_view(&wgpu::TextureViewDescriptor {
            format: Some(FRAME_SRGB_FORMAT),
            ..Default::default()
        });
        let readable = attachment | wgpu::TextureUsages::TEXTURE_BINDING;
        let color_msaa = texture("scene color", SCENE_FORMAT, SAMPLES, readable, &[]);
        let depth = texture("scene depth", DEPTH_FORMAT, SAMPLES, readable, &[]);
        let bytes = texture_bytes(&frame) + texture_bytes(&color_msaa) + texture_bytes(&depth);
        Self {
            size,
            frame_view: frame.create_view(&Default::default()),
            frame_srgb_view,
            frame,
            color_msaa: color_msaa.create_view(&Default::default()),
            depth: depth.create_view(&Default::default()),
            bytes,
        }
    }

    pub fn ensure_size(&mut self, device: &wgpu::Device, size: (u32, u32)) {
        if size != self.size {
            *self = Self::new(device, size);
        }
    }

    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub fn aspect(&self) -> f32 {
        self.size.0 as f32 / self.size.1 as f32
    }

    pub fn frame(&self) -> &wgpu::Texture {
        &self.frame
    }

    pub fn frame_view(&self) -> &wgpu::TextureView {
        &self.frame_view
    }

    pub fn frame_srgb_view(&self) -> &wgpu::TextureView {
        &self.frame_srgb_view
    }

    pub fn color_msaa(&self) -> &wgpu::TextureView {
        &self.color_msaa
    }

    pub fn depth(&self) -> &wgpu::TextureView {
        &self.depth
    }
}
