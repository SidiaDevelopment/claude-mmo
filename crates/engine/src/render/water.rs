//! Draws the [`Water`]: a net around the camera whose vertices move with the
//! waves, after everything solid. The shader (`water.wgsl`) reads a copy of the
//! scene, because it cannot read what it draws into; the net is drawn as something
//! solid, with what is seen through it already mixed in.
//!
//! The waves and what gets wet at the shore are in `water_model.wgsl`. Its
//! bindings are part of the group of the sky, which every shader of the scene has:
//! there is no fifth group, and meshes need them too.

use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec2, Vec3, Vec4};
use wgpu::util::DeviceExt;

use super::ahead::Ahead;
use super::gpu_timer::{GpuTimer, Pass};
use super::sky::SkyPass;
use super::stats::texture_bytes;
use super::targets::{reading_scene, Targets, DEPTH_FORMAT, SCENE_FORMAT};
use super::water_light::{self, WaterLight};
use super::water_seen::{Tracker, View, WaterBox, WaterSeen, MOST_BOXES};
use super::Scene;
use super::{foam_pattern, water_pattern};
use crate::water::{
    Contacts, InlandVertex, InlandWater, ObstacleRecord, Shore, Water, WaterQuality, Waves,
    CELL as CELL_OF_MAP, CELLS, GROUPS, HULLS, MOST, WAVES,
};
use crate::{Camera, Color};

const DISTANCE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;
const SHORE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Cells along one side of a block. Far away the triangles are flat slivers whose
/// edges cost more than the waves: more of them is only for the best quality.
fn cells(quality: WaterQuality) -> i32 {
    match quality {
        WaterQuality::High => 32,
        _ => 16,
    }
}

/// Rings around the camera, each with cells twice as large as the one inside.
/// The last one ends after 4 or 8 kilometres.
const RINGS: i32 = 10;
/// Metres along a cell of the first one.
const CELL: f32 = 0.25;
/// The net reaches this far, whatever the camera does.
const HORIZON: f32 = 12_000.0;
/// Farther away than this in metres nobody sees a stream.
const INLAND_REACH: f32 = 160.0;

/// `WaterModel` in `water_model.wgsl`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Pod, Zeroable)]
#[repr(C)]
pub(super) struct WaterModel {
    place: [f32; 4],
    shore: [f32; 4],
    clock: [f32; 4],
    waves: [[f32; 4]; WAVES],
    groups: [[f32; 4]; GROUPS],
    hulls: [[f32; 8]; HULLS],
    light_areas: [[f32; 4]; 2],
    light_middles: [f32; 4],
    glints: [f32; 4],
}

impl WaterModel {
    fn new(waves: &Waves, time: f64, hulls: [[f32; 8]; HULLS]) -> Self {
        let sea = waves.at(time);
        let ((part, crest), angles) = (sea.clock(), sea.angles());
        let mut numbers = waves.numbers().into_iter().zip(angles);
        let shore = waves.shore();
        Self {
            place: [waves.level(), 1.0, waves.run_up(), waves.surf_height()],
            shore: shore.map_or([0.0; 4], |s| s.place()),
            clock: [
                part,
                crest as f32,
                f32::from(u8::from(shore.is_some())),
                0.0,
            ],
            waves: std::array::from_fn(|_| {
                let ([x, y, amplitude], angle) = numbers.next().unwrap_or_default();
                [x, y, amplitude, angle]
            }),
            groups: std::array::from_fn(|i| {
                let number = waves.group_numbers()[i];
                [number.x, number.y, sea.groups()[i], 0.0]
            }),
            hulls,
            ..Self::default()
        }
    }

    /// With the light that is gathered for this camera.
    fn with_light(self, camera: &Camera, to_light: Vec3) -> Self {
        let (light_areas, light_middles) = water_light::areas(camera);
        let aside = water_light::thrown(to_light);
        Self {
            light_areas,
            light_middles,
            glints: [aside.x, aside.y, 1.0, 0.0],
            ..self
        }
    }
}

/// `WaterSettings` in `water_ripples.wgsl`.
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct Settings {
    absorption: [f32; 4],
    deep: [f32; 4],
    crests: [f32; 4],
    drift: [[f32; 4]; 2],
    gusts: [f32; 4],
    nets: [f32; 4],
    lean: [f32; 4],
    crossing: [[f32; 4]; water_light::CROSSING],
}

impl Settings {
    fn new(water: &Water, waves: &Waves, wind: Vec2, time: f64, to_light: Vec3) -> Self {
        let number = |value: f32, most: f32| {
            if value.is_finite() {
                value.clamp(0.0, most)
            } else {
                0.0
            }
        };
        let look = &water.look;
        let state = number(water.sea_state, 1.0);
        let along = water.direction.unwrap_or(wind).normalize_or(Vec2::X);
        // Metres in a second, divided by the size of the picture.
        let moved = |turn: f32, speed: f32, size: f64| {
            let way = Vec2::from_angle(turn).rotate(along) * speed;
            [way.x, way.y].map(|v| (-f64::from(v) * time / size).rem_euclid(1.0) as f32)
        };
        let [a, b, c] = [
            moved(0.0, 0.55, 7.3),
            moved(1.2, 0.40, 2.9),
            moved(-0.8, 0.30, 1.13),
        ];
        // The nets of light hardly drift: the waves move them. They have numbers of their
        // own: a part of one that begins again at 1 would jump by a part of a picture.
        let [first, second] = [moved(1.2, 0.20, 2.9), moved(-0.8, 0.05, 2.6)];
        // The wind goes faster than what it does to the water.
        let [wide, narrow] = [moved(0.1, 2.3, 430.0), moved(-0.3, 1.3, 83.0)];
        let squeeze = waves.squeeze().max(1e-4);
        // A calm sea has none: single threads of foam would look like litter.
        let white = ((state - 0.35) / 0.3).clamp(0.0, 1.0);
        let ripples = number(look.ripples, 5.0) * (0.055 + 0.075 * state);
        let color = |c: crate::Color, last: f32| {
            [
                number(c.r, 50.0),
                number(c.g, 50.0),
                number(c.b, 50.0),
                last,
            ]
        };
        Self {
            absorption: color(look.absorption, ripples),
            deep: color(look.deep, number(look.foam, 3.0)),
            // The last one is the clock of `water_inland.wgsl`.
            crests: [
                1.5 * squeeze,
                1.0 / (1.6 * squeeze),
                white * white,
                time.rem_euclid(60.0) as f32,
            ],
            drift: [[a[0], a[1], b[0], b[1]], [c[0], c[1], along.x, along.y]],
            gusts: [wide[0], wide[1], narrow[0], narrow[1]],
            nets: [first[0], first[1], second[0], second[1]],
            lean: water_light::lean(to_light)
                .extend(0.0)
                .extend(0.0)
                .to_array(),
            crossing: water_light::crossing(along, time),
        }
    }
}

/// `Obstacles` in `water.wgsl`.
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct Obstacles {
    /// Corner of the map of cells, size of a cell, 1 if there are any.
    place: [f32; 4],
    all: [ObstacleRecord; MOST],
}

