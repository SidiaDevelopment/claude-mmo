//! Which local lights reach which part of the picture. The space that the
//! camera sees is divided into cells: 20 to the right, 12 up, 24 forwards, of
//! which each is a little longer than the one before. For each cell there is a
//! list of the lights that may reach it, so a pixel only calculates those near
//! it (clustered forward shading). `lights.wgsl` reads the lists.
//!
//! Everything is calculated on the main thread: for a few hundred lights that
//! takes some hundredths of a millisecond, and needs no pass of its own.

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};

use super::batch::Frustum;
use crate::lights::{ShiningLight, MOST_LIGHT_SHADOWS, MOST_PLAIN_SHADOWS};
use crate::{Camera, PointLight};

const CELLS: [u32; 3] = [20, 12, 24];
/// Depth of the first slice.
const FIRST: f32 = 2.0;
/// Depth at which the last one begins. It has no end.
const LAST: f32 = 160.0;
/// The cells cover this many times the width and the height of the view: grass
/// and particles calculate their light at places a little out of view.
const WIDER: f32 = 1.15;
/// Lights that can be drawn in one frame. The closest ones stay.
pub(super) const MOST_LIGHTS: usize = 512;
/// Lights in one cell; the number has 8 bits.
const MOST_IN_CELL: u32 = 255;

/// See `LocalLight` in `lights.wgsl`.
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
#[repr(C)]
struct GpuLight {
    place: [f32; 4],
    color: [f32; 4],
    cone: [f32; 4],
    more: [f32; 4],
}

/// See `LocalShadow` in `lights.wgsl`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Pod, Zeroable)]
#[repr(C)]
pub(super) struct GpuShadow {
    pub origin: [f32; 4],
    pub numbers: [f32; 4],
    pub maps: [Mat4; 6],
}

/// The sharp shadows, and then the plain ones.
pub(super) const ALL_SHADOWS: usize = (MOST_LIGHT_SHADOWS + MOST_PLAIN_SHADOWS) as usize;

/// See `LocalLights` in `lights.wgsl`; the shadows and then the lights follow.
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct Header {
    right: [f32; 4],
    up: [f32; 4],
    slices: [f32; 4],
    size: [u32; 4],
}

/// Where the lights begin.
const BEFORE_LIGHTS: usize = size_of::<Header>() + ALL_SHADOWS * size_of::<GpuShadow>();

/// A light that may reach something in view.
#[derive(Debug, Clone, Copy)]
pub(super) struct SeenLight {
    pub shining: ShiningLight,
    /// Around everything that it reaches.
    middle: Vec3,
    reach: f32,
    /// From the camera to that.
    distance: f32,
}

/// The sphere around everything that a light reaches.
fn sphere(light: &PointLight) -> (Vec3, f32) {
    let Some(cone) = light.cone else {
        return (light.position, light.radius);
    };
    let (sin, cos) = cone.outer.to_radians().sin_cos();
    let (ahead, reach) = if cone.outer > 45.0 {
        (cos * light.radius, sin * light.radius)
    } else {
        let half = 0.5 * light.radius / cos;
        (half, half)
    };
    (light.position + cone.direction * ahead, reach)
}

/// Those in view, from near to far.
pub(super) fn lights_in_view(
    lights: impl Iterator<Item = ShiningLight>,
    camera: &Camera,
    frustum: &Frustum,
) -> Vec<SeenLight> {
    let mut seen: Vec<_> = lights
        .filter_map(|shining| {
            let (middle, reach) = sphere(&shining.light);
            frustum.touches(middle, reach).then(|| SeenLight {
                shining,
                middle,
                reach,
                distance: middle.distance(camera.position) - reach,
            })
        })
        .collect();
    seen.sort_by(|a, b| a.distance.total_cmp(&b.distance));
    seen.truncate(MOST_LIGHTS);
    seen
}

/// The view of a camera, as the cells need it.
struct View {
    position: Vec3,
    forward: Vec3,
    right: Vec3,
    up: Vec3,
    /// Half of the width and the height at a distance of one metre, with the
    /// border.
    half: [f32; 2],
}

impl View {
    /// The same directions as in `Globals`.
    fn new(camera: &Camera, aspect: f32) -> Self {
        let forward = (camera.target - camera.position).normalize_or(Vec3::NEG_Z);
        let right = forward.cross(camera.up).normalize_or(Vec3::X);
        let tan = (camera.fov_y * 0.5).tan() * WIDER;
        Self {
            position: camera.position,
            forward,
            right,
            up: right.cross(forward),
            half: [tan * aspect, tan],
        }
    }
}

