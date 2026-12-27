//! The handles on what is chosen: arrows to move it, a ring to turn it, a square to make
//! it larger. They have the same size in the window however far away they are.

use engine::egui::{pos2, Color32, Painter, Pos2, Shape, Stroke};
use engine::{Ray, Vec2, Vec3};

use super::camera::Lens;
use super::shapes::Place;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    #[default]
    Move,
    Turn,
    Scale,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    /// Along both axes of the ground.
    Ground,
    X,
    Z,
    Lift,
    Turn,
    Scale,
}

/// How far a pull goes at a time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Snap {
    pub on: bool,
    /// Metres.
    pub grid: f32,
    /// Degrees.
    pub angle: f32,
}

impl Default for Snap {
    fn default() -> Self {
        Self {
            on: true,
            grid: 0.5,
            angle: 15.0,
        }
    }
}

impl Snap {
    pub fn place(&self, at: Place) -> Place {
        at.map(|v| self.metres(v))
    }

    fn metres(&self, value: f32) -> f32 {
        rounded(value, self.grid, self.on)
    }

    fn degrees(&self, value: f32) -> f32 {
        rounded(value, self.angle, self.on)
    }
}

fn rounded(value: f32, step: f32, on: bool) -> f32 {
    if on && step > 0.0 {
        (value / step).round() * step
    } else {
        value
    }
}

/// What a pull has changed since it began.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pulled {
    By(Place),
    /// Metres up.
    Lift(f32),
    /// Degrees.
    Turn(f32),
    Factor(f32),
}

const ARM: f32 = 88.0;
const RING: f32 = 74.0;
/// How close the mouse has to be, in points.
const NEAR: f32 = 8.0;
const RED: Color32 = Color32::from_rgb(226, 82, 70);
const GREEN: Color32 = Color32::from_rgb(120, 200, 84);
const BLUE: Color32 = Color32::from_rgb(76, 140, 240);
const YELLOW: Color32 = Color32::from_rgb(250, 206, 70);

pub fn pos(at: Vec2) -> Pos2 {
    pos2(at.x, at.y)
}

/// The handles around a place on the map.
#[derive(Clone, Copy, Debug)]
pub struct Gizmo {
    pub at: Vec3,
    pub tool: Tool,
    /// Whether there is anything among the chosen that can be lifted.
    pub lifts: bool,
}

impl Gizmo {
    fn metres(&self, lens: &Lens, points: f32) -> f32 {
        points / lens.scale_at(self.at)
    }

    fn arms(&self) -> Vec<(Handle, Vec3, Color32)> {
        let mut arms = vec![(Handle::X, Vec3::X, RED), (Handle::Z, Vec3::Z, BLUE)];
        if self.lifts {
            arms.push((Handle::Lift, Vec3::Y, GREEN));
        }
        arms
    }

    fn ring(&self, lens: &Lens) -> Vec<Vec2> {
        let radius = self.metres(lens, RING);
        let points = (0..=64).filter_map(|i| {
            let (sin, cos) = (std::f32::consts::TAU * i as f32 / 64.0).sin_cos();
            lens.on_window(self.at + Vec3::new(sin, 0.0, cos) * radius)
        });
        points.collect()
    }

    /// The corners of the square between the arms.
    fn square(&self, lens: &Lens) -> Option<[Vec2; 4]> {
        let (near, far) = (self.metres(lens, 14.0), self.metres(lens, 36.0));
        let corners = [(near, near), (far, near), (far, far), (near, far)];
        let corners = corners.map(|(x, z)| lens.on_window(self.at + Vec3::new(x, 0.0, z)));
        let [Some(a), Some(b), Some(c), Some(d)] = corners else {
            return None;
        };
        Some([a, b, c, d])
    }