impl Obstacles {
    fn new(contacts: &Contacts) -> Self {
        let mut obstacles = Self::zeroed();
        let some = f32::from(u8::from(!contacts.records.is_empty()));
        obstacles.place = [contacts.corner.x, contacts.corner.y, CELL_OF_MAP, some];
        for (to, from) in obstacles.all.iter_mut().zip(&contacts.records) {
            *to = *from;
        }
        obstacles
    }
}

/// Of a block with this many cells along its sides.
fn index_count(side: u32) -> u32 {
    side * side * 6
}

/// A part of the net, `WaterInput` in the shader.
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
#[repr(C)]
struct Block {
    ring: [f32; 4],
    block: [f32; 4],
}

/// The blocks that are in view and may have water in them.
fn blocks(camera: &Camera, aspect: f32, waves: &Waves, side: i32, out: &mut Vec<Block>) {
    out.clear();
    let far = Camera {
        far: HORIZON,
        ..*camera
    };
    let seen = far.view_projection(aspect);
    let eye = Vec2::new(camera.position.x, camera.position.z);
    if !eye.is_finite() {
        return;
    }
    let reach = waves.reach();
    let middle = |size: f32| (eye / (2.0 * size)).floor() * 2.0 * size;
    for ring in 0..RINGS {
        let size = CELL * (1 << ring) as f32;
        let center = middle(size);
        let hole = ring > 0;
        let shift = if hole {
            (middle(size * 0.5) - center) / size
        } else {
            Vec2::ZERO
        };
        for i in 0..16 {
            let (x, z) = (i % 4 - 2, i / 4 - 2);
            if hole && (-1..=0).contains(&x) && (-1..=0).contains(&z) {
                continue;
            }
            let first = Vec2::new((x * side) as f32, (z * side) as f32);
            let block = Block {
                ring: [center.x, center.y, size, f32::from(u8::from(hole))],
                block: [first.x, first.y, shift.x, shift.y],
            };
            let (low, high) = block.area(side, reach);
            if shows_water(&seen, waves, low, high) {
                out.push(block);
            }
        }
    }
}

impl Block {
    /// Where its water can be, if waves carry it this far.
    fn area(&self, side: i32, reach: f32) -> (Vec2, Vec2) {
        let (center, size) = (Vec2::new(self.ring[0], self.ring[1]), self.ring[2]);
        let first = Vec2::new(self.block[0], self.block[1]);
        (
            center + (first - 1.0) * size - reach,
            center + (first + side as f32 + 1.0) * size + reach,
        )
    }
}

/// Boxes around everything of the sea in these blocks that can be on the screen. Stops
/// when there are too many.
fn sea_boxes(
    camera: &Camera,
    aspect: f32,
    waves: &Waves,
    side: i32,
    blocks: &[Block],
    out: &mut Vec<WaterBox>,
) {
    let far = Camera {
        far: HORIZON,
        ..*camera
    };
    let seen = far.view_projection(aspect);
    for block in blocks {
        let (low, high) = block.area(side, waves.reach());
        collect_sea(&seen, waves, camera.position, (low, high), out);
    }
}

/// Divides a rectangle until its parts are small, as seen from the camera: the land in a
/// box counts as water.
fn collect_sea(
    seen: &Mat4,
    waves: &Waves,
    eye: Vec3,
    (low, high): (Vec2, Vec2),
    out: &mut Vec<WaterBox>,
) {
    let (level, reach) = (waves.level(), waves.reach());
    let has_sea = |shore: &Arc<Shore>| shore.has_sea(low, high, waves.run_up() + 0.1);
    if out.len() > MOST_BOXES
        || !in_view(seen, low, high, level, reach)
        || !waves.shore().is_none_or(has_sea)
    {
        return;
    }
    let from = Vec2::new(eye.x, eye.z);
    let away = from.distance(from.clamp(low, high));
    if high.x - low.x < (away * 0.5).max(30.0) {
        let corner = |at: Vec2, y: f32| Vec3::new(at.x, level + y, at.y);
        out.push(WaterBox::around(
            corner(low, -reach),
            corner(high, reach),
            eye,
        ));
        return;
    }
    let middle = (low + high) * 0.5;
    for part in [
        (low, middle),
        (middle, high),
        (Vec2::new(low.x, middle.y), Vec2::new(middle.x, high.y)),
        (Vec2::new(middle.x, low.y), Vec2::new(high.x, middle.y)),
    ] {
        collect_sea(seen, waves, eye, part, out);
    }
}

/// The same for streams and ponds, also for those that are too far away to be a reason
/// to draw any: they are drawn together.
fn inland_boxes(camera: &Camera, aspect: f32, inland: &InlandWater, out: &mut Vec<WaterBox>) {
    let seen = camera.view_projection(aspect);
    for (low, high) in inland.pieces() {
        if piece_in_view(&seen, *low, *high) {
            out.push(WaterBox::around(*low, *high, camera.position));
        }
    }
}

/// Whether there is water in a rectangle that can be on the screen. The far blocks
/// are kilometres long and reach from the land in front of the camera to the sea
/// behind it, so they are asked in pieces.
fn shows_water(seen: &Mat4, waves: &Waves, low: Vec2, high: Vec2) -> bool {
    if !in_view(seen, low, high, waves.level(), waves.reach()) {
        return false;
    }
    let Some(shore) = waves.shore() else {
        return true;
    };
    if !shore.has_sea(low, high, waves.run_up() + 0.1) {
        return false;
    }
    let middle = (low + high) * 0.5;
    high.x - low.x < 30.0
        || [
            (low, middle),
            (middle, high),
            (Vec2::new(low.x, middle.y), Vec2::new(middle.x, high.y)),
            (Vec2::new(middle.x, low.y), Vec2::new(high.x, middle.y)),
        ]
        .into_iter()
        .any(|(low, high)| shows_water(seen, waves, low, high))
}

/// Whether something that the waves shed light on can be on the screen: the ground below
/// them, or what stands a little above. That can be so where the water itself is not in
/// view, below a pier for example.
fn shows_lit(camera: &Camera, aspect: f32, waves: &Waves) -> bool {
    let seen = camera.view_projection(aspect);
    let eye = Vec2::new(camera.position.x, camera.position.z);
    // In pieces, as light goes only a few metres from the water to what it falls on.
    const PIECE: f32 = 12.0;
    let reach = water_light::REACH;
    let count = (reach / PIECE).ceil() as i32;
    (-count..count).any(|x| {
        (-count..count).any(|z| {
            let low = eye + Vec2::new(x as f32, z as f32) * PIECE;
            let high = low + PIECE;
            eye.distance(eye.clamp(low, high)) < reach
                && in_view(
                    &seen,
                    low - water_light::ASIDE,
                    high + water_light::ASIDE,
                    waves.level(),
                    waves.reach().max(water_light::HIGHEST),
                )
                && waves
                    .shore()
                    .is_none_or(|shore| shore.has_sea(low, high, waves.run_up() + 0.1))
        })
    })
}

