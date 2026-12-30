//! How a map looks where nothing stands: the sky, the air, and what lies around it.

use serde::{Deserialize, Serialize};

use super::text::is_zero;

/// `#7fb0dc` in a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct Colour(pub u32);

impl From<Colour> for String {
    fn from(colour: Colour) -> Self {
        format!("#{:06x}", colour.0)
    }
}

impl TryFrom<String> for Colour {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        let digits = text.strip_prefix('#').filter(|d| d.len() == 6);
        let number = digits.and_then(|d| u32::from_str_radix(d, 16).ok());
        let number = number.ok_or_else(|| format!("{text:?} is no colour like #7fb0dc"))?;
        Ok(Self(number))
    }
}

/// What stands along the edge of the map without being a thing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Border {
    /// Nothing, or things of the map.
    Open,
    Fence,
}

/// What lies beyond the edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Beyond {
    Grass,
    Forest,
}

/// The sea, towards +z. The beach and all beyond are worked out by the client.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Coast {
    /// The land ends at this z.
    pub edge: f32,
    /// The x of the middle of the beach, whose models have the harbour in their middle.
    /// Plain coast goes on to both sides.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub middle: f32,
    /// The planks over the sand.
    pub way: Way,
}

/// It begins at the edge of the land.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Way {
    /// Its middle.
    pub x: f32,
    pub width: f32,
    pub length: f32,
}

/// Fields that a file leaves out are those of a fair day over open country.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Look {
    /// All that looks random follows from it, like grass and the trees beyond the edge.
    /// The same on every client.
    pub seed: u32,
    /// Any word: what weather comes when follows from it, for the server as well. Maps
    /// with the same word have the same weather.
    pub weather: String,
    /// High above the horizon, for those who have switched off the calculated sky.
    pub sky: Colour,
    /// Linear light from above and from below: red, green, blue.
    pub sky_light: [f32; 3],
    pub ground_light: [f32; 3],
    pub fog: Colour,
    /// Metres from the camera where it begins.
    pub fog_start: f32,
    pub exposure: f32,
    pub haze: f32,
    /// How much of the sky flat clouds cover, 0 to 1, and thick ones, which cover more at
    /// the same number.
    pub clouds: f32,
    pub thick_clouds: f32,
    /// Metres per second along x and z.
    pub cloud_wind: [f32; 2],
    /// Strength of the wind in the plants on a fair day, 0 to 1.
    pub wind: f32,
    pub border: Border,
    pub beyond: Beyond,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coast: Option<Coast>,
    /// The outline of where people live, if that is not the whole map: outside of it the
    /// grass is higher and the country is heard. From the last corner it goes back to the
    /// first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub settled: Vec<[f32; 2]>,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            seed: 1,
            weather: String::new(),
            sky: Colour(0x87b5d9),
            sky_light: [0.40, 0.49, 0.62],
            ground_light: [0.18, 0.22, 0.12],
            fog: Colour(0xb0cfe2),
            fog_start: 50.0,
            exposure: 1.0,
            haze: 0.8,
            clouds: 0.35,
            thick_clouds: 0.3,
            cloud_wind: [9.0, 4.0],
            wind: 0.3,
            border: Border::Fence,
            beyond: Beyond::Forest,
            coast: None,
            settled: Vec::new(),
        }
    }
}

impl Look {
    /// What is wrong with it.
    pub(crate) fn problem(&self) -> Option<&'static str> {
        let light = self.sky_light.iter().chain(&self.ground_light);
        let factors = [self.exposure, self.haze];
        if !light.chain(&factors).all(|v| (0.0..=10.0).contains(v)) {
            return Some("light, exposure and haze must be 0 to 10");
        }
        let parts = [self.clouds, self.thick_clouds, self.wind];
        if !parts.iter().all(|v| (0.0..=1.0).contains(v)) {
            return Some("clouds and wind must be 0 to 1");
        }
        if !(1.0..=90.0).contains(&self.fog_start) {
            return Some("the fog must begin 1 to 90 metres away");
        }
        if !self.cloud_wind.iter().all(|v| v.abs() <= 200.0) {
            return Some("cloud_wind is too strong");
        }
        if let Some(Coast { edge, middle, way }) = &self.coast {
            let sound = edge.is_finite()
                && middle.is_finite()
                && way.x.is_finite()
                && [way.width, way.length]
                    .iter()
                    .all(|v| (0.2..=60.0).contains(v));
            if !sound {
                return Some("the coast needs an edge, and a way with a width and a length");
            }
        }
        let near = |v: &f32| v.abs() <= super::FARTHEST;
        if matches!(self.settled.len(), 1 | 2) || !self.settled.as_flattened().iter().all(near) {
            return Some("settled needs at least three corners");
        }
        None
    }
}
