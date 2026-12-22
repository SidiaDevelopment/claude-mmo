//! Smoke from the chimneys of the map that is being shown.

use std::cell::RefCell;

use engine::{Context, Emitter, Mat4, MeshData, ParticleStyle, SpawnArea, Vec3};

/// Chimney pots end at the highest point of a house. What is this close below
/// it belongs to them, in metres; the ridge is lower.
const POTS: f32 = 0.03;

/// Shared by all maps, because only one of them is shown at a time.
#[derive(Default)]
pub struct Chimneys {
    /// Key of the map whose chimneys smoke.
    smoking: RefCell<Option<(String, Vec<Emitter>)>>,
}

impl Chimneys {
    /// Call every frame. `tops`: where the smoke comes out.
    pub fn show(&self, ctx: &mut Context, map: &str, tops: &[Vec3], on: bool) {
        let mut smoking = self.smoking.borrow_mut();
        let shown = smoking.as_ref().map(|(key, _)| key.as_str());
        if shown == on.then_some(map) {
            return;
        }
        *smoking = None;
        // Also what fights have left behind: it belongs to the other map.
        ctx.clear_particles();
        if on {
            let style = style();
            let emitters = tops
                .iter()
                .map(|top| ctx.create_emitter(&style, Mat4::from_translation(*top)));
            *smoking = Some((map.to_owned(), emitters.collect()));
        }
    }
}

/// Of a small fire: thinner than the engine's.
fn style() -> ParticleStyle {
    let smoke = ParticleStyle::smoke();
    ParticleStyle {
        rate: 6.0,
        area: SpawnArea::Disc(0.2),
        size: [0.35, 1.9],
        color: smoke.color.map(|c| engine::Color { a: c.a * 0.7, ..c }),
        ..smoke
    }
}

/// The middle of the chimney pots of a house: the models have no name for them,
/// but nothing else is as high.
pub fn chimney(house: &MeshData) -> Option<Vec3> {
    let (_, highest) = house.bounds()?;
    let pots = house.vertices.iter().map(|v| Vec3::from(v.position));
    let pots = pots.filter(|p| p.y > highest.y - POTS);
    let (low, high) = pots.fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, high), p| {
        (low.min(p), high.max(p))
    });
    Some(((low + high) * 0.5).with_y(highest.y))
}

#[cfg(test)]
mod tests {
    use super::super::props::Prop;
    use super::*;

    #[test]
    fn every_house_has_a_chimney_of_the_right_size() {
        let assets = crate::game::testing::assets();
        for (house, x, z) in [
            (Prop::House, 2.95, -1.35),
            (Prop::HouseStone, 2.55, -0.9),
            (Prop::HouseThatched, -4.45, 0.0),
        ] {
            let mesh = engine::load_gltf(house.path(&assets)).unwrap();
            let top = chimney(&mesh).unwrap();
            let off = (top - Vec3::new(x, 6.32, z)).abs().max_element();
            assert!(off < 0.1, "{house:?}: {top}");
        }
    }
}
