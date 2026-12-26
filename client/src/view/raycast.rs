//! Rays through the world of the game, on top of those of the crate `scenery`.

use engine::Ray;
use gamedata::Obstacle;
pub use scenery::raycast::{cylinder, first_obstacle, ground};

use crate::game::World;

/// Distance to the first thing on the ray that one cannot see through, up to
/// `reach`: an obstacle or a hill. `open`: which obstacles do not count.
pub fn first_opaque(
    ray: &Ray,
    world: &World,
    reach: f32,
    open: impl Fn(&Obstacle) -> bool,
) -> Option<f32> {
    let hits = world.obstacles.iter().filter_map(|o| {
        let hit = scenery::raycast::obstacle(ray, o).filter(|d| *d < reach)?;
        (!open(o)).then_some(hit)
    });
    let obstacle = hits.min_by(f32::total_cmp);
    // Flat ground hides nobody who stands on it.
    let hills = world.collision.terrain().is_some();
    let hill = hills
        .then(|| ground(ray, reach, |x, z| world.collision.height_at(x, z)))
        .flatten();
    [obstacle, hill]
        .into_iter()
        .flatten()
        .min_by(f32::total_cmp)
}
