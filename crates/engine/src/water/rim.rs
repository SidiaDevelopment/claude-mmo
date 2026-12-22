//! Keeps the sea out of boats. Their floor lies little above the calm surface or
//! even below it, so that the waves would show inside.

use glam::{Vec2, Vec3};

use crate::MeshData;

/// How close to the outline something belongs to the rim, in metres.
const NEAR: f32 = 0.06;

/// The opening of a boat, for [`Context::keep_dry`](crate::Context::keep_dry): the
/// points of its rim in order. For hulls that bulge outwards everywhere when seen
/// from above, as boats do. Only what is higher than the origin of the model counts,
/// which is best on the water line; oars and nets that hang over the rim should be
/// models of their own.
pub fn boat_rim(boat: &MeshData) -> Vec<Vec3> {
    let above = boat.vertices.iter().map(|v| Vec3::from(v.position));
    let above: Vec<Vec3> = above.filter(|v| v.is_finite() && v.y > 0.0).collect();
    let mut flat: Vec<Vec2> = above.iter().map(|v| Vec2::new(v.x, v.z)).collect();
    flat.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    flat.dedup_by(|a, b| a.distance_squared(*b) < 1e-6);
    if flat.len() < 3 {
        return Vec::new();
    }
    // Andrew's monotone chain, along one side and back along the other.
    let mut outline: Vec<Vec2> = Vec::new();
    for points in [flat.clone(), flat.into_iter().rev().collect()] {
        let begin = outline.len();
        for point in points {
            while let [.., a, b] = outline[begin..] {
                if (b - a).perp_dot(point - b) > 0.0 {
                    break;
                }
                outline.pop();
            }
            outline.push(point);
        }
        outline.pop();
    }
    let rim = outline.iter().map(|at| {
        let near = above
            .iter()
            .filter(|v| Vec2::new(v.x, v.z).distance_squared(*at) < NEAR * NEAR);
        Vec3::new(at.x, near.map(|v| v.y).fold(0.0, f32::max), at.y)
    });
    rim.collect()
}

/// Triangles that close an opening. The middle is as low as the lowest place of the
/// rim: whoever looks over the boat sees the water behind it.
pub(crate) fn lid(rim: &[Vec3]) -> impl Iterator<Item = Vec3> + '_ {
    let count = rim.len().max(1) as f32;
    let mut middle = rim.iter().sum::<Vec3>() / count;
    middle.y = rim.iter().map(|v| v.y).fold(f32::INFINITY, f32::min);
    let next = rim.iter().cycle().skip(1);
    rim.iter()
        .zip(next)
        .flat_map(move |(a, b)| [middle, *a, *b])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rim_goes_around_the_boat_at_its_height() {
        // With a mast, and a keel that is wider than the rim.
        let boat = MeshData::cuboid(Vec3::new(1.6, 0.5, 4.0));
        let mast = MeshData::cuboid(Vec3::new(0.1, 3.0, 0.1));
        let keel = MeshData::cuboid(Vec3::new(3.0, 0.1, 9.0));
        let mut all = boat;
        all.append(&mast);
        all.append(&keel.transformed(glam::Mat4::from_translation(Vec3::NEG_Y)));
        let rim = boat_rim(&all);
        assert_eq!(rim.len(), 4, "{rim:?}");
        for point in &rim {
            assert_eq!((point.x.abs(), point.y, point.z.abs()), (0.8, 0.5, 2.0));
        }
        let lid: Vec<Vec3> = lid(&rim).collect();
        assert_eq!(lid.len(), 12);
        let area: f32 = lid
            .as_chunks::<3>()
            .0
            .iter()
            .map(|[a, b, c]| (*b - *a).cross(*c - *a).length() * 0.5)
            .sum();
        assert!((area - 6.4).abs() < 1e-4, "{area}");
        assert!(boat_rim(&MeshData::default()).is_empty());
    }
}
