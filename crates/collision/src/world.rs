use std::sync::Arc;

use gamedata::map::inland::Inland;
use gamedata::{sin_cos_degrees, MapDef, Obstacle, Terrain};
use parry2d::bounding_volume::Aabb;
use parry2d::math::Vector;
use parry2d::partitioning::{Bvh, BvhBuildStrategy};
use parry2d::query::PointQuery;
use parry2d::shape::{Ball, Cuboid};
use protocol::Vec3;

use crate::terrain::{blocked_cells, Wedge};
use crate::GROUND_Y;

/// Upper bound on the slide iterations of one step. Real steps need one to
/// four; running out only means the rest of the motion is dropped.
const MAX_ITERATIONS: usize = 32;

enum Shape {
    Box(Cuboid),
    Cylinder(Ball),
    Wedge(Wedge),
}

pub(crate) struct Solid {
    center: Vector,
    shape: Shape,
    /// Sine and cosine of the angle the shape is turned by; none if it lies
    /// along the axes.
    turn: Option<(f32, f32)>,
}

/// The nearest point of an obstacle seen from some position.
pub(crate) struct Contact {
    /// Signed distance to the surface; negative inside the obstacle.
    pub distance: f32,
    /// Unit vector pointing out of the obstacle.
    pub normal: Vector,
}

impl Solid {
    pub(crate) fn cuboid(low: Vector, high: Vector) -> Self {
        Self {
            center: (low + high) * 0.5,
            shape: Shape::Box(Cuboid::new((high - low) * 0.5)),
            turn: None,
        }
    }

    /// Half of the rectangle between two opposite corners: the half at
    /// `corner`.
    pub(crate) fn wedge(corner: Vector, opposite: Vector) -> Self {
        Self {
            center: (corner + opposite) * 0.5,
            shape: Shape::Wedge(Wedge::new((corner - opposite) * 0.5)),
            turn: None,
        }
    }

    fn new(obstacle: &Obstacle) -> Self {
        match obstacle {
            Obstacle::Box {
                center,
                half_extents,
                rotation,
                ..
            } => Self {
                center: Vector::new(center[0], center[1]),
                shape: Shape::Box(Cuboid::new(Vector::new(half_extents[0], half_extents[1]))),
                turn: (*rotation != 0.0).then(|| sin_cos_degrees(*rotation)),
            },
            Obstacle::Cylinder { center, radius, .. } => Self {
                center: Vector::new(center[0], center[1]),
                shape: Shape::Cylinder(Ball::new(*radius)),
                turn: None,
            },
        }
    }

    /// Of the rectangle along the axes around it.
    fn half_size(&self) -> Vector {
        let half = match &self.shape {
            Shape::Box(c) => c.half_extents,
            Shape::Cylinder(b) => Vector::new(b.radius, b.radius),
            Shape::Wedge(w) => w.half_size(),
        };
        let Some((sin, cos)) = self.turn.map(|(sin, cos)| (sin.abs(), cos.abs())) else {
            return half;
        };
        // A little more, so that rounding never leaves out a corner.
        Vector::new(
            half.x * cos + half.y * sin + 1e-3,
            half.x * sin + half.y * cos + 1e-3,
        )
    }

    fn contact(&self, p: Vector) -> Contact {
        let away = p - self.center;
        let Some((sin, cos)) = self.turn else {
            return self.local_contact(away);
        };
        let local = Vector::new(away.x * cos - away.y * sin, away.x * sin + away.y * cos);
        let Contact { distance, normal } = self.local_contact(local);
        let normal = Vector::new(
            normal.x * cos + normal.y * sin,
            normal.y * cos - normal.x * sin,
        );
        Contact { distance, normal }
    }

    /// The same around the origin and before turning.
    fn local_contact(&self, local: Vector) -> Contact {
        // `solid = false`: from inside, project to the nearest boundary.
        let projection = match &self.shape {
            Shape::Box(c) => c.project_local_point(local, false),
            Shape::Cylinder(b) => b.project_local_point(local, false),
            Shape::Wedge(w) => return w.contact(local),
        };
        let outward = if projection.is_inside {
            projection.point - local
        } else {
            local - projection.point
        };
        let length = outward.length();
        let distance = if projection.is_inside {
            -length
        } else {
            length
        };
        let normal = if length > 1e-9 {
            outward / length
        } else {
            self.outward_from_surface(local)
        };
        Contact { distance, normal }
    }