    /// The handle under the mouse.
    pub fn hit(&self, lens: &Lens, mouse: Vec2) -> Option<Handle> {
        let middle = lens.on_window(self.at)?;
        match self.tool {
            Tool::Move => {
                if self.square(lens).is_some_and(|s| in_square(mouse, &s)) {
                    return Some(Handle::Ground);
                }
                let arms = self.arms().into_iter().filter_map(|(handle, way, _)| {
                    let end = lens.on_window(self.at + way * self.metres(lens, ARM))?;
                    // An arm that points at the eye is no arm.
                    (end.distance(middle) > 12.0)
                        .then(|| (handle, to_line(mouse, middle.lerp(end, 0.15), end)))
                });
                let nearest = arms.min_by(|a, b| a.1.total_cmp(&b.1));
                let arm = nearest.filter(|(_, away)| *away < NEAR).map(|(h, _)| h);
                arm.or((mouse.distance(middle) < NEAR).then_some(Handle::Ground))
            }
            Tool::Turn => {
                let ring = self.ring(lens);
                let away = ring.windows(2).map(|w| to_line(mouse, w[0], w[1]));
                let on = away.min_by(f32::total_cmp).is_some_and(|away| away < NEAR);
                on.then_some(Handle::Turn)
            }
            Tool::Scale => {
                let end = lens.on_window(self.at + Vec3::Y * self.metres(lens, ARM * 0.8));
                let on = |at: Option<Vec2>| at.is_some_and(|at| mouse.distance(at) < 13.0);
                (on(Some(middle)) || on(end)).then_some(Handle::Scale)
            }
        }
    }

    /// `active`: the handle that is held or under the mouse.
    pub fn draw(&self, painter: &Painter, lens: &Lens, active: Option<Handle>) {
        let Some(middle) = lens.on_window(self.at) else {
            return;
        };
        let color = |handle, usual| {
            if active == Some(handle) {
                YELLOW
            } else {
                usual
            }
        };
        // A dark line around each, so that they are seen on every ground.
        let line = |from: Vec2, to: Vec2, color: Color32| {
            let shade = Stroke::new(5.5, Color32::from_black_alpha(120));
            painter.line_segment([pos(from), pos(to)], shade);
            painter.line_segment([pos(from), pos(to)], Stroke::new(3.0, color));
        };
        match self.tool {
            Tool::Move => {
                if let Some(square) = self.square(lens) {
                    let color = color(Handle::Ground, Color32::from_rgb(236, 226, 190));
                    let fill = color.gamma_multiply(0.45);
                    let points = square.map(pos).to_vec();
                    let edge = Stroke::new(1.5, color);
                    painter.add(Shape::convex_polygon(points, fill, edge));
                }
                for (handle, way, usual) in self.arms() {
                    let Some(end) = lens.on_window(self.at + way * self.metres(lens, ARM)) else {
                        continue;
                    };
                    let color = color(handle, usual);
                    line(middle, end, color);
                    let ahead = (end - middle).normalize_or_zero();
                    let aside = Vec2::new(-ahead.y, ahead.x);
                    if end.distance(middle) > 12.0 {
                        let head = [end + ahead * 12.0, end + aside * 7.0, end - aside * 7.0];
                        let edge = Stroke::new(1.0, Color32::from_black_alpha(140));
                        let head = head.map(pos).to_vec();
                        painter.add(Shape::convex_polygon(head, color, edge));
                    }
                }
            }
            Tool::Turn => {
                let points: Vec<Pos2> = self.ring(lens).into_iter().map(pos).collect();
                let color = color(Handle::Turn, GREEN);
                let shade = Stroke::new(6.0, Color32::from_black_alpha(120));
                painter.add(Shape::line(points.clone(), shade));
                painter.add(Shape::line(points, Stroke::new(3.0, color)));
            }
            Tool::Scale => {
                let color = color(Handle::Scale, YELLOW);
                if let Some(end) = lens.on_window(self.at + Vec3::Y * self.metres(lens, ARM * 0.8))
                {
                    line(middle, end, color);
                    square(painter, end, 7.0, color);
                }
                square(painter, middle, 7.0, color);
            }
        }
    }

    /// Takes hold of a handle.
    pub fn hold(&self, handle: Handle, lens: &Lens, mouse: Vec2) -> Hold {
        Hold {
            handle,
            at: self.at,
            grabbed: value(handle, self.at, lens, mouse).unwrap_or_default(),
        }
    }
}

pub fn square(painter: &Painter, at: Vec2, half: f32, color: Color32) {
    let rect =
        engine::egui::Rect::from_center_size(pos(at), engine::egui::vec2(half * 2.0, half * 2.0));
    painter.rect_filled(rect.expand(1.5), 2.0, Color32::from_black_alpha(150));
    painter.rect_filled(rect, 1.5, color);
}

/// A handle that is held.
#[derive(Clone, Copy, Debug)]
pub struct Hold {
    pub handle: Handle,
    /// Where the handles were when it was taken hold of.
    at: Vec3,
    grabbed: Vec2,
}

