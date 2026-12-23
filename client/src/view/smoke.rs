//! Smoke from the chimneys and the fires of the map that is being shown.

use std::cell::RefCell;

use engine::{Context, Emitter, Mat4, MeshData, ParticleStyle, SpawnArea, Vec3};

/// Chimney pots end at the highest point of a house. What is this close below
/// it belongs to them, in metres; the ridge is lower.
const POTS: f32 = 0.03;

/// What rises somewhere all the time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rising {
    Smoke,
    /// Of a hearth.
    Flames,
    /// Of a forge.
    Sparks,
}

/// Shared by all maps, because only one of them is shown at a time.
#[derive(Default)]
pub struct Chimneys {
    /// Key of the map whose chimneys smoke.
    smoking: RefCell<Option<(String, Vec<Emitter>)>>,
}

impl Chimneys {
    /// Call every frame. `places`: what comes out where.
    pub fn show(&self, ctx: &mut Context, map: &str, places: &[(Rising, Vec3)], on: bool) {
        let mut smoking = self.smoking.borrow_mut();
        let shown = smoking.as_ref().map(|(key, _)| key.as_str());
        if shown == on.then_some(map) {
            return;
        }
        *smoking = None;
        // Also what fights have left behind: it belongs to the other map.
        ctx.clear_particles();
        if on {
            let styles = [Rising::Smoke, Rising::Flames, Rising::Sparks].map(|r| (r, style(r)));
            let emitters = places.iter().filter_map(|(rising, at)| {
                let (_, style) = styles.iter().find(|(kind, _)| kind == rising)?;
                Some(ctx.create_emitter(style, Mat4::from_translation(*at)))
            });
            *smoking = Some((map.to_owned(), emitters.collect()));
        }
    }
}

fn style(rising: Rising) -> ParticleStyle {
    match rising {
        Rising::Smoke => smoke(),
        Rising::Flames => ParticleStyle {
            rate: 26.0,
            area: SpawnArea::Disc(0.16),
            size: [0.42, 0.14],
            ..ParticleStyle::fire()
        },
        // Now and then one, not as from a blow.
        Rising::Sparks => ParticleStyle {
            rate: 5.0,
            life: 0.5..1.3,
            spread: 40.0,
            speed: 1.0..2.6,
            gravity: 1.6,
            ..ParticleStyle::sparks()
        },
    }
}

/// Of a small fire: thinner than the engine's.
fn smoke() -> ParticleStyle {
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
