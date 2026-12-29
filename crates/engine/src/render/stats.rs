//! What a frame consisted of and what it cost, for performance displays.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use super::batch::Call;

/// What the previous frame drew; see
/// [`Context::render_stats`](crate::Context::render_stats).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RenderStats {
    /// What the camera sees.
    pub scene: PassStats,
    /// The grass that the camera sees, which is not in `scene`; an instance is a
    /// [`GrassPlant`](crate::GrassPlant). Its time is part of
    /// [`GpuTimes::scene`].
    pub grass: PassStats,
    /// The same world drawn into the shadow map.
    pub shadows: PassStats,
    /// The same world drawn once more for the ambient occlusion.
    pub depth: PassStats,
    pub ui: PassStats,
    /// The particles in view; an instance is one of them.
    pub particles: PassStats,
    /// The surfaces and ribbons of `EFFECTS.md`; an instance is one of them.
    /// Their time is that of the particles.
    pub surfaces: PassStats,
    /// Mesh instances the game drew that are outside the camera's view. Those
    /// in view are `scene.instances`.
    pub culled: usize,
    /// Meshes that exist, used or not.
    pub meshes: usize,
    /// Different meshes drawn in the frame. Only counted with
    /// [`Context::set_detailed_stats`](crate::Context::set_detailed_stats).
    pub meshes_drawn: usize,
    /// Textures that exist: those of the meshes, what the frame is drawn into,
    /// the shadow map, and the UI's fonts and pictures.
    pub textures: usize,
    /// Different textures read by the frame. Only counted with
    /// [`Context::set_detailed_stats`](crate::Context::set_detailed_stats).
    pub textures_bound: usize,
    /// Estimate of the memory of all textures, without the window's own images.
    pub texture_bytes: u64,
    /// Estimate of the memory of all buffers, without those of the UI.
    pub buffer_bytes: u64,
    /// Of a frame that is a few frames older than the rest.
    pub gpu: GpuTiming,
}

/// What one pass of a frame was told to draw. `triangles` are those of the
/// levels of detail that were chosen; see
/// [`Context::set_levels_of_detail`](crate::Context::set_levels_of_detail).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PassStats {
    pub draw_calls: usize,
    pub instances: usize,
    pub triangles: u64,
    pub vertices: u64,
}

impl PassStats {
    /// `draw_calls`: textures that need a call of their own.
    fn add(&mut self, draw_calls: usize, triangles: u64, vertices: u64, instances: u32) {
        self.draw_calls += draw_calls;
        self.instances += instances as usize;
        self.triangles += triangles * u64::from(instances);
        self.vertices += vertices * u64::from(instances);
    }

    pub(super) fn of_calls(calls: &[Call<'_>], shape_only: bool) -> Self {
        let mut stats = Self::default();
        for call in calls {
            stats.add(
                call.mesh.parts(shape_only).len(),
                call.mesh.triangles_at(call.level),
                call.mesh.vertices(),
                call.instances.len() as u32,
            );
        }
        stats
    }

    pub(super) fn of_particles(count: usize) -> Self {
        let mut stats = Self::default();
        if count > 0 {
            stats.add(1, 2, 6, count as u32);
        }
        stats
    }

    pub(super) fn of_ui(primitives: &[egui::ClippedPrimitive]) -> Self {
        let mut stats = Self::default();
        for mesh in ui_meshes(primitives) {
            stats.add(
                1,
                mesh.indices.len() as u64 / 3,
                mesh.vertices.len() as u64,
                1,
            );
        }
        stats
    }
}

impl std::ops::Add for PassStats {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self {
            draw_calls: self.draw_calls + other.draw_calls,
            instances: self.instances + other.instances,
            triangles: self.triangles + other.triangles,
            vertices: self.vertices + other.vertices,
        }
    }
}

fn ui_meshes(primitives: &[egui::ClippedPrimitive]) -> impl Iterator<Item = &egui::Mesh> {
    primitives.iter().filter_map(|p| match &p.primitive {
        egui::epaint::Primitive::Mesh(mesh) => Some(mesh),
        _ => None,
    })
}

pub(super) fn distinct<T: Ord>(items: impl Iterator<Item = T>) -> usize {
    let mut items: Vec<_> = items.collect();
    items.sort_unstable();
    items.dedup();
    items.len()
}

/// Fonts and pictures that the UI reads.
pub(super) fn ui_textures(primitives: &[egui::ClippedPrimitive]) -> usize {
    distinct(ui_meshes(primitives).map(|mesh| mesh.texture_id))
}

