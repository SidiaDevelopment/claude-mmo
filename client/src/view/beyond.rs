//! What lies beyond the ground and the forest of the plan, for whoever sees
//! farther than those reach. Nobody gets there, and the light computation knows
//! nothing about it: it is not in the dump, and its light is taken from what
//! lies next to it.

use engine::{MeshData, Vec2};
use gamedata::MapDef;

use super::dressing::Placed;
use super::ground::{self, Floor, BLOCK};
use super::layout::Layout;
use super::plan::{Object, Role};
use super::props::Textures;
use super::{forest, plan};

/// The world ends this far outside the playable area.
const END: f32 = 236.0;
/// Trees on each square metre. As dense as the last ones of the plan would be
/// without the gaps that nobody can look through from here.
const TREES: f32 = 0.0055;
/// The light map of the outer ground is repeated in strips of this many metres
/// along its edge, forwards and backwards. A multiple of [`BLOCK`], and less than
/// the distance to the inner ground, where that light map is empty.
const STRIP: f32 = 60.0;

/// Ground around `floor`, which is the outer one. It is lit with the same light
/// map.
pub fn ground(textures: &Textures, map: &MapDef, layout: &Layout, floor: &Floor) -> MeshData {
    let first = ((Vec2::from(map.min) - END) / BLOCK).floor();
    let last = ((Vec2::from(map.max) + END) / BLOCK).ceil();
    let (columns, rows) = ((last.x - first.x) as u32 + 1, (last.y - first.y) as u32 + 1);
    let mut mesh = MeshData::default();
    for iz in 0..rows {
        for ix in 0..columns {
            let block = (first.x as i32 + ix as i32, first.y as i32 + iz as i32);
            let at = ground::corner_of(block);
            let shades = ground::shades(layout, at);
            let color = ground::blend(&shades, Vec2::ZERO);
            let mut vertex = floor.vertex(at, color, ground::covers(layout, at));
            let lit_like = folded(at, floor);
            vertex.lightmap_uv = floor.vertex(lit_like, color, [0.0; 2]).lightmap_uv;
            vertex.tangent = ground::TANGENT;
            layout.land.raise(&mut vertex);
            mesh.vertices.push(vertex);
            let inside = floor.contains(at + BLOCK / 2.0);
            let sea = layout.coast.is_some_and(|c| at.y >= c.edge);
            if !inside && !sea && ix + 1 < columns && iz + 1 < rows {
                let a = iz * columns + ix;
                let quad = ground::two_triangles(a, a + 1, a + columns, a + columns + 1);
                mesh.indices.extend(quad);
            }
        }
    }
    mesh.textured(ground::material(textures, ground::has_cliffs(layout)))
}

/// The place on the floor whose light is the light of `at`: the same on it, and
/// without a step at its edge.
fn folded(at: Vec2, floor: &Floor) -> Vec2 {
    let fold = |at: f32, from: f32, size: f32| {
        let beyond = (from - at).max(at - from - size);
        if beyond <= 0.0 {
            return at;
        }
        let along = beyond.rem_euclid(2.0 * STRIP);
        let back = along.min(2.0 * STRIP - along);
        if at < from {
            from + back
        } else {
            from + size - back
        }
    };
    Vec2::new(
        fold(at.x, floor.corner.x, floor.size.x),
        fold(at.y, floor.corner.y, floor.size.y),
    )
}

