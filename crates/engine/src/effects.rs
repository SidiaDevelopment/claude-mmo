//! Surfaces of light for spells and strikes: circles, beams, rings, domes, pillars
//! and ribbons with a picture on them. What they look like and where their
//! corners are; drawing is the business of `render::effect_pass`.
//!
//! The game says in every frame what is shown, as it does for meshes. Nothing here
//! has a clock: what moves, moves because the game gives other numbers.

use std::f32::consts::{PI, TAU};
use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use glam::{Mat3, Mat4, Vec2, Vec3};

use crate::render::EffectPicture;
use crate::{Camera, Color, ParticleBlend};

/// How a surface covers what is behind it: the same two ways as particles.
pub type EffectBlend = ParticleBlend;

/// More corners than this are never made of one ribbon.
const MOST_RIBBON_EDGES: usize = 512;
/// Steps between two points of a ribbon, if there are few of them.
const RIBBON_STEPS: usize = 8;

/// The shape of a surface. Each has the radius 1 and is made larger, turned and
/// placed by the transform that it is drawn with. `u` and `v` are where the
/// picture's left to right and top to bottom end up.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum EffectShape {
    /// A square that lies flat and faces up: from -1 to 1 along X and Z. `u`
    /// along X, `v` along Z: upright for somebody who looks down on it with X to
    /// the right.
    #[default]
    Quad,
    /// A square that faces the camera, from -1 to 1. Of the transform it takes
    /// the place; its scale along X and Y is the size on the screen, and a turn
    /// around Z turns the picture on the screen.
    Billboard,
    /// A strip from the origin to 1 along Y that turns around that line to face
    /// the camera. Its scale along X is half its width. `u` across, `v` along
    /// it from 0 at the origin.
    Beam,
    /// A flat ring around the Y axis, from the radius `inner` (0 to 1) to 1.
    /// `u` once around, `v` from the inner edge (0) to the outer one (1).
    Ring { inner: f32 },
    /// A ball. `u` once around, `v` from the lowest point (0) to the highest (1).
    Sphere,
    /// The upper half of a ball. `u` once around, `v` from the rim (0) to the top (1).
    Dome,
    /// A wall around the Y axis, from the origin to 1 along it, without ends:
    /// radius 1 below and `top` above (0 is a cone, 1 a pipe, more a funnel).
    /// `u` once around, `v` from below (0) to above (1).
    Tube { top: f32 },
    /// A picture laid on whatever is there: the ground with its slopes, walls,
    /// stones. A box from -1 to 1 along X, Y and Z; everything of the world
    /// inside it shows the picture as seen from above, `u` along X and `v`
    /// along Z as on a [`Quad`](Self::Quad), fading out towards the top and the
    /// bottom of the box. Keep the box low (a small scale along Y), or what
    /// stands in it is painted too. No `rim`, `softness` or `distort`.
    Decal,
}

/// What a surface or a ribbon looks like. Plain numbers: change them from frame
/// to frame to make it move, grow and end.
///
/// ```
/// use engine::{Color, EffectLook};
/// let shockwave = EffectLook {
///     color: Color::linear(8.0, 4.0, 1.0),
///     fade_v: [0.6, 0.15],
///     ..EffectLook::default()
/// };
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct EffectLook {
    /// `None` is plain white.
    pub picture: Option<EffectPicture>,
    /// How often the picture repeats along `u` and `v`. Negative turns it over.
    pub uv_scale: Vec2,
    /// Moves the picture, in parts of itself. Add to it in every frame to let
    /// it run.
    pub uv_offset: Vec2,
    /// A second picture that the first is multiplied with: clouds that drift
    /// through a pillar of light.
    pub mask: Option<EffectPicture>,
    pub mask_scale: Vec2,
    pub mask_offset: Vec2,
    /// Eats the surface away, from 0 (all there) to 1 (all gone): first where
    /// the mask is dark, or the picture if there is no mask.
    pub dissolve: f32,
    /// How soft the eaten edge is: the part of the range from dark to bright
    /// over which it fades. 0 is a hard edge.
    pub dissolve_edge: f32,
    /// How much brighter a thin line along the eaten edge is: 0 not at all, 4
    /// glows.
    pub dissolve_glow: f32,
    /// Linear, and brighter than 1 for what should glow with
    /// [`Context::set_bloom`](crate::Context::set_bloom). Its alpha is how much
    /// is seen.
    pub color: Color,
    /// A factor on how much is seen, from 0 to 1: to fade the whole in and out.
    pub alpha: f32,
    pub blend: EffectBlend,
    /// 0: the same from every side. Positive: only where the surface is seen at
    /// a flat angle, as the shell of a dome; the larger, the thinner the shell
    /// (2 to 4). Negative: only where it is seen face on, fading to the
    /// outline; the more negative, the smaller the bright part. A billboard
    /// counts as a ball and a beam as a pipe.
    pub rim: f32,
    /// The parts of `u` over which it fades in from the beginning and out to
    /// the end, 0 to 1: `[0.2, 0.5]` is soft over the first fifth and the last
    /// half.
    pub fade_u: [f32; 2],
    /// The same along `v`.
    pub fade_v: [f32; 2],
    /// Metres in front of something solid in which it fades, so that it does not
    /// cut into the ground.
    pub softness: f32,
    /// Bends the picture of what is behind it: metres by which that seems to be
    /// pushed away from the middle of the shape, where the look is at its
    /// strongest. 0, as usual, costs nothing. With `alpha` 0 only that is seen.
    pub distort: f32,
}

impl Default for EffectLook {
    /// Plain white light.
    fn default() -> Self {
        Self {
            picture: None,
            uv_scale: Vec2::ONE,
            uv_offset: Vec2::ZERO,
            mask: None,
            mask_scale: Vec2::ONE,
            mask_offset: Vec2::ZERO,
            dissolve: 0.0,
            dissolve_edge: 0.1,
            dissolve_glow: 0.0,
            color: Color::WHITE,
            alpha: 1.0,
            blend: EffectBlend::Additive,
            rim: 0.0,
            fade_u: [0.0; 2],
            fade_v: [0.0; 2],
            softness: 0.0,
            distort: 0.0,
        }
    }
}

