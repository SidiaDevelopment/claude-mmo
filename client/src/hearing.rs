//! What is heard on a map without anything happening: worked out from its scenery, which
//! itself knows nothing of sounds.

use engine::{Vec2, Vec3};
use gamedata::MapDef;
use scenery::scene::Scenery;
use scenery::shore::Seaside;
use scenery::weather::Shown;

use crate::ambience::heard::{Now, Sources};
use crate::sea_sound::{AtSea, Earshot};
use crate::weather_sound::Heard;

pub struct Hearing {
    /// Where sounds come from.
    sources: Sources,
    /// Only of a map with a sea.
    sea: Option<Earshot>,
}

impl Hearing {
    pub fn new(map: &MapDef, scenery: &Scenery) -> Self {
        let earshot =
            |sea: &Seaside| Earshot::of_shore(&sea.shore, sea.near, sea.pier, sea.boats.clone());
        Self {
            sources: Sources::new(map, scenery.forges()),
            sea: scenery.seaside().map(earshot),
        }
    }

    pub fn sources(&self) -> &Sources {
        &self.sources
    }

    /// What of the sea is heard at a place; `None` on a map without one.
    pub fn at_sea(&self, scenery: &Scenery, ears: Vec3, shown: &Shown) -> Option<AtSea> {
        let (earshot, sea) = self.sea.as_ref().zip(scenery.seaside())?;
        let at = Vec2::new(ears.x, ears.z);
        let wet = sea.shore.depth_at(at.x, at.y) >= 0.0;
        let heard = AtSea {
            heard: earshot.heard(at, wet, sea.sea_state),
            to_shore: earshot.nearest(at).map_or(Vec2::ZERO, |p| p - at),
        };
        Some(heard.in_weather(shown.numbers.sea))
    }
}

pub fn weather_at(scenery: &Scenery, ears: Vec3, shown: &Shown) -> Heard {
    Heard::of(shown, scenery.wind(), scenery.has_roof(ears))
}

/// The hour and the weather that are shown, for the sounds of [`Hearing::sources`].
pub fn now(scenery: &Scenery, shown: &Shown, sea: Option<&AtSea>) -> Now {
    Now {
        hour: scenery.hour(),
        rain: shown.numbers.rain,
        wind: shown.numbers.wind,
        sea: sea.map_or(0.0, |sea| sea.heard.sea),
    }
}