/// Trees that go on where the forest of the plan ends.
pub fn trees(map: &MapDef, layout: &Layout) -> Vec<Object> {
    let mut random = layout.random(9);
    let (min, max) = (Vec2::from(map.min), Vec2::from(map.max));
    let size = max - min + 2.0 * END;
    let count = (size.x * size.y * TREES) as usize;
    let mut trees: Vec<Placed> = Vec::new();
    for _ in 0..count {
        let at = Vec2::new(
            random.range(min.x - END, max.x + END),
            random.range(min.y - END, max.y + END),
        );
        let what = random.unit();
        let scale = 1.0 + 0.8 * random.unit();
        let (yaw, light) = (random.angle(), random.range(0.82, 1.1));
        let outside = (min - at).max(at - max).max_element();
        let close = |other: &Placed| other.at.distance(at) < 1.3 * (other.scale + scale);
        if outside < plan::SURROUNDINGS + 2.0 || trees.iter().any(close) {
            continue;
        }
        trees.push(Placed {
            prop: forest::kind(layout, at, what),
            at,
            lift: 0.0,
            yaw,
            scale,
            light,
        });
    }
    let object = |(i, tree): (usize, &Placed)| Object {
        id: format!("beyond-{i}"),
        prop: tree.prop,
        role: Role::Forest,
        transform: tree.transform(&layout.land),
        at: tree.at,
        lift: 0.0,
        scale: tree.scale,
        light: tree.light,
    };
    let trees = trees.iter().enumerate().map(object);
    trees.filter(|tree| layout.keeps(tree)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::testing;

    #[test]
    fn the_ground_goes_on_around_that_of_the_plan() {
        let data = testing::lands();
        let textures = Textures::load(&testing::assets()).unwrap();
        for map in data.maps.values() {
            let layout = testing::layout(map);
            let [_, outer] = ground::create(&textures, map, &layout, plan::SURROUNDINGS);
            let floor = &outer.floor;
            let mesh = ground(&textures, map, &layout, floor);
            mesh.validate().unwrap();
            let mut area = 0.0;
            for triangle in mesh.indices.as_chunks::<3>().0 {
                let corners = triangle.map(|i| mesh.vertices[i as usize]);
                let [a, b, c] = corners.map(|v| Vec2::new(v.position[0], v.position[2]));
                assert!(!floor.contains((a + b + c) / 3.0));
                area += (b - a).perp_dot(c - a).abs() / 2.0;
                for v in corners {
                    let uv = Vec2::from(v.lightmap_uv);
                    assert!(uv.cmpge(Vec2::ZERO).all() && uv.cmple(Vec2::ONE).all());
                    // Never where the light map is that of the other ground.
                    let lit = floor.corner + uv * floor.size;
                    let depth = (lit - floor.corner).min(floor.corner + floor.size - lit);
                    assert!(depth.min_element() <= STRIP + 0.1);
                }
            }
            let (lo, hi) = mesh.bounds().unwrap();
            // Vertices beyond the coast stay unused.
            let end = layout.coast.map_or(hi.z, |c| c.edge);
            let hole = end.min(floor.corner.y + floor.size.y) - floor.corner.y;
            let expected = (hi.x - lo.x) * (end - lo.z) - floor.size.x * hole;
            assert!((area - expected).abs() < 1.0, "{area} of {expected}");
            assert!(lo.x < map.min[0] - 230.0 && lo.z < map.min[1] - 230.0);
        }
    }

    #[test]
    fn the_light_has_no_step_at_the_edge() {
        let floor = Floor {
            corner: Vec2::new(-100.0, -80.0),
            size: Vec2::new(200.0, 160.0),
            paved: Vec::new(),
        };
        let at = |x, z| folded(Vec2::new(x, z), &floor);
        assert_eq!(at(20.0, 30.0), Vec2::new(20.0, 30.0));
        assert_eq!(at(-100.0, 80.0), Vec2::new(-100.0, 80.0));
        assert_eq!(at(-104.0, 0.0), Vec2::new(-96.0, 0.0));
        assert_eq!(
            at(0.0, 80.0 + 1.5 * STRIP),
            Vec2::new(0.0, 80.0 - STRIP / 2.0)
        );
    }

    #[test]
    fn the_forest_goes_on_outside_that_of_the_plan() {
        let data = testing::lands();
        for map in data.maps.values() {
            let trees = trees(map, &testing::layout(map));
            assert!((500..3500).contains(&trees.len()), "{}", trees.len());
            for tree in &trees {
                let outside = (Vec2::from(map.min) - tree.at).max(tree.at - Vec2::from(map.max));
                assert!(outside.max_element() > plan::SURROUNDINGS);
            }
        }
    }
}
