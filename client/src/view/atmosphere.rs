//! The sky, the light and the distance of each map. A new map gets its look
//! here; until then it looks like the engine's default.

use engine::{Atmosphere, Color, Context, Wind};

/// Nothing is visible beyond this many metres from the camera. The ground ends
/// 70 m outside the playable area, and nobody should see where.
pub const HORIZON: f32 = 97.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    /// High above the horizon; everywhere if the player has switched off fog.
    sky: Color,
    air: Atmosphere,
    /// Strength of the wind in the grass.
    wind: f32,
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
            },
            _ => Self {
                sky: Color::hex(0x87b5d9),
                air: Atmosphere {
                    fog_end: HORIZON,
                    ..Atmosphere::default()
                },
                wind: 0.3,
            },
        }
    }

    pub fn sky(&self) -> Color {
        self.sky
    }

    pub fn air(&self) -> &Atmosphere {
        &self.air
    }

    /// `wind_time`: see [`GrassOptions`](super::grass::GrassOptions).
    pub fn apply(&self, ctx: &mut Context, wind_time: Option<f64>) {
        ctx.set_sky_color(self.sky);
        ctx.set_atmosphere(self.air);
        ctx.set_wind(Wind {
            strength: self.wind,
            time: wind_time,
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