/// One edge across a ribbon; see [`Context::draw_ribbon`](crate::Context::draw_ribbon).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RibbonPoint {
    /// One side of the strip, in the world: the base of a blade.
    pub a: Vec3,
    /// The other side: its tip.
    pub b: Vec3,
    /// Where along the ribbon this edge is, from 0 (the newest) to 1 (the
    /// oldest). It is the `u` of the picture.
    pub along: f32,
}

/// One corner for the graphics device.
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
#[repr(C)]
pub(crate) struct EffectVertex {
    pub position: Vec3,
    /// Number of its [`LookData`].
    pub look: u32,
    /// Which way the surface faces; see `ROUND`.
    pub normal: Vec3,
    pub u: f32,
    /// Which way what is behind is pushed, for [`EffectLook::distort`].
    pub push: Vec3,
    pub v: f32,
}

/// An [`EffectLook`] for the graphics device.
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
#[repr(C)]
pub(crate) struct LookData {
    /// The alpha is all that decides how much is seen.
    pub color: [f32; 4],
    /// Scale and offset.
    pub uv: [f32; 4],
    pub mask_uv: [f32; 4],
    /// Along `u` in and out, along `v` in and out.
    pub fade: [f32; 4],
    /// Dissolve, its edge, its glow, rim.
    pub dissolve: [f32; 4],
    /// 1 if it only adds light, softness, distort, and what else is true of it.
    pub kind: [f32; 4],
    /// For a decal: the three rows that take a place of the world into its
    /// box, where it reaches from -1 to 1.
    pub decal: [[f32; 4]; 3],
}

/// The look has a mask.
const MASKED: u32 = 1;
/// The normals are not such: they say how far from the middle a place is, from
/// 0 to 1, on something that faces the camera and counts as round.
const ROUND: u32 = 2;
/// The camera sees two walls of it, one behind the other. Only the one that
/// faces it bends what is behind, or the two would undo each other in stripes:
/// the outside from outside, ...
const BENDS_IN_FRONT: u32 = 4;
/// ... and the inside from within.
const BENDS_BEHIND: u32 = 8;
/// It is a picture laid on the world; see [`EffectShape::Decal`].
const DECAL: u32 = 16;

/// What is drawn in one go.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct EffectDraw {
    /// Metres along the camera's axis.
    pub depth: f32,
    pub indices: Range<u32>,
    pub pictures: [Option<EffectPicture>; 2],
    pub distorts: bool,
}

/// Everything that a frame's surfaces consist of.
#[derive(Debug, Default)]
pub(crate) struct EffectGeometry {
    pub vertices: Vec<EffectVertex>,
    pub indices: Vec<u32>,
    pub looks: Vec<LookData>,
    /// The farthest first.
    pub draws: Vec<EffectDraw>,
}

impl EffectGeometry {
    fn clear(&mut self) {
        self.vertices.clear();
        self.indices.clear();
        self.looks.clear();
        self.draws.clear();
    }

    /// Corners in `columns + 1` by `rows + 1` places, with `u` along the first.
    /// `corner` gives the place, the normal and the push of each.
    fn grid(
        &mut self,
        look: u32,
        (columns, rows): (usize, usize),
        corner: impl Fn(f32, f32) -> [Vec3; 3],
    ) {
        let first = self.vertices.len() as u32;
        for row in 0..=rows {
            for column in 0..=columns {
                let (u, v) = (column as f32 / columns as f32, row as f32 / rows as f32);
                let [position, normal, push] = corner(u, v);
                self.vertices.push(EffectVertex {
                    position,
                    look,
                    normal,
                    u,
                    push,
                    v,
                });
            }
        }
        self.join(first, columns, rows);
    }

    /// Triangles between corners that are already there, row after row.
    fn join(&mut self, first: u32, columns: usize, rows: usize) {
        let across = columns as u32 + 1;
        for row in 0..rows as u32 {
            for column in 0..columns as u32 {
                let a = first + row * across + column;
                let (b, c, d) = (a + 1, a + across, a + across + 1);
                self.indices.extend([a, c, b, b, c, d]);
            }
        }
    }
}

enum Kind {
    Shape(EffectShape, Mat4),
    /// Its part of the points.
    Ribbon(Range<usize>),
}

/// What the game wants drawn in this frame.
#[derive(Default)]
pub(crate) struct EffectList {
    items: Vec<(Kind, EffectLook)>,
    points: Vec<RibbonPoint>,
}