    /// Outward direction for a point exactly on the surface (or at the exact
    /// centre of a cylinder), where the projection gives no direction.
    fn outward_from_surface(&self, local: Vector) -> Vector {
        match &self.shape {
            Shape::Wedge(w) => w.contact(local).normal,
            Shape::Cylinder(_) => {
                let length = local.length();
                if length > 1e-9 {
                    local / length
                } else {
                    Vector::new(1.0, 0.0)
                }
            }
            Shape::Box(c) => {
                let depth_x = c.half_extents.x - local.x.abs();
                let depth_z = c.half_extents.y - local.y.abs();
                if depth_x <= depth_z {
                    Vector::new(1f32.copysign(local.x), 0.0)
                } else {
                    Vector::new(0.0, 1f32.copysign(local.y))
                }
            }
        }
    }
}

/// What stops somebody, see [`CollisionWorld::touched`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Touch {
    /// By its place in [`MapDef::obstacle`].
    Obstacle(usize),
    /// Ground that is too steep.
    Slope,
    /// Water that is too deep.
    Water,
    /// The edge of the map.
    Border,
}

/// The solid parts of one map: its border rectangle, its obstacles and the
/// ground that is too steep or too deep under water.
///
/// Immutable after construction; share it freely between threads.
pub struct CollisionWorld {
    min: Vector,
    max: Vector,
    spawn: Vector,
    /// The obstacles of the map in their order, and after them its ground.
    solids: Vec<Solid>,
    obstacles: usize,
    tree: Bvh,
    /// Gap kept between a moving circle and an obstacle, so that rounding
    /// can never put the circle inside it. Grows with the size of the
    /// coordinates because `f32` gets coarser.
    skin: f32,
    /// None: flat.
    terrain: Option<Arc<Terrain>>,
    inland: Arc<Inland>,
}

impl CollisionWorld {
    /// Builds the collision world of a map. `map` must have passed the
    /// validation in `gamedata::GameData::load`.
    pub fn new(map: &MapDef) -> Self {
        let mut solids: Vec<Solid> = map.obstacle.iter().map(Solid::new).collect();
        if let Some(terrain) = &map.terrain {
            solids.extend(blocked_cells(map, terrain));
        }
        let boxes: Vec<Aabb> = solids
            .iter()
            .map(|s| Aabb::from_half_extents(s.center, s.half_size()))
            .collect();
        let largest = [map.min[0], map.min[1], map.max[0], map.max[1]]
            .iter()
            .fold(0f32, |a, v| a.max(v.abs()));
        Self {
            min: Vector::new(map.min[0], map.min[1]),
            max: Vector::new(map.max[0], map.max[1]),
            spawn: Vector::new(map.spawn[0], map.spawn[1]),
            tree: Bvh::from_leaves(BvhBuildStrategy::default(), &boxes),
            solids,
            obstacles: map.obstacle.len(),
            skin: (largest * 2e-6).max(1e-3),
            terrain: map.terrain.clone(),
            inland: map.scene.inland.clone(),
        }
    }

    /// The height of the ground: 0 on a map without a height file.
    pub fn height_at(&self, x: f32, z: f32) -> f32 {
        match &self.terrain {
            Some(terrain) => terrain.heights().height_at(x, z),
            None => GROUND_Y,
        }
    }

    /// The point on the ground at `[x, z]`.
    pub fn ground_at(&self, [x, z]: [f32; 2]) -> Vec3 {
        Vec3::new(x, self.height_at(x, z), z)
    }

    /// The ground of the map, if it is not flat.
    pub fn terrain(&self) -> Option<&Terrain> {
        self.terrain.as_deref()
    }

    fn on_ground(&self, p: Vector) -> Vec3 {
        self.ground_at([p.x, p.y])
    }

    /// Moves a circle for one time step and returns its new position.
    ///
    /// The height of the result is that of the ground there. Slopes do not
    /// change the speed: it counts along the ground plane.
    ///
    /// * `position`: the current position (`y` is ignored).
    /// * `dir`: wanted direction `[x, z]`. Longer than 1 is shortened to 1;
    ///   shorter means slower. A non-finite component means no movement.
    /// * `speed` in metres per second, `radius` of the circle in metres, `dt`
    ///   in seconds.
    ///
    /// The circle slides along obstacles and the map border. Starting from a
    /// free position (see [`is_free`](Self::is_free)) the result is always
    /// free and at most `speed * dt` away, whatever the other arguments are.
    /// Starting from a position that is not free, the circle is first put on
    /// a free one with [`nearest_free`](Self::nearest_free). Only if the map
    /// has no free place at all for this radius is the map's spawn returned.
    pub fn step(&self, position: Vec3, dir: [f32; 2], speed: f32, radius: f32, dt: f32) -> Vec3 {
        let radius = usable_radius(radius);
        let start = match self.find_free(Vector::new(position.x, position.z), radius) {
            Some(p) => p,
            None => return self.on_ground(self.clamp(self.spawn, radius)),
        };
        self.on_ground(self.slide(start, self.wanted_motion(dir, speed, dt), radius))
    }