fn slices_per_doubling() -> f32 {
    (CELLS[2] - 2) as f32 / (LAST / FIRST).log2()
}

/// Where a slice begins.
fn slice_begin(slice: u32) -> f32 {
    match slice {
        0 => 0.0,
        _ => FIRST * ((slice - 1) as f32 / slices_per_doubling()).exp2(),
    }
}

/// Cells of one slice that a light may reach, up to and without the last.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Block {
    light: u32,
    slice: u32,
    x: (u32, u32),
    y: (u32, u32),
}

/// Kept between frames to reuse its memory.
#[derive(Default)]
struct Cells {
    blocks: Vec<Block>,
    /// For each cell the entry of the shader, then the lists.
    data: Vec<u32>,
    counts: Vec<u32>,
}

impl Cells {
    fn fill(&mut self, view: &View, lights: &[SeenLight]) {
        self.blocks.clear();
        for (light, seen) in (0..).zip(lights) {
            self.add_blocks(view, light, seen);
        }
        let [wide, high, deep] = CELLS;
        let total = (wide * high * deep) as usize;
        let row = |block: &Block, y: u32| {
            let first = wide * (y + high * block.slice);
            (first + block.x.0) as usize..(first + block.x.1) as usize
        };
        self.counts.clear();
        self.counts.resize(total, 0);
        for block in &self.blocks {
            for y in block.y.0..block.y.1 {
                for count in &mut self.counts[row(block, y)] {
                    *count = (*count + 1).min(MOST_IN_CELL);
                }
            }
        }
        self.data.clear();
        let mut next = total as u32;
        for count in &mut self.counts {
            self.data.push(next | *count << 24);
            // From here on: where the next light of this cell goes.
            next += std::mem::replace(count, next);
        }
        self.data.resize(next as usize, 0);
        for block in &self.blocks {
            for y in block.y.0..block.y.1 {
                for cell in row(block, y) {
                    let entry = self.data[cell];
                    let place = self.counts[cell];
                    if place < (entry & 0xff_ffff) + (entry >> 24) {
                        self.data[place as usize] = block.light;
                        self.counts[cell] = place + 1;
                    }
                }
            }
        }
    }

    fn add_blocks(&mut self, view: &View, light: u32, seen: &SeenLight) {
        let place = seen.middle - view.position;
        let depth = place.dot(view.forward);
        let across = [place.dot(view.right), place.dot(view.up)];
        let (near, far) = ((depth - seen.reach).max(0.01), depth + seen.reach);
        if far <= 0.0 {
            return;
        }
        let slice_at = |depth: f32| {
            let slice = 1.0 + (depth / FIRST).log2() * slices_per_doubling();
            slice.clamp(0.0, (CELLS[2] - 1) as f32) as u32
        };
        // One more on both sides, because the shader may round differently.
        let (first, last) = (slice_at(near * 0.999), slice_at(far.max(near) * 1.001));
        for slice in first..=last {
            let begin = slice_begin(slice).max(near);
            let end = if slice + 1 == CELLS[2] {
                far
            } else {
                slice_begin(slice + 1).min(far)
            };
            let end = end.max(begin);
            // Where in the slice the sphere is widest, and how wide.
            let off = depth.clamp(begin, end) - depth;
            let wide = (seen.reach * seen.reach - off * off).max(0.0).sqrt() * 1.001;
            let cells = |axis: usize| {
                let (low, high) = (across[axis] - wide, across[axis] + wide);
                // Seen under the largest angle where it is closest, on the side
                // away from the middle.
                let low = low / if low < 0.0 { begin } else { end };
                let high = high / if high > 0.0 { begin } else { end };
                let size = CELLS[axis] as f32;
                let cell = |at: f32| (at / view.half[axis] * 0.5 + 0.5) * size;
                // What is beside the view reads the cells at the edge.
                let first = (cell(low) - 1e-3).clamp(0.0, size - 1.0) as u32;
                let last = (cell(high) + 1e-3).clamp(0.0, size - 1.0) as u32;
                (first, last + 1)
            };
            self.blocks.push(Block {
                light,
                slice,
                x: cells(0),
                y: cells(1),
            });
        }
    }
}

/// The lights and their lists on the graphics device.
pub(super) struct LightBuffers {
    pub lights: wgpu::Buffer,
    pub cells: wgpu::Buffer,
    staging: Vec<GpuLight>,
    lists: Cells,
}

