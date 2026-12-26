//! The lanterns on lamp posts and houses: their glass and the light they throw.

use protocol::MapId;
use std::cell::RefCell;

use engine::{Color, Context, LocalLight, Mat4, Mesh, MeshData, PointLight, Vec3};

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
/// Brightness of the light, as a factor: the lantern of a house hangs so close
/// to its wall that the wall would be white.
const AT_WALL: f32 = 0.45;

/// How much stronger a fire is at noon than at night. The engine lets daylight outshine
/// lamps wherever they are, but a hearth stands in the shade of its roof, where one works
/// in its light by day as well.
const FIRE_AT_NOON: f32 = 1.7;
/// Smaller changes of the light are not worth telling the engine.
const STEP: f32 = 0.01;

/// The part of a model that glows, for the game to turn up and down.
pub struct Glass {
    pub mesh: Mesh,
    /// Its middle, where the light comes from.
    pub middle: Vec3,
    pub strength: f32,
}

/// A lantern in the world.
#[derive(Clone, Copy)]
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
    shining: RefCell<Option<Shining>>,
}

struct Shining {
    map: MapId,
    lights: Vec<(LocalLight, Lantern)>,
    lit: f32,
    daylight: f32,
}

impl Lamps {
    /// Call every frame. `lit`: 0 to 1. `daylight`: as of
    /// [`Moment::daylight`](super::clock::Moment::daylight).
    pub fn show(
        &self,
        ctx: &mut Context,
        map: MapId,
        lanterns: &[Lantern],
        (lit, daylight): (f32, f32),
    ) {
        let mut shining = self.shining.borrow_mut();
        let shine = |lantern: &Lantern| {
            let light = PointLight::lantern(lantern.place);
            PointLight {
                color: LIGHT,
                intensity: light.intensity * lantern.brightness(lit, daylight),
                ..light
            }
        };
        match &mut *shining {
            Some(now) if now.map == map && (now.lit > 0.0) == (lit > 0.0) => {
                let changed = (now.lit - lit).abs().max((now.daylight - daylight).abs());
                if changed > STEP || (changed > 0.0 && [0.0, 1.0].contains(&lit)) {
                    (now.lit, now.daylight) = (lit, daylight);
                    for (light, lantern) in &now.lights {
                        ctx.change_light(light, shine(lantern));
                    }
                }
            }
            other => {
                // By day only the fires.
                let lights = lanterns.iter().filter(|l| l.fire || lit > 0.0);
                *other = Some(Shining {
                    map,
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

/// Where the light of this glass is in the model.
pub fn middle(glass: &MeshData) -> Vec3 {
    glass
        .bounds()
        .map_or(Vec3::ZERO, |(low, high)| (low + high) * 0.5)
}

impl Glass {
    pub fn new(mesh: Mesh, middle: Vec3, at_wall: bool) -> Self {
        Self {
            mesh,
            middle,
            strength: if at_wall { AT_WALL } else { 1.0 },
        }
    }

    /// `model`: where the lamp post or house stands.
    pub fn lantern(&self, model: &Mat4) -> Lantern {
        Lantern {
            place: model.transform_point3(self.middle),
            strength: self.strength,
            fire: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::props::Prop;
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
    fn lamp_posts_and_houses_have_one_lantern_each() {
        let assets = crate::game::testing::assets();
        for prop in Prop::ALL {
            let mut model = engine::load_gltf(prop.path(&assets)).unwrap();
            let before = model.indices.len();
            let glass = split_glass(&mut model);
            let lamp = matches!(
                prop,
                Prop::LampPost | Prop::House | Prop::HouseStone | Prop::HouseThatched
            );
            assert_eq!(glass.is_some(), lamp, "{prop:?}");
            assert_eq!(model.indices.len(), before);
            model.validate().unwrap();
            let Some(glass) = glass else { continue };
            glass.validate().unwrap();
            let (low, high) = glass.bounds().unwrap();
            assert!(
                (high - low).max_element() < 0.4,
                "one, not several: {prop:?}"
            );
            assert!((1.8..2.4).contains(&middle(&glass).y), "{prop:?}");
        }
    }
}
