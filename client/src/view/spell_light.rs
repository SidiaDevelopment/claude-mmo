//! The light that portals, spells and blows throw on what is around them. Like
//! [`sparks`](super::sparks) it follows from the effects of the world.

use std::collections::HashMap;

use engine::{Color, Context, LocalLight, Mat4, PointLight, Vec3};
use protocol::EntityId;

use super::sparks::CHEST;
use crate::game::effects::{Flare, HitKind};
use crate::game::World;

/// Redder than fire is, or it would be yellow on grass.
const FIRE: Color = Color::linear(1.0, 0.24, 0.06);
const HEALING: Color = Color::linear(0.30, 1.0, 0.42);
const STEEL: Color = Color::linear(1.0, 0.66, 0.36);
const PORTAL: Color = Color::linear(0.22, 0.55, 1.0);
/// How high and how far in front of and behind the arch its lights are.
const PORTAL_PLACE: (f32, f32) = (1.6, 1.0);

const STRIKE_SECONDS: f64 = 0.4;
const BLOW_SECONDS: f64 = 0.15;

#[derive(Default)]
pub struct SpellLights {
    /// One for each side.
    portals: HashMap<EntityId, [LocalLight; 2]>,
    /// Where and when a Fire Bolt will hit.
    strikes: Vec<(Vec3, f64)>,
    /// Time of the last frame.
    last: Option<f64>,
}

impl SpellLights {
    /// Call once for each frame.
    pub fn show(&mut self, ctx: &mut Context, world: &World, now: f64) {
        let last = self.last.replace(now).unwrap_or(now);
        let new = |start: f64| start > last && start <= now;
        self.portals.retain(|id, _| world.entities.contains_key(id));
        for (flare, start) in &world.effects.flares {
            let part = ((now - start) / flare.seconds()).clamp(0.0, 1.0) as f32;
            // Comes and goes softly.
            let swell = (part * std::f32::consts::PI).sin();
            match *flare {
                Flare::Bolt { from, to } => {
                    let at = from.lerp(to, part) + Vec3::Y * CHEST;
                    ctx.draw_light(PointLight::spell(at, FIRE));
                    if new(*start) {
                        self.strikes.push((to, start + flare.seconds()));
                    }
                }
                Flare::Glow { center } => ctx.draw_light(PointLight {
                    intensity: 3.0 * swell,
                    radius: 6.0,
                    ..PointLight::spell(center + Vec3::Y * CHEST, HEALING)
                }),
                Flare::Burst { center, radius } => ctx.draw_light(PointLight {
                    intensity: 1.5 * swell,
                    radius: radius + 2.0,
                    ..PointLight::spell(center + Vec3::Y * 0.7, STEEL)
                }),
            }
        }
        // Not by the engine's flashes: those fade by the clock of the lights,
        // which stands still in scripts.
        self.strikes.retain(|(at, time)| {
            if let Some(left) = left(now, *time, STRIKE_SECONDS) {
                ctx.draw_light(PointLight {
                    intensity: 14.0 * left,
                    radius: 9.0,
                    ..PointLight::spell(*at + Vec3::Y * (CHEST + 0.4), FIRE)
                });
            }
            now - *time < STRIKE_SECONDS
        });
        for number in &world.effects.numbers {
            let blow = matches!(
                number.kind,
                HitKind::Dealt | HitKind::DealtSkill | HitKind::Taken | HitKind::Other
            );
            // A Fire Bolt has its own light, and it is not there yet.
            let thrown = self.strikes.iter().any(|(at, _)| *at == number.at);
            let Some(left) = left(now, number.start, BLOW_SECONDS) else {
                continue;
            };
            if blow && !thrown {
                ctx.draw_light(PointLight {
                    intensity: 0.5 * left,
                    radius: 2.5,
                    ..PointLight::spell(number.at + Vec3::Y * CHEST, STEEL)
                });
            }
        }
    }

    /// `arch`: its place.
    pub fn portal(&mut self, ctx: &mut Context, id: EntityId, arch: Mat4) {
        self.portals.entry(id).or_insert_with(|| {
            let (up, off) = PORTAL_PLACE;
            [off, -off].map(|z| {
                let at = arch.transform_point3(Vec3::new(0.0, up, z));
                ctx.create_light(PointLight {
                    intensity: 5.0,
                    ..PointLight::portal(at, PORTAL)
                })
            })
        });
    }
}

/// How much is left of a flash, from 1 to 0. `None` before and after it.
fn left(now: f64, start: f64, seconds: f64) -> Option<f32> {
    let part = (now - start) / seconds;
    (0.0..1.0)
        .contains(&part)
        .then(|| (1.0 - part as f32).powi(2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flash_begins_bright_and_ends() {
        assert_eq!(left(0.9, 1.0, 0.4), None);
        assert_eq!(left(1.0, 1.0, 0.4), Some(1.0));
        assert!(left(1.3, 1.0, 0.4).unwrap() < 0.1);
        assert_eq!(left(1.5, 1.0, 0.4), None);
    }
}
