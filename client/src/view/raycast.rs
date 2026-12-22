//! Rays against upright boxes and cylinders: for keeping the camera out of
//! obstacles and for clicking on things.

use engine::{Ray, Vec3};
use gamedata::Obstacle;

/// Distance along the ray to an upright cylinder from `base` (centre of its
/// bottom), 0 if the ray starts inside.
pub fn cylinder(ray: &Ray, base: Vec3, radius: f32, height: f32) -> Option<f32> {
    let o = ray.origin - base;
    let d = ray.direction;
    // Where the ray is inside the infinitely tall cylinder.
    let a = d.x * d.x + d.z * d.z;
    let c = o.x * o.x + o.z * o.z - radius * radius;
    let side = if a < 1e-9 {
        if c > 0.0 {
            return None;
        }
        (f32::NEG_INFINITY, f32::INFINITY)
    } else {
        let b = o.x * d.x + o.z * d.z;
        let discriminant = b * b - a * c;
        if discriminant < 0.0 {
            return None;
        }
        let root = discriminant.sqrt();
        ((-b - root) / a, (-b + root) / a)
    };
    overlap(&[side, slab(o.y, d.y, 0.0, height)?])
}

/// Distance along the ray to an axis-aligned box, 0 if it starts inside.
pub fn cuboid(ray: &Ray, min: Vec3, max: Vec3) -> Option<f32> {
    let (o, d) = (ray.origin, ray.direction);
    overlap(&[
        slab(o.x, d.x, min.x, max.x)?,
        slab(o.y, d.y, min.y, max.y)?,
        slab(o.z, d.z, min.z, max.z)?,
    ])
}

pub fn obstacle(ray: &Ray, obstacle: &Obstacle) -> Option<f32> {
    match obstacle {
        Obstacle::Box {
            center: [x, z],
            half_extents: [hx, hz],
            height,
        } => cuboid(
            ray,
            Vec3::new(x - hx, 0.0, z - hz),
            Vec3::new(x + hx, *height, z + hz),
        ),
        Obstacle::Cylinder {
            center: [x, z],
            radius,
            height,
        } => cylinder(ray, Vec3::new(*x, 0.0, *z), *radius, *height),
    }
}

/// Distance to the first obstacle on the ray.
pub fn first_obstacle(ray: &Ray, obstacles: &[Obstacle]) -> Option<f32> {
    obstacles
        .iter()
        .filter_map(|o| obstacle(ray, o))
        .min_by(f32::total_cmp)
}

/// The part of the ray between two parallel planes.
fn slab(origin: f32, direction: f32, min: f32, max: f32) -> Option<(f32, f32)> {
    if direction.abs() < 1e-9 {
        return (min..=max)
            .contains(&origin)
            .then_some((f32::NEG_INFINITY, f32::INFINITY));
    }
    let (a, b) = ((min - origin) / direction, (max - origin) / direction);
    Some((a.min(b), a.max(b)))
}

fn overlap(parts: &[(f32, f32)]) -> Option<f32> {
    let enter = parts.iter().map(|p| p.0).fold(0.0, f32::max);
    let leave = parts.iter().map(|p| p.1).fold(f32::INFINITY, f32::min);
    (enter <= leave).then_some(enter)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ray(origin: [f32; 3], direction: [f32; 3]) -> Ray {
        Ray {
            origin: origin.into(),
            direction: Vec3::from(direction).normalize(),
        }
    }

    #[test]
    fn cylinder_from_all_sides() {
        let hit = |r: Ray| cylinder(&r, Vec3::new(5.0, 0.0, 0.0), 1.0, 2.0);
        let near = |a: Option<f32>, b: f32| a.is_some_and(|a| (a - b).abs() < 1e-4);
        assert!(near(hit(ray([0., 1., 0.], [1., 0., 0.])), 4.0));
        assert!(
            near(hit(ray([5., 9., 0.], [0., -1., 0.])), 7.0),
            "from above"
        );
        assert!(near(hit(ray([5., 1., 0.], [0., 0., 1.])), 0.0), "inside");
        assert_eq!(hit(ray([0., 3., 0.], [1., 0., 0.])), None, "over it");
        assert_eq!(hit(ray([0., 1., 0.], [-1., 0., 0.])), None, "behind");
        assert_eq!(hit(ray([0., 1., 2.], [1., 0., 0.])), None, "beside");
    }

    #[test]
    fn box_and_nearest_obstacle() {
        let wall = Obstacle::Box {
            center: [0.0, 10.0],
            half_extents: [2.0, 1.0],
            height: 3.0,
        };
        let tree = Obstacle::Cylinder {
            center: [0.0, 5.0],
            radius: 1.0,
            height: 6.0,
        };
        let north = ray([0., 1., 0.], [0., 0., 1.]);
        assert!((obstacle(&north, &wall).unwrap() - 9.0).abs() < 1e-4);
        assert!((first_obstacle(&north, &[wall, tree]).unwrap() - 4.0).abs() < 1e-4);
        assert_eq!(first_obstacle(&north, &[]), None);
    }
}