    /// Whether a circle of this radius fits at `position`: finite, completely
    /// inside the map and not overlapping any obstacle.
    pub fn is_free(&self, position: Vec3, radius: f32) -> bool {
        self.free(Vector::new(position.x, position.z), usable_radius(radius))
    }

    /// A free position at or close to `position`: the position itself if it
    /// is free, otherwise one found by pushing it out of what it overlaps, or
    /// by searching outwards. `None` if the search finds no room in the map.
    /// A non-finite position is treated as the map's spawn.
    ///
    /// The search is meant for rare events such as placing a player; it is
    /// cheap only when `position` is already free or barely blocked.
    pub fn nearest_free(&self, position: Vec3, radius: f32) -> Option<Vec3> {
        self.find_free(Vector::new(position.x, position.z), usable_radius(radius))
            .map(|p| self.on_ground(p))
    }

    /// Whether a circle can go from one free position straight to another
    /// without touching an obstacle or leaving the map.
    pub fn is_path_free(&self, from: Vec3, to: Vec3, radius: f32) -> bool {
        let radius = usable_radius(radius);
        let (from, to) = (Vector::new(from.x, from.z), Vector::new(to.x, to.z));
        // The map is convex: free ends mean the border is not crossed.
        if !self.free(from, radius) || !self.free(to, radius) {
            return false;
        }
        let (center, half) = ((from + to) * 0.5, (to - from).abs() * 0.5);
        let margin = Vector::new(radius + self.skin, radius + self.skin);
        let area = Aabb::from_half_extents(center, half + margin);
        let clear = self
            .solids_in(&area)
            .all(|s| passes(s, from, to - from, radius));
        clear
    }

    /// Whether there is nothing at all within a square around a position, so that every way inside
    /// of it is free. Cheaper than asking for each; false does not mean that one is blocked.
    pub(crate) fn is_open_around(&self, position: Vec3, reach: f32) -> bool {
        let p = Vector::new(position.x, position.z);
        let (low, high) = self.bounds(reach);
        let inside = p.x >= low.x && p.x <= high.x && p.y >= low.y && p.y <= high.y;
        let reach = reach + self.skin;
        let area = Aabb::from_half_extents(p, Vector::new(reach, reach));
        let open = inside && self.solids_in(&area).next().is_none();
        open
    }

    /// What a circle at a free position pushes against when it wants to go in
    /// the direction `dir`, as in [`step`](Self::step): of all it touches what
    /// is most in the way. `None`: nothing holds it up. To tell people; moving
    /// does not need it.
    pub fn touched(&self, position: Vec3, dir: [f32; 2], radius: f32) -> Option<Touch> {
        let radius = usable_radius(radius);
        let p = Vector::new(position.x, position.z);
        let motion = self.wanted_motion(dir, 1.0, 1.0);
        let length = motion.length();
        if length <= 1e-6 || !p.is_finite() {
            return None;
        }
        // Half a degree along a wall is not against it.
        let least = length * 0.01;
        // `slide` stops within two skins.
        let near = 3.0 * self.skin;
        let mut most: Option<(f32, Touch)> = None;
        let mut push = |approach: f32, touch: Touch| {
            if approach > least && most.is_none_or(|(before, _)| approach > before) {
                most = Some((approach, touch));
            }
        };
        let reach = radius + near;
        let area = Aabb::from_half_extents(p, Vector::new(reach, reach));
        for i in self.tree.intersect_aabb(&area).map(|i| i as usize) {
            let Some(solid) = self.solids.get(i) else {
                continue;
            };
            let contact = solid.contact(p);
            if contact.distance - radius > near {
                continue;
            }
            let touch = if i < self.obstacles {
                Touch::Obstacle(i)
            } else {
                self.kind_of_ground(p - contact.normal * contact.distance, contact.normal)
            };
            push(-motion.dot(contact.normal), touch);
        }
        let (lo, hi) = self.bounds(radius);
        for (gap, approach) in [
            (p.x - lo.x, -motion.x),
            (hi.x - p.x, motion.x),
            (p.y - lo.y, -motion.y),
            (hi.y - p.y, motion.y),
        ] {
            if gap <= near {
                push(approach, Touch::Border);
            }
        }
        most.map(|(_, touch)| touch)
    }