/// How far along a line the mouse is.
fn along(ray: &Ray, from: Vec3, way: Vec3) -> Option<f32> {
    // The point of the line that is nearest to the ray.
    let across = way.cross(ray.direction);
    let size = across.length_squared();
    if size < 1e-4 {
        return None;
    }
    let away = (ray.origin - from).cross(ray.direction).dot(across) / size;
    (away.abs() < 4000.0).then_some(away)
}

/// Where the mouse is, as the handle sees it.
fn value(handle: Handle, at: Vec3, lens: &Lens, mouse: Vec2) -> Option<Vec2> {
    let ray = lens.ray(mouse);
    match handle {
        Handle::X => Some(Vec2::new(along(&ray, at, Vec3::X)?, 0.0)),
        Handle::Z => Some(Vec2::new(0.0, along(&ray, at, Vec3::Z)?)),
        Handle::Lift => Some(Vec2::new(along(&ray, at, Vec3::Y)?, 0.0)),
        Handle::Ground | Handle::Turn => {
            let hit = ray.intersect_ground(at.y)?;
            let away = Vec2::new(hit.x - at.x, hit.z - at.z);
            (away.length() < 4000.0).then_some(away)
        }
        Handle::Scale => Some(mouse),
    }
}

impl Hold {
    /// What the mouse has done to it, from the beginning. `yaw`: the direction of what is
    /// turned, if it is only one: then its direction snaps, and not how far it is turned.
    pub fn pulled(
        &self,
        lens: &Lens,
        mouse: Vec2,
        snap: &Snap,
        yaw: Option<f32>,
    ) -> Option<Pulled> {
        let now = value(self.handle, self.at, lens, mouse)?;
        let by = now - self.grabbed;
        let to = |axis: f32, by: f32| {
            if by == 0.0 {
                0.0
            } else {
                snap.metres(axis + by) - axis
            }
        };
        Some(match self.handle {
            Handle::X => Pulled::By([to(self.at.x, by.x), 0.0]),
            Handle::Z => Pulled::By([0.0, to(self.at.z, by.y)]),
            Handle::Ground => Pulled::By([to(self.at.x, by.x), to(self.at.z, by.y)]),
            Handle::Lift => Pulled::Lift(rounded(by.x, snap.grid * 0.2, snap.on)),
            Handle::Turn => {
                // 0 is +z, as for everything on a map.
                let angle = |v: Vec2| v.x.atan2(v.y).to_degrees();
                let turned = angle(now) - angle(self.grabbed);
                Pulled::Turn(match yaw {
                    Some(yaw) => snap.degrees(yaw + turned) - yaw,
                    None => snap.degrees(turned),
                })
            }
            Handle::Scale => {
                // To the right and up is larger.
                let factor = ((by.x - by.y) / 140.0).exp();
                Pulled::Factor(rounded(factor, 0.05, snap.on).max(0.05))
            }
        })
    }
}

/// From a point to a piece of a line.
pub fn to_line(at: Vec2, from: Vec2, to: Vec2) -> f32 {
    let way = to - from;
    let part = (at - from).dot(way) / way.length_squared().max(1e-6);
    at.distance(from + way * part.clamp(0.0, 1.0))
}

fn in_square(at: Vec2, corners: &[Vec2; 4]) -> bool {
    let next = corners.iter().cycle().skip(1);
    let sides = corners
        .iter()
        .zip(next)
        .map(|(a, b)| (*b - *a).perp_dot(at - *a));
    let sides: Vec<f32> = sides.collect();
    sides.iter().all(|s| *s >= 0.0) || sides.iter().all(|s| *s <= 0.0)
}

#[cfg(test)]
mod tests {
    use super::super::camera::View;
    use super::*;
    use crate::effects::Room;

    fn lens() -> Lens {
        let room = Room::whole(1920.0, 1080.0);
        let view = View {
            look_at: Vec3::new(5.0, 1.0, 5.0),
            distance: 25.0,
            angle: 0.0,
            pitch: 50.0,
            top: None,
        };
        Lens::new(view.camera(&room), &room)
    }

    fn gizmo(tool: Tool) -> Gizmo {
        Gizmo {
            at: Vec3::new(5.2, 1.0, 5.0),
            tool,
            lifts: true,
        }
    }

    const FREE: Snap = Snap {
        on: false,
        grid: 0.5,
        angle: 15.0,
    };

