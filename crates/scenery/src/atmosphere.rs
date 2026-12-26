//! The sky, the light and the distance of a map, as its look says.

use engine::{
    Atmosphere, CloudQuality, Clouds, Cloudscape, Color, Context, Light, LightLevels, Sky, SkyFog,
    Vec2, Wind,
};

use super::clock::Moment;
use super::grass::GrassOptions;
use super::skies;

/// Nothing is visible beyond this many metres from the camera, times
/// [`ViewDistance::fog`](super::scene_options::ViewDistance::fog).
pub const HORIZON: f32 = 97.0;

/// What the sky window changes, to try out how the sky looks. Not saved.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SkyTuning {
    /// How much of the sky the clouds cover, from 0 to 1, instead of what the
    /// map has by itself.
    pub clouds: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    /// High above the horizon; everywhere if the player has switched off fog.
    sky: Color,
    air: Atmosphere,
    /// Strength of the wind in the plants.
    wind: f32,
    haze: f32,
    /// How much of the calculated sky the flat clouds cover.
    clouds: f32,
    /// The same for clouds with a thickness, which cover more at the same number.
    thick_clouds: f32,
    /// Metres per second, along X and Z. Thick clouds only have its speed, and move
    /// where the wind in the grass blows to.
    drift: Vec2,
}

impl Look {
    pub fn of(look: &gamedata::map::look::Look) -> Self {
        let linear = |[r, g, b]: [f32; 3]| Color::linear(r, g, b);
        Self {
            sky: Color::hex(look.sky.0),
            air: Atmosphere {
                sky_light: linear(look.sky_light),
                ground_light: linear(look.ground_light),
                fog_color: Color::hex(look.fog.0),
                fog_start: look.fog_start,
                fog_end: HORIZON,
                exposure: look.exposure,
            },
            wind: look.wind,
            haze: look.haze,
            clouds: look.clouds,
            thick_clouds: look.thick_clouds,
            drift: look.cloud_wind.into(),
        }
    }

    /// How much of the sky the clouds of the map cover, from 0 to 1. `thick`:
    /// those with a thickness, which cover more at the same number.
    pub fn cloud_cover(&self, thick: bool) -> f32 {
        if thick {
            self.thick_clouds
        } else {
            self.clouds
        }
    }

    /// Strength of the wind in good weather.
    pub fn wind(&self) -> f32 {
        self.wind
    }

    /// `ground`: mean colour of the ground, which the sky is reflected from.
    /// `moment`: `None` is the eternal noon, as is any time without a
    /// calculated sky. `clear`: a factor on how far one sees, for an eye that is far away.
    pub fn apply(
        &self,
        ctx: &mut Context,
        ground: Color,
        options: &GrassOptions,
        moment: Option<&Moment>,
        clear: f32,
    ) {
        let mut air = self.air;
        let farther = options.scene.view.fog() * clear;
        // In rain and mist it begins nearer still than it ends.
        let shown = &options.weather;
        let view = shown.numbers.view;
        air.fog_start *= farther * view * view;
        air.fog_end *= farther * view;
        // Rain hides most near the ground, where it splashes; roofs and crowns of trees
        // stand out of it.
        let low = shown.numbers.rain.clamp(0.0, 1.0).sqrt();
        let mut light = Light::default();
        let quality = options.scene.clouds;
        let thick = quality != CloudQuality::Off;
        let mut levels = LightLevels::default();
        let mut sky = options.scene.calculated_sky(ctx).then(|| {
            // Clouds that come with a front are fast.
            let hurry = shown.front.map_or(1.0, |front| front.hurry());
            Sky {
                haze: self.haze,
                ground,
                clouds: Clouds {
                    front: skies::cloud_front(shown, self.cloud_cover(thick))
                        .filter(|_| options.sky.clouds.is_none()),
                    cover: options
                        .sky
                        .clouds
                        .unwrap_or_else(|| skies::cover(shown, self.cloud_cover(thick)))
                        .clamp(0.0, 1.0),
                    velocity: self.drift * (1.0 + 1.6 * shown.numbers.wind) * hurry,
                    time: options.wind_time,
                },
                fog: SkyFog {
                    falloff: 60.0 - 36.0 * low,
                    ..SkyFog::default()
                },
                ..Sky::default()
            }
        });
        if let Some(sky) = &mut sky {
            light.color = sky.sunlight(light.direction);
            if let Some(moment) = moment {
                (light.direction, light.color) = moment.night.main_light(sky);
            }
            let night = moment.map_or(0.0, Moment::lamps);
            levels = skies::change_light(shown, night, sky);
        }
        ctx.set_night(moment.map(|m| engine::Night {
            time: options.wind_time,
            ..m.night
        }));
        ctx.set_night_look(moment.map(Moment::colours).unwrap_or_default());
        ctx.set_light(light);
        ctx.set_light_levels(levels);
        ctx.set_sky(sky);
        // The login screen has a sky as well: what clouds need is made there.
        ctx.set_cloudscape(thick.then(|| Cloudscape {
            quality,
            ..Cloudscape::default()
        }));
        ctx.set_sky_color(self.sky);
        ctx.set_atmosphere(air);
        ctx.set_wind(Wind {
            direction: shown.wind_direction(),
            strength: shown.wind_strength(self.wind),
            time: options.wind_time,
            ..Wind::default()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_map_has_its_own_look() {
        let data = crate::testing::data();
        let looks = data.maps.iter().map(|map| Look::of(&map.scene.look));
        let looks: Vec<Look> = looks.collect();
        assert!(looks.iter().all(|l| l.air.fog_start < l.air.fog_end));
        assert_ne!(looks[0], looks[1]);
    }
}
