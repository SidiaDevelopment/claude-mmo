use std::borrow::Cow;
use std::sync::atomic::{AtomicU64, Ordering};

use super::stats::texture_bytes;

/// The finished frame, holding gamma-encoded values: what egui expects to
/// blend with, and what a PNG file stores.
pub(super) const FRAME_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// The same memory seen by the final pass, which outputs linear values.
pub(super) const FRAME_SRGB_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// What the scene is drawn in: linear light that can be brighter than white.
pub(super) const SCENE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
pub(super) const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// Samples for each pixel of the scene as long as nobody chooses: the one count
/// above 1 that every device must support.
pub(super) const SAMPLES: u32 = 4;
/// What can be chosen, if the device can do it.
const COUNTS: [u32; 3] = [1, 2, 4];

/// The next count that the device can do: rather smoother edges than asked for than
/// steps.
pub(super) fn usable_samples(wanted: u32, supported: impl Fn(u32) -> bool) -> u32 {
    let mut counts = COUNTS.into_iter().filter(|count| *count >= wanted);
    counts
        .find(|count| matches!(count, 1 | 4) || supported(*count))
        .unwrap_or(SAMPLES)
}

/// The size of the scene in a frame of this size, at so many percent of each side.
fn scene_size((width, height): (u32, u32), percent: u32) -> (u32, u32) {
    let part = |side: u32| ((side * percent.min(100) + 50) / 100).max(1);
    (part(width), part(height))
}

/// A shader that reads the textures of the scene, for this many samples in them. They
/// are of another type with one sample; the last argument of `textureLoad` is then the
/// level, and 0 as well. `SCENE_SAMPLES` is for shaders that read more than the first.
pub(super) fn reading_scene(shader: &'static str, samples: u32) -> Cow<'static, str> {
    if samples == SAMPLES {
        return shader.into();
    }
    let shader = shader.replace(
        "const SCENE_SAMPLES: i32 = 4;",
        &format!("const SCENE_SAMPLES: i32 = {samples};"),
    );
    if samples > 1 {
        return shader.into();
    }
    shader
        .replace("texture_depth_multisampled_2d", "texture_depth_2d")
        .replace("texture_multisampled_2d", "texture_2d")
        .into()
}

/// The scene at its own size, already as it is shown, while that is smaller than the
/// frame.
struct Small {
    /// To write what the final pass gives.
    srgb_view: wgpu::TextureView,
    /// To read the values as they are in the frame.
    view: wgpu::TextureView,
    bytes: u64,
}

/// What the scene is drawn into.
struct SceneTargets {
    /// Another one for each that was ever made.
    id: u64,
    size: (u32, u32),
    samples: u32,
    color: wgpu::TextureView,
    depth: wgpu::TextureView,
    bytes: u64,
}

/// The textures a frame is drawn into.
pub(super) struct Targets {
    frame_size: (u32, u32),
    frame: wgpu::Texture,
    frame_view: wgpu::TextureView,
    frame_srgb_view: wgpu::TextureView,
    small: Option<Small>,
    scene: SceneTargets,
}

fn texture(
    device: &wgpu::Device,
    label: &str,
    size: (u32, u32),
    format: wgpu::TextureFormat,
    sample_count: u32,
    more: wgpu::TextureUsages,
) -> wgpu::Texture {
    let srgb = [FRAME_SRGB_FORMAT];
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
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | more,
        view_formats: if format == FRAME_FORMAT { &srgb } else { &[] },
    })
}

fn srgb_view(texture: &wgpu::Texture) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor {
        format: Some(FRAME_SRGB_FORMAT),
        ..Default::default()
    })
}

impl SceneTargets {
    fn new(device: &wgpu::Device, size: (u32, u32), samples: u32) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let none = wgpu::TextureUsages::empty();
        let color = texture(device, "scene color", size, SCENE_FORMAT, samples, none);
        let depth = texture(device, "scene depth", size, DEPTH_FORMAT, samples, none);
        Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            size,
            samples,
            bytes: texture_bytes(&color) + texture_bytes(&depth),
            color: color.create_view(&Default::default()),
            depth: depth.create_view(&Default::default()),
        }
    }
}

impl Targets {
    /// The scene as large as the frame, with the usual samples.
    pub fn new(device: &wgpu::Device, size: (u32, u32)) -> Self {
        Self::with(device, size, 100, SAMPLES)
    }

    fn with(device: &wgpu::Device, size: (u32, u32), percent: u32, samples: u32) -> Self {
        let read = wgpu::TextureUsages::COPY_SRC;
        let frame = texture(device, "frame", size, FRAME_FORMAT, 1, read);
        let scene_size = scene_size(size, percent);
        Self {
            frame_size: size,
            frame_view: frame.create_view(&Default::default()),
            frame_srgb_view: srgb_view(&frame),
            frame,
            small: Self::small_for(device, size, scene_size),
            scene: SceneTargets::new(device, scene_size, samples),
        }
    }