/// Whether something of a box can be on the screen: not if all of its corners are
/// beyond the same edge. Blocks are so flat that a ball around them would be
/// in view nearly always.
fn in_view(seen: &Mat4, low: Vec2, high: Vec2, level: f32, reach: f32) -> bool {
    let corners: [Vec4; 8] = std::array::from_fn(|i| {
        let x = if i & 1 == 0 { low.x } else { high.x };
        let z = if i & 2 == 0 { low.y } else { high.y };
        let y = if i & 4 == 0 { -reach } else { reach };
        *seen * Vec4::new(x, level + y, z, 1.0)
    });
    let edges = [
        |c: &Vec4| c.x < -c.w,
        |c: &Vec4| c.x > c.w,
        |c: &Vec4| c.y < -c.w,
        |c: &Vec4| c.y > c.w,
        |c: &Vec4| c.z < 0.0,
    ];
    !edges.iter().any(|beyond| corners.iter().all(beyond))
}

/// Whether a stream or pond can be on the screen.
fn shows_inland(camera: &Camera, aspect: f32, inland: &InlandWater) -> bool {
    let seen = camera.view_projection(aspect);
    let mut pieces = inland.pieces().iter();
    pieces.any(|(low, high)| {
        let near = camera.position.clamp(*low, *high);
        near.distance(camera.position) < INLAND_REACH && piece_in_view(&seen, *low, *high)
    })
}

/// Of a stream or pond.
fn piece_in_view(seen: &Mat4, low: Vec3, high: Vec3) -> bool {
    let (middle, half) = ((low.y + high.y) * 0.5, (high.y - low.y) * 0.5);
    in_view(
        seen,
        Vec2::new(low.x, low.z),
        Vec2::new(high.x, high.z),
        middle,
        half + 0.01,
    )
}

/// Streams and ponds on the graphics device.
struct Inland {
    from: Arc<InlandWater>,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
}

/// Copies of the scene, as large as that.
struct Copies {
    /// Number of the targets that they are made from.
    targets: u64,
    color: wgpu::TextureView,
    distance: wgpu::TextureView,
    sky: wgpu::TextureView,
    /// To make them.
    input: wgpu::BindGroup,
    /// To read them.
    group: wgpu::BindGroup,
    bytes: u64,
}

/// Everything that exists only once there was water.
struct Parts {
    copy_layout: wgpu::BindGroupLayout,
    copy: wgpu::RenderPipeline,
    copy_sky: wgpu::RenderPipeline,
    copy_settings: wgpu::Buffer,
    layout: wgpu::BindGroupLayout,
    settings: wgpu::Buffer,
    obstacles: wgpu::Buffer,
    cells: wgpu::Texture,
    /// What is in it.
    known_cells: Vec<[u8; 4]>,
    pattern: wgpu::Texture,
    foam: wgpu::Texture,
    pattern_sampler: wgpu::Sampler,
    shader: wgpu::ShaderModule,
    pipeline_layout: wgpu::PipelineLayout,
    pipelines: Vec<(WaterQuality, wgpu::RenderPipeline)>,
    inland_pipelines: Vec<(WaterQuality, wgpu::RenderPipeline)>,
    inland: Option<Inland>,
    indices: wgpu::Buffer,
    instances: wgpu::Buffer,
    /// Writes only depth: water behind it is not seen.
    lid: wgpu::RenderPipeline,
    lids: wgpu::Buffer,
    copies: Option<Copies>,
    /// Once there was water of the best quality.
    light: Option<WaterLight>,
    /// Whether any of it can be seen.
    seen: WaterSeen,
    /// Of the scene.
    samples: u32,
}

#[derive(Default)]
pub(super) struct WaterPass {
    parts: Option<Parts>,
    ahead: Ahead<Parts>,
    /// What `water_model.wgsl` reads, and the map that was uploaded for it.
    shore: Option<(Arc<Shore>, u64)>,
    model: WaterModel,
    blocks: Vec<Block>,
    quality: WaterQuality,
    /// Corners of lids that were uploaded.
    lids: u32,
    /// Whether a stream or pond is in view.
    inland: bool,
    /// Whether light below the waves has to be gathered.
    gathers: bool,
    /// Draw it also if it seems to be hidden: for pictures, which must not depend on the
    /// frames before them.
    pub always: bool,
    /// What the graphics device has said about it.
    known: Tracker,
    /// Around the water in view. Kept between frames to reuse its memory.
    boxes: Vec<WaterBox>,
    /// Whether it is drawn in this frame.
    drawn: bool,
}

/// Bind group layouts of group 0, 2 and 3.
pub(super) type Layouts<'a> = [&'a wgpu::BindGroupLayout; 2];

impl WaterPass {
    /// What was made was for another number of samples.
    pub fn forget_samples(&mut self) {
        self.parts = None;
        self.ahead = Ahead::default();
        self.known.forget();
    }

    /// Makes on a thread what is needed when water is first in view. `layouts`: of group 0,
    /// 2 and 3. `samples`: of the scene.
    pub fn make_ahead(
        &mut self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        layouts: [&wgpu::BindGroupLayout; 3],
        quality: WaterQuality,
        samples: u32,
    ) {
        if self.parts.is_some() || quality == WaterQuality::Off {
            return;
        }
        let (device, queue, layouts) = (device.clone(), queue.clone(), layouts.map(Clone::clone));
        self.ahead.begin(move || {
            let mut parts = Parts::new(&device, &queue, layouts.each_ref(), samples);
            parts.ensure_pipeline(&device, quality);
            parts.ensure_inland_pipeline(&device, quality);
            parts
        });
    }