    /// Why the ground behind a point on the surface of a solid cannot be entered.
    fn kind_of_ground(&self, surface: Vector, normal: Vector) -> Touch {
        let Some(terrain) = &self.terrain else {
            return Touch::Slope;
        };
        let heights = terrain.heights();
        let cell = Vector::from(heights.position(1, 1)) - Vector::from(heights.position(0, 0));
        // At corners that are filled the cell itself is one that could be entered.
        let behind = [0.1, 0.5, 1.0].map(|part| surface - normal * (cell.length() * part));
        let deep = behind
            .iter()
            .map(|at| (at, heights.cell_at(at.to_array())))
            .map(|(at, [i, j])| {
                let deep = self.inland.is_cell_too_deep(terrain, i, j);
                let deep = deep || terrain.is_too_deep(at.x, at.y);
                (deep, deep || !terrain.is_cell_walkable(i, j))
            })
            .find(|(_, is_blocked)| *is_blocked)
            .is_some_and(|(is_deep, _)| is_deep);
        if deep {
            Touch::Water
        } else {
            Touch::Slope
        }
    }

    /// The displacement asked for, never longer than the map's diagonal.
    fn wanted_motion(&self, dir: [f32; 2], speed: f32, dt: f32) -> Vector {
        let valid = dir[0].is_finite() && dir[1].is_finite() && speed.is_finite() && dt.is_finite();
        if !valid || speed <= 0.0 || dt <= 0.0 {
            return Vector::ZERO;
        }
        // Scale down first: squaring huge components would overflow.
        let largest = dir[0].abs().max(dir[1].abs()).max(1.0);
        let mut direction = Vector::new(dir[0] / largest, dir[1] / largest);
        let length = direction.length();
        if largest > 1.0 || length > 1.0 {
            direction /= length;
        }
        let diagonal = (self.max - self.min).length();
        direction * (speed * dt).min(diagonal)
    }

    /// Conservative advancement with sliding. Obstacles are convex, so the
    /// line through the nearest point of one, perpendicular to its normal,
    /// separates it from us: moving up to that line is always safe, however
    /// long the motion, and nothing can be tunnelled through.
    fn slide(&self, start: Vector, mut motion: Vector, radius: f32) -> Vector {
        let reach = motion.length();
        if reach <= 0.0 {
            return start;
        }
        // Everything reachable in this step; sliding never lengthens it.
        let margin = reach + radius + 2.0 * self.skin;
        let area = Aabb::from_half_extents(start, Vector::new(margin, margin));
        let near: Vec<&Solid> = self.solids_in(&area).collect();

        let mut position = start;
        for _ in 0..MAX_ITERATIONS {
            // Only when needed: the round trip through `position` would add
            // rounding errors that turn a tangential motion into a wall.
            let target = position + motion;
            let clamped = self.clamp(target, radius);
            if clamped != target {
                motion = clamped - position;
            }
            let length = motion.length();
            if length <= 1e-7 {
                break;
            }
            let mut fraction = 1.0f32;
            let mut blocked: Option<(f32, f32, Vector)> = None;
            for solid in &near {
                let contact = solid.contact(position);
                let approach = -motion.dot(contact.normal);
                if approach <= length * 1e-6 {
                    continue;
                }
                let gap = contact.distance - radius;
                if gap <= 2.0 * self.skin {
                    if blocked.is_none_or(|(deepest, _, _)| approach > deepest) {
                        blocked = Some((approach, gap, contact.normal));
                    }
                } else {
                    fraction = fraction.min((gap - self.skin) / approach);
                }
            }
            if let Some((approach, gap, normal)) = blocked {
                // Touching: keep only the part along the surface, and back
                // off to the full skin if rounding has eaten into it. The
                // back-off is at most what was removed, so the motion never
                // gets longer.
                motion += normal * (approach + (self.skin - gap).clamp(0.0, approach));
                continue;
            }
            let candidate = position + motion * fraction;
            // Guards the guarantee of `step` against rounding: a position
            // that is not free is never returned.
            if !self.free(candidate, radius) {
                break;
            }
            position = candidate;
            motion *= 1.0 - fraction;
        }
        position
    }

