//! What keeps the rain off on a map: roofs, stalls, the pier. The engine lets drops
//! end there and splash on it.

use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use engine::{load_gltf, Mat4, MeshData, RainCover, Shore, Vec2, Vec3};
use gamedata::MapDef;
use serde::Deserialize;

use super::coast::Coast;
use super::land::Land;
use super::layout::Layout;
use super::props::Prop;

/// Side of a cell in metres.
const CELL: f32 = 0.4;
/// So far around the part of the map where players are.
const AROUND: f32 = 24.0;
/// Something this far above the ears is a roof.
const HEAD: f32 = 1.2;

/// Where the pier stands, as [`super::shore`] reads it.
const LAYOUT: &str = include_str!("../../../tools/blender/shore_layout.json");

#[derive(Deserialize)]
struct LayoutFile {
    /// Model, x, y, z, degrees, scale.
    things: Vec<(String, f32, f32, f32, f32, f32)>,
}

/// What of the models is needed, for all maps.
#[derive(Default)]
pub struct Shelters(HashMap<Prop, Arc<MeshData>>);

impl Shelters {
    /// Only its shape. Trees let the rain through.
    pub fn add(&mut self, prop: Prop, model: &MeshData) {
        if matches!(
            prop,
            Prop::House
                | Prop::HouseStone
                | Prop::HouseThatched
                | Prop::Well
                | Prop::MarketStall
                | Prop::Barrel
                | Prop::Crate
                | Prop::HayBale
        ) {
            self.0.insert(prop, Arc::new(shape(model)));
        }
    }
}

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
    layout: Rc<Layout>,
}

impl Things {
    /// `map`: as in the file, with its coast. `things`: every prop on it. `roofs`: other
    /// shapes that keep the rain off.
    pub fn new(
        map: &MapDef,
        layout: Rc<Layout>,
        shelters: &Shelters,
        things: impl Iterator<Item = (Prop, Mat4)>,
        roofs: impl Iterator<Item = (Arc<MeshData>, Mat4)>,
        assets: &Path,
    ) -> Self {
        let corner = Vec2::from(map.min) - AROUND;
        let size = (Vec2::from(map.max) + AROUND - corner) / CELL;
        let size = size.ceil().clamp(Vec2::ONE, Vec2::splat(2048.0));
        let mut meshes: Vec<_> = roofs.collect();
        for (prop, place) in things {
            if let Some(mesh) = shelters.0.get(&prop) {
                meshes.push((mesh.clone(), place));
            }
        }
        if let Some(coast) = Coast::of(&map.key) {
            match pier(coast, assets) {
                Ok((pier, place)) => meshes.push((Arc::new(pier), place)),
                // Rain falls through it then.
                Err(error) => tracing::warn!("the pier keeps no rain off: {error:#}"),
            }
        }
        Self {
            corner,
            size: (size.x as usize, size.y as usize),
            edge: Coast::of(&map.key).map_or(f32::INFINITY, |c| c.edge),
            land: layout.land.clone(),
            meshes,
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

fn pier(coast: &Coast, assets: &Path) -> anyhow::Result<(MeshData, Mat4)> {
    let layout: LayoutFile = serde_json::from_str(LAYOUT)?;
    let found = layout.things.into_iter().find(|t| t.0 == "pier");
    let (_, x, y, z, degrees, scale) =
        found.ok_or_else(|| anyhow::anyhow!("the layout has no pier"))?;
    let place = Mat4::from_translation(Vec3::new(x, y, z + coast.edge))
        * Mat4::from_rotation_y(degrees.to_radians())
        * Mat4::from_scale(Vec3::splat(scale));
    let model = load_gltf(assets.join("models/pier.gltf"))?;
    Ok((shape(&model), place))
}

pub fn has_roof(cover: &RainCover, ears: Vec3) -> bool {
    cover.height_at(ears.x, ears.z) > ears.y + HEAD + 1.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::testing;

    fn of(map: &MapDef, shelters: &Shelters, things: &[(Prop, Mat4)]) -> Things {
        let layout = Rc::new(testing::layout(&Coast::land(map)));
        let things = things.iter().copied();
        let roofs = std::iter::empty();
        Things::new(map, layout, shelters, things, roofs, &testing::assets())
    }

    #[test]
    fn the_pier_and_roofs_keep_the_rain_off() {
        let data = testing::lands();
        let assets = testing::assets();
        let mut shelters = Shelters::default();
        shelters.add(Prop::House, &load_gltf(Prop::House.path(&assets)).unwrap());
        shelters.add(Prop::Oak, &MeshData::plane(9.0));
        assert_eq!(shelters.0.len(), 1);
        let house = [(
            Prop::House,
            Mat4::from_translation(Vec3::new(3.0, 0.0, 2.0)),
        )];
        let things = of(&data.maps["town"], &shelters, &house);
        let cover = things.cover(None).unwrap();
        assert!(cover.height_at(3.0, 2.0) > 2.0);
        assert!(has_roof(&cover, Vec3::new(3.0, 0.0, 2.0)));
        assert!(!has_roof(&cover, Vec3::new(-20.0, 0.0, 2.0)));
        // Drops end on the hills, which are no roofs.
        let meadow = &data.maps["meadow"];
        let hills = of(meadow, &shelters, &[]);
        let hills = hills.cover(None).unwrap();
        let knoll = Vec2::new(36.0, -30.0);
        let top = Land::of(meadow).on(knoll);
        assert!(top.y > 5.0);
        assert!((hills.height_at(top.x, top.z) - top.y).abs() < 0.3);
        assert!(!has_roof(&hills, top));
        // The deck is as high as the land, and so only shows above lower ground.
        let (pier, place) = pier(Coast::of("town").unwrap(), &assets).unwrap();
        let mut sea = RainCover::new(Vec2::new(0.0, 40.0), CELL, (50, 100), -3.0).unwrap();
        sea.add(&pier, place);
        let deck = sea.height_at(8.0, 60.0);
        assert!((-0.3..0.3).contains(&deck), "{deck}");
        assert!(!has_roof(&sea, Vec3::new(8.0, deck, 60.0)));
        assert_eq!(sea.height_at(1.0, 60.0), -3.0);
    }
}
