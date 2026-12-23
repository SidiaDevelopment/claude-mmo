//! What the game says about the sea: [`Water`]. The waves themselves are in
//! [`waves`], the coast in [`shore`], things that float in [`floating`];
//! `render/water.rs` draws it. Nothing in here needs a graphics device, so a
//! server can ask for the same sea. `WATER.md` describes how to use it.

mod contact;
mod floating;
mod inland;
mod rim;
mod shore;
mod waves;

use std::sync::Arc;

use glam::Vec2;

pub use contact::WaterObstacle;
pub(crate) use contact::{Contacts, ObstacleRecord, CELL, CELLS, HULLS, MOST};
pub use floating::{Floating, Hull, Mooring};
pub use inland::{InlandVertex, InlandWater};
pub use rim::boat_rim;
pub(crate) use rim::lid;
pub use shore::Shore;
pub use waves::{Sea, Surf, Waves};
pub(crate) use waves::{GROUPS, WAVES};

use crate::Color;

/// How much work the [`Water`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WaterQuality {
    /// Not drawn at all.
    Off,
    /// Reflects only the calculated sky; the ground below is seen sharply.
    Low,
    /// Also reflects what is on the screen: clouds, the pier, the shore.
    #[default]
    Medium,
    /// Looks for reflections in smaller steps and further away.
    High,
}

/// A sea, or a lake; for the game to set with
/// [`Context::set_water`](crate::Context::set_water). `crates/engine/WATER.md`
/// describes how to use it.
#[derive(Debug, Clone)]
pub struct Water {
    pub quality: WaterQuality,
    /// Height of the calm surface in the world, in metres.
    pub level: f32,
    /// From 0 (calm: waves of a hand's breadth) over 0.5 (as high as a metre) to
    /// 1 (a storm, three metres). May change slowly at any time: only the heights
    /// change, so nothing jumps.
    pub sea_state: f32,
    /// Factor on the height of all waves: 0 is a pond without any.
    pub waves: f32,
    /// Where the waves move to: X and Z, any length. `None`: where the
    /// [`Wind`](crate::Wind) blows to when the water is set or drawn. The sea
    /// jumps when this changes, so choose it for a map.
    pub direction: Option<Vec2>,
    /// Seconds. `None`: [`Context::elapsed`](crate::Context::elapsed). The same time is
    /// always the same sea: with the time of the server, all players see the same
    /// one.
    pub time: Option<f64>,
    /// Where the land is. Without one the sea is deep everywhere, and simply ends
    /// where the ground is higher.
    pub shore: Option<Arc<Shore>>,
    /// What stands in the water and does not move: rocks, posts. Foam and spray come up
    /// where waves hit them. Keep the list: a new one is looked at from the start.
    pub obstacles: Arc<[WaterObstacle]>,
    pub look: WaterLook,
    /// Streams and ponds, at heights of their own.
    pub inland: Option<Arc<InlandWater>>,
}

impl Default for Water {
    fn default() -> Self {
        Self {
            quality: WaterQuality::default(),
            level: 0.0,
            sea_state: 0.0,
            waves: 1.0,
            direction: None,
            time: None,
            shore: None,
            obstacles: Arc::new([]),
            look: WaterLook::default(),
            inland: None,
        }
    }
}

impl Water {
    /// The waves, to ask for heights and to let things float on. `wind`: used if
    /// [`direction`](Self::direction) is not set. [`Context::water_waves`] does
    /// this with the wind of the scene.
    ///
    /// [`Context::water_waves`]: crate::Context::water_waves
    pub fn waves(&self, wind: Vec2) -> Waves {
        Waves::new(self, self.direction.unwrap_or(wind))
    }
}

/// Colours of the [`Water`], in linear light.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WaterLook {
    /// How much of each colour a metre of water takes away. Red goes first; that
    /// makes shallow water over sand turquoise.
    pub absorption: Color,
    /// Colour of deep water from above in white light.
    pub deep: Color,
    /// How rough the small ripples are; 1 is natural.
    pub ripples: f32,
    /// How much foam there is, on crests and at the shore.
    pub foam: f32,
}

impl Default for WaterLook {
    fn default() -> Self {
        Self {
            absorption: Color::linear(0.42, 0.105, 0.09),
            deep: Color::linear(0.006, 0.045, 0.055),
            ripples: 1.0,
            foam: 1.0,
        }
    }
}