    /// Call before anything of the frame is drawn: what gets wet needs it too.
    /// Returns whether water is drawn, which is when the depth of the scene has to be
    /// kept: it is in view, and not known to be hidden.
    /// `light`: what shines, its colour and the direction it travels in.
    pub fn prepare(
        &mut self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        scene: &Scene,
        light: (Color, Vec3),
        targets: &Targets,
        [globals, arriving]: Layouts,
        sky: &mut SkyPass,
    ) -> bool {
        self.blocks.clear();
        self.inland = false;
        self.gathers = false;
        self.drawn = false;
        if let Some(parts) = &mut self.parts {
            parts.seen.hear(&mut self.known);
        }
        let water = scene.water.as_ref();
        let Some(water) = water.filter(|w| w.quality != WaterQuality::Off) else {
            self.upload_model(queue, sky, WaterModel::default());
            self.known.forget();
            return false;
        };
        let wind = scene.grass.wind.direction;
        let time = water.time.unwrap_or(scene.grass.clock);
        let time = if time.is_finite() { time } else { 0.0 };
        let waves = water.waves(wind);
        if let Some(shore) = waves.shore() {
            let known = self.shore.as_ref();
            if known.is_none_or(|(known, _)| !Arc::ptr_eq(known, shore)) {
                let texture = upload_shore(device, queue, shore);
                sky.set_shore(device, texture.create_view(&Default::default()));
                self.shore = Some((shore.clone(), texture_bytes(&texture)));
            }
        }
        let side = cells(water.quality);
        blocks(
            &scene.camera,
            targets.aspect(),
            &waves,
            side,
            &mut self.blocks,
        );
        let inland = water
            .inland
            .as_ref()
            .filter(|inland| shows_inland(&scene.camera, targets.aspect(), inland));
        self.inland = inland.is_some();
        self.gathers = water.quality == WaterQuality::High
            && water_light::is_bright(light.0)
            && shows_lit(&scene.camera, targets.aspect(), &waves);
        let mut model = WaterModel::new(&waves, time, scene.contacts.hulls);
        if self.gathers {
            model = model.with_light(&scene.camera, -light.1);
        }
        self.upload_model(queue, sky, model);
        if self.is_unseen() {
            self.known.forget();
            if !self.gathers {
                return false;
            }
        }
        self.quality = water.quality;
        let parts = self.parts.get_or_insert_with(|| {
            let make = || {
                let layouts = [globals, arriving, sky.layout()];
                Parts::new(device, queue, layouts, targets.samples())
            };
            self.ahead.take_or(make)
        });
        parts.ensure_pipeline(device, water.quality);
        if let Some(inland) = inland {
            parts.ensure_inland(device, water.quality, inland);
        }
        if self.gathers && parts.light.is_none() {
            let light = parts.new_light(device, sky.layout());
            sky.set_water_light(device, light.texture().create_view(&Default::default()));
            parts.light = Some(light);
        }
        parts.ensure_size(device, targets);
        let settings = Settings::new(water, &waves, wind, time, -light.1);
        queue.write_buffer(&parts.settings, 0, bytemuck::bytes_of(&settings));
        let contacts = &scene.contacts;
        let obstacles = Obstacles::new(contacts);
        queue.write_buffer(&parts.obstacles, 0, bytemuck::bytes_of(&obstacles));
        if !contacts.cells.is_empty() && parts.known_cells != contacts.cells {
            queue.write_texture(
                parts.cells.as_image_copy(),
                bytemuck::cast_slice(&contacts.cells),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(CELLS as u32 * 4),
                    rows_per_image: None,
                },
                parts.cells.size(),
            );
            parts.known_cells.clone_from(&contacts.cells);
        }
        let camera = [scene.camera.near, scene.camera.far, 0.0, 0.0];
        queue.write_buffer(&parts.copy_settings, 0, bytemuck::bytes_of(&camera));
        queue.write_buffer(&parts.instances, 0, bytemuck::cast_slice(&self.blocks));
        self.lids = scene.lids.len() as u32;
        let lids: &[u8] = bytemuck::cast_slice(&scene.lids);
        if lids.len() as u64 > parts.lids.size() {
            parts.lids = lid_buffer(device, lids.len() as u64 * 2);
        }
        if !lids.is_empty() {
            queue.write_buffer(&parts.lids, 0, lids);
        }
        if self.is_unseen() {
            return false;
        }
        self.look(queue, scene, targets, water, &waves);
        let hidden = self.known.is_hidden() && !self.always;
        self.drawn = !hidden;
        self.drawn
    }

    /// Prepares the question whether anything in view can be seen, for the frames after
    /// this one.
    fn look(
        &mut self,
        queue: &wgpu::Queue,
        scene: &Scene,
        targets: &Targets,
        water: &Water,
        waves: &Waves,
    ) {
        let Some(parts) = &mut self.parts else {
            return;
        };
        let (camera, aspect) = (&scene.camera, targets.aspect());
        let number = |at: Option<usize>| at.map_or(0, |at| at as u64);
        self.known.follow(View {
            eye: camera.position,
            forward: (camera.target - camera.position).normalize_or(Vec3::NEG_Z),
            fov: camera.fov_y,
            what: [
                targets.id(),
                number(waves.shore().map(|s| Arc::as_ptr(s) as usize)),
                number(water.inland.as_ref().map(|i| Arc::as_ptr(i) as usize)),
                // The one can come into view while the other is known to be hidden.
                u64::from(self.inland) * 2 + u64::from(!self.blocks.is_empty()),
            ],
            level: waves.level(),
        });
        if !self.known.is_due() {
            return;
        }
        self.boxes.clear();
        let side = cells(water.quality);
        sea_boxes(camera, aspect, waves, side, &self.blocks, &mut self.boxes);
        if let Some(inland) = water.inland.as_ref().filter(|_| self.inland) {
            inland_boxes(camera, aspect, inland, &mut self.boxes);
        }
        let known = &mut self.known;
        parts.seen.ask(queue, known, &self.boxes, camera.position);
    }

    /// For the scene pass, which finds out whether the water can be seen.
    pub fn queries(&self) -> Option<&wgpu::QuerySet> {
        self.parts.as_ref().and_then(|parts| parts.seen.queries())
    }

    /// In that pass, after everything that hides water.
    pub fn look_for_it(&self, pass: &mut wgpu::RenderPass<'_>) {
        if let Some(parts) = &self.parts {
            parts.seen.draw(pass);
        }
    }

    /// After it.
    pub fn end_look(&self, encoder: &mut wgpu::CommandEncoder) {
        if let Some(parts) = &self.parts {
            parts.seen.resolve(encoder);
        }
    }

    /// Call after the commands were submitted.
    pub fn submitted(&mut self) {
        if let Some(parts) = &mut self.parts {
            parts.seen.submitted();
        }
    }

    /// Gathers the light that goes through the waves and that they throw back. Call before
    /// anything that it falls on is drawn.
    pub fn record_light(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        sky: &SkyPass,
        timer: &GpuTimer,
    ) {
        let light = self.parts.as_ref().and_then(|p| p.light.as_ref());
        if let Some(light) = light.filter(|_| self.gathers) {
            let times = timer.compute_writes(Pass::Water);
            light.record(encoder, sky.bare_bind_group(), times);
        }
    }

    fn is_unseen(&self) -> bool {
        self.blocks.is_empty() && !self.inland
    }

    fn upload_model(&mut self, queue: &wgpu::Queue, sky: &SkyPass, model: WaterModel) {
        if model != self.model {
            queue.write_buffer(sky.water(), 0, bytemuck::bytes_of(&model));
            self.model = model;
        }
    }

    /// Call after the scene, if [`prepare`](Self::prepare) said so. `groups`: 0, 2
    /// and 3. `keep_depth`: somebody reads it after this.
    pub fn record(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        targets: &Targets,
        [globals, arriving, sky]: [&wgpu::BindGroup; 3],
        keep_depth: bool,
        timer: &GpuTimer,
    ) {
        let Some(parts) = self.parts.as_ref().filter(|_| self.drawn) else {
            return;
        };
        let pipeline = parts.pipelines.iter().find(|p| p.0 == self.quality);
        let (Some((_, pipeline)), Some(copies)) = (pipeline, &parts.copies) else {
            return;
        };
        let (begin, end) = timer.span(Pass::Water);
        // Nothing of what was there is needed, but there is no way to say so.
        let whole = |view| {
            Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })
        };
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("copy for water"),
                color_attachments: &[whole(&copies.color), whole(&copies.distance)],
                timestamp_writes: begin,
                ..Default::default()
            });
            pass.set_pipeline(&parts.copy);
            pass.set_bind_group(0, &copies.input, &[]);
            pass.draw(0..3, 0..1);
        }
        if self.quality != WaterQuality::Low {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("sky for water"),
                color_attachments: &[whole(&copies.sky)],
                ..Default::default()
            });
            pass.set_pipeline(&parts.copy_sky);
            pass.set_bind_group(0, &copies.input, &[]);
            pass.draw(0..3, 0..1);
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("water"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: targets.color_msaa(),
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: targets.depth(),
                // Written: waves hide waves, and what is behind them.
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: if keep_depth {
                        wgpu::StoreOp::Store
                    } else {
                        wgpu::StoreOp::Discard
                    },
                }),
                stencil_ops: None,
            }),
            timestamp_writes: end,
            ..Default::default()
        });
        pass.set_bind_group(0, globals, &[]);
        if self.lids > 0 {
            pass.set_pipeline(&parts.lid);
            pass.set_vertex_buffer(0, parts.lids.slice(..));
            pass.draw(0..self.lids, 0..1);
        }
        pass.set_bind_group(1, &copies.group, &[]);
        pass.set_bind_group(2, arriving, &[]);
        pass.set_bind_group(3, sky, &[]);
        if let Some(inland) = parts.inland.as_ref().filter(|_| self.inland) {
            let mut pipelines = parts.inland_pipelines.iter();
            if let Some((_, pipeline)) = pipelines.find(|p| p.0 == self.quality) {
                pass.set_pipeline(pipeline);
                pass.set_vertex_buffer(0, inland.vertices.slice(..));
                pass.set_index_buffer(inland.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..inland.from.indices().len() as u32, 0, 0..1);
            }
        }
        if self.blocks.is_empty() {
            return;
        }
        pass.set_pipeline(pipeline);
        pass.set_vertex_buffer(0, parts.instances.slice(..));
        pass.set_index_buffer(parts.indices.slice(..), wgpu::IndexFormat::Uint16);
        let (many, all) = (index_count(32), index_count(32) + index_count(16));
        let range = match cells(self.quality) {
            32 => 0..many,
            _ => many..all,
        };
        // Those close to the camera first: they hide others.
        pass.draw_indexed(range, 0, 0..self.blocks.len() as u32);
    }

    pub fn buffer_bytes(&self) -> u64 {
        let of = |p: &Parts| {
            p.copy_settings.size()
                + p.settings.size()
                + p.obstacles.size()
                + p.indices.size()
                + p.instances.size()
                + p.lids.size()
                + p.seen.buffer_bytes()
                + p.light.as_ref().map_or(0, WaterLight::buffer_bytes)
                + p.inland
                    .as_ref()
                    .map_or(0, |i| i.vertices.size() + i.indices.size())
        };
        self.parts.as_ref().map_or(0, of)
    }

    /// Number and bytes.
    pub fn textures(&self) -> (usize, u64) {
        let (mut count, mut bytes) = (0, 0);
        if let Some((_, shore)) = &self.shore {
            count += 1;
            bytes += shore;
        }
        if let Some(parts) = &self.parts {
            count += 3;
            bytes += texture_bytes(&parts.cells);
            if let Some(light) = &parts.light {
                count += 1;
                bytes += light.texture_bytes();
            }
            bytes += (texture_bytes(&parts.pattern) + texture_bytes(&parts.foam)) * 4 / 3;
            if let Some(copies) = &parts.copies {
                count += 3;
                bytes += copies.bytes;
            }
        }
        (count, bytes)
    }
}