impl LightBuffers {
    pub fn new(device: &wgpu::Device) -> Self {
        let size = BEFORE_LIGHTS + MOST_LIGHTS * size_of::<GpuLight>();
        Self {
            lights: buffer(device, "local lights", size as u64),
            cells: buffer(device, "local light cells", 1 << 16),
            staging: Vec::new(),
            lists: Cells::default(),
        }
    }

    pub fn bytes(&self) -> u64 {
        self.lights.size() + self.cells.size()
    }

    /// Entries in all lists.
    pub fn entries(&self) -> usize {
        let cells = CELLS.iter().product::<u32>() as usize;
        self.lists.data.len().saturating_sub(cells)
    }

    /// Uploads the lights of a frame, if there are any. `slots`: which sharp
    /// and which plain shadow a light has. Returns whether there is a new buffer.
    #[allow(clippy::too_many_arguments)]
    pub fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        camera: &Camera,
        aspect: f32,
        lights: &[SeenLight],
        shadows: &[GpuShadow],
        slots: [&dyn Fn(u64) -> Option<usize>; 2],
        daylight: f32,
    ) -> bool {
        if lights.is_empty() {
            self.lists.data.clear();
            return false;
        }
        self.staging.clear();
        self.staging.extend(lights.iter().map(|seen| {
            let ShiningLight { id, light, now } = seen.shining;
            let slots = slots.map(|slot| id.and_then(slot).map_or(-1.0, |slot| slot as f32));
            gpu_light(&light, now, slots)
        }));
        let view = View::new(camera, aspect);
        self.lists.fill(&view, lights);
        let header = Header {
            right: (view.right / view.half[0]).extend(0.0).to_array(),
            up: (view.up / view.half[1]).extend(0.0).to_array(),
            slices: [FIRST, slices_per_doubling(), beside(daylight), 0.0],
            size: [CELLS[0], CELLS[1], CELLS[2], 0],
        };
        queue.write_buffer(&self.lights, 0, bytemuck::bytes_of(&header));
        let shadows: &[u8] = bytemuck::cast_slice(shadows);
        queue.write_buffer(&self.lights, size_of::<Header>() as u64, shadows);
        let lights: &[u8] = bytemuck::cast_slice(&self.staging);
        queue.write_buffer(&self.lights, BEFORE_LIGHTS as u64, lights);
        let lists: &[u8] = bytemuck::cast_slice(&self.lists.data);
        let grown = lists.len() as u64 > self.cells.size();
        if grown {
            let size = (lists.len() as u64).next_power_of_two();
            self.cells = buffer(device, "local light cells", size);
        }
        queue.write_buffer(&self.cells, 0, lists);
        grown
    }
}

/// How much daylight weakens a lamp. At 1, little is left of a lantern at noon.
pub(super) fn beside(daylight: f32) -> f32 {
    6.0 * daylight
}

fn gpu_light(light: &PointLight, now: f32, [sharp, plain]: [f32; 2]) -> GpuLight {
    let [r, g, b, _] = light.color.scaled(light.intensity * now).to_array();
    let (cone, fade) = light.cone.map_or(([0.0, 0.0, 0.0, -2.0], 0.0), |cone| {
        let edge = cone.outer.to_radians().cos();
        let begin = cone.inner.to_radians().cos();
        (
            cone.direction.extend(edge).to_array(),
            1.0 / (begin - edge).max(1e-4),
        )
    });
    let capped = light.capped && light.shadows && light.cone.is_none();
    GpuLight {
        place: light.position.extend(1.0 / light.radius).to_array(),
        color: [r, g, b, light.size * light.size],
        cone,
        more: [fade, sharp, plain, f32::from(u8::from(capped))],
    }
}

