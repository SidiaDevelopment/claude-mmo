//! What keeps the rain off on a map: roofs, stalls, the pier. The engine lets drops
//! end there and splash on it.

use std::sync::Arc;

use engine::{Mat4, MeshData, RainCover, Shore, Vec2, Vec3};
use gamedata::MapDef;

use super::coast::Coast;
use super::land::Land;
use super::layout::Layout;

/// Side of a cell in metres.
const CELL: f32 = 0.4;
/// So far around the part of the map where players are.
const AROUND: f32 = 24.0;
/// Something this far above the ears is a roof.
const HEAD: f32 = 1.2;

pub fn shape(model: &MeshData) -> MeshData {
    MeshData {
        vertices: model.vertices.clone(),
        indices: model.indices.clone(),
        ..MeshData::default()
    }
}

/// Things that stand on the map, until the ground below them is known.
pub struct Things {
    corner: Vec2,
    size: (usize, usize),
    /// From this z on the ground is that of the shore.
    edge: f32,
    land: Land,
    meshes: Vec<(Arc<MeshData>, Mat4)>,
    /// Knows where stones and paths are.
    layout: Arc<Layout>,
}

impl Things {
    /// `map`: as in the file, with its coast. `roofs`: shapes that keep the rain off, and
    /// where they are.
    pub fn new(
        map: &MapDef,
        layout: Arc<Layout>,
        roofs: impl Iterator<Item = (Arc<MeshData>, Mat4)>,
    ) -> Self {
        let corners = (Vec2::from(map.min) - AROUND, Vec2::from(map.max) + AROUND);
        Self::between(map, layout, roofs, corners)
    }

    /// The same for a part of the map only: its corners.
    pub fn between(
        map: &MapDef,
        layout: Arc<Layout>,
        roofs: impl Iterator<Item = (Arc<MeshData>, Mat4)>,
        (corner, high): (Vec2, Vec2),
    ) -> Self {
        let size = (high - corner) / CELL;
        let size = size.ceil().clamp(Vec2::ONE, Vec2::splat(2048.0));
        Self {
            corner,
            size: (size.x as usize, size.y as usize),
            edge: Coast::of(map).map_or(f32::INFINITY, |c| c.edge),
            land: layout.land.clone(),
            meshes: roofs.collect(),
            layout,
        }
    }

    /// `shore`: of a map with a sea, whose surface counts as ground.
    pub fn cover(&self, shore: Option<&Shore>) -> Option<Arc<RainCover>> {
        let cover = RainCover::new(self.corner, CELL, self.size, 0.0);
        let mut cover = match cover {
            Ok(cover) => cover,
            Err(error) => {
                tracing::warn!("no cover from the rain: {error}");
                return None;
            }
        };
        let edge = self.edge;
        cover = cover.with_hard_ground(|x, z| {
            let (square, path) = self.layout.depths(Vec2::new(x, z));
            let on_way = z < edge && square.max(path) > 0.0;
            // Rings on the sea as well.
            let on_sea = z >= edge && shore.is_some_and(|s| s.depth_at(x, z) > 0.0);
            f32::from(u8::from(on_way || on_sea))
        });
        if let Some(shore) = shore {
            let level = shore.level();
            // The land behind the beach is not in its height map.
            cover = cover.with_ground(|x, z| {
                if z < edge {
                    self.land.height(Vec2::new(x, z))
                } else {
                    level + (-shore.depth_at(x, z)).max(0.0)
                }
            });
        } else if !self.land.is_flat() {
            cover = cover.with_ground(|x, z| self.land.height(Vec2::new(x, z)));
        }
        for (mesh, place) in &self.meshes {
            cover.add(mesh, *place);
        }
        Some(Arc::new(cover))
    }
}

pub fn has_roof(cover: &RainCover, ears: Vec3) -> bool {
    cover.height_at(ears.x, ears.z) > ears.y + HEAD + 1.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;

    /// With one model on it.
    fn of(map: &MapDef, model: &str, place: Mat4) -> Things {
        let layout = Arc::new(Layout::of(&Coast::land(map)));
        let model = testing::reader().shape(model).unwrap();
        let roof = (Arc::new(shape(&model)), place);
        Things::new(map, layout, std::iter::once(roof))
    }

    #[test]
    fn the_pier_and_roofs_keep_the_rain_off() {
        let data = testing::data();
        let meadow = &data.maps["meadow"];
        // On the meadow at a place that is level.
        let land = Land::of(meadow);
        let house = land.on(Vec2::new(3.0, 2.0));
        let things = of(meadow, "models/house.glb", Mat4::from_translation(house));
        let cover = things.cover(None).unwrap();
        assert!(cover.height_at(3.0, 2.0) > house.y + 2.0);
        assert!(has_roof(&cover, house));
        assert!(!has_roof(&cover, land.on(Vec2::new(-20.0, 2.0))));
        // Drops end on the hills, which are no roofs.
        let top = land.on(Vec2::new(36.0, -30.0));
        assert!(top.y > 5.0);
        assert!((cover.height_at(top.x, top.z) - top.y).abs() < 0.3);
        assert!(!has_roof(&cover, top));
        // The deck is as high as the land, and so only shows above lower ground.
        let town = &data.maps["town"].scene.things;
        let pier = town.iter().find(|t| t.component.name == "pier").unwrap();
        let model = testing::assets().join(pier.model.as_deref().unwrap());
        let model = shape(&engine::load_gltf(model).unwrap());
        let mut sea = RainCover::new(Vec2::new(0.0, 40.0), CELL, (50, 100), -3.0).unwrap();
        sea.add(&model, crate::things::transform(pier));
        let deck = sea.height_at(8.0, 60.0);
        assert!((-0.3..0.3).contains(&deck), "{deck}");
        assert!(!has_roof(&sea, Vec3::new(8.0, deck, 60.0)));
        assert_eq!(sea.height_at(1.0, 60.0), -3.0);
    }
}