impl Parts {
    fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        [globals, arriving, sky]: [&wgpu::BindGroupLayout; 3],
        samples: u32,
    ) -> Self {
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty,
            count: None,
        };
        let uniform = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let texture = |sample_type, multisampled| wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled,
        };
        let float = |filterable| wgpu::TextureSampleType::Float { filterable };
        let copy_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("copy for water"),
            entries: &[
                entry(0, uniform),
                entry(1, texture(float(false), samples > 1)),
                entry(2, texture(wgpu::TextureSampleType::Depth, samples > 1)),
            ],
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("water"),
            entries: &[
                entry(0, uniform),
                entry(1, texture(float(true), false)),
                entry(2, texture(float(false), false)),
                entry(3, texture(float(true), false)),
                entry(
                    4,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
                entry(5, texture(float(true), false)),
                entry(6, texture(float(true), false)),
                entry(7, uniform),
                entry(8, texture(wgpu::TextureSampleType::Uint, false)),
            ],
        });
        let buffer = |label, size: usize, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size as u64,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let block = |side: u16| {
            (0..side * side).flat_map(move |i| {
                let first = i / side * (side + 1) + i % side;
                let (right, down) = (first + 1, first + side + 1);
                // Counter-clockwise from above.
                [down, down + 1, right, down, right, first]
            })
        };
        let indices: Vec<u16> = block(32).chain(block(16)).collect();
        let index_buffer = buffer(
            "water net",
            size_of_val(&indices[..]),
            wgpu::BufferUsages::INDEX,
        );
        queue.write_buffer(&index_buffer, 0, bytemuck::cast_slice(&indices));
        let most = 16 * RINGS as usize * size_of::<Block>();
        Self {
            copy: copy_pipeline(
                device,
                &copy_layout,
                "fs_copy",
                &[SCENE_FORMAT, DISTANCE_FORMAT],
                samples,
            ),
            copy_sky: copy_pipeline(device, &copy_layout, "fs_sky", &[SCENE_FORMAT], samples),
            copy_layout,
            copy_settings: buffer("copy for water", 16, wgpu::BufferUsages::UNIFORM),
            settings: buffer("water", size_of::<Settings>(), wgpu::BufferUsages::UNIFORM),
            obstacles: buffer(
                "obstacles in water",
                size_of::<Obstacles>(),
                wgpu::BufferUsages::UNIFORM,
            ),
            cells: device.create_texture(&wgpu::TextureDescriptor {
                label: Some("cells of obstacles in water"),
                size: wgpu::Extent3d {
                    width: CELLS as u32,
                    height: CELLS as u32,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Uint,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            }),
            known_cells: Vec::new(),
            pattern: upload_pattern(device, queue, "water pattern", &water_pattern::pictures()),
            foam: upload_pattern(device, queue, "foam", &foam_pattern::pictures()),
            pattern_sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("water pattern"),
                address_mode_u: wgpu::AddressMode::Repeat,
                address_mode_v: wgpu::AddressMode::Repeat,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                // Water is mostly seen at a flat angle.
                anisotropy_clamp: 2,
                ..Default::default()
            }),
            shader: device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("water"),
                source: wgpu::ShaderSource::Wgsl(
                    concat!(
                        include_str!("tone.wgsl"),
                        include_str!("common.wgsl"),
                        include_str!("sky.wgsl"),
                        include_str!("shadow.wgsl"),
                        include_str!("lights.wgsl"),
                        include_str!("water_model.wgsl"),
                        include_str!("water_ripples.wgsl"),
                        include_str!("water.wgsl"),
                        include_str!("water_inland.wgsl")
                    )
                    .into(),
                ),
            }),
            pipeline_layout: device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("water"),
                bind_group_layouts: &[Some(globals), Some(&layout), Some(arriving), Some(sky)],
                immediate_size: 0,
            }),
            layout,
            pipelines: Vec::new(),
            inland_pipelines: Vec::new(),
            inland: None,
            indices: index_buffer,
            instances: buffer("water blocks", most, wgpu::BufferUsages::VERTEX),
            lid: lid_pipeline(device, globals, samples),
            lids: lid_buffer(device, 4096),
            copies: None,
            light: None,
            seen: WaterSeen::new(device, globals, samples),
            samples,
        }
    }

    fn new_light(&self, device: &wgpu::Device, sky: &wgpu::BindGroupLayout) -> WaterLight {
        WaterLight::new(
            device,
            sky,
            &self.settings,
            [&self.pattern, &self.foam],
            &self.pattern_sampler,
        )
    }

    fn ensure_pipeline(&mut self, device: &wgpu::Device, quality: WaterQuality) {
        if self.pipelines.iter().any(|p| p.0 == quality) {
            return;
        }
        let buffer = wgpu::VertexBufferLayout {
            array_stride: size_of::<Block>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4],
        };
        let pipeline = self.pipeline(device, quality, ["vs_water", "fs_water"], buffer);
        self.pipelines.push((quality, pipeline));
    }

    fn ensure_inland_pipeline(&mut self, device: &wgpu::Device, quality: WaterQuality) {
        if !self.inland_pipelines.iter().any(|p| p.0 == quality) {
            let buffer = wgpu::VertexBufferLayout {
                array_stride: size_of::<InlandVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Float32x2, 3 => Float32x2],
            };
            let pipeline = self.pipeline(device, quality, ["vs_inland", "fs_inland"], buffer);
            self.inland_pipelines.push((quality, pipeline));
        }
    }

    /// What is needed to draw these streams and ponds.
    fn ensure_inland(
        &mut self,
        device: &wgpu::Device,
        quality: WaterQuality,
        inland: &Arc<InlandWater>,
    ) {
        self.ensure_inland_pipeline(device, quality);
        let known = self.inland.as_ref();
        if known.is_some_and(|known| Arc::ptr_eq(&known.from, inland)) {
            return;
        }
        let buffer = |contents, usage| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("streams and ponds"),
                contents,
                usage,
            })
        };
        self.inland = Some(Inland {
            vertices: buffer(
                bytemuck::cast_slice(inland.vertices()),
                wgpu::BufferUsages::VERTEX,
            ),
            indices: buffer(
                bytemuck::cast_slice(inland.indices()),
                wgpu::BufferUsages::INDEX,
            ),
            from: inland.clone(),
        });
    }

    fn pipeline(
        &self,
        device: &wgpu::Device,
        quality: WaterQuality,
        [vertex, fragment]: [&str; 2],
        buffer: wgpu::VertexBufferLayout<'_>,
    ) -> wgpu::RenderPipeline {
        let steps = match quality {
            WaterQuality::Off | WaterQuality::Low => 0.0,
            WaterQuality::Medium => 10.0,
            WaterQuality::High => 24.0,
        };
        let gathered = f64::from(u8::from(quality == WaterQuality::High));
        let constants = [
            ("STEPS", steps),
            ("CELLS", f64::from(cells(quality))),
            ("GATHERED", gathered),
        ];
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("water"),
            layout: Some(&self.pipeline_layout),
            vertex: wgpu::VertexState {
                module: &self.shader,
                entry_point: Some(vertex),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &constants,
                    ..Default::default()
                },
                buffers: &[Some(buffer)],
            },
            primitive: wgpu::PrimitiveState {
                cull_mode: Some(wgpu::Face::Back),
                ..Default::default()
            },
            depth_stencil: Some(water_depth()),
            multisample: wgpu::MultisampleState {
                count: self.samples,
                ..Default::default()
            },
            fragment: Some(wgpu::FragmentState {
                module: &self.shader,
                entry_point: Some(fragment),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &constants,
                    ..Default::default()
                },
                targets: &[Some(SCENE_FORMAT.into())],
            }),
            multiview_mask: None,
            cache: None,
        })
    }

    fn ensure_size(&mut self, device: &wgpu::Device, targets: &Targets) {
        let id = targets.id();
        if self.copies.as_ref().is_some_and(|c| c.targets == id) {
            return;
        }
        let size = targets.size();
        let texture = |label, format, part: u32| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: size.0.div_ceil(part),
                    height: size.1.div_ceil(part),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
        };
        let color = texture("scene for water", SCENE_FORMAT, 1);
        let distance = texture("distances for water", DISTANCE_FORMAT, 1);
        let sky = texture("sky for water", SCENE_FORMAT, 8);
        let bytes = texture_bytes(&color) + texture_bytes(&distance) + texture_bytes(&sky);
        let sky = sky.create_view(&Default::default());
        let color = color.create_view(&Default::default());
        let distance = distance.create_view(&Default::default());
        let pattern = self.pattern.create_view(&Default::default());
        let foam = self.foam.create_view(&Default::default());
        let cells = self.cells.create_view(&Default::default());
        let group = |label, layout, resources: &[wgpu::BindingResource]| {
            let entries: Vec<_> = (0..)
                .zip(resources)
                .map(|(binding, resource)| wgpu::BindGroupEntry {
                    binding,
                    resource: resource.clone(),
                })
                .collect();
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout,
                entries: &entries,
            })
        };
        use wgpu::BindingResource::{Sampler, TextureView};
        self.copies = Some(Copies {
            targets: id,
            input: group(
                "copy for water",
                &self.copy_layout,
                &[
                    self.copy_settings.as_entire_binding(),
                    TextureView(targets.color_msaa()),
                    TextureView(targets.depth()),
                ],
            ),
            group: group(
                "water",
                &self.layout,
                &[
                    self.settings.as_entire_binding(),
                    TextureView(&color),
                    TextureView(&distance),
                    TextureView(&pattern),
                    Sampler(&self.pattern_sampler),
                    TextureView(&sky),
                    TextureView(&foam),
                    self.obstacles.as_entire_binding(),
                    TextureView(&cells),
                ],
            ),
            color,
            distance,
            sky,
            bytes,
        });
    }
}

