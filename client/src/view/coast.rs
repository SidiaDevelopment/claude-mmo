//! Where a map meets the sea: a beach, a pier and boats along one of its edges.
//!
//! In the map file the playable area goes on to the end of the pier, and boxes
//! block the beach on both sides of the way there. All that belongs to the land
//! (houses, wall, forest) follows from
//! [`Coast::land`], the map without that part. What stands on the shore comes
//! from `tools/blender/shore_layout.json`; [`super::shore`] draws it.

use std::borrow::Cow;

use engine::Vec2;
use gamedata::{MapDef, Obstacle};

pub struct Coast {
    map: &'static str,
    /// The land ends at this z; the sea lies towards +Z.
    pub edge: f32,
    /// From where to where along x the wall is open.
    pub opening: (f32, f32),
    /// The way over the sand to the pier, which begins at the edge: half its
    /// width and its length.
    pub way: (f32, f32),
}

/// Where the land of the town ends.
pub const BEACH: f32 = 40.0;

const COASTS: [Coast; 1] = [Coast {
    map: "town",
    edge: BEACH,
    opening: (6.0, 10.0),
    way: (1.5, 8.0),
}];

impl Coast {
    pub fn of(map: &str) -> Option<&'static Self> {
        COASTS.iter().find(|c| c.map == map)
    }

    /// The map without what lies beyond its coast; the same map if it has none.
    pub fn land(map: &MapDef) -> Cow<'_, MapDef> {
        let Some(coast) = Self::of(&map.key) else {
            return Cow::Borrowed(map);
        };
        let mut land = map.clone();
        land.max[1] = land.max[1].min(coast.edge);
        land.obstacle.retain(|o| match o {
            Obstacle::Box { center, .. } | Obstacle::Cylinder { center, .. } => {
                center[1] < coast.edge
            }
        });
        Cow::Owned(land)
    }

    /// Where the way through the wall begins.
    pub fn gate(&self) -> Vec2 {
        Vec2::new((self.opening.0 + self.opening.1) * 0.5, self.edge)
    }
}

#[cfg(test)]
mod tests {
    use collision::CollisionWorld;

    use super::*;
    use crate::game::testing;

    #[test]
    fn one_can_walk_to_the_end_of_the_pier_and_not_into_the_sea() {
        let data = testing::data();
        let map = &data.maps["town"];
        let radius = data.game.player.radius;
        let coast = Coast::of("town").unwrap();
        let world = CollisionWorld::new(map);
        let at = |x: f32, z: f32| protocol::Vec3 {
            x,
            y: world.height_at(x, z),
            z,
        };
        let walk = |from: protocol::Vec3, to: [f32; 2]| {
            let mut place = from;
            for _ in 0..2000 {
                let dir = [to[0] - place.x, to[1] - place.z];
                place = world.step(place, dir, 6.0, radius, 0.05);
            }
            place
        };
        let gate = coast.gate();
        let start = at(gate.x, coast.edge - 5.0);
        assert!(walk(start, [gate.x, 60.0]).z > 59.5);
        // Past what stands on the deck, to its end.
        let end = walk(at(8.2, 60.0), [8.2, 90.0]);
        assert!((69.0..70.0).contains(&end.z), "{end:?}");
        // The sand is open as well, but nobody gets deeper than one can wade.
        let deepest =
            map.terrain.as_ref().unwrap().water_level().unwrap() - data.game.terrain.wading_depth;
        for x in [-55.0, -20.0, 0.0, 30.0, 55.0] {
            let end = walk(at(x, coast.edge + 2.0), [x, 90.0]);
            assert!(end.z > 45.0, "{end:?}");
            assert!(world.height_at(end.x, end.z) >= deepest - 0.02, "{end:?}");
        }
    }

    #[test]
    fn the_land_ends_at_the_beach() {
        let data = testing::data();
        let map = &data.maps["town"];
        let land = Coast::land(map);
        assert_eq!((land.min, land.max), (map.min, [map.max[0], 40.0]));
        assert!(land.obstacle.len() < map.obstacle.len());
        let meadow = &data.maps["meadow"];
        assert_eq!(Coast::land(meadow).max, meadow.max);
    }
}
