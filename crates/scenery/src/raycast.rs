//! Rays against upright boxes and cylinders: for keeping the camera out of
//! obstacles and for clicking on things.

use engine::{MeshData, Ray, Vec3};
use gamedata::Obstacle;

/// Obstacles go down to here, below the lowest ground.
const BOTTOM: f32 = -100.0;
/// Metres between two looks at the ground along a ray. Hills are far wider.
const STEP: f32 = 1.0;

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

/// A direction as something sees it that is turned by `degrees`, counted as in
/// the map file (and as `collision` does it).
pub fn unturned(v: Vec3, degrees: f32) -> Vec3 {
    if degrees == 0.0 {
        return v;
    }
    let (sin, cos) = gamedata::sin_cos_degrees(degrees);
    Vec3::new(v.x * cos - v.z * sin, v.y, v.x * sin + v.z * cos)
}

/// `height`: of its top, from height 0.
pub fn obstacle(ray: &Ray, obstacle: &Obstacle) -> Option<f32> {
    match obstacle {
        Obstacle::Box {
            center: [x, z],
            half_extents: [hx, hz],
            height,
            rotation,
        } => {
            if misses(ray, *x, *z, hx.hypot(*hz)) {
                return None;
            }
            // As the box sees it, which stands along the axes around the origin.
            let from = ray.origin - Vec3::new(*x, 0.0, *z);
            let turned = Ray {
                origin: unturned(from, *rotation),
                direction: unturned(ray.direction, *rotation),
            };
            cuboid(
                &turned,
                Vec3::new(-hx, BOTTOM, -hz),
                Vec3::new(*hx, *height, *hz),
            )
        }
        Obstacle::Cylinder {
            center: [x, z],
            radius,
            height,
        } => cylinder(ray, Vec3::new(*x, BOTTOM, *z), *radius, *height - BOTTOM),
    }
}

/// Whether the ray passes a circle around x and z, however high. Quickly told, for a
/// town has hundreds of boxes and every name asks for all of them.
fn misses(ray: &Ray, x: f32, z: f32, radius: f32) -> bool {
    let (x, z) = (x - ray.origin.x, z - ray.origin.z);
    let (along_x, along_z) = (ray.direction.x, ray.direction.z);
    let length = along_x.hypot(along_z);
    // A little more, so that rounding never loses one that is touched.
    let radius = radius + 0.01;
    if length < 1e-4 {
        return x.hypot(z) > radius;
    }
    let aside = (x * along_z - z * along_x).abs();
    let ahead = x * along_x + z * along_z;
    aside > radius * length || ahead < -radius * length
}

/// Distance to the first obstacle on the ray.
pub fn first_obstacle(ray: &Ray, obstacles: &[Obstacle]) -> Option<f32> {
    obstacles
        .iter()
        .filter_map(|o| obstacle(ray, o))
        .min_by(f32::total_cmp)
}

/// Distance along the ray, up to `reach`, to where it goes into the ground.
/// `height`: that of the ground at x and z.
pub fn ground(ray: &Ray, reach: f32, height: impl Fn(f32, f32) -> f32) -> Option<f32> {
    let below = |distance: f32| {
        let at = ray.origin + ray.direction * distance;
        at.y < height(at.x, at.z)
    };
    let steps = (1..).map(|i| i as f32 * STEP).take_while(|d| *d < reach);
    let mut inside = steps.chain([reach]).find(|d| below(*d))?;
    let mut outside = (inside - STEP).max(0.0);
    for _ in 0..8 {
        let middle = (inside + outside) / 2.0;
        if below(middle) {
            inside = middle;
        } else {
            outside = middle;
        }
    }
    Some(inside)
}