impl EffectList {
    pub fn clear(&mut self) {
        self.items.clear();
        self.points.clear();
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn add(&mut self, shape: EffectShape, transform: Mat4, look: &EffectLook) {
        if transform.is_finite() && is_seen(look) {
            self.items
                .push((Kind::Shape(shape, transform), look.clone()));
        }
    }

    pub fn add_ribbon(&mut self, points: &[RibbonPoint], look: &EffectLook) {
        let usable = |p: &RibbonPoint| p.a.is_finite() && p.b.is_finite() && p.along.is_finite();
        if points.len() < 2 || !points.iter().all(usable) || !is_seen(look) {
            return;
        }
        let first = self.points.len();
        self.points.extend_from_slice(points);
        let kind = Kind::Ribbon(first..self.points.len());
        self.items.push((kind, look.clone()));
    }

    /// The corners of everything, for this camera: some shapes turn to it. What
    /// is far comes first. `seen` decides about a box around each thing, given by
    /// its middle and the ways to its sides; of what it does not want nothing is
    /// made.
    pub fn build(
        &self,
        camera: &Camera,
        seen: impl Fn(Vec3, &[Vec3]) -> bool,
        out: &mut EffectGeometry,
    ) {
        out.clear();
        let eye = Eye::of(camera);
        let depth = |(kind, _): &(Kind, EffectLook)| {
            let middle = match kind {
                Kind::Shape(EffectShape::Beam, place) => place.transform_point3(Vec3::Y * 0.5),
                Kind::Shape(_, place) => place.w_axis.truncate(),
                Kind::Ribbon(points) => {
                    let points = &self.points[points.clone()];
                    let sum: Vec3 = points.iter().map(|p| p.a + p.b).sum();
                    sum / (points.len() * 2) as f32
                }
            };
            (middle - eye.position).dot(eye.forward)
        };
        let in_view = |(kind, _): &&(Kind, EffectLook)| match kind {
            Kind::Shape(shape, place) => {
                let (middle, sides) = shape_box(*shape, place, &eye);
                seen(middle, &sides)
            }
            Kind::Ribbon(points) => {
                let (middle, sides) = ribbon_box(&self.points[points.clone()]);
                seen(middle, &sides)
            }
        };
        let mut order: Vec<(f32, &(Kind, EffectLook))> = self
            .items
            .iter()
            .filter(in_view)
            .map(|item| (depth(item), item))
            .collect();
        // Stable, so that what is equally far does not change places.
        order.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (depth, (kind, look)) in order {
            let number = out.looks.len() as u32;
            let first = out.indices.len() as u32;
            let flags = match kind {
                Kind::Shape(shape, place) => shape_corners(out, number, *shape, place, &eye),
                Kind::Ribbon(points) => {
                    ribbon_corners(out, number, &self.points[points.clone()]);
                    0
                }
            };
            let mut data = look_data(look, flags);
            if let Kind::Shape(EffectShape::Decal, place) = kind {
                let into = place.inverse();
                data.decal = [into.row(0), into.row(1), into.row(2)].map(|row| row.to_array());
            }
            out.looks.push(data);
            out.draws.push(EffectDraw {
                depth,
                indices: first..out.indices.len() as u32,
                pictures: [look.picture.clone(), look.mask.clone()],
                distorts: look.distort.is_finite() && look.distort != 0.0,
            });
        }
    }
}

/// Whether anything of it can come out.
fn is_seen(look: &EffectLook) -> bool {
    let shown = look.alpha * look.color.a > 0.0 && look.dissolve < 1.0;
    shown || (look.distort.is_finite() && look.distort != 0.0)
}

/// Without numbers that no picture can come of.
fn look_data(look: &EffectLook, mut flags: u32) -> LookData {
    let number = |n: f32, low: f32, high: f32, or: f32| {
        if n.is_finite() {
            n.clamp(low, high)
        } else {
            or
        }
    };
    let part = |n: f32| number(n, 0.0, 1.0, 0.0);
    let pair = |v: Vec2, or: f32| [v.x, v.y].map(|n| number(n, -1e6, 1e6, or));
    let [r, g, b, a] = look.color.to_array().map(|n| number(n, 0.0, 1e4, 0.0));
    let (scale, offset) = (pair(look.uv_scale, 1.0), pair(look.uv_offset, 0.0));
    let (mask_scale, mask_offset) = (pair(look.mask_scale, 1.0), pair(look.mask_offset, 0.0));
    if look.mask.is_some() {
        flags |= MASKED;
    }
    let additive = look.blend == EffectBlend::Additive;
    LookData {
        color: [r, g, b, a.min(1.0) * part(look.alpha)],
        uv: [scale[0], scale[1], offset[0], offset[1]],
        mask_uv: [mask_scale[0], mask_scale[1], mask_offset[0], mask_offset[1]],
        fade: [
            part(look.fade_u[0]),
            part(look.fade_u[1]),
            part(look.fade_v[0]),
            part(look.fade_v[1]),
        ],
        dissolve: [
            part(look.dissolve),
            part(look.dissolve_edge),
            number(look.dissolve_glow, 0.0, 1e3, 0.0),
            number(look.rim, -64.0, 64.0, 0.0),
        ],
        kind: [
            f32::from(u8::from(additive)),
            number(look.softness, 0.0, 100.0, 0.0),
            number(look.distort, -100.0, 100.0, 0.0),
            flags as f32,
        ],
        decal: [[0.0; 4]; 3],
    }
}

/// Where the camera is and how it is turned.
struct Eye {
    /// Metres in front of it at which a decal's sheet is drawn.
    close: f32,
    position: Vec3,
    forward: Vec3,
    right: Vec3,
    up: Vec3,
}

impl Eye {
    fn of(camera: &Camera) -> Self {
        let forward = (camera.target - camera.position).normalize_or(Vec3::NEG_Z);
        let right = forward.cross(camera.up).normalize_or(Vec3::X);
        Self {
            close: camera.near.max(1e-3) * 1.5,
            position: camera.position,
            forward,
            right,
            up: right.cross(forward),
        }
    }
}

/// A box around all corners that [`shape_corners`] makes, in the world: its middle
/// and the ways from there to its sides. The shader moves none of them.
fn shape_box(shape: EffectShape, place: &Mat4, eye: &Eye) -> (Vec3, [Vec3; 4]) {
    let turn = Mat3::from_mat4(*place);
    let (x, y, z, none) = (turn.x_axis, turn.y_axis, turn.z_axis, Vec3::ZERO);
    let origin = place.w_axis.truncate();
    let half_up = origin + y * 0.5;
    match shape {
        EffectShape::Quad | EffectShape::Ring { .. } => (origin, [x, z, none, none]),
        // Of a decal the corners are elsewhere, but it is seen only on what is
        // inside its box.
        EffectShape::Sphere | EffectShape::Decal => (origin, [x, y, z, none]),
        EffectShape::Dome => (half_up, [x, y * 0.5, z, none]),
        EffectShape::Tube { top } => {
            let wide = if top.is_finite() {
                top.clamp(1.0, 1000.0)
            } else {
                1.0
            };
            (half_up, [x * wide, y * 0.5, z * wide, none])
        }
        EffectShape::Billboard => {
            let seen = |v: Vec3| eye.right * v.x + eye.up * v.y - eye.forward * v.z;
            (origin, [seen(x), seen(y), none, none])
        }
        EffectShape::Beam => {
            // It turns to the camera: as wide to every side.
            let half = x.length();
            let [a, b, c] = [Vec3::X, Vec3::Y, Vec3::Z].map(|axis| axis * half);
            (half_up, [y * 0.5, a, b, c])
        }
    }
}

/// The same for a ribbon. The curve between its points swings out beyond them, at
/// most by half of how far they are apart along each axis (an eighth, and more at
/// the ends, where [`smooth_ribbon`] makes up a point outside of them).
fn ribbon_box(points: &[RibbonPoint]) -> (Vec3, [Vec3; 3]) {
    let (mut low, mut high) = (Vec3::MAX, Vec3::MIN);
    for point in points {
        low = low.min(point.a).min(point.b);
        high = high.max(point.a).max(point.b);
    }
    let size = high - low;
    let sides = [Vec3::X, Vec3::Y, Vec3::Z].map(|axis| axis * size);
    ((low + high) * 0.5, sides)
}

/// Adds the corners of a shape. Returns what is true of it: `ROUND` and which
/// of its walls bends.
fn shape_corners(
    out: &mut EffectGeometry,
    look: u32,
    shape: EffectShape,
    place: &Mat4,
    eye: &Eye,
) -> u32 {
    let turn = Mat3::from_mat4(*place);
    // Normals stay upright on a surface that is stretched.
    let upright = if turn.determinant().abs() > 1e-12 {
        turn.inverse().transpose()
    } else {
        turn
    };
    let at = |local: Vec3| place.transform_point3(local);
    let facing = |local: Vec3| (upright * local).normalize_or_zero();
    let pushing = |local: Vec3| (turn * local).normalize_or_zero();
    let around = |u: f32| {
        let (sin, cos) = (u * TAU).sin_cos();
        Vec3::new(cos, 0.0, sin)
    };
    let usable = |n: f32, or: f32| if n.is_finite() { n } else { or };
    // Where the camera is for the shape, and with that which wall bends. A
    // shape that is turned inside out has its walls the other way round.
    let wall = |inside: &dyn Fn(Vec3) -> bool| {
        let known = turn.determinant().abs() > 1e-12;
        let within = known && inside(place.inverse().transform_point3(eye.position));
        if within == (turn.determinant() >= 0.0) {
            BENDS_BEHIND
        } else {
            BENDS_IN_FRONT
        }
    };
    match shape {
        EffectShape::Quad => {
            out.grid(look, (1, 1), |u, v| {
                let local = Vec3::new(u * 2.0 - 1.0, 0.0, v * 2.0 - 1.0);
                [at(local), facing(Vec3::Y), pushing(local)]
            });
            0
        }
        EffectShape::Ring { inner } => {
            let inner = usable(inner, 0.0).clamp(0.0, 1.0);
            out.grid(look, (64, 1), |u, v| {
                let out = around(u);
                [
                    at(out * (inner + (1.0 - inner) * v)),
                    facing(Vec3::Y),
                    pushing(out),
                ]
            });
            0
        }
        EffectShape::Sphere | EffectShape::Dome => {
            let (rows, lowest) = if shape == EffectShape::Dome {
                (8, 0.0)
            } else {
                (16, -PI * 0.5)
            };
            out.grid(look, (32, rows), |u, v| {
                let (high, level) = (lowest + (PI * 0.5 - lowest) * v).sin_cos();
                let local = around(u) * level + Vec3::Y * high;
                [at(local), facing(local), pushing(local)]
            });
            wall(&|eye| eye.length() < 1.0 && eye.y >= lowest.sin())
        }
        EffectShape::Tube { top } => {
            let top = usable(top, 1.0).clamp(0.0, 1000.0);
            out.grid(look, (32, 1), |u, v| {
                let out = around(u);
                let local = out * (1.0 + (top - 1.0) * v) + Vec3::Y * v;
                // A wall that leans in faces up a little.
                let normal = facing(out + Vec3::Y * (1.0 - top));
                [at(local), normal, pushing(out)]
            });
            wall(&|eye| {
                (0.0..=1.0).contains(&eye.y) && eye.with_y(0.0).length() < 1.0 + (top - 1.0) * eye.y
            })
        }
        EffectShape::Decal => {
            // A sheet close before the camera that covers the box as the camera
            // sees it. The shader looks through it at the world behind.
            let known = turn.determinant().abs() > 1e-12;
            let corner = |n: u32| {
                let side = |bit: u32| if n >> bit & 1 == 1 { 1.0 } else { -1.0 };
                at(Vec3::new(side(0), side(1), side(2))) - eye.position
            };
            let corners: Vec<Vec3> = (0..8).map(corner).collect();
            let deep = |c: &Vec3| c.dot(eye.forward);
            let before = corners.iter().filter(|c| deep(c) > eye.close).count();
            if !known || before == 0 {
                return DECAL;
            }
            // With a corner behind the camera, the box can be anywhere on the
            // screen: then the sheet is wider than any view.
            let wide = eye.close * 12.0;
            let (mut low, mut high) = (Vec2::splat(-wide), Vec2::splat(wide));
            if before == 8 {
                (low, high) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN));
                for corner in &corners {
                    let on = Vec2::new(corner.dot(eye.right), corner.dot(eye.up)) * eye.close
                        / deep(corner);
                    (low, high) = (low.min(on), high.max(on));
                }
                (low, high) = (low.max(Vec2::splat(-wide)), high.min(Vec2::splat(wide)));
            }
            out.grid(look, (1, 1), |u, v| {
                let on = low + (high - low) * Vec2::new(u, v);
                let position =
                    eye.position + eye.forward * eye.close + eye.right * on.x + eye.up * on.y;
                [position, Vec3::ZERO, Vec3::ZERO]
            });
            DECAL
        }
        EffectShape::Billboard => {
            let middle = place.w_axis.truncate();
            out.grid(look, (1, 1), |u, v| {
                // Seen by the camera: X to the right, Y up, Z towards it.
                let (x, y) = (u * 2.0 - 1.0, 1.0 - v * 2.0);
                let seen = turn * Vec3::new(x, y, 0.0);
                let position = middle + eye.right * seen.x + eye.up * seen.y - eye.forward * seen.z;
                let out = eye.right * x + eye.up * y;
                [position, out, out.normalize_or_zero()]
            });
            ROUND
        }
        EffectShape::Beam => {
            let (from, to) = (at(Vec3::ZERO), at(Vec3::Y));
            let half = turn.x_axis.length();
            out.grid(look, (1, 8), |u, v| {
                let middle = from.lerp(to, v);
                let side = (to - from)
                    .cross(eye.position - middle)
                    .try_normalize()
                    .unwrap_or(eye.right);
                let out = side * (u * 2.0 - 1.0);
                [middle + out * half, out, out]
            });
            ROUND
        }
    }
}