fn lid_buffer(device: &wgpu::Device, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("lids on boats"),
        size,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn lid_pipeline(
    device: &wgpu::Device,
    globals: &wgpu::BindGroupLayout,
    samples: u32,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("lids on boats"),
        source: wgpu::ShaderSource::Wgsl(
            concat!(
                include_str!("tone.wgsl"),
                include_str!("common.wgsl"),
                "@vertex fn vs_lid(@location(0) world: vec3<f32>) -> @builtin(position) vec4<f32> {
                    return globals.view_projection * vec4<f32>(world, 1.0);
                }
                @fragment fn fs_lid() -> @location(0) vec4<f32> {
                    return vec4<f32>(0.0);
                }"
            )
            .into(),
        ),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("lids on boats"),
        bind_group_layouts: &[Some(globals)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("lids on boats"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_lid"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: 12,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Float32x3],
            })],
        },
        primitive: Default::default(),
        depth_stencil: Some(water_depth()),
        multisample: wgpu::MultisampleState {
            count: samples,
            ..Default::default()
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_lid"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: SCENE_FORMAT,
                blend: None,
                write_mask: wgpu::ColorWrites::empty(),
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// It hides what is behind it.
fn water_depth() -> wgpu::DepthStencilState {
    wgpu::DepthStencilState {
        format: DEPTH_FORMAT,
        depth_write_enabled: Some(true),
        depth_compare: Some(wgpu::CompareFunction::Less),
        stencil: Default::default(),
        bias: Default::default(),
    }
}

fn copy_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    entry: &str,
    formats: &[wgpu::TextureFormat],
    samples: u32,
) -> wgpu::RenderPipeline {
    let targets: Vec<_> = formats.iter().map(|f| Some((*f).into())).collect();
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("copy for water"),
        source: wgpu::ShaderSource::Wgsl(reading_scene(include_str!("water_copy.wgsl"), samples)),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("copy for water"),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("copy for water"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_copy"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            targets: &targets,
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// `levels`: a square picture of four bytes for each pixel, in all sizes.
fn upload_pattern(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    levels: &[Vec<u8>],
) -> wgpu::Texture {
    let side = 1u32 << (levels.len() - 1);
    let size = |level: u32| wgpu::Extent3d {
        width: side >> level,
        height: side >> level,
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: size(0),
        mip_level_count: levels.len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (level, pixels) in (0..).zip(levels) {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                mip_level: level,
                ..texture.as_image_copy()
            },
            pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size(level).width * 4),
                rows_per_image: None,
            },
            size(level),
        );
    }
    texture
}

