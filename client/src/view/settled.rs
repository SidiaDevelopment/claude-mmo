//! Where people live on a map: inside of the outline that its look has, or everywhere if
//! it has none.

use engine::Vec2;
use gamedata::MapDef;

#[derive(Clone)]
pub struct Settled {
    /// Its corners, [x, z]. Empty: the whole map.
    outline: Vec<Vec2>,
    min: Vec2,
    max: Vec2,
}

impl Settled {
    pub fn of(map: &MapDef) -> Self {
        let outline = map.scene.look.settled.iter().copied();
        Self {
            outline: outline.map(Vec2::from).collect(),
            min: map.min.into(),
            max: map.max.into(),
        }
    }

    pub fn has_outline(&self) -> bool {
        !self.outline.is_empty()
    }

    /// Metres outside, below 0 inside.
    pub fn outside(&self, at: Vec2) -> f32 {
        if self.outline.is_empty() {
            return (self.min - at).max(at - self.max).max_element();
        }
        let next = self.outline.iter().cycle().skip(1);
        let (mut nearest, mut inside) = (f32::INFINITY, false);
        for (a, b) in self.outline.iter().zip(next) {
            let along = *b - *a;
            let part = (at - *a).dot(along) / along.length_squared().max(1e-6);
            nearest = nearest.min((*a + along * part.clamp(0.0, 1.0)).distance(at));
            if (a.y > at.y) != (b.y > at.y) && at.x < a.x + along.x * (at.y - a.y) / along.y {
                inside = !inside;
            }
        }
        if inside {
            -nearest
        } else {
            nearest
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::testing;

    #[test]
    fn a_town_ends_at_its_wall_and_other_maps_at_their_edge() {
        let data = testing::data();
        let town = Settled::of(&data.maps["town"]);
        assert!(town.has_outline());
        assert!(town.outside(Vec2::new(2.0, -7.5)) < -20.0);
        assert!(town.outside(Vec2::new(5.8, -112.0)) > 5.0);
        assert!(town.outside(Vec2::new(80.0, -20.0)) > 10.0);
        let meadow = Settled::of(&data.maps["meadow"]);
        assert_eq!(meadow.outside(Vec2::new(60.0, 0.0)), -4.0);
        assert_eq!(meadow.outside(Vec2::new(0.0, 70.0)), 6.0);
    }
}
