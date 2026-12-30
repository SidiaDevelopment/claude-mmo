//! The lanterns on lamp posts and houses: their glass and the light they throw.

use ids::MapId;
use std::sync::{Mutex, PoisonError};

use engine::{Color, Context, LocalLight, MeshData, PointLight, Still, Vec3};

/// Brightness of the glass, which is multiplied with the engine's strength of
/// glowing surfaces if that is on: unlit, by day in the eternal noon, and at
/// night, when the same light would be a white blob.
const UNLIT: f32 = 0.7;
const AT_NOON: f32 = 5.0;
const AT_NIGHT: f32 = 1.8;
/// At night the glass has the colour of its light; bright, it would be white.
const WARM: Color = Color::linear(1.0, 0.72, 0.45);
/// A little redder than the engine's, which is olive on our grass.
const LIGHT: Color = Color::linear(1.0, 0.42, 0.19);
/// How much stronger a fire is at noon than at night. The engine lets daylight outshine
/// lamps wherever they are, but a hearth stands in the shade of its roof, where one works
/// in its light by day as well.
const FIRE_AT_NOON: f32 = 1.7;
/// Smaller changes of the light are not worth telling the engine.
const STEP: f32 = 0.01;

/// A lantern in the world.
#[derive(Clone, Copy, PartialEq)]
pub struct Lantern {
    pub place: Vec3,
    pub strength: f32,
    /// Burns by day as well.
    pub fire: bool,
}

impl Lantern {
    /// `lit`: how far lanterns are turned up, `daylight`: how much of it there is, both
    /// from 0 to 1.
    fn brightness(&self, lit: f32, daylight: f32) -> f32 {
        if self.fire {
            self.strength * (1.0 + (FIRE_AT_NOON - 1.0) * daylight)
        } else {
            self.strength * lit
        }
    }
}

/// Takes what glows out of a model. `None` if nothing does.
pub fn split_glass(model: &mut MeshData) -> Option<MeshData> {
    let mut glass = MeshData::default();
    for triangle in model.indices.as_chunks_mut::<3>().0 {
        let corners = triangle.map(|i| model.vertices[i as usize]);
        if corners.iter().any(|v| v.glow <= 0.0) {
            continue;
        }
        let first = glass.vertices.len() as u32;
        glass.indices.extend([first, first + 1, first + 2]);
        glass.vertices.extend(corners);
        // Empty triangles instead of fewer, or the ranges of the textures would
        // have to move.
        *triangle = [triangle[0]; 3];
    }
    (!glass.indices.is_empty()).then_some(glass)
}

/// How bright the glass is. `lit`: as of [`Moment::lamps`](super::clock::Moment::lamps),
/// `None` in the eternal noon, where lanterns burn all the time. Below zero: the same,
/// but lit that much because of dark clouds.
pub fn glass_look(ctx: &Context, lit: Option<f32>) -> Color {
    let strength = ctx.emissive_strength().max(1.0);
    let by_day = lit.is_none_or(|lit| lit < 0.0);
    let unlit = if by_day { AT_NOON } else { UNLIT };
    let warm = lit.unwrap_or(0.0).abs();
    let bright = unlit + (AT_NIGHT - unlit) * warm;
    let part = |warm_part: f32| 1.0 + (warm_part - 1.0) * warm;
    let color = Color::linear(part(WARM.r), part(WARM.g), part(WARM.b));
    // Without glow nothing is brighter than white.
    color.scaled(bright.min(strength) / strength)
}

/// Shared by all maps, because only one of them is shown at a time.
#[derive(Default)]
pub struct Lamps {
    shining: Mutex<Option<Shining>>,
}

struct Shining {
    map: MapId,
    /// The lanterns may be others now.
    stale: bool,
    lights: Vec<(LocalLight, Lantern)>,
    lit: f32,
    daylight: f32,
}

impl Lamps {
    /// The lanterns of the map are others now. Those that are still there go on shining: what
    /// the engine has worked out for them stays right.
    pub fn forget(&self) {
        let mut shining = self.shining.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(shining) = &mut *shining {
            shining.stale = true;
        }
    }

    /// Call every frame. `lit`: 0 to 1. `daylight`: as of
    /// [`Moment::daylight`](super::clock::Moment::daylight).
    pub fn show(
        &self,
        ctx: &mut Context,
        map: MapId,
        lanterns: &[Lantern],
        (lit, daylight): (f32, f32),
    ) {
        let mut shining = self.shining.lock().unwrap_or_else(PoisonError::into_inner);
        let shine = |lantern: &Lantern| {
            let light = PointLight::lantern(lantern.place);
            PointLight {
                color: LIGHT,
                still: Some(Still {
                    group: usize::from(lantern.fire),
                    full: light.intensity * lantern.strength,
                }),
                intensity: light.intensity * lantern.brightness(lit, daylight),
                ..light
            }
        };
        match &mut *shining {
            Some(now) if now.map == map => {
                if std::mem::take(&mut now.stale) {
                    let mut old = std::mem::take(&mut now.lights);
                    for lantern in lanterns {
                        let same = old.iter().position(|(_, known)| known == lantern);
                        let light = match same {
                            Some(i) => old.swap_remove(i).0,
                            None => ctx.create_light(shine(lantern)),
                        };
                        now.lights.push((light, *lantern));
                    }
                }
                let changed = (now.lit - lit).abs().max((now.daylight - daylight).abs());
                if changed > STEP || (changed > 0.0 && [0.0, 1.0].contains(&lit)) {
                    (now.lit, now.daylight) = (lit, daylight);
                    for (light, lantern) in &now.lights {
                        ctx.change_light(light, shine(lantern));
                    }
                }
            }
            other => {
                // Also by day, when lanterns are off: the engine may work out ahead what
                // they will light.
                let lights = lanterns.iter();
                *other = Some(Shining {
                    map,
                    stale: false,
                    lights: lights
                        .map(|lantern| (ctx.create_light(shine(lantern)), *lantern))
                        .collect(),
                    lit,
                    daylight,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fires_burn_by_day_and_lanterns_do_not() {
        let lantern = Lantern {
            place: Vec3::ZERO,
            strength: 1.0,
            fire: false,
        };
        let fire = Lantern {
            fire: true,
            ..lantern
        };
        assert_eq!(lantern.brightness(0.0, 1.0), 0.0);
        assert_eq!(fire.brightness(0.0, 1.0), FIRE_AT_NOON);
        // At night as any other light.
        assert_eq!(lantern.brightness(1.0, 0.0), fire.brightness(1.0, 0.0));
    }

    #[test]
    fn a_lamp_post_has_one_glass_and_a_barrel_none() {
        let files = crate::testing::reader();
        let load = |name: &str| files.shape(&format!("models/{name}")).unwrap();
        assert!(split_glass(&mut load("barrel.glb")).is_none());
        let mut post = load("lamp_post.glb");
        let before = post.indices.len();
        let glass = split_glass(&mut post).unwrap();
        assert_eq!(post.indices.len(), before);
        post.validate().unwrap();
        glass.validate().unwrap();
        let (low, high) = glass.bounds().unwrap();
        assert!((high - low).max_element() < 0.4, "one, not several");
    }
}