fn upload_shore(device: &wgpu::Device, queue: &wgpu::Queue, shore: &Shore) -> wgpu::Texture {
    let (cells, (width, height)) = shore.cells();
    let texels: Vec<[u16; 4]> = cells
        .iter()
        .map(|cell| {
            let depth = cell.depth.clamp(-50.0, 100.0);
            [depth, cell.arrival, cell.slowness.x, cell.slowness.y].map(half)
        })
        .collect();
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("shore"),
        size: wgpu::Extent3d {
            width: width as u32,
            height: height as u32,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: SHORE_FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        texture.as_image_copy(),
        bytemuck::cast_slice(&texels),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width as u32 * 8),
            rows_per_image: None,
        },
        texture.size(),
    );
    texture
}

/// A number with 16 bits. For what is in a [`Shore`]: never larger than 60,000.
fn half(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = (bits >> 16) as u16 & 0x8000;
    let size = f32::from_bits(bits & 0x7fff_ffff).min(60_000.0);
    if size < 6.103_515_6e-5 {
        // So small that it has steps of 2^-24.
        return sign | (size * 16_777_216.0).round() as u16;
    }
    let rounded = size.to_bits() + 0x1000;
    sign | ((rounded >> 13) - (112 << 10)) as u16
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

    fn beach() -> Arc<Shore> {
        let bed = |x: f32, z: f32| ((z + 3.0 * (x / 9.0).sin()) / 12.0).clamp(-8.0, 4.0);
        Arc::new(Shore::from_heights(Vec2::new(-40.0, -110.0), 1.0, (80, 150), 0.5, bed).unwrap())
    }

    #[test]
    fn numbers_with_half_the_bits() {
        for (value, expected) in [
            (0.0, 0),
            (1.0, 0x3c00),
            (-2.0, 0xc000),
            (0.333_251_95, 0x3555),
            (6.0e-8, 1),
            (1e9, 0x7b53),
        ] {
            assert_eq!(half(value), expected, "{value}");
        }
    }

    /// Every ring has to end where the hole of the next one is, or there would be
    /// gaps.
    #[test]
    fn the_net_has_no_holes() {
        let water = Water::default();
        let waves = water.waves(Vec2::X);
        for (step, side) in (0..60).flat_map(|step| [(step, 16), (step, 32)]) {
            let half = side as f32;
            let eye = Vec3::new(step as f32 * 0.73 - 9.0, 3000.0, step as f32 * -1.37);
            let mut camera = Camera::look_at(eye, eye - Vec3::Y);
            camera.up = Vec3::Z;
            camera.fov_y = 2.9;
            let mut net = Vec::new();
            blocks(&camera, 1.0, &waves, side, &mut net);
            let rings: Vec<_> = (0..RINGS)
                .map(|ring| {
                    let size = CELL * (1 << ring) as f32;
                    *net.iter().find(|b| b.ring[2] == size).unwrap()
                })
                .collect();
            for pair in rings.windows(2) {
                let [inner, outer] = [pair[0], pair[1]];
                for axis in 0..2 {
                    let shift = outer.block[2 + axis];
                    assert!(shift == 0.0 || shift == 1.0, "{shift}");
                    for side in [-1.0, 1.0] {
                        let end = inner.ring[axis] + side * 2.0 * half * inner.ring[2];
                        let hole = outer.ring[axis] + (side * half + shift) * outer.ring[2];
                        assert_eq!(end, hole);
                        // The last vertices have turned into those of the next ring.
                        let eye = [eye.x, eye.z][axis];
                        assert!((end - eye).abs() / inner.ring[2] / half >= 1.8);
                    }
                }
            }
        }
    }

    #[test]
    fn only_what_is_in_view_and_wet_is_drawn() {
        let water = Water {
            shore: Some(beach()),
            level: 0.5,
            ..Water::default()
        };
        let waves = water.waves(Vec2::X);
        let count = |target: Vec3, waves: &Waves| {
            let eye = Vec3::new(0.0, 6.0, 30.0);
            let mut net = Vec::new();
            blocks(
                &Camera::look_at(eye, eye + target),
                1.8,
                waves,
                16,
                &mut net,
            );
            net.len()
        };
        let (sea, land) = (
            count(Vec3::new(0.0, -0.1, -1.0), &waves),
            Vec3::new(0.0, -0.1, 1.0),
        );
        assert!((5..100).contains(&sea), "{sea}");
        assert_eq!(count(land, &waves), 0);
        assert!(count(land, &Water::default().waves(Vec2::X)) > 5, "all sea");
        assert_eq!(count(Vec3::new(0.01, 1.0, 0.0), &waves), 0, "the sky");
    }

    #[test]
    fn light_is_gathered_where_something_above_the_water_is_in_view() {
        let water = Water {
            shore: Some(beach()),
            level: 0.5,
            ..Water::default()
        };
        let waves = water.waves(Vec2::X);
        let lit = |eye: Vec3, way: Vec3| shows_lit(&Camera::look_at(eye, eye + way), 1.8, &waves);
        let low = Vec3::new(0.0, 1.0, -60.0);
        // The underside of a pier above the eye, without any water in the picture.
        assert!(lit(low, Vec3::new(0.0, 1.0, -0.3)));
        assert!(lit(low, Vec3::new(0.0, -0.1, -1.0)));
        // From high above there is nothing but sky, and from the land only land.
        assert!(!lit(low + Vec3::Y * 9.0, Vec3::new(0.0, 1.0, -0.3)));
        assert!(!lit(Vec3::new(0.0, 6.0, 38.0), Vec3::new(0.0, -0.1, 1.0)));
        assert!(!lit(Vec3::NAN, Vec3::X));
    }

    /// The real graphics card, if there is one.
    fn graphics_card() -> Option<(wgpu::Device, wgpu::Queue)> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&Default::default()));
        let Ok(adapter) = adapter else {
            eprintln!("no graphics card: the shader was not compared");
            return None;
        };
        let device = adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: wgpu::Limits::downlevel_defaults(),
            ..Default::default()
        });
        Some(pollster::block_on(device).unwrap())
    }

    /// Waves gather light into lines, but they make none and lose none.
    #[test]
    fn waves_gather_light_and_keep_all_of_it() {
        let Some((device, queue)) = graphics_card() else {
            return;
        };
        let globals = globals_layout(&device);
        let sky = SkyPass::new(&device, &globals);
        let parts = Parts::new(&device, &queue, [&globals, &globals, sky.layout()], 4);
        let light = parts.new_light(&device, sky.layout());
        let eye = Vec3::new(3.0, 4.0, -2.0);
        let camera = Camera::look_at(eye, eye + Vec3::new(0.5, -1.0, 1.0));
        for (waves, lines) in [(0.0, false), (1.0, true)] {
            let mut water = Water {
                sea_state: 0.4,
                waves,
                ..Water::default()
            };
            water.look.ripples = waves;
            let (waves, time) = (water.waves(Vec2::X), 1.8e9 + 0.7);
            let to_light = Vec3::new(0.4, 0.8, 0.3).normalize();
            let model =
                WaterModel::new(&waves, time, [[0.0; 8]; HULLS]).with_light(&camera, to_light);
            queue.write_buffer(sky.water(), 0, bytemuck::bytes_of(&model));
            let settings = Settings::new(&water, &waves, Vec2::X, time, to_light);
            queue.write_buffer(&parts.settings, 0, bytemuck::bytes_of(&settings));
            let size = light.arrived.size();
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut encoder = device.create_command_encoder(&Default::default());
            light.record(&mut encoder, sky.bare_bind_group(), None);
            encoder.copy_buffer_to_buffer(&light.arrived, 0, &buffer, 0, size);
            queue.submit([encoder.finish()]);
            buffer.map_async(wgpu::MapMode::Read, .., |result| result.unwrap());
            device
                .poll(wgpu::PollType::Wait {
                    submission_index: None,
                    timeout: None,
                })
                .unwrap();
            let bytes = buffer.get_mapped_range(..).unwrap();
            let counts: Vec<u32> = bytemuck::pod_collect_to_vec(&bytes[..]);
            let side = water_light::SIDE as usize;
            for square in counts.chunks(side * side) {
                // Not its edge: rays from outside are missing there.
                let inner = (0..side * side).filter(|i| {
                    let margin = side / 8..side - side / 8;
                    margin.contains(&(i % side)) && margin.contains(&(i / side))
                });
                let seen: Vec<f32> = inner.map(|i| square[i] as f32 / 1024.0).collect();
                let mean = seen.iter().sum::<f32>() / seen.len() as f32;
                assert!((mean - 1.0).abs() < 0.06, "{mean}");
                let bright = seen.iter().filter(|v| **v > 2.0).count() as f32;
                let share = bright / seen.len() as f32;
                assert_eq!(share > 0.02, lines, "{share} of it is bright");
                assert!(share < 0.3, "{share} of it is bright");
            }
        }
    }

    /// Draws the heights and slopes of a strip with the shader and compares them
    /// with those of the main thread.
    #[test]
    fn the_shader_calculates_the_same_waves() {
        let Some((device, queue)) = graphics_card() else {
            return;
        };
        for (shore, sea_state, time) in [
            (None, 0.0, 1.0),
            (None, 1.0, 1.8e9),
            (Some(beach()), 0.2, 12.7),
            (Some(beach()), 0.8, 1.8e9 + 3.3),
        ] {
            let water = Water {
                level: 0.5,
                sea_state,
                shore,
                ..Water::default()
            };
            let waves = water.waves(Vec2::new(0.4, 1.0));
            let seen = strip(&device, &queue, &waves, time);
            let sea = waves.at(time);
            for (i, texel) in seen.iter().enumerate() {
                let at = strip_place(i);
                let expected = sea.displacement(at.x, at.y);
                let shown = Vec3::new(texel[0], texel[1], texel[2]);
                // The map of the shore has only 16 bits on the graphics card, and
                // its filter 8.
                let most = if water.shore.is_some() { 0.012 } else { 2e-3 };
                assert!(
                    shown.distance(expected) < most,
                    "at {at} and {time}: {shown}, not {expected}"
                );
            }
        }
    }

    fn globals_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        })
    }

    const STRIP: usize = 256;

    fn strip_place(i: usize) -> Vec2 {
        Vec2::new(-20.0 + i as f32 * 0.17, 6.0 - i as f32 * 0.37)
    }

    fn strip(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        waves: &Waves,
        time: f64,
    ) -> Vec<[f32; 4]> {
        let globals = globals_layout(device);
        let mut sky = SkyPass::new(device, &globals);
        if let Some(shore) = waves.shore() {
            let texture = upload_shore(device, queue, shore);
            sky.set_shore(device, texture.create_view(&Default::default()));
        }
        let model = WaterModel::new(waves, time, [[0.0; 8]; HULLS]);
        queue.write_buffer(sky.water(), 0, bytemuck::bytes_of(&model));
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(
                concat!(
                    include_str!("tone.wgsl"),
                    include_str!("common.wgsl"),
                    include_str!("sky.wgsl"),
                    include_str!("water_model.wgsl"),
                    "@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
                        return vec4<f32>(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
                    }
                    @fragment fn fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
                        let i = floor(at.x);
                        let rest = vec2<f32>(-20.0 + i * 0.17, 6.0 - i * 0.37);
                        let coast = coast_at(rest);
                        let swell = swell_at(rest, coast.depth, 0.0, 1.0, groups_at(rest, coast.depth));
                        let incoming = incoming_wave(coast, rest);
                        return vec4<f32>(swell.offset.x, swell.height + incoming.height,
                            swell.offset.y, 1.0);
                    }"
                )
                .into(),
            ),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[None, None, None, Some(sky.layout())],
            immediate_size: 0,
        });
        let format = wgpu::TextureFormat::Rgba32Float;
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(format.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: STRIP as u32,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let size = STRIP * 16;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: size as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let view = texture.create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Default::default(),
                })],
                ..Default::default()
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(3, sky.bind_group(), &[]);
            pass.draw(0..3, 0..1);
        }
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(size as u32),
                    rows_per_image: None,
                },
            },
            texture.size(),
        );
        queue.submit([encoder.finish()]);
        buffer.map_async(wgpu::MapMode::Read, .., |result| result.unwrap());
        device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: None,
            })
            .unwrap();
        let bytes = buffer.get_mapped_range(..).unwrap();
        bytemuck::pod_collect_to_vec(&bytes[..])
    }
}
