//! The ground of a map that has pictures of it: how high it is drawn, and where cobbles
//! and bare earth are. Where one can walk is up to the heights of the map: feet are higher
//! on bridges and floors.

use std::sync::Arc;

use engine::Vec2;
use gamedata::map::painted::Painted;
use gamedata::MapDef;

use super::coast::Coast;
use super::settled::Settled;

pub struct PaintedLand {
    painted: Arc<Painted>,
    /// The z where the land ends and the beach begins, both at the height 0.
    sea: Option<f32>,
    settled: Settled,
}

impl PaintedLand {
    /// `None` for a map without pictures.
    pub fn of(map: &MapDef) -> Option<Arc<Self>> {
        Some(Arc::new(Self {
            painted: map.scene.painted.clone()?,
            sea: Coast::of(map).map(|coast| coast.edge),
            settled: Settled::of(map),
        }))
    }

    /// The ground, also under bridges. Around the map it goes over into gentle hills,
    /// which end at the beach.
    pub fn height(&self, at: Vec2) -> f32 {
        let ground = &self.painted.ground;
        let (min, max) = ground.bounds();
        let edge = at.clamp(min.into(), max.into());
        let out = edge.distance(at);
        let height = ground.height_at(at.x, at.y);
        if out <= 0.0 {
            return height;
        }
        let from_sea = self
            .sea
            .map_or(1.0, |sea| ((sea - at.y) / 60.0).clamp(0.0, 1.0));
        let waves = (at.x * 0.031 + 1.0).sin() * (at.y * 0.027).sin();
        height + from_sea * (out.min(200.0) * 0.05 + 3.0 * waves * (out / 60.0).min(1.0))
    }

    /// The lowest and the highest ground where people live.
    pub fn extent(&self) -> (f32, f32) {
        let ground = &self.painted.ground;
        let [columns, rows] = ground.size();
        let all = (0..rows).flat_map(|j| (0..columns).map(move |i| (i, j)));
        let lived_in = |(i, j): &(usize, usize)| {
            let at = Vec2::from(ground.position(*i, *j));
            self.settled.outside(at) < 0.0
        };
        let none = (f32::INFINITY, f32::NEG_INFINITY);
        let (low, high) = all.filter(lived_in).fold(none, |(low, high), (i, j)| {
            let height = ground.sample(i, j);
            (low.min(height), high.max(height))
        });
        if low <= high {
            (low, high)
        } else {
            (0.0, 0.0)
        }
    }

    /// See [`Painted::depths`].
    pub fn depths(&self, at: Vec2) -> (f32, f32) {
        self.painted.depths(at.to_array())
    }

    /// See [`Painted::free`].
    pub fn free(&self, at: Vec2) -> f32 {
        self.painted.free(at.to_array())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::testing;

    fn town() -> Arc<PaintedLand> {
        PaintedLand::of(&testing::data().maps["town"]).unwrap()
    }

    #[test]
    fn the_ground_of_the_town_is_what_is_known_of_it() {
        let town = town();
        // The gate is higher than the square, and that higher than the quay.
        let height = |x, z| town.height(Vec2::new(x, z));
        assert!(height(5.8, -95.0) > 9.0);
        assert!((5.0..6.0).contains(&height(2.0, -7.5)));
        assert!((0.5..1.0).contains(&height(0.0, 35.0)));
        // Cobbles on the square, earth on the farm lane, grass behind the houses.
        let depths = |x, z| town.depths(Vec2::new(x, z));
        assert!(depths(2.0, -7.5).0 > 1.0);
        assert!(depths(-20.0, -60.0).0 < 0.0);
        assert!(PaintedLand::of(&testing::data().maps["meadow"]).is_none());
    }

    #[test]
    fn the_ground_meets_the_beach_everywhere() {
        let town = town();
        for x in -300..300 {
            let height = town.height(Vec2::new(x as f32, 40.0));
            assert!(height.abs() < 0.02, "{height} at {x}");
        }
        // And has no step where the hills begin.
        for z in -110..40 {
            let at = |x| town.height(Vec2::new(x, z as f32));
            assert!((at(72.01) - at(71.99)).abs() < 0.05);
        }
    }

    #[test]
    fn feet_are_on_the_ground_that_is_drawn() {
        let town = town();
        let data = testing::data();
        let world = collision::CollisionWorld::new(&data.maps["town"]);
        let radius = data.game.player.radius;
        // There feet are on planks and stones, which are models.
        let decks = [
            (Vec2::new(5.5, 40.0), Vec2::new(10.5, 72.0)),
            (Vec2::new(21.0, -76.0), Vec2::new(35.0, -71.0)),
            (Vec2::new(25.0, -17.5), Vec2::new(35.0, -14.5)),
        ];
        let (mut count, mut off) = (0, Vec::new());
        for (x, z) in (-134..134).flat_map(|x| (-226..140).map(move |z| (x, z))) {
            let at = Vec2::new(x as f32, z as f32) * 0.5;
            let place = protocol::Vec3 {
                x: at.x,
                y: 0.0,
                z: at.y,
            };
            let on_deck = decks
                .iter()
                .any(|(a, b)| at.cmpgt(*a).all() && at.cmplt(*b).all());
            if on_deck || !world.is_free(place, radius) {
                continue;
            }
            count += 1;
            let step = world.height_at(at.x, at.y) - town.height(at);
            if step.abs() > 0.1 {
                off.push((at, step));
            }
        }
        assert!(count > 30_000, "{count}");
        assert!(
            off.is_empty(),
            "{}: {:?}",
            off.len(),
            &off[..off.len().min(30)]
        );
    }
}