/// A point on the curve through `p[1]` and `p[2]` that also knows the two
/// beside them (Catmull-Rom): `t` from 0 at `p[1]` to 1 at `p[2]`.
fn curve(p: [Vec3; 4], t: f32) -> Vec3 {
    let (t2, t3) = (t * t, t * t * t);
    0.5 * (2.0 * p[1]
        + (p[2] - p[0]) * t
        + (2.0 * p[0] - 5.0 * p[1] + 4.0 * p[2] - p[3]) * t2
        + (3.0 * p[1] - p[0] - 3.0 * p[2] + p[3]) * t3)
}

/// The edges of a ribbon with more of them in between, so that a few points of
/// a fast swing give a curve and not corners.
pub(crate) fn smooth_ribbon(points: &[RibbonPoint]) -> Vec<RibbonPoint> {
    let spans = points.len().saturating_sub(1).max(1);
    let steps = (MOST_RIBBON_EDGES / spans).clamp(1, RIBBON_STEPS);
    let mut edges = Vec::with_capacity(spans * steps + 1);
    // Beyond the ends it goes on as it came: in the same bend, if there are
    // enough points to know one.
    let point = |i: isize| -> RibbonPoint {
        let last = points.len() as isize - 1;
        let beyond = |end: isize, step: isize| {
            let [first, second] = [end, end + step].map(|i| points[i as usize]);
            let third = points.get((end + 2 * step) as usize).filter(|_| last >= 2);
            let on = |of: fn(&RibbonPoint) -> Vec3| match third {
                Some(third) => of(&first) * 3.0 - of(&second) * 3.0 + of(third),
                None => of(&first) * 2.0 - of(&second),
            };
            RibbonPoint {
                a: on(|p| p.a),
                b: on(|p| p.b),
                along: first.along,
            }
        };
        if i < 0 {
            beyond(0, 1)
        } else if i > last {
            beyond(last, -1)
        } else {
            points[i as usize]
        }
    };
    for span in 0..spans as isize {
        let four = [span - 1, span, span + 1, span + 2].map(point);
        for step in 0..steps {
            let t = step as f32 / steps as f32;
            edges.push(RibbonPoint {
                a: curve(four.map(|p| p.a), t),
                b: curve(four.map(|p| p.b), t),
                along: four[1].along + (four[2].along - four[1].along) * t,
            });
        }
    }
    edges.push(points[points.len() - 1]);
    edges
}

