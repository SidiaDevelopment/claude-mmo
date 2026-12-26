//! Which entity a click hits.

use engine::{Context, Ray, Vec2, Vec3};
use protocol::EntityId;

use super::actors::Models;
use super::raycast;
use crate::game::entities::Kind;
use crate::game::World;

/// Entities are a little easier to hit than they look.
const MARGIN: f32 = 0.15;
/// Nobody is seen farther away than this.
const PICKED: f32 = 150.0;

/// The nearest entity under a window position that is not behind an obstacle.
pub fn entity_at(
    ctx: &Context,
    models: &Models,
    world: &World,
    screen: Vec2,
    now: f64,
) -> Option<EntityId> {
    let ray = ctx.screen_to_ray(screen);
    let shapes = world.entities.iter().map(|(id, entity)| {
        let (feet, _) = world.drawn(entity, now);
        let height = models.height(&entity.kind);
        let radius = match &entity.kind {
            Kind::Player { .. } => 0.45,
            Kind::Monster { id, .. } => {
                world.data.monsters.get(*id).map_or(0.5, |m| m.radius) + 0.1
            }
            Kind::Npc { .. } => 0.55,
            Kind::Loot { .. } => 0.4,
            // One walks into the one, and there is nothing to do with most of the others.
            Kind::Townsperson { .. } if world.has_words(entity) => 0.5,
            Kind::Portal { .. } | Kind::Townsperson { .. } => return None,
        };
        Some((*id, feet, radius, height))
    });
    let shapes = shapes.flatten();
    let blocked = raycast::first_opaque(&ray, world, PICKED, |_| false);
    nearest_hit(&ray, shapes, blocked)
}

fn nearest_hit(
    ray: &Ray,
    shapes: impl Iterator<Item = (EntityId, Vec3, f32, f32)>,
    blocked: Option<f32>,
) -> Option<EntityId> {
    shapes
        .filter_map(|(id, feet, radius, height)| {
            raycast::cylinder(ray, feet, radius + MARGIN, height + MARGIN).map(|d| (id, d))
        })
        .filter(|(_, d)| blocked.is_none_or(|b| *d < b))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _)| id)
}

/// Where to click to hit an entity: the middle of its body on the screen.
pub fn screen_position(
    ctx: &Context,
    models: &Models,
    world: &World,
    id: EntityId,
    now: f64,
) -> Option<Vec2> {
    let entity = world.entities.get(&id)?;
    let (feet, _) = world.drawn(entity, now);
    let middle = feet + Vec3::Y * models.height(&entity.kind) * 0.55;
    ctx.world_to_screen(middle).visible()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_wins_and_walls_protect() {
        let ray = Ray {
            origin: Vec3::Y,
            direction: Vec3::Z,
        };
        let shape = |id, z| (EntityId(id), Vec3::new(0.0, 0.0, z), 0.5, 1.8);
        let shapes = || [shape(1, 9.0), shape(2, 5.0)].into_iter();
        assert_eq!(nearest_hit(&ray, shapes(), None), Some(EntityId(2)));
        assert_eq!(nearest_hit(&ray, shapes(), Some(3.0)), None);
        let away = Ray {
            direction: -Vec3::Z,
            ..ray
        };
        assert_eq!(nearest_hit(&away, shapes(), None), None);
    }
}
