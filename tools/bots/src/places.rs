//! Where things are on the large map, which holds the town and what lies before it.
//! `Bot::travel` and `Seed::place` take these names; they used to be maps of their own.

use gamedata::MapDef;
use protocol::Vec3;

pub const WORLD: &str = "world";
/// Within the walls.
pub const TOWN: &str = "town";
/// Everything before the gate.
pub const HUNTING_MAP: &str = "outside";
/// The town was a map of its own; so far its places have moved.
pub const TOWN_ORIGIN: [f32; 2] = [140.0, 1464.0];
/// The area that is the town.
const TOWN_AREA: &str = "stonebridge";

/// On the High Street, behind the gate.
const BEHIND_THE_GATE: [f32; 2] = [146.0, 1362.0];
/// On the road, before the gate and out of sight of all wolves.
const BEFORE_THE_GATE: [f32; 2] = [146.0, 1322.0];
/// Within 40 m of the first wolves, but out of their sight.
pub const NEAR_THE_WOLVES: Vec3 = Vec3 {
    x: 202.7,
    y: 0.0,
    z: 1298.0,
};
/// More than 40 m from all of them, and out of sight of all others.
pub const FAR_FROM_THE_WOLVES: Vec3 = Vec3 {
    x: 146.0,
    y: 0.0,
    z: 1318.0,
};

/// One of the names above that is not a map.
pub fn is_part(name: &str) -> bool {
    [TOWN, HUNTING_MAP].contains(&name)
}

/// Whether `at` on the large map belongs to `part`.
pub fn is_in(world: &MapDef, part: &str, at: Vec3) -> bool {
    let town = world.area.iter().find(|area| area.key == TOWN_AREA);
    town.is_some_and(|town| town.contains([at.x, at.z])) == (part == TOWN)
}

/// Where somebody arrives there.
pub fn entrance(part: &str) -> [f32; 2] {
    if part == TOWN {
        BEHIND_THE_GATE
    } else {
        BEFORE_THE_GATE
    }
}

/// A place in the town as it was counted when the town was a map, on the large map.
pub fn in_town([x, z]: [f32; 2]) -> [f32; 2] {
    [x + TOWN_ORIGIN[0], z + TOWN_ORIGIN[1]]
}

#[cfg(test)]
mod tests {
    use super::*;
    use gamedata::GameData;

    /// Where the first wolves are.
    const FIRST_WOLVES: [f32; 2] = [202.7, 1271.1];

    #[test]
    fn the_places_are_where_they_should_be() {
        let data = GameData::load(concat!(env!("CARGO_MANIFEST_DIR"), "/../../data")).unwrap();
        let world = &data.maps[WORLD];
        assert_eq!(data.game.world.start_map, world.id);
        let at = |[x, z]: [f32; 2]| Vec3::new(x, 0.0, z);
        for part in [TOWN, HUNTING_MAP] {
            assert!(is_in(world, part, at(entrance(part))), "{part}");
            assert!(world.is_walkable(entrance(part)[0], entrance(part)[1]));
        }
        assert!(is_in(world, TOWN, at(world.spawn)));
        let wolf = data.monsters["wolf"].id;
        let away =
            |s: &gamedata::Spawner, from: Vec3| (s.center[0] - from.x).hypot(s.center[1] - from.z);
        let sight = data.monsters["wolf"].aggro_radius;
        let first = world.spawner.iter().find(|s| s.center == FIRST_WOLVES);
        let first = first.expect("the first wolves are elsewhere");
        assert_eq!(first.monster, wolf);
        let range = sight + first.radius;
        assert!((range..40.0).contains(&away(first, NEAR_THE_WOLVES)));
        assert!(away(first, FAR_FROM_THE_WOLVES) - first.radius > 40.0);
        for spawner in &world.spawner {
            for place in [NEAR_THE_WOLVES, FAR_FROM_THE_WOLVES] {
                assert!(away(spawner, place) > sight + spawner.radius, "{spawner:?}");
            }
        }
    }
}
