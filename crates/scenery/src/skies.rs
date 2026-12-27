//! Puts the weather of [`crate::weather`] into the scene.

use std::cell::OnceCell;
use std::sync::Arc;

use engine::{
    CloudFront, CloudSide, Context, DistantRain, LightLevels, Lightning, RainCover, RainQuality,
    Shore, Sky, Vec3, WaterQuality, Weather,
};

use super::grass::GrassOptions;
use super::rain_cover::{has_roof, Things};
use crate::weather::{Numbers, Shown};

/// How much more of its light the sky keeps on a stormy night than it looks like, or
/// people away from lamps would not be seen.
const KEPT_AT_NIGHT: f32 = 0.3;

/// THE ONE PLACE where the weather changes the light of a scene. (The light of a
/// flash is made by the engine: `Weather::lightning`.)
///
/// `night`: from 0 by day to 1.
pub fn change_light(shown: &Shown, night: f32, sky: &mut Sky) -> LightLevels {
    let numbers = &shown.numbers;
    // A night that is as much darker as a day would be black.
    let around = numbers.light.powf(1.0 - 0.45 * night);
    // Of the sky: its picture, the clouds, the fog and the ambient light.
    sky.brightness *= around;
    LightLevels {
        // Of the sun or moon, with what is thrown back of it.
        sun: numbers.sun,
        // Of the light that arrives from the sky, on top of its own brightness.
        sky: 1.0 + KEPT_AT_NIGHT * night * (1.0 - around).max(0.0),
    }
}

/// How much of the sky the clouds cover, on a map with this much by itself.
pub fn cover(shown: &Shown, own: f32) -> f32 {
    cover_of(&shown.numbers, own)
}

fn cover_of(numbers: &Numbers, own: f32) -> f32 {
    let cover = numbers.cover.clamp(0.0, 2.0);
    if cover <= 1.0 {
        own * cover
    } else {
        own + (1.0 - own) * (cover - 1.0)
    }
}

/// The line of clouds that is on its way over the sky, if there is one. `own`: as in
/// [`cover`].
pub fn cloud_front(shown: &Shown, own: f32) -> Option<CloudFront> {
    let front = shown.front?;
    let side = |numbers: &Numbers| CloudSide {
        cover: cover_of(numbers, own).clamp(0.0, 1.0),
        // More than it really is: haze in front of far clouds takes most of it away.
        brightness: (numbers.light / shown.numbers.light.max(0.05))
            .powf(1.5)
            .clamp(0.2, 4.0),
    };
    Some(CloudFront {
        toward: front.toward,
        edge: front.gone,
        width: front.width,
        ahead: side(&front.ahead),
        behind: side(&front.behind),
    })
}

/// What rain needs to know of a map.
pub struct Ground {
    things: Things,
    cover: OnceCell<Option<Arc<RainCover>>>,
    has_sea: bool,
}

impl Ground {
    pub fn new(things: Things, has_sea: bool) -> Self {
        Self {
            things,
            cover: OnceCell::new(),
            has_sea,
        }
    }

    /// Makes it before the map is drawn: that takes long. `shore`: of the sea, if there is one.
    pub fn prepare(&self, shore: Option<&Shore>) {
        self.cover.get_or_init(|| self.things.cover(shore));
    }

    /// Made when the map is first drawn if nobody did before, because only the sea knows how
    /// high the beach is.
    fn cover(&self, ctx: &Context, water: WaterQuality) -> Option<Arc<RainCover>> {
        let made = self.cover.get();
        if made.is_none() {
            let shore = ctx.water().and_then(|w| w.shore.clone());
            // Not known before the second picture.
            if shore.is_none() && self.has_sea && water != WaterQuality::Off {
                return None;
            }
            let start = std::time::Instant::now();
            let shore = shore.filter(|_| self.has_sea);
            let cover = self.things.cover(shore.as_deref());
            tracing::debug!(took = ?start.elapsed(), "made the cover from the rain");
            return self.cover.get_or_init(|| cover).clone();
        }
        made.cloned().flatten()
    }

    /// Call before the water is drawn, whose waves follow. `night`: as for
    /// [`change_light`].
    pub fn show(&self, ctx: &mut Context, options: &GrassOptions, night: f32) {
        let shown = &options.weather;
        let numbers = &shown.numbers;
        let cover = self.cover(ctx, options.scene.water);
        let wind = shown.wind_direction() * (1.0 + 6.0 * numbers.wind * (1.0 + 0.4 * shown.gust));
        ctx.set_weather(Weather {
            rain: numbers.rain,
            quality: options.scene.rain,
            wind,
            wetness: shown.wetness,
            gloom: numbers.gloom,
            cover: cover.filter(|_| options.scene.rain != RainQuality::Off),
            lightning: shown.flash.map(|flash| Lightning {
                place: flash.place,
                // Eyes that are used to the dark are not to be dazzled.
                light: flash.light * (1.0 - 0.45 * night),
                color: Lightning::WHITE,
                bolt: flash.bolt,
                channel: flash.channel,
                branches: flash.branches,
            }),
            distant: shown.front.and_then(|front| {
                let (to, metres, amount) = front.distant_rain()?;
                Some(DistantRain { to, metres, amount })
            }),
            sea_state: Some(numbers.sea),
            time: options.wind_time,
        });
    }

    /// Whether there is a roof over somebody with ears here.
    pub fn has_roof(&self, ears: Vec3) -> bool {
        let cover = self.cover.get().and_then(Option::as_ref);
        cover.is_some_and(|cover| has_roof(cover, ears))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::weather::{Look, State};

    fn shown(state: State) -> Shown {
        Shown {
            numbers: state.numbers(),
            ..Shown::default()
        }
    }

    #[test]
    fn fair_weather_leaves_the_light_alone_and_a_storm_is_dark() {
        let changed = |state: State, night: f32| {
            let mut sky = Sky::default();
            let levels = change_light(&shown(state), night, &mut sky);
            (sky, levels)
        };
        for night in [0.0, 1.0] {
            let fair = changed(State::Fair, night);
            assert_eq!(fair, (Sky::default(), LightLevels::default()));
        }
        let (sky, levels) = changed(State::Thunderstorm, 0.0);
        assert!(sky.brightness < 0.3 && levels.sky == 1.0 && levels.sun < 0.01);
        let (at_night, levels) = changed(State::Thunderstorm, 1.0);
        assert!(at_night.brightness > sky.brightness && at_night.brightness < 0.6);
        // Still darker than a night without clouds.
        assert!(at_night.brightness * levels.sky < 1.0 && levels.sky > 1.05);
    }

    #[test]
    fn clouds_go_from_few_to_a_closed_layer() {
        let own = 0.26;
        assert!(cover(&shown(State::Clear), own) < 0.1);
        assert_eq!(cover(&shown(State::Fair), own), own);
        assert!(cover(&shown(State::Overcast), own) > 0.85);
        assert_eq!(cover(&shown(State::Thunderstorm), own), 1.0);
    }
}
