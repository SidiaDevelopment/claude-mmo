//! The places that the caller gives an effect: where it is, and where its
//! target, the ends of a blade and so on are.

use engine::{Mat4, Quat, Vec3};

/// A place with an orientation. Y is up for it, as for everything.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub position: Vec3,
    pub rotation: Quat,
}

impl Default for Point {
    fn default() -> Self {
        Self::at(Vec3::ZERO)
    }
}

impl Point {
    /// Standing upright at this place.
    pub fn at(position: Vec3) -> Self {
        Self {
            position,
            rotation: Quat::IDENTITY,
        }
    }

    pub fn new(position: Vec3, rotation: Quat) -> Self {
        Self { position, rotation }
    }

    /// Place and turn of a transform, such as that of a bone; its scale is
    /// not used.
    pub fn from_mat4(transform: Mat4) -> Self {
        let (_, rotation, position) = transform.to_scale_rotation_translation();
        if position.is_finite() && rotation.is_finite() {
            Self::new(position, rotation.normalize())
        } else {
            Self::default()
        }
    }

    /// On the way from this one to the other.
    pub(crate) fn towards(self, to: Self, part: f32) -> Self {
        Self {
            position: self.position.lerp(to.position, part),
            rotation: self.rotation.slerp(to.rotation, part),
        }
    }

    /// A place that is `offset` away along its axes, or along those of the
    /// world.
    pub(crate) fn offset(self, offset: Vec3, upright: bool) -> Vec3 {
        if upright {
            self.position + offset
        } else {
            self.position + self.rotation * offset
        }
    }
}

/// The points of one playing effect by their names. `origin` is always there.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Points {
    origin: Point,
    named: Vec<(String, Point)>,
}

impl Points {
    /// With the origin upright at this place.
    pub fn at(position: Vec3) -> Self {
        Self::new(Point::at(position))
    }

    pub fn new(origin: Point) -> Self {
        Self {
            origin,
            named: Vec::new(),
        }
    }

    /// With one more: `Points::at(caster).with("target", Point::at(enemy))`.
    pub fn with(mut self, name: &str, point: Point) -> Self {
        self.set(name, point);
        self
    }

    /// Sets or moves a point; `"origin"` is the origin.
    pub fn set(&mut self, name: &str, point: Point) {
        if name == "origin" {
            self.origin = point;
        } else if let Some(known) = self.named.iter_mut().find(|(known, _)| known == name) {
            known.1 = point;
        } else {
            self.named.push((name.to_owned(), point));
        }
    }

    pub fn origin(&self) -> Point {
        self.origin
    }

    pub fn get(&self, name: &str) -> Option<Point> {
        if name == "origin" {
            return Some(self.origin);
        }
        let found = self.named.iter().find(|(known, _)| known == name);
        found.map(|(_, point)| *point)
    }

    /// The names besides `origin`.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.named.iter().map(|(name, _)| name.as_str())
    }
}