    #[test]
    fn an_arrow_moves_along_its_axis_only() {
        let (lens, gizmo) = (lens(), gizmo(Tool::Move));
        let grab = lens.on_window(gizmo.at + Vec3::X * 1.2).unwrap();
        assert_eq!(gizmo.hit(&lens, grab), Some(Handle::X));
        let hold = gizmo.hold(Handle::X, &lens, grab);
        let to = lens.on_window(gizmo.at + Vec3::new(4.5, 0.0, 0.0)).unwrap();
        let Some(Pulled::By([x, z])) = hold.pulled(&lens, to, &FREE, None) else {
            panic!("nothing was moved");
        };
        assert!((x - 3.3).abs() < 0.02 && z == 0.0, "{x} {z}");
        // On the grid the place is a round one, not the way there.
        let snap = Snap { on: true, ..FREE };
        let snapped = hold.pulled(&lens, to, &snap, None);
        assert!(matches!(snapped, Some(Pulled::By([x, _])) if (5.2 + x - 8.5).abs() < 1e-4));
        // Without a pull it stays where it is, on the grid or not.
        let still = hold.pulled(&lens, grab, &snap, None);
        assert_eq!(still, Some(Pulled::By([0.0, 0.0])));
    }

    #[test]
    fn the_square_moves_over_the_ground_and_the_green_arrow_lifts() {
        let (lens, gizmo) = (lens(), gizmo(Tool::Move));
        let square = gizmo.square(&lens).unwrap();
        let grab = (square[0] + square[2]) / 2.0;
        assert_eq!(gizmo.hit(&lens, grab), Some(Handle::Ground));
        let hold = gizmo.hold(Handle::Ground, &lens, grab);
        let from = lens.ray(grab).intersect_ground(1.0).unwrap();
        let to = lens.on_window(from + Vec3::new(-2.0, 0.0, 3.0)).unwrap();
        let Some(Pulled::By([x, z])) = hold.pulled(&lens, to, &FREE, None) else {
            panic!("nothing was moved");
        };
        assert!((x + 2.0).abs() < 0.02 && (z - 3.0).abs() < 0.02, "{x} {z}");
        let grab = lens.on_window(gizmo.at + Vec3::Y * 1.5).unwrap();
        assert_eq!(gizmo.hit(&lens, grab), Some(Handle::Lift));
        let hold = gizmo.hold(Handle::Lift, &lens, grab);
        let to = lens.on_window(gizmo.at + Vec3::Y * 3.5).unwrap();
        let lifted = hold.pulled(&lens, to, &FREE, None);
        assert!(matches!(lifted, Some(Pulled::Lift(up)) if (up - 2.0).abs() < 0.02));
    }

    #[test]
    fn a_turn_snaps_to_directions() {
        let (lens, gizmo) = (lens(), gizmo(Tool::Turn));
        let radius = gizmo.metres(&lens, RING);
        let on = |degrees: f32| {
            let (sin, cos) = degrees.to_radians().sin_cos();
            let place = gizmo.at + Vec3::new(sin, 0.0, cos) * radius;
            lens.on_window(place).unwrap()
        };
        assert_eq!(gizmo.hit(&lens, on(0.0)), Some(Handle::Turn));
        let hold = gizmo.hold(Handle::Turn, &lens, on(0.0));
        let turned = |snap: &Snap, yaw| hold.pulled(&lens, on(40.0), snap, yaw);
        assert!(matches!(turned(&FREE, None), Some(Pulled::Turn(d)) if (d - 40.0).abs() < 0.1));
        let snap = Snap { on: true, ..FREE };
        assert_eq!(turned(&snap, None), Some(Pulled::Turn(45.0)));
        // One thing that looks to 7 degrees looks to 45 afterwards.
        assert_eq!(turned(&snap, Some(7.0)), Some(Pulled::Turn(38.0)));
    }

    #[test]
    fn scaling_goes_up_and_down() {
        let (lens, gizmo) = (lens(), gizmo(Tool::Scale));
        let grab = lens.on_window(gizmo.at).unwrap();
        assert_eq!(gizmo.hit(&lens, grab), Some(Handle::Scale));
        let hold = gizmo.hold(Handle::Scale, &lens, grab);
        let factor = |by: Vec2| match hold.pulled(&lens, grab + by, &FREE, None) {
            Some(Pulled::Factor(factor)) => factor,
            other => panic!("{other:?}"),
        };
        assert_eq!(factor(Vec2::ZERO), 1.0);
        assert!(factor(Vec2::new(60.0, 0.0)) > 1.3 && factor(Vec2::new(0.0, 60.0)) < 0.7);
    }
}
