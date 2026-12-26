//! How high the seats are on which townsfolk sit: measured at the things that stand
//! there, so that a bench can be moved or replaced without a table to keep in step.

use engine::{MeshData, Vec2, Vec3};
use gamedata::map::place::Placed;

use super::super::land::Land;
use super::{stands_at, transform};

/// Metres above the ground between which a seat is; a table or the back of a bench is
/// higher, and a floor lower.
const HEIGHTS: (f32, f32) = (0.22, 0.68);
/// What stands farther away has no seat here, not even a house with a terrace.
const NEAR: f32 = 20.0;
/// Looked at so far beside the place as well, for there are gaps between planks; and if
/// there is nothing, farther out: some sit on the edge of their bench.
const ASIDE: [f32; 3] = [0.1, 0.25, 0.4];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Seat {
    pub at: Vec2,
    /// Of its top.
    pub height: f32,
}

/// The things that may have one of the seats.
pub fn near<'a>(things: &'a [&'a Placed], places: &'a [Vec2]) -> impl Iterator<Item = &'a Placed> {
    let near = |thing: &&Placed| {
        let stands = stands_at(thing);
        places.iter().any(|place| place.distance(stands) < NEAR)
    };
    things.iter().copied().filter(near)
}

/// `things`: those of [`near`]. `shape`: of a model. A place where nothing is to sit on is
/// left out.
pub fn measure<'a>(
    things: &[&Placed],
    land: &Land,
    places: &[Vec2],
    shape: impl Fn(&str) -> Option<&'a MeshData>,
) -> Vec<Seat> {
    let shaped = |thing: &&'_ Placed| shape(thing.model.as_deref()?);
    let things = things.iter().filter_map(|t| Some((*t, shaped(t)?)));
    let things: Vec<(&Placed, &MeshData)> = things.collect();
    let mut seats = Vec::new();
    for at in places {
        let ground = land.height(*at);
        let top_at = |at: Vec2| {
            let tops = things
                .iter()
                .flat_map(|(thing, shape)| tops(thing, shape, at));
            let seats = tops.filter(|top| (HEIGHTS.0..HEIGHTS.1).contains(&(top - ground)));
            seats.max_by(f32::total_cmp)
        };
        let around = |aside: f32| {
            let places = [Vec2::ZERO, Vec2::X, Vec2::NEG_X, Vec2::Y, Vec2::NEG_Y];
            let tops = places.map(|way| top_at(*at + way * aside));
            let mut tops: Vec<f32> = tops.into_iter().flatten().collect();
            tops.sort_by(f32::total_cmp);
            tops.get(tops.len() / 2).copied()
        };
        match ASIDE.into_iter().find_map(around) {
            Some(height) => seats.push(Seat { at: *at, height }),
            None => tracing::warn!(%at, "somebody sits here, but there is no seat"),
        }
    }
    seats
}

/// The heights of the faces of a thing at a place that look up.
fn tops(thing: &Placed, shape: &MeshData, at: Vec2) -> Vec<f32> {
    let transform = transform(thing);
    let Some((low, high)) = shape.bounds() else {
        return Vec::new();
    };
    // Upright things: a line down is one in the model as well.
    let back = transform.inverse();
    let top = back.transform_point3(Vec3::new(at.x, 0.0, at.y));
    if top.x < low.x || top.x > high.x || top.z < low.z || top.z > high.z {
        return Vec::new();
    }
    let corner = |i: u32| {
        let vertex = shape.vertices.get(i as usize)?;
        Some(Vec3::from(vertex.position))
    };
    let triangles = shape.indices.as_chunks::<3>().0.iter();
    triangles
        .filter_map(|&[a, b, c]| {
            let (a, b, c) = (corner(a)?, corner(b)?, corner(c)?);
            let across = (b - a).cross(c - a);
            if across.y <= 0.8 * across.length() || across.y < 1e-9 {
                return None;
            }
            let part = |p: Vec3, q: Vec3| {
                let (edge, to) = (q - p, top - p);
                (edge.z * to.x - edge.x * to.z) / across.y
            };
            let (wa, wb, wc) = (part(b, c), part(c, a), part(a, b));
            let inside = wa >= 0.0 && wb >= 0.0 && wc >= 0.0;
            let height = a.y * wa + b.y * wb + c.y * wc;
            let place = Vec3::new(top.x, height, top.z);
            inside.then(|| transform.transform_point3(place).y)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::super::super::layout::Layout;
    use super::*;
    use crate::game::testing;

    #[test]
    fn seats_of_the_town_are_as_high_as_what_stands_there() {
        let assets = testing::assets();
        let data = testing::data();
        let map = &data.maps["town"];
        let town = Layout::of(map).land;
        let things: Vec<&Placed> = map.scene.things.iter().collect();
        let spots = &data.people["town"].spots;
        let bench = |key: &str| spots[key].places.iter().copied().map(Vec2::from);
        let places: Vec<_> = ["fountain_bench", "balcony_bench"]
            .into_iter()
            .flat_map(bench)
            .chain([Vec2::new(2.0, -7.5)])
            .collect();
        let mut shapes = HashMap::new();
        let near: Vec<&Placed> = near(&things, &places).collect();
        for model in near.iter().filter_map(|t| t.model.as_deref()) {
            let shape = shapes.entry(model.to_owned());
            shape.or_insert_with(|| engine::load_gltf(assets.join(model)).unwrap());
        }
        let seats = measure(&near, &town, &places, |name| shapes.get(name));
        assert_eq!(seats.len(), 4, "nothing to sit on in the square: {seats:?}");
        for seat in &seats {
            let above = seat.height - town.height(seat.at);
            assert!((0.35..0.6).contains(&above), "{above} at {}", seat.at);
        }
        // Stone is higher than wood.
        let above = |i: usize| seats[i].height - town.height(seats[i].at);
        assert!(above(0) > 0.46, "{}", above(0));
    }
}
