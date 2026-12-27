//! What light does on the things the client builds itself: normal, roughness
//! and height maps of the ground. Models from files bring their own.

use std::sync::Arc;

use engine::{Detail, HeightMap, Material, MeshData, NormalMap, TextureData};

use super::props::Textures;
use assets::Reader;

struct Relief {
    /// From the lowest to the highest place.
    metres: f32,
    /// Which height, from 0 to 1, is level with the feet of the characters.
    level: f32,
    /// Of the normal map.
    strength: f32,
}

/// Grass has models for its height: raising it as well would cost a lot and
/// show nothing.
const GRASS: Relief = Relief {
    metres: 0.0,
    level: 0.5,
    strength: 1.0,
};
const DIRT: Relief = Relief {
    metres: 0.025,
    level: 0.4,
    strength: 1.0,
};
/// Drawn for 4 cm and a strength of 1. The sun is high and the camera far, so
/// that is hardly seen in the game; these two are chosen by eye.
const COBBLE: Relief = Relief {
    metres: 0.06,
    level: 0.75,
    strength: 2.0,
};

/// In the order of [`Textures::FILES`].
pub struct Surfaces([Detail; Textures::FILES.len()]);

impl Surfaces {
    pub fn load(files: &Reader) -> Self {
        let load = |file: &'static str, relief: Relief| {
            let name = file.trim_end_matches(".png");
            let map =
                move |kind: &str| optional(files, &format!("models/textures/{name}_{kind}.png"));
            Detail {
                normal: map("n").map(|texture| NormalMap {
                    texture,
                    scale: relief.strength,
                }),
                metallic_roughness: map("orm"),
                height: map("h").map(|texture| HeightMap {
                    texture,
                    metres: relief.metres,
                    level: relief.level,
                }),
                ..Detail::default()
            }
        };
        let reliefs = [GRASS, DIRT, COBBLE];
        let mut details = [const { None }; Textures::FILES.len()];
        std::thread::scope(|scope| {
            let files = Textures::FILES.into_iter().zip(reliefs);
            for (slot, (file, relief)) in details.iter_mut().zip(files) {
                scope.spawn(move || *slot = Some(load(file, relief)));
            }
        });
        Self(details.map(Option::unwrap_or_default))
    }

    fn of(&self, textures: &Textures, texture: &Arc<TextureData>) -> Detail {
        let mut known = textures.all().into_iter().zip(&self.0);
        let found = known.find(|(t, _)| Arc::ptr_eq(t, texture));
        found.map_or_else(Detail::default, |(_, detail)| detail.clone())
    }

    /// Gives every material its maps.
    pub fn apply(&self, textures: &Textures, mesh: &mut MeshData) {
        for part in &mut mesh.textured {
            let material: &mut Material = &mut part.material;
            material.detail = self.of(textures, &material.texture);
            for layer in &mut material.layers {
                layer.detail = self.of(textures, &layer.texture);
            }
        }
    }
}

/// Without a map the surface is only simpler, so that is no error.
fn optional(files: &Reader, path: &str) -> Option<Arc<TextureData>> {
    let map = files.picture(path);
    map.inspect_err(|error| tracing::warn!("drawing without a map: {error:#}"))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;

    #[test]
    fn each_texture_gets_its_own_maps() {
        let files = testing::reader();
        let textures = Textures::load(&files).unwrap();
        let surfaces = Surfaces::load(&files);
        let ground = surfaces.of(&textures, &textures.cobble);
        assert!(ground.normal.is_some() && ground.metallic_roughness.is_some());
        assert_eq!(ground.height.unwrap().metres, COBBLE.metres);
        assert_eq!(
            surfaces.of(&textures, &TextureData::white()),
            Detail::default()
        );
    }

    #[test]
    fn missing_maps_are_left_out() {
        let nowhere = assets::Files::new("no such folder");
        let surfaces = Surfaces::load(&Reader::new(&nowhere));
        assert!(surfaces.0.iter().all(|d| *d == Detail::default()));
    }
}