/// How long the graphics device worked on a frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GpuTiming {
    /// Not measured: see
    /// [`Context::set_detailed_stats`](crate::Context::set_detailed_stats).
    #[default]
    Off,
    /// The graphics device cannot measure it.
    Unsupported,
    /// The first result takes a few frames.
    Pending,
    Measured(GpuTimes),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GpuTimes {
    pub shadows: Duration,
    /// Drawing the depth that the ambient occlusion needs.
    pub depth: Duration,
    /// Calculating and smoothing the ambient occlusion, and following the sun
    /// with the light that [`Surroundings`](crate::Surroundings) throw back.
    pub ambient_occlusion: Duration,
    /// Everything from the meshes to the picture without the UI: includes the
    /// sky and the fog, and also particles, bloom and tone mapping, which
    /// [`Context::post_times`](crate::Context::post_times) has separately.
    pub scene: Duration,
    pub ui: Duration,
}

impl GpuTimes {
    pub fn total(&self) -> Duration {
        self.shadows + self.depth + self.ambient_occlusion + self.scene + self.ui
    }
}

/// How long the graphics device worked on the last passes over the scene. All of
/// it is part of [`GpuTimes::scene`]; see
/// [`Context::post_times`](crate::Context::post_times).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PostTimes {
    pub particles: Duration,
    pub bloom: Duration,
    /// Smoothing the edges, exposure and tone mapping.
    pub finish: Duration,
}

impl PostTimes {
    pub fn total(&self) -> Duration {
        self.particles + self.bloom + self.finish
    }
}

/// Parts of what [`GpuTimes`] and [`PostTimes`] add up; see
/// [`Context::part_times`](crate::Context::part_times).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PartTimes {
    /// Of [`GpuTimes::shadows`].
    pub local_shadows: Duration,
    /// Of [`GpuTimes::scene`], with their shadows.
    pub clouds: Duration,
    /// Of `clouds`.
    pub cloud_shadows: Duration,
    /// Of [`GpuTimes::scene`]: the reflections of the sky, in the frames in which it has
    /// changed.
    pub sky_cube: Duration,
    /// Of [`GpuTimes::scene`].
    pub water: Duration,
    /// Of [`PostTimes::particles`].
    pub rain: Duration,
    /// Of [`PostTimes::particles`]: clouds of smoke, without laying them over the scene.
    pub plumes: Duration,
}

/// How long the main thread worked on the previous frame. The rest of the
/// frame it was waiting for the time of the next one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CpuTimes {
    /// The callbacks of the [`App`](crate::App), including the widgets that
    /// they add to the UI.
    pub app: Duration,
    /// Turning the UI into triangles.
    pub ui: Duration,
    /// Sorting out what is visible, recording and submitting it.
    pub render: Duration,
    /// Handing the frame to the window. With vsync this waits for the monitor.
    pub present: Duration,
}

/// Counts the meshes or textures that exist and their memory.
#[derive(Debug, Default)]
pub(super) struct Memory {
    count: AtomicUsize,
    bytes: AtomicU64,
}

impl Memory {
    pub fn add(&self, bytes: u64) {
        self.count.fetch_add(1, Ordering::Relaxed);
        self.bytes.fetch_add(bytes, Ordering::Relaxed);
    }

    pub fn remove(&self, bytes: u64) {
        self.count.fetch_sub(1, Ordering::Relaxed);
        self.bytes.fetch_sub(bytes, Ordering::Relaxed);
    }

    pub fn count(&self) -> usize {
        self.count.load(Ordering::Relaxed)
    }

    pub fn bytes(&self) -> u64 {
        self.bytes.load(Ordering::Relaxed)
    }
}

pub(super) fn texture_bytes(texture: &wgpu::Texture) -> u64 {
    let texel = texture.format().block_copy_size(None).unwrap_or(4);
    let texels = u64::from(texture.width()) * u64::from(texture.height());
    let layers = u64::from(texture.depth_or_array_layers());
    texels * u64::from(texel) * u64::from(texture.sample_count()) * layers
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ui_is_counted_by_its_meshes() {
        let mesh = |texture, triangles: u32| {
            let mut mesh = egui::Mesh::with_texture(texture);
            for i in 0..triangles * 3 {
                mesh.vertices.push(egui::epaint::Vertex::default());
                mesh.indices.push(i);
            }
            egui::ClippedPrimitive {
                clip_rect: egui::Rect::EVERYTHING,
                primitive: egui::epaint::Primitive::Mesh(mesh),
            }
        };
        let font = egui::TextureId::Managed(0);
        let picture = egui::TextureId::Managed(1);
        let primitives = [mesh(font, 2), mesh(picture, 5), mesh(font, 1)];
        let expected = PassStats {
            draw_calls: 3,
            instances: 3,
            triangles: 8,
            vertices: 24,
        };
        assert_eq!(PassStats::of_ui(&primitives), expected);
        assert_eq!(ui_textures(&primitives), 2);
    }
}