fn ribbon_corners(out: &mut EffectGeometry, look: u32, points: &[RibbonPoint]) {
    let edges = smooth_ribbon(points);
    let first = out.vertices.len() as u32;
    let middle = |i: usize| (edges[i].a + edges[i].b) * 0.5;
    for (i, edge) in edges.iter().enumerate() {
        let (before, after) = (i.saturating_sub(1), (i + 1).min(edges.len() - 1));
        // Towards the newer end: the way that it went.
        let mut way = middle(before) - middle(after);
        if edges[before].along > edges[after].along {
            way = -way;
        }
        let way = way.normalize_or_zero();
        let normal = (edge.b - edge.a).cross(way).normalize_or_zero();
        for (position, v) in [(edge.a, 0.0), (edge.b, 1.0)] {
            out.vertices.push(EffectVertex {
                position,
                look,
                normal,
                u: edge.along,
                push: way,
                v,
            });
        }
    }
    // Two corners for each edge: the rows of `join` are the edges here.
    out.join(first, 1, edges.len() - 1);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera() -> Camera {
        Camera::look_at(Vec3::new(0.0, 2.0, 20.0), Vec3::ZERO)
    }

    fn built(list: &EffectList) -> EffectGeometry {
        let mut geometry = EffectGeometry::default();
        list.build(&camera(), |_, _| true, &mut geometry);
        geometry
    }

    fn one(shape: EffectShape, place: Mat4) -> EffectGeometry {
        let mut list = EffectList::default();
        list.add(shape, place, &EffectLook::default());
        built(&list)
    }

    const SHAPES: [EffectShape; 8] = [
        EffectShape::Quad,
        EffectShape::Billboard,
        EffectShape::Beam,
        EffectShape::Ring { inner: 0.4 },
        EffectShape::Ring { inner: 0.0 },
        EffectShape::Sphere,
        EffectShape::Dome,
        EffectShape::Tube { top: 0.3 },
    ];

    #[test]
    fn every_shape_has_whole_triangles_and_the_whole_picture() {
        for shape in SHAPES {
            let geometry = one(shape, Mat4::IDENTITY);
            let (vertices, indices) = (&geometry.vertices, &geometry.indices);
            assert!(!indices.is_empty() && indices.len() % 3 == 0, "{shape:?}");
            assert!(indices.iter().all(|i| (*i as usize) < vertices.len()));
            assert_eq!(geometry.draws[0].indices, 0..indices.len() as u32);
            for (name, of) in [("u", 0), ("v", 1)] {
                let values = vertices.iter().map(|vertex| [vertex.u, vertex.v][of]);
                let (low, high) = values.fold((f32::MAX, f32::MIN), |(low, high), n| {
                    (low.min(n), high.max(n))
                });
                assert_eq!((low, high), (0.0, 1.0), "{shape:?} {name}");
            }
            for vertex in vertices {
                assert!(vertex.position.is_finite() && vertex.position.length() < 1.5);
                assert!(vertex.normal.is_finite() && vertex.push.is_finite());
            }
        }
    }

    #[test]
    fn shapes_are_where_their_names_say() {
        let reach = |shape, place| {
            let vertices = one(shape, place).vertices;
            let (mut low, mut high) = (Vec3::MAX, Vec3::MIN);
            for vertex in &vertices {
                (low, high) = (low.min(vertex.position), high.max(vertex.position));
            }
            (low, high)
        };
        let near = |a: Vec3, b: Vec3| a.distance(b) < 1e-3;
        let (low, high) = reach(EffectShape::Quad, Mat4::IDENTITY);
        assert!(near(low, Vec3::new(-1.0, 0.0, -1.0)) && near(high, Vec3::new(1.0, 0.0, 1.0)));
        let (low, high) = reach(EffectShape::Ring { inner: 0.5 }, Mat4::IDENTITY);
        assert!(near(low, Vec3::new(-1.0, 0.0, -1.0)) && near(high, Vec3::new(1.0, 0.0, 1.0)));
        let (low, high) = reach(EffectShape::Sphere, Mat4::IDENTITY);
        assert!(near(low, -Vec3::ONE) && near(high, Vec3::ONE));
        let (low, high) = reach(EffectShape::Dome, Mat4::IDENTITY);
        assert!(near(low, Vec3::new(-1.0, 0.0, -1.0)) && near(high, Vec3::ONE));
        let (low, high) = reach(EffectShape::Tube { top: 2.0 }, Mat4::IDENTITY);
        assert!(near(low, Vec3::new(-2.0, 0.0, -2.0)) && near(high, Vec3::new(2.0, 1.0, 2.0)));

        // The inner edge of a ring is where v is 0, the top of a tube where it is 1.
        for vertex in one(EffectShape::Ring { inner: 0.25 }, Mat4::IDENTITY).vertices {
            let radius = vertex.position.length();
            assert!((radius - (0.25 + 0.75 * vertex.v)).abs() < 1e-4);
            assert_eq!(vertex.normal, Vec3::Y);
        }
        for vertex in one(EffectShape::Tube { top: 0.5 }, Mat4::IDENTITY).vertices {
            let radius = vertex.position.with_y(0.0).length();
            assert!((radius - (1.0 - 0.5 * vertex.v)).abs() < 1e-4);
            assert_eq!(vertex.position.y, vertex.v);
            assert!(
                vertex.normal.y > 0.0,
                "it leans in, so it faces up a little"
            );
        }
        // The transform makes it larger and puts it somewhere.
        let place =
            Mat4::from_translation(Vec3::new(5.0, 1.0, 0.0)) * Mat4::from_scale(Vec3::splat(3.0));
        let (low, high) = reach(EffectShape::Sphere, place);
        assert!(near(low, Vec3::new(2.0, -2.0, -3.0)) && near(high, Vec3::new(8.0, 4.0, 3.0)));
        // A flattened ball still has normals that stand on it.
        let flat = Mat4::from_scale(Vec3::new(4.0, 0.5, 4.0));
        for vertex in one(EffectShape::Sphere, flat).vertices {
            let local = vertex.position / Vec3::new(4.0, 0.5, 4.0);
            let expected = (local / Vec3::new(4.0, 0.5, 4.0)).normalize();
            assert!(vertex.normal.distance(expected) < 1e-3);
        }
    }

    /// Whether a place is in a box that has its sides along these ways, as far as
    /// some directions can tell.
    fn holds((middle, sides): (Vec3, &[Vec3]), place: Vec3) -> bool {
        let steps = || [-1.0, -0.5, 0.0, 0.5, 1.0].into_iter();
        steps().all(|x| {
            steps().all(|y| {
                steps().all(|z| {
                    let way = Vec3::new(x, y, z);
                    let reach: f32 = sides.iter().map(|side| side.dot(way).abs()).sum();
                    (place - middle).dot(way) <= reach + 1e-3
                })
            })
        })
    }

    #[test]
    fn the_box_that_is_tested_holds_every_corner() {
        let eye = Eye::of(&camera());
        let place = Mat4::from_scale_rotation_translation(
            Vec3::new(3.0, 5.0, -1.5),
            glam::Quat::from_rotation_z(0.8) * glam::Quat::from_rotation_x(2.0),
            Vec3::new(4.0, 1.0, -7.0),
        );
        for shape in SHAPES.into_iter().chain([
            EffectShape::Tube { top: 4.0 },
            EffectShape::Tube { top: f32::NAN },
        ]) {
            let (middle, sides) = shape_box(shape, &place, &eye);
            for vertex in one(shape, place).vertices {
                assert!(holds((middle, &sides), vertex.position), "{shape:?}");
            }
        }
        // Sharp turns, where the curve swings out the most, and a short one.
        let edge = |x: f32, y: f32| RibbonPoint {
            a: Vec3::new(x, y, 0.0),
            b: Vec3::new(x, y, 1.0),
            along: 0.0,
        };
        let turns = [(0.0, 0.0), (9.0, 1.0), (9.5, -8.0), (0.0, 0.5), (0.1, 7.0)];
        let points = turns.map(|(x, y)| edge(x, y));
        for points in [&points[..], &points[..3], &points[1..4], &points[..2]] {
            let (middle, sides) = ribbon_box(points);
            for edge in smooth_ribbon(points) {
                assert!(holds((middle, &sides), edge.a) && holds((middle, &sides), edge.b));
            }
        }
    }

    #[test]
    fn nothing_is_made_of_what_is_out_of_view() {
        use crate::render::Frustum;
        let camera = camera();
        let frustum = Frustum::new(camera.view_projection(16.0 / 9.0));
        let bending = EffectLook {
            distort: 0.5,
            ..EffectLook::default()
        };
        let mut list = EffectList::default();
        let shapes = SHAPES.into_iter().chain([EffectShape::Decal]);
        for shape in shapes.clone() {
            // Behind the camera and beside the view.
            for at in [Vec3::Z * 40.0, Vec3::X * 60.0] {
                list.add(shape, Mat4::from_translation(at), &bending);
            }
        }
        let behind = [0.0, 1.0].map(|x| RibbonPoint {
            a: Vec3::new(x, 0.0, 30.0),
            b: Vec3::new(x, 1.0, 30.0),
            along: x,
        });
        list.add_ribbon(&behind, &bending);
        let mut geometry = EffectGeometry::default();
        let seen = |middle, sides: &[Vec3]| frustum.touches_box(middle, sides);
        list.build(&camera, seen, &mut geometry);
        assert!(geometry.draws.is_empty() && geometry.vertices.is_empty());
        for shape in shapes.clone() {
            list.add(shape, Mat4::IDENTITY, &bending);
        }
        list.build(&camera, seen, &mut geometry);
        assert_eq!(geometry.draws.len(), shapes.count());
        assert_eq!(geometry.looks.len(), geometry.draws.len());
    }

    #[test]
    fn a_billboard_and_a_beam_face_the_camera() {
        let camera = camera();
        let ahead = (camera.target - camera.position).normalize();
        let place = Mat4::from_translation(Vec3::new(3.0, 1.0, -2.0))
            * Mat4::from_scale(Vec3::new(2.0, 0.5, 1.0));
        let vertices = one(EffectShape::Billboard, place).vertices;
        let middle = Vec3::new(3.0, 1.0, -2.0);
        for vertex in &vertices {
            assert!((vertex.position - middle).dot(ahead).abs() < 1e-4);
        }
        // Left to right on the screen is u, top to bottom v, and the scale its size.
        let right = ahead.cross(Vec3::Y).normalize();
        let corner = |u: f32, v: f32| vertices.iter().find(|x| x.u == u && x.v == v).unwrap();
        let across = corner(1.0, 0.0).position - corner(0.0, 0.0).position;
        let down = corner(0.0, 1.0).position - corner(0.0, 0.0).position;
        assert!(across.distance(right * 4.0) < 1e-3, "{across}");
        assert!((down.length() - 1.0).abs() < 1e-3 && down.y < 0.0);

        let place =
            Mat4::from_translation(Vec3::X * 2.0) * Mat4::from_scale(Vec3::new(0.25, 6.0, 1.0));
        let vertices = one(EffectShape::Beam, place).vertices;
        for vertex in &vertices {
            // On the line, or a quarter of a metre beside it, across the view.
            let on_line = Vec3::new(2.0, vertex.v * 6.0, 0.0);
            let beside = vertex.position - on_line;
            assert!((beside.length() - 0.25).abs() < 1e-3);
            assert!(beside.dot(Vec3::Y).abs() < 1e-3);
            assert!(beside.dot((camera.position - on_line).normalize()).abs() < 1e-3);
        }
    }

    #[test]
    fn what_is_far_comes_first() {
        let mut list = EffectList::default();
        for z in [3.0, -40.0, 10.0] {
            let place = Mat4::from_translation(Vec3::Z * z);
            list.add(EffectShape::Quad, place, &EffectLook::default());
        }
        let ribbon = |z: f32| {
            [0.0, 1.0].map(|x| RibbonPoint {
                a: Vec3::new(x, 0.0, z),
                b: Vec3::new(x, 1.0, z),
                along: x,
            })
        };
        list.add_ribbon(&ribbon(-5.0), &EffectLook::default());
        let geometry = built(&list);
        let depths: Vec<_> = geometry.draws.iter().map(|d| d.depth.round()).collect();
        assert!(depths.is_sorted_by(|a, b| a >= b), "{depths:?}");
        // The quad at -40, the ribbon, then the other two.
        let first = |draw: &EffectDraw| {
            geometry.vertices[geometry.indices[draw.indices.start as usize] as usize]
        };
        let along: Vec<_> = geometry.draws.iter().map(|d| first(d).position.z).collect();
        assert_eq!(along, [-41.0, -5.0, 2.0, 9.0]);
        // Each has its own look, and the triangles follow one another.
        let mut next = 0;
        for (number, draw) in geometry.draws.iter().enumerate() {
            assert_eq!(first(draw).look, number as u32);
            assert_eq!(draw.indices.start, next);
            next = draw.indices.end;
        }
        assert_eq!(next as usize, geometry.indices.len());
        assert_eq!(geometry.looks.len(), 4);
    }

    #[test]
    fn a_ribbon_becomes_a_curve_through_its_points() {
        // A quarter of a swing in three samples.
        let edge = |angle: f32| RibbonPoint {
            a: Vec3::new(angle.cos() * 0.3, 1.0, angle.sin() * 0.3),
            b: Vec3::new(angle.cos() * 1.3, 1.0, angle.sin() * 1.3),
            along: angle / (PI * 0.5),
        };
        let points = [0.0, PI * 0.25, PI * 0.5].map(edge);
        let edges = smooth_ribbon(&points);
        assert_eq!(edges.len(), 2 * RIBBON_STEPS + 1);
        // It goes through what was given.
        for (i, point) in points.iter().enumerate() {
            let found = edges[i * RIBBON_STEPS];
            assert!(found.a.distance(point.a) < 1e-5 && found.b.distance(point.b) < 1e-5);
            assert_eq!(found.along, point.along);
        }
        // In between, the tip stays close to the circle; straight lines would
        // cut 10 cm off it.
        let mut worst = 0.0f32;
        for pair in edges.windows(2) {
            assert!(pair[1].along > pair[0].along);
            let radius = pair[0].b.with_y(0.0).length();
            worst = worst.max((radius - 1.3).abs());
        }
        assert!(worst < 0.02, "{worst}");
        let straight = (points[0].b.lerp(points[1].b, 0.5)).with_y(0.0).length();
        assert!(1.3 - straight > 0.09);

        // Two points are one straight piece, and many are not made more.
        assert_eq!(smooth_ribbon(&points[..2]).len(), RIBBON_STEPS + 1);
        let many: Vec<_> = (0..2000).map(|i| edge(i as f32 * 1e-3)).collect();
        assert_eq!(smooth_ribbon(&many).len(), 2000);

        let mut list = EffectList::default();
        list.add_ribbon(&points, &EffectLook::default());
        let geometry = built(&list);
        assert_eq!(geometry.vertices.len(), edges.len() * 2);
        assert_eq!(geometry.indices.len(), (edges.len() - 1) * 6);
        for (i, vertex) in geometry.vertices.iter().enumerate() {
            assert_eq!(vertex.v, (i % 2) as f32, "from a to b");
            assert!((0.0..=1.0).contains(&vertex.u));
            assert!(vertex.normal.y.abs() > 0.99, "the swing is level");
        }
    }

    #[test]
    fn what_cannot_be_seen_is_left_out_and_broken_numbers_do_no_harm() {
        let mut list = EffectList::default();
        let look = EffectLook::default();
        list.add(EffectShape::Quad, Mat4::NAN, &look);
        list.add(
            EffectShape::Quad,
            Mat4::IDENTITY,
            &EffectLook {
                alpha: 0.0,
                ..look.clone()
            },
        );
        list.add(
            EffectShape::Quad,
            Mat4::IDENTITY,
            &EffectLook {
                dissolve: 1.0,
                ..look.clone()
            },
        );
        let point = RibbonPoint {
            a: Vec3::ZERO,
            b: Vec3::Y,
            along: 0.0,
        };
        list.add_ribbon(&[point], &look);
        list.add_ribbon(
            &[
                point,
                RibbonPoint {
                    a: Vec3::NAN,
                    ..point
                },
            ],
            &look,
        );
        assert!(list.is_empty());

        // Only bending what is behind it is something too.
        let lens = EffectLook {
            alpha: 0.0,
            distort: 0.5,
            ..look.clone()
        };
        list.add(EffectShape::Sphere, Mat4::IDENTITY, &lens);
        let broken = EffectLook {
            uv_scale: Vec2::NAN,
            color: Color::linear(f32::INFINITY, -1.0, 0.5),
            rim: f32::NAN,
            fade_u: [7.0, -1.0],
            softness: f32::NAN,
            ..look
        };
        list.add(
            EffectShape::Ring { inner: f32::NAN },
            Mat4::from_scale(Vec3::ZERO),
            &broken,
        );
        list.add(
            EffectShape::Tube { top: f32::INFINITY },
            Mat4::IDENTITY,
            &broken,
        );
        list.add(EffectShape::Beam, Mat4::from_scale(Vec3::ZERO), &broken);
        list.add_ribbon(&[point, point], &broken);
        let geometry = built(&list);
        assert_eq!(geometry.draws.len(), 5);
        assert_eq!(geometry.draws.iter().filter(|d| d.distorts).count(), 1);
        for vertex in &geometry.vertices {
            assert!(vertex.position.is_finite() && vertex.normal.is_finite());
            assert!(vertex.push.is_finite() && vertex.u.is_finite() && vertex.v.is_finite());
        }
        for look in &geometry.looks {
            let numbers = [
                look.color,
                look.uv,
                look.mask_uv,
                look.fade,
                look.dissolve,
                look.kind,
            ];
            assert!(numbers.iter().flatten().all(|n| n.is_finite()));
            assert!(look.fade.iter().all(|n| (0.0..=1.0).contains(n)));
        }
    }

    #[test]
    fn of_two_walls_the_one_that_faces_the_camera_bends() {
        let flags = |shape, place| {
            let mut list = EffectList::default();
            list.add(shape, place, &EffectLook::default());
            built(&list).looks[0].kind[3] as u32
        };
        let (near, far) = (BENDS_IN_FRONT, BENDS_BEHIND);
        // The camera is 20 m from the origin.
        let large = Mat4::from_scale(Vec3::splat(50.0));
        let tube = EffectShape::Tube { top: 1.0 };
        assert_eq!(flags(EffectShape::Sphere, Mat4::IDENTITY), near);
        assert_eq!(flags(EffectShape::Sphere, large), far);
        assert_eq!(flags(EffectShape::Dome, large), far);
        // Under the rim of the dome it is outside again.
        let above = Mat4::from_translation(Vec3::Y * 5.0) * large;
        assert_eq!(flags(EffectShape::Dome, above), near);
        assert_eq!(flags(tube, large), far);
        assert_eq!(flags(tube, above), near);
        let cone = Mat4::from_scale(Vec3::new(50.0, 2.5, 50.0));
        assert_eq!(flags(EffectShape::Tube { top: 0.0 }, cone), near);
        // Turned inside out, the inside faces out.
        let mirrored = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
        assert_eq!(flags(EffectShape::Sphere, mirrored), far);
        // What has one wall bends with it.
        for shape in [EffectShape::Quad, EffectShape::Ring { inner: 0.5 }] {
            assert_eq!(flags(shape, large), 0);
        }
    }

    #[test]
    fn the_look_says_what_the_shader_needs() {
        let mut list = EffectList::default();
        let look = EffectLook {
            color: Color {
                a: 0.5,
                ..Color::linear(2.0, 3.0, 4.0)
            },
            alpha: 0.5,
            blend: EffectBlend::Alpha,
            uv_scale: Vec2::new(2.0, -1.0),
            uv_offset: Vec2::new(0.25, 7.0),
            rim: -2.0,
            ..EffectLook::default()
        };
        list.add(EffectShape::Dome, Mat4::IDENTITY, &look);
        list.add(
            EffectShape::Billboard,
            Mat4::IDENTITY,
            &EffectLook::default(),
        );
        let geometry = built(&list);
        let dome = geometry.looks[0];
        assert_eq!(dome.color, [2.0, 3.0, 4.0, 0.25]);
        assert_eq!(dome.uv, [2.0, -1.0, 0.25, 7.0]);
        // Seen from outside, only its near wall bends.
        let outside = BENDS_IN_FRONT as f32;
        assert_eq!(
            (dome.dissolve[3], dome.kind[0], dome.kind[3]),
            (-2.0, 0.0, outside)
        );
        let billboard = geometry.looks[1];
        assert_eq!((billboard.kind[0], billboard.kind[3]), (1.0, ROUND as f32));
    }

    #[test]
    fn a_decal_is_a_sheet_before_the_camera_and_knows_its_box() {
        // A box 4 m wide and 1 m high, 10 m in front of the camera.
        let place = Mat4::from_scale_rotation_translation(
            Vec3::new(2.0, 0.5, 2.0),
            glam::Quat::IDENTITY,
            Vec3::new(0.0, 0.0, -10.0),
        );
        let camera = Camera {
            position: Vec3::ZERO,
            target: Vec3::NEG_Z,
            ..Camera::default()
        };
        let mut list = EffectList::default();
        list.add(EffectShape::Decal, place, &EffectLook::default());
        let mut geometry = EffectGeometry::default();
        list.build(&camera, |_, _| true, &mut geometry);
        assert_eq!(geometry.looks[0].kind[3], DECAL as f32);
        // The middle of the box is the middle of its own space, a corner is at 1.
        let rows = geometry.looks[0].decal;
        let into = |p: Vec3| rows.map(|row| glam::Vec4::from_array(row).dot(p.extend(1.0)));
        assert_eq!(into(Vec3::new(0.0, 0.0, -10.0)), [0.0, 0.0, 0.0]);
        assert_eq!(into(Vec3::new(2.0, 0.5, -8.0)), [1.0, 1.0, 1.0]);
        // The sheet is close before the camera and as wide as the box looks:
        // its nearest face is 8 m away and 2 m to each side.
        let close = camera.near * 1.5;
        assert_eq!(geometry.vertices.len(), 4);
        for vertex in &geometry.vertices {
            assert!((vertex.position.z + close).abs() < 1e-6, "{vertex:?}");
            assert!((vertex.position.x.abs() - 2.0 / 8.0 * close).abs() < 1e-6);
        }
        // From inside the box it covers every view.
        let within = Camera {
            position: Vec3::new(0.0, 0.2, -10.0),
            target: Vec3::new(0.0, 0.2, -11.0),
            ..Camera::default()
        };
        list.build(&within, |_, _| true, &mut geometry);
        let widest = geometry.vertices.iter().map(|v| v.position.x.abs());
        assert!(widest.fold(0.0, f32::max) > close * 10.0);
        // Behind the camera there is nothing of it.
        let away = Camera {
            position: Vec3::ZERO,
            target: Vec3::Z,
            ..Camera::default()
        };
        list.build(&away, |_, _| true, &mut geometry);
        assert!(geometry.vertices.is_empty());
    }
}