    fn solids_in<'a>(&'a self, area: &'a Aabb) -> impl Iterator<Item = &'a Solid> + 'a {
        self.tree
            .intersect_aabb(area)
            .filter_map(|i| self.solids.get(i as usize))
    }

    /// Range of positions that keep the whole circle inside the map.
    fn bounds(&self, radius: f32) -> (Vector, Vector) {
        let r = Vector::new(radius, radius);
        (self.min + r, self.max - r)
    }

    fn clamp(&self, p: Vector, radius: f32) -> Vector {
        let (lo, hi) = self.bounds(radius);
        let axis = |v: f32, lo: f32, hi: f32| {
            if lo <= hi {
                v.clamp(lo, hi)
            } else {
                lo * 0.5 + hi * 0.5
            }
        };
        Vector::new(axis(p.x, lo.x, hi.x), axis(p.y, lo.y, hi.y))
    }

    fn free(&self, p: Vector, radius: f32) -> bool {
        let (lo, hi) = self.bounds(radius);
        // Written so that NaN fails.
        if !(p.x >= lo.x && p.x <= hi.x && p.y >= lo.y && p.y <= hi.y) {
            return false;
        }
        let reach = radius + self.skin;
        let area = Aabb::from_half_extents(p, Vector::new(reach, reach));
        let free = self.solids_in(&area).all(|s| {
            let distance = s.contact(p).distance;
            distance > 0.0 && distance >= radius
        });
        free
    }

    fn find_free(&self, p: Vector, radius: f32) -> Option<Vector> {
        if self.free(p, radius) {
            return Some(p);
        }
        let origin = self.clamp(if p.is_finite() { p } else { self.spawn }, radius);
        let pushed = self.push_out(origin, radius);
        if self.terrain.is_none() {
            return pushed.or_else(|| self.search_around(origin, radius));
        }
        // Steep ground consists of many solids: pushed out of one after the
        // other, one can end up far away although there is a place close by.
        let found = self.search_around(origin, radius);
        let distance = |p: &Vector| (*p - origin).length_squared();
        pushed
            .into_iter()
            .chain(found)
            .min_by(|a, b| distance(a).total_cmp(&distance(b)))
    }

    /// Repeatedly leaves the obstacle overlapped the most. Finds the closest
    /// place in the common case of overlapping a single obstacle.
    fn push_out(&self, mut p: Vector, radius: f32) -> Option<Vector> {
        for _ in 0..8 {
            if self.free(p, radius) {
                return Some(p);
            }
            let reach = radius + self.skin;
            let area = Aabb::from_half_extents(p, Vector::new(reach, reach));
            let deepest = self
                .solids_in(&area)
                .map(|s| s.contact(p))
                .min_by(|a, b| a.distance.total_cmp(&b.distance))?;
            p = self.clamp(
                p + deepest.normal * (radius + 1.5 * self.skin - deepest.distance),
                radius,
            );
        }
        None
    }

    /// Tries points on growing circles around `origin`, up to the far corner
    /// of the map.
    fn search_around(&self, origin: Vector, radius: f32) -> Option<Vector> {
        const RINGS: u32 = 256;
        const POINTS: u32 = 48;
        let diagonal = (self.max - self.min).length();
        for ring in 1..=RINGS {
            let distance = diagonal * ring as f32 / RINGS as f32;
            for point in 0..POINTS {
                let angle = std::f32::consts::TAU * point as f32 / POINTS as f32;
                let candidate = origin + Vector::new(angle.cos(), angle.sin()) * distance;
                if self.free(candidate, radius) {
                    return Some(candidate);
                }
            }
        }
        None
    }
}

/// Whether a circle moving by `motion` keeps clear of one obstacle. Advances
/// to the separating line of the nearest point, like `slide`.
fn passes(solid: &Solid, from: Vector, motion: Vector, radius: f32) -> bool {
    let mut travelled = 0.0f32;
    for _ in 0..MAX_ITERATIONS {
        let contact = solid.contact(from + motion * travelled);
        let gap = contact.distance - radius;
        let approach = -motion.dot(contact.normal);
        if gap < 0.0 {
            return false;
        }
        // Moving away from a convex obstacle, or arriving before touching.
        if approach <= 0.0 || gap >= approach * (1.0 - travelled) {
            return true;
        }
        if gap < 1e-4 {
            return false;
        }
        travelled += gap / approach;
    }
    false
}

fn usable_radius(radius: f32) -> f32 {
    if radius.is_finite() {
        radius.max(0.0)
    } else {
        0.0
    }
}
