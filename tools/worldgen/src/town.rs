//! The old town, moved to its corner of the world.

use gamedata::map::component::Solid;
use gamedata::map::file::{Area, MapFile, Water};
use gamedata::{Heightfield, Shape};

use crate::plan::TOWN;

fn moved(at: &mut [f32; 2]) {
    // Two decimals more than any file has, so that the sums stay short.
    *at = [0, 1].map(|i| ((f64::from(at[i]) + TOWN[i]) * 1e4).round() as f32 / 1e4);
}

/// Everything of it at its new place, still as high as it was. `before` and `after`: the
/// ground for feet in the old and in the new pictures.
pub fn moved_to(town: &MapFile, before: &Heightfield, after: &Heightfield) -> MapFile {
    let mut map = town.clone();
    moved(&mut map.spawn.at);
    if let Some(coast) = &mut map.look.coast {
        coast.edge += TOWN[1] as f32;
        coast.middle += TOWN[0] as f32;
        coast.way.x += TOWN[0] as f32;
    }
    map.look.settled.iter_mut().for_each(moved);
    for thing in &mut map.things {
        let height = before.height_at(thing.at[0], thing.at[1]);
        moved(&mut thing.at);
        // The new pictures are coarser: on banks the ground differs a little.
        let off = height - after.height_at(thing.at[0], thing.at[1]);
        if off.abs() > 0.004 {
            thing.lift = ((thing.lift + off) * 1000.0).round() / 1000.0;
        }
    }
    // Two of them closed the forest behind the wall, two the ends of the beach.
    map.walls.drain(..4);
    for wall in &mut map.walls {
        let (Solid::Box { center, .. } | Solid::Cylinder { center, .. }) = wall;
        moved(center);
    }
    map.portals.clear();
    map.npcs.iter_mut().for_each(|npc| moved(&mut npc.at));
    map.areas.iter_mut().for_each(move_area);
    let objects = map.objects.iter_mut().filter_map(|o| o.at.as_mut());
    objects.for_each(moved);
    for spot in &mut map.spots {
        spot.at.iter_mut().chain(&mut spot.beside).for_each(moved);
    }
    let homes = map.people.iter_mut().filter_map(|p| p.home.as_mut());
    homes.filter_map(|home| home.at.as_mut()).for_each(moved);
    for water in &mut map.waters {
        match water {
            Water::Stream { line, .. } => {
                for point in line {
                    let mut at = [point[0], point[1]];
                    moved(&mut at);
                    [point[0], point[1]] = at;
                }
            }
            Water::Pond { at, .. } => moved(at),
        }
    }
    for bridge in &mut map.bridges {
        moved(&mut bridge.min);
        moved(&mut bridge.max);
    }
    map
}

fn move_area(area: &mut Area) {
    match &mut area.shape {
        Shape::Circle { center, .. } => moved(center),
        Shape::Polygon(corners) => corners.iter_mut().for_each(moved),
    }
}