    fn small_for(device: &wgpu::Device, frame: (u32, u32), scene: (u32, u32)) -> Option<Small> {
        (scene != frame).then(|| {
            let none = wgpu::TextureUsages::empty();
            let small = texture(device, "small frame", scene, FRAME_FORMAT, 1, none);
            Small {
                srgb_view: srgb_view(&small),
                view: small.create_view(&Default::default()),
                bytes: texture_bytes(&small),
            }
        })
    }

    /// `size`: of the frame. `percent`: of each side of it, for the scene. `samples`:
    /// what [`usable_samples`] gave.
    pub fn ensure(&mut self, device: &wgpu::Device, size: (u32, u32), percent: u32, samples: u32) {
        if size != self.frame_size {
            *self = Self::with(device, size, percent, samples);
            return;
        }
        let wanted = scene_size(size, percent);
        if wanted != self.scene.size {
            self.small = Self::small_for(device, size, wanted);
        }
        if (wanted, samples) != (self.scene.size, self.scene.samples) {
            self.scene = SceneTargets::new(device, wanted, samples);
        }
    }

    /// Number and bytes.
    pub fn textures(&self) -> (usize, u64) {
        let small = self.small.as_ref();
        (
            3 + usize::from(small.is_some()),
            texture_bytes(&self.frame) + self.scene.bytes + small.map_or(0, |s| s.bytes),
        )
    }

    /// Of the scene, in pixels. That of the frame can be larger.
    pub fn size(&self) -> (u32, u32) {
        self.scene.size
    }

    /// Whoever keeps something that reads the scene compares this: a size can come
    /// back, but with other textures.
    pub fn id(&self) -> u64 {
        self.scene.id
    }

    pub fn samples(&self) -> u32 {
        self.scene.samples
    }

    /// Of the frame: the smaller scene is rounded to whole pixels.
    pub fn aspect(&self) -> f32 {
        self.frame_size.0 as f32 / self.frame_size.1 as f32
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

    /// To write and to read the finished scene, if it still has to be made larger.
    pub fn small(&self) -> Option<(&wgpu::TextureView, &wgpu::TextureView)> {
        self.small.as_ref().map(|s| (&s.srgb_view, &s.view))
    }

    /// With [`samples`](Self::samples) for each pixel, which can be a single one.
    pub fn color_msaa(&self) -> &wgpu::TextureView {
        &self.scene.color
    }

    pub fn depth(&self) -> &wgpu::TextureView {
        &self.scene.depth
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_count_that_the_device_cannot_do_becomes_the_next_one() {
        let all = [0, 1, 2, 3, 4, 8].map(|wanted| usable_samples(wanted, |_| true));
        assert_eq!(all, [1, 1, 2, 4, 4, 4]);
        // Those are always there.
        let few = [1, 2, 4].map(|wanted| usable_samples(wanted, |_| false));
        assert_eq!(few, [1, 4, 4]);
    }

    #[test]
    fn a_part_of_the_frame_is_never_nothing() {
        assert_eq!(scene_size((2560, 1440), 100), (2560, 1440));
        assert_eq!(scene_size((2560, 1440), 50), (1280, 720));
        assert_eq!(scene_size((1283, 721), 70), (898, 505));
        assert_eq!(scene_size((1, 1), 50), (1, 1));
        assert_eq!(scene_size((1, 1), 0), (1, 1));
        assert_eq!(scene_size((640, 360), 200), (640, 360));
    }

    #[test]
    fn shaders_are_written_for_the_samples() {
        let shader = "const SCENE_SAMPLES: i32 = 4;\n\
             var a: texture_multisampled_2d<f32>; var b: texture_depth_multisampled_2d;";
        assert_eq!(reading_scene(shader, 4), shader);
        let two = reading_scene(shader, 2);
        assert!(two.contains("SCENE_SAMPLES: i32 = 2;") && two.contains("texture_multisampled_2d"));
        assert_eq!(
            reading_scene(shader, 1),
            "const SCENE_SAMPLES: i32 = 1;\n\
             var a: texture_2d<f32>; var b: texture_depth_2d;"
        );
        // Those that read more than the first sample have to have the number.
        for shader in [
            include_str!("post.wgsl"),
            include_str!("effect_copy.wgsl"),
            include_str!("water_copy.wgsl"),
        ] {
            assert!(shader.contains("const SCENE_SAMPLES: i32 = 4;"));
        }
    }

    /// On a pretend device.
    #[test]
    fn only_what_changes_is_made_again() {
        let (device, _) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
        let mut targets = Targets::new(&device, (200, 100));
        let first = targets.id();
        assert_eq!(targets.textures(), (3, 20_000 * (4 + 4 * 12)));
        targets.ensure(&device, (200, 100), 100, 4);
        assert_eq!(targets.id(), first);
        targets.ensure(&device, (200, 100), 50, 4);
        assert_eq!((targets.size(), targets.aspect()), ((100, 50), 2.0));
        assert!(targets.small().is_some() && targets.id() != first);
        assert_eq!(targets.textures(), (4, 20_000 * 4 + 5_000 * (4 + 4 * 12)));
        targets.ensure(&device, (200, 100), 50, 1);
        assert_eq!((targets.samples(), targets.size()), (1, (100, 50)));
        targets.ensure(&device, (200, 100), 100, 4);
        assert!(targets.small().is_none() && targets.id() != first);
    }
}