fn buffer(device: &wgpu::Device, label: &str, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Cone;

    const ASPECT: f32 = 16.0 / 9.0;

    fn camera() -> Camera {
        Camera::look_at(Vec3::new(3.0, 6.0, 12.0), Vec3::new(1.0, 1.0, 0.0))
    }

    struct Random(u32);

    impl Random {
        fn part(&mut self) -> f32 {
            self.0 = self.0.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
            ((self.0 >> 16) & 0x7fff) as f32 / 32767.0
        }

        fn place(&mut self, size: f32) -> Vec3 {
            let mut part = || (self.part() - 0.5) * size;
            Vec3::new(part(), part() * 0.2, part())
        }
    }

    fn shining(light: PointLight) -> ShiningLight {
        ShiningLight {
            id: None,
            light,
            now: 1.0,
        }
    }

    /// What `lights_near` in the shader finds.
    fn near<'a>(cells: &'a Cells, view: &View, world: Vec3) -> &'a [u32] {
        let place = world - view.position;
        let depth = place.dot(view.forward);
        let at = |axis: Vec3, half: f32| place.dot(axis) / half / depth.max(0.01);
        let part = [
            (at(view.right, view.half[0]) * 0.5 + 0.5) * CELLS[0] as f32,
            (at(view.up, view.half[1]) * 0.5 + 0.5) * CELLS[1] as f32,
            1.0 + (depth.max(0.001) / FIRST).log2() * slices_per_doubling(),
        ];
        let cell = |i: usize| part[i].clamp(0.0, (CELLS[i] - 1) as f32) as u32;
        let index = cell(0) + CELLS[0] * (cell(1) + CELLS[1] * cell(2));
        let entry = cells.data[index as usize];
        let first = (entry & 0xff_ffff) as usize;
        &cells.data[first..first + (entry >> 24) as usize]
    }

    #[test]
    fn every_place_in_view_finds_its_lights() {
        let mut random = Random(3);
        let lights: Vec<_> = (0..200)
            .map(|i| {
                let cone = (i % 3 == 0).then(|| Cone {
                    direction: random.place(2.0).normalize_or(Vec3::X),
                    inner: 5.0,
                    outer: 10.0 + 80.0 * random.part(),
                });
                shining(PointLight {
                    position: random.place(120.0),
                    radius: 1.0 + 12.0 * random.part(),
                    cone,
                    ..PointLight::default()
                })
            })
            .collect();
        let camera = camera();
        let frustum = Frustum::new(camera.view_projection(ASPECT));
        let seen = lights_in_view(lights.iter().copied(), &camera, &frustum);
        assert!(seen.len() > 20 && seen.len() < 200);
        assert!(seen.windows(2).all(|w| w[0].distance <= w[1].distance));
        let view = View::new(&camera, ASPECT);
        let mut cells = Cells::default();
        cells.fill(&view, &seen);
        let (mut reached, mut listed) = (0, 0);
        for _ in 0..200_000 {
            let place = random.place(120.0);
            if !frustum.touches(place, 0.0) {
                continue;
            }
            let near = near(&cells, &view, place);
            listed += near.len();
            for (i, light) in (0..).zip(&seen) {
                let PointLight {
                    position,
                    radius,
                    cone,
                    ..
                } = light.shining.light;
                let way = place - position;
                let lit = way.length() < radius
                    && cone.is_none_or(|c| {
                        way.normalize_or_zero().dot(c.direction) > c.outer.to_radians().cos()
                    });
                if lit {
                    reached += 1;
                    assert!(near.contains(&i), "{light:?} at {place}");
                }
            }
        }
        assert!(reached > 1000);
        assert!(listed < reached * 6, "{listed} listed, {reached} needed");
    }

    #[test]
    fn a_full_cell_keeps_the_closest() {
        let lights = (0..600).map(|i| {
            shining(PointLight {
                position: Vec3::X * i as f32 * 0.01,
                radius: 500.0 - i as f32 * 0.1,
                ..PointLight::default()
            })
        });
        let camera = camera();
        let frustum = Frustum::new(camera.view_projection(ASPECT));
        let seen = lights_in_view(lights, &camera, &frustum);
        assert_eq!(seen.len(), MOST_LIGHTS);
        let mut cells = Cells::default();
        let view = View::new(&camera, ASPECT);
        cells.fill(&view, &seen);
        let expected: Vec<u32> = (0..MOST_IN_CELL).collect();
        assert_eq!(near(&cells, &view, Vec3::ZERO), expected);
    }

    #[test]
    fn the_sphere_holds_the_whole_cone() {
        for outer in [10.0f32, 44.0, 46.0, 90.0] {
            let light = PointLight {
                radius: 5.0,
                cone: Some(Cone {
                    direction: Vec3::X,
                    inner: 0.0,
                    outer,
                }),
                ..PointLight::default()
            };
            let (middle, reach) = sphere(&light);
            for angle in [0.0, outer * 0.5, outer] {
                let (sin, cos) = angle.to_radians().sin_cos();
                let edge = Vec3::new(cos, sin, 0.0) * 5.0;
                assert!(middle.distance(edge) <= reach + 1e-3);
            }
            assert!(middle.length() <= reach + 1e-3 && reach <= 5.0 + 1e-3);
        }
    }
}
