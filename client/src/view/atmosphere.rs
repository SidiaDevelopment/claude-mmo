//! The sky, the light and the distance of each map. A new map gets its look
//! here; until then it looks like the engine's default.

use engine::{
    Atmosphere, CloudQuality, Clouds, Cloudscape, Color, Context, Light, Sky, SkyFog, Vec2, Wind,
};

use super::clock::Moment;
use super::grass::GrassOptions;
use super::weather;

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
    weather: Weather,
}

/// The calculated sky of a map, which takes the place of the colours above.
/// At noon the sun stands where the baked light was made for, on every map.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Weather {
    /// Factor on the light of the sky.
    brightness: f32,
    haze: f32,
    /// How much of the sky the flat clouds cover.
    clouds: f32,
    /// The same for clouds with a thickness, which cover more at the same number.
    thick_clouds: f32,
    /// Metres per second, along X and Z. Thick clouds only have its speed, and move
    /// where the wind in the grass blows to.
    drift: Vec2,
    /// In place of that of the air.
    exposure: f32,
}

impl Weather {
    const FAIR: Self = Self {
        brightness: 1.0,
        haze: 0.8,
        clouds: 0.35,
        thick_clouds: 0.30,
        drift: Vec2::new(9.0, 4.0),
        exposure: 1.0,
    };
}

impl Look {
    /// `map`: the key of the map.
    pub fn of(map: &str) -> Self {
        match map {
            // A warm, clear afternoon among light stone.
            "town" => Self {
                sky: Color::hex(0x7fb0dc),
                air: Atmosphere {
                    sky_light: Color::linear(0.42, 0.48, 0.60),
                    ground_light: Color::linear(0.24, 0.21, 0.15),
                    fog_color: Color::hex(0xb4d0e6),
                    fog_start: 52.0,
                    fog_end: HORIZON,
                    exposure: 1.0,
                    lightmap_occlusion: 0.5,
                },
                // Between walls and houses.
                wind: 0.16,
                weather: Weather {
                    clouds: 0.3,
                    thick_clouds: 0.26,
                    drift: Vec2::new(6.0, 3.0),
                    ..Weather::FAIR
                },
            },
            // Open grass: greener light from below, a little more haze.
            "meadow" => Self {
                sky: Color::hex(0x79aedb),
                air: Atmosphere {
                    sky_light: Color::linear(0.40, 0.49, 0.62),
                    ground_light: Color::linear(0.18, 0.22, 0.12),
                    fog_color: Color::hex(0xabcfdf),
                    fog_start: 48.0,
                    fog_end: HORIZON,
                    exposure: 1.05,
                    lightmap_occlusion: 0.5,
                },
                wind: 0.38,
                weather: Weather {
                    haze: 1.2,
                    clouds: 0.36,
                    thick_clouds: 0.31,
                    drift: Vec2::new(13.0, 6.0),
                    exposure: 1.05,
                    ..Weather::FAIR
                },
            },
            _ => Self {
                sky: Color::hex(0x87b5d9),
                air: Atmosphere {
                    fog_end: HORIZON,
                    ..Atmosphere::default()
                },
                wind: 0.3,
                weather: Weather::FAIR,
            },
        }
    }

    /// How much of the sky the clouds of the map cover, from 0 to 1. `thick`:
    /// those with a thickness, which cover more at the same number.
    pub fn cloud_cover(&self, thick: bool) -> f32 {
        if thick {
            self.weather.thick_clouds
        } else {
            self.weather.clouds
        }
    }

    /// Strength of the wind in good weather.
    pub fn wind(&self) -> f32 {
        self.wind
    }

    pub fn sky(&self) -> Color {
        self.sky
    }

    pub fn air(&self) -> &Atmosphere {
        &self.air
    }

    /// `ground`: mean colour of the ground, which the sky is reflected from.
    /// `moment`: `None` is the eternal noon, as is any time without a
    /// calculated sky.
    pub fn apply(
        &self,
        ctx: &mut Context,
        ground: Color,
        options: &GrassOptions,
        moment: Option<&Moment>,
    ) {
        let mut air = self.air;
        let farther = options.scene.view.fog();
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
        let mut baked = moment.map_or(1.0, Moment::baked);
        let mut sky = options.scene.calculated_sky(ctx).then(|| {
            let own = self.weather;
            // Clouds that come with a front are fast.
            let hurry = shown.front.map_or(1.0, |front| front.hurry());
            Sky {
                brightness: own.brightness,
                haze: own.haze,
                ground,
                clouds: Clouds {
                    front: weather::cloud_front(shown, self.cloud_cover(thick))
                        .filter(|_| options.sky.clouds.is_none()),
                    cover: options
                        .sky
                        .clouds
                        .unwrap_or_else(|| weather::cover(shown, self.cloud_cover(thick)))
                        .clamp(0.0, 1.0),
                    velocity: own.drift * (1.0 + 1.6 * shown.numbers.wind) * hurry,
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
            air.exposure = self.weather.exposure;
            light.color = sky.sunlight(light.direction);
            if let Some(moment) = moment {
                (light.direction, light.color) = moment.night.main_light(sky);
            }
            let night = moment.map_or(0.0, Moment::lamps);
            weather::change_light(shown, night, sky, &mut light, &mut baked);
        }
        ctx.set_night(moment.map(|m| engine::Night {
            time: options.wind_time,
            ..m.night
        }));
        ctx.set_night_look(moment.map(Moment::colours).unwrap_or_default());
        ctx.set_baked_brightness(baked);
        ctx.set_light(light);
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
        let data = crate::game::testing::data();
        for key in data.maps.keys() {
            let look = Look::of(key);
            assert_ne!(look, Look::of("no such map"), "{key}");
            assert!(look.air.fog_start < look.air.fog_end);
        }
    }
}
