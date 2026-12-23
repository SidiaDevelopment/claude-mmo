//! The lanterns on lamp posts and houses: their glass and the light they throw.

use std::cell::RefCell;

use engine::{Appearance, Color, Context, LocalLight, Mat4, Mesh, MeshData, PointLight, Vec3};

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
pub fn glass_look(ctx: &Context, lit: Option<f32>) -> Appearance {
    let strength = ctx.emissive_strength().max(1.0);
    let by_day = lit.is_none_or(|lit| lit < 0.0);
    let unlit = if by_day { AT_NOON } else { UNLIT };
    let warm = lit.unwrap_or(0.0).abs();
    let bright = unlit + (AT_NIGHT - unlit) * warm;
    let part = |warm_part: f32| 1.0 + (warm_part - 1.0) * warm;
    let color = Color::linear(part(WARM.r), part(WARM.g), part(WARM.b));
    // Without glow nothing is brighter than white.
    color.scaled(bright.min(strength) / strength).into()
}

/// Shared by all maps, because only one of them is shown at a time.
#[derive(Default)]
pub struct Lamps {
    shining: RefCell<Option<Shining>>,
}

struct Shining {
    map: String,
    lights: Vec<(LocalLight, Lantern)>,
    lit: f32,
}

impl Lamps {
    /// Call every frame. `lit`: 0 to 1.
    pub fn show(&self, ctx: &mut Context, map: &str, lanterns: &[Lantern], lit: f32) {
        let mut shining = self.shining.borrow_mut();
        if lit <= 0.0 {
            *shining = None;
            return;
        }
        let shine = |lantern: &Lantern| {
            let light = PointLight::lantern(lantern.place);
            PointLight {
                color: LIGHT,
                intensity: light.intensity * lantern.strength * lit,
                ..light
            }
        };
        match &mut *shining {
            Some(now) if now.map == map => {
                if now.lit != lit {
                    now.lit = lit;
                    for (light, lantern) in &now.lights {
                        ctx.change_light(light, shine(lantern));
                    }
                }
            }
            other => {
                let lights = lanterns.iter();
                *other = Some(Shining {
                    map: map.to_owned(),
                    lights: lights
                        .map(|lantern| (ctx.create_light(shine(lantern)), *lantern))
                        .collect(),
                    lit,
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
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::props::Prop;
    use super::*;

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