/// Distance along the ray, in lengths of its direction, to the first face of a shape, from
/// either side.
pub fn first_face(ray: &Ray, shape: &MeshData) -> Option<f32> {
    let corner = |i: u32| Some(Vec3::from(shape.vertices.get(i as usize)?.position));
    let hit = |&[a, b, c]: &[u32; 3]| {
        let a = corner(a)?;
        let (along, aside) = (corner(b)? - a, corner(c)? - a);
        let across = ray.direction.cross(aside);
        let size = along.dot(across);
        if size.abs() < 1e-12 {
            return None;
        }
        let from = ray.origin - a;
        let u = from.dot(across) / size;
        let over = from.cross(along);
        let v = ray.direction.dot(over) / size;
        let distance = aside.dot(over) / size;
        (u >= 0.0 && v >= 0.0 && u + v <= 1.0 && distance > 0.0).then_some(distance)
    };
    let faces = shape.indices.as_chunks::<3>().0.iter();
    faces.filter_map(hit).min_by(f32::total_cmp)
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
    fn no_box_that_is_hit_is_passed_over() {
        let block = Obstacle::Box {
            center: [3.0, -2.0],
            half_extents: [2.0, 0.4],
            height: 3.0,
            rotation: 33.0,
        };
        let (mut hits, mut passed) = (0, 0);
        for i in 0..4000 {
            let turn = i as f32 * 2.399;
            let from = [(i % 13) as f32 - 6.0, 1.0, (i % 17) as f32 - 9.0];
            let ray = ray(from, [turn.sin(), (i % 5) as f32 * 0.4 - 0.8, turn.cos()]);
            let hit = obstacle(&ray, &block).is_some();
            hits += u32::from(hit);
            // The same without the short cut, by a circle that is far too large.
            let origin = unturned(ray.origin - Vec3::new(3.0, 0.0, -2.0), 33.0);
            let direction = unturned(ray.direction, 33.0);
            let turned = Ray { origin, direction };
            let (low, high) = (Vec3::new(-2.0, BOTTOM, -0.4), Vec3::new(2.0, 3.0, 0.4));
            assert_eq!(hit, cuboid(&turned, low, high).is_some(), "{ray:?}");
            passed += u32::from(misses(&ray, 3.0, -2.0, 2.04));
        }
        assert!(hits > 100 && passed > 1000, "{hits} {passed}");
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
            rotation: 0.0,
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

    #[test]
    fn a_turned_box_is_hit_where_feet_stop() {
        // Long and thin, and turned: the same corners as in the collision world.
        for rotation in [30.0f32, 90.0, 140.0, -20.0] {
            let wall = Obstacle::Box {
                center: [3.0, 10.0],
                half_extents: [4.0, 0.5],
                height: 3.0,
                rotation,
            };
            // +x turned by a yaw goes to (cos, -sin).
            let (sin, cos) = rotation.to_radians().sin_cos();
            let (along, across) = (Vec3::new(cos, 0.0, -sin), Vec3::new(sin, 0.0, cos));
            let middle = Vec3::new(3.0, 1.0, 10.0);
            let hit = |from: Vec3, to: Vec3| {
                let direction = (to - from).normalize();
                obstacle(
                    &Ray {
                        origin: from,
                        direction,
                    },
                    &wall,
                )
            };
            let near = |hit: Option<f32>, d: f32| hit.is_some_and(|h| (h - d).abs() < 1e-3);
            assert!(near(hit(middle + along * 9.0, middle), 5.0), "{rotation}");
            assert!(near(hit(middle + across * 9.0, middle), 8.5), "{rotation}");
            let past = along * 4.2;
            assert_eq!(hit(middle + past + across * 9.0, middle + past), None);
        }
    }

    #[test]
    fn a_hill_is_in_the_way() {
        // Rises from z = 10 on by 1 in 2.
        let hill = |_: f32, z: f32| ((z - 10.0) * 0.5).max(0.0);
        let level = ray([0., 2., 0.], [0., 0., 1.]);
        assert!((ground(&level, 50.0, hill).unwrap() - 14.0).abs() < 0.01);
        assert_eq!(ground(&level, 13.5, hill), None, "in front of it");
        assert_eq!(ground(&ray([0., 2., 0.], [0., 1., 1.]), 50.0, hill), None);
        let down = ground(&ray([0., 2., 0.], [0., -1., 0.]), 2.5, hill);
        assert!((down.unwrap() - 2.0).abs() < 0.01);
    }
}
