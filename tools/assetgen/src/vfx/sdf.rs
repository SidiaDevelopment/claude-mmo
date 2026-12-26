//! Distances to lines and shapes, and the light a drawing of such lines gives.
//!
//! Drawings live in a square from -1 to 1 with **+Y up**. Angles of things
//! placed around the centre are measured from straight up, clockwise.

use std::f32::consts::TAU;

use engine::Vec2;

/// Half the width of the blend at the rim of a stroke: about one pixel of a
/// 1024 picture. The rest of the anti-aliasing is done by supersampling.
const RIM: f32 = 0.0012;

pub fn smoothstep(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The point on the unit circle at `angle` from straight up, clockwise.
pub fn direction(angle: f32) -> Vec2 {
    Vec2::new(angle.sin(), angle.cos())
}

/// `p` seen from a frame turned so that [`direction`]`(angle)` is +Y: y is
/// then the distance outwards along that direction, x the distance sideways.
pub fn to_sector(p: Vec2, angle: f32) -> Vec2 {
    let (sin, cos) = angle.sin_cos();
    Vec2::new(p.x * cos - p.y * sin, p.x * sin + p.y * cos)
}

/// `p` in the frame of the nearest of `count` evenly spaced directions (the
/// first one at `turn`), and which one that is.
pub fn fold(p: Vec2, count: usize, turn: f32) -> (Vec2, usize) {
    let step = TAU / count as f32;
    let nearest = ((p.x.atan2(p.y) - turn) / step).round();
    let index = (nearest as i64).rem_euclid(count as i64) as usize;
    (to_sector(p, turn + nearest * step), index)
}

pub fn segment(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let along = b - a;
    let t = ((p - a).dot(along) / along.length_squared().max(1e-12)).clamp(0.0, 1.0);
    (p - a - along * t).length()
}

/// Distance to a piece of a circle line. Angles in degrees, counter-clockwise
/// from +X, `from` below `to`.
pub fn arc(p: Vec2, center: Vec2, radius: f32, from: f32, to: f32) -> f32 {
    let v = p - center;
    let angle = v.y.atan2(v.x).to_degrees();
    if (angle - from).rem_euclid(360.0) <= to - from {
        return (v.length() - radius).abs();
    }
    let end = |degrees: f32| {
        let (sin, cos) = degrees.to_radians().sin_cos();
        (v - Vec2::new(cos, sin) * radius).length()
    };
    end(from).min(end(to))
}

/// Signed distance to a spike along +Y of a sector frame: `half` wide at
/// `base`, a point at `tip`.
pub fn spike(local: Vec2, base: f32, tip: f32, half: f32) -> f32 {
    let (left, right) = (Vec2::new(-half, base), Vec2::new(half, base));
    let point = Vec2::new(0.0, tip);
    let rim = segment(local, left, right)
        .min(segment(local, right, point))
        .min(segment(local, point, left));
    let along = (local.y - tip) / (base - tip);
    let within = (0.0..=1.0).contains(&along) && local.x.abs() <= half * along;
    if within {
        -rim
    } else {
        rim
    }
}

/// Signed distance to a diamond around the origin, `half.x` and `half.y` to
/// its points.
pub fn diamond(p: Vec2, half: Vec2) -> f32 {
    let p = p.abs();
    let rim = segment(p, Vec2::new(half.x, 0.0), Vec2::new(0.0, half.y));
    if p.x / half.x + p.y / half.y <= 1.0 {
        -rim
    } else {
        rim
    }
}

/// How strokes shine beyond their rim: two layers of (brightness at the rim,
/// distance over which it falls to a third).
#[derive(Debug, Clone, Copy)]
pub struct Glow {
    pub near: (f32, f32),
    pub far: (f32, f32),
}

/// Crisp lines with a faint halo.
pub const CRISP: Glow = Glow {
    near: (0.34, 0.011),
    far: (0.13, 0.04),
};

/// A drawing: the signed distance to the rim of the nearest stroke.
pub struct Ink {
    distance: f32,
    p: Vec2,
}

impl Ink {
    pub fn new(p: Vec2) -> Self {
        Self {
            distance: f32::INFINITY,
            p,
        }
    }

    /// A stroke `half` wide to each side of a line `distance` away.
    pub fn stroke(&mut self, distance: f32, half: f32) {
        self.distance = self.distance.min(distance - half);
    }

    /// A filled shape, by its signed distance.
    pub fn fill(&mut self, signed: f32) {
        self.distance = self.distance.min(signed);
    }

    /// Wipes everything drawn so far inside a disc.
    pub fn clear_disc(&mut self, center: Vec2, radius: f32) {
        self.distance = self.distance.max(radius - (self.p - center).length());
    }

    pub fn ring(&mut self, radius: f32, half: f32) {
        self.stroke((self.p.length() - radius).abs(), half);
    }

    pub fn circle(&mut self, center: Vec2, radius: f32, half: f32) {
        self.stroke(((self.p - center).length() - radius).abs(), half);
    }

    pub fn disc(&mut self, center: Vec2, radius: f32) {
        self.fill((self.p - center).length() - radius);
    }

    pub fn line(&mut self, a: Vec2, b: Vec2, half: f32) {
        self.stroke(segment(self.p, a, b), half);
    }

    /// The outline joining every `skip`-th of `count` points on a circle:
    /// `skip` 1 is a polygon, 2 of 5 a pentagram, 2 of 6 a hexagram.
    pub fn star(&mut self, count: usize, skip: usize, radius: f32, turn: f32, half: f32) {
        let corner = |i: usize| direction(turn + TAU * i as f32 / count as f32) * radius;
        for i in 0..count {
            self.line(corner(i), corner(i + skip), half);
        }
    }

    /// `count` straight marks pointing at the centre, from `inner` to `outer`.
    pub fn ticks(&mut self, count: usize, turn: f32, inner: f32, outer: f32, half: f32) {
        let (local, _) = fold(self.p, count, turn);
        let mark = segment(local, Vec2::new(0.0, inner), Vec2::new(0.0, outer));
        self.stroke(mark, half);
    }

    /// `count` filled dots on a circle.
    pub fn dots(&mut self, count: usize, turn: f32, at: f32, radius: f32) {
        let (local, _) = fold(self.p, count, turn);
        self.fill((local - Vec2::new(0.0, at)).length() - radius);
    }

    /// `count` spikes, `half` wide at `base` and pointed at `tip`.
    pub fn spikes(&mut self, count: usize, turn: f32, base: f32, tip: f32, half: f32) {
        let (local, _) = fold(self.p, count, turn);
        self.fill(spike(local, base, tip, half));
    }

    /// `count` pieces of a circle line, each reaching `half_angle` to both
    /// sides of its direction.
    pub fn arcs(&mut self, count: usize, turn: f32, radius: f32, half_angle: f32, half: f32) {
        let (local, _) = fold(self.p, count, turn);
        let mark = if local.x.atan2(local.y).abs() <= half_angle {
            (local.length() - radius).abs()
        } else {
            (Vec2::new(local.x.abs(), local.y) - direction(half_angle) * radius).length()
        };
        self.stroke(mark, half);
    }

    /// `count` small circle lines on a circle.
    pub fn circles(&mut self, count: usize, turn: f32, at: f32, radius: f32, half: f32) {
        let (local, _) = fold(self.p, count, turn);
        self.stroke(((local - Vec2::new(0.0, at)).length() - radius).abs(), half);
    }

    /// `count` filled diamonds on a circle, `half.y` long towards the centre.
    pub fn diamonds(&mut self, count: usize, turn: f32, at: f32, half: Vec2) {
        let (local, _) = fold(self.p, count, turn);
        self.fill(diamond(local - Vec2::new(0.0, at), half));
    }

    /// `count` filled crescents on a circle, all open towards the same side:
    /// a disc of `radius` with a disc of `bite.1` at `bite.0` from its centre
    /// taken out.
    pub fn crescents(&mut self, count: usize, turn: f32, at: f32, radius: f32, bite: (Vec2, f32)) {
        let (local, _) = fold(self.p, count, turn);
        let from_centre = local - Vec2::new(0.0, at);
        let moon = from_centre.length() - radius;
        let shadow = (from_centre - bite.0).length() - bite.1;
        self.fill(moon.max(-shadow));
    }

    /// 0 to 1: full inside the strokes, the halo around them.
    pub fn light(&self, glow: Glow) -> f32 {
        let cover = 1.0 - smoothstep(-RIM, RIM, self.distance);
        let away = self.distance.max(0.0);
        let halo =
            glow.near.0 * (-away / glow.near.1).exp() + glow.far.0 * (-away / glow.far.1).exp();
        cover + (1.0 - cover) * halo.min(1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fold_finds_the_nearest_direction() {
        let (local, index) = fold(direction(TAU / 4.0) * 0.5, 4, 0.0);
        assert_eq!(index, 1);
        assert!(local.x.abs() < 1e-5 && (local.y - 0.5).abs() < 1e-5);
        let (_, index) = fold(direction(-0.1), 12, 0.0);
        assert_eq!(index, 0);
        let (_, index) = fold(direction(-0.4), 12, 0.0);
        assert_eq!(index, 11);
    }

    #[test]
    fn arc_ends_where_it_is_told() {
        let center = Vec2::ZERO;
        // On the arc.
        assert!(arc(Vec2::new(0.0, 1.0), center, 1.0, 0.0, 180.0) < 1e-5);
        // Opposite the arc: the nearest point is an end, one unit away at least.
        assert!((arc(Vec2::new(0.0, -1.0), center, 1.0, 0.0, 180.0) - 2f32.sqrt()).abs() < 1e-4);
    }

    #[test]
    fn a_stroke_is_bright_inside_and_fades_outside() {
        let mut ink = Ink::new(Vec2::new(0.5, 0.0));
        ink.ring(0.5, 0.01);
        assert!(ink.light(CRISP) > 0.99);
        let mut near = Ink::new(Vec2::new(0.53, 0.0));
        near.ring(0.5, 0.01);
        let mut far = Ink::new(Vec2::new(0.8, 0.0));
        far.ring(0.5, 0.01);
        assert!(near.light(CRISP) < 0.4 && near.light(CRISP) > far.light(CRISP));
        assert!(far.light(CRISP) < 0.01);
    }
}
