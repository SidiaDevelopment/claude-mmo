//! How long the grass is at a place: patches of tall grass and of lawn that
//! follow from smooth noise, and what people and walls do to them.
//! [`super::Turf`] asks for every plant. Only the place on the map counts, so it
//! is the same for every player.

use engine::Vec2;

use super::super::layout::Layout;
use super::smooth;

/// How much taller the grass is along the edges of paths, where nobody walks
/// and nobody mows: 0 is as tall as elsewhere, 1 turns lawn into the tallest
/// grass, and below 0 it is shorter there.
pub const PATH_EDGE: f32 = 1.0;
/// The same beside walls, fences, trunks, rocks and lamp posts.
const BESIDE_THINGS: f32 = 0.9;
/// Metres from such a thing up to which that is noticed.
pub const BESIDE: f32 = 1.3;

/// How wild the grass of a map is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wildness {
    /// Metres across the large patches, and the clumps in them.
    patch: f32,
    clump: f32,
    /// Between these values of the noise, which is mostly from 0.25 to 0.75,
    /// lawn turns into tall grass. Closer together: harder borders.
    border: (f32, f32),
    /// Metres: lawn and tall grass.
    heights: (f32, f32),
    /// Nothing is taller where players walk. One still has to see what lies on
    /// the ground; the grass gives way around bodies, loot and targets.
    pub highest: f32,
}

const TOWN: Wildness = Wildness {
    patch: 20.0,
    clump: 5.5,
    border: (0.44, 0.58),
    heights: (0.09, 0.45),
    highest: 0.48,
};
const WILDERNESS: Wildness = Wildness {
    patch: 30.0,
    clump: 7.5,
    border: (0.39, 0.53),
    heights: (0.13, 0.62),
    highest: 0.66,
};

/// What is around a place, in metres.
#[derive(Debug, Clone, Copy)]
pub struct Site {
    /// To the edge of the paved square and of the nearest path, positive on it.
    pub square: f32,
    pub path: f32,
    /// To the nearest thing that nobody walks through or cuts grass beside.
    pub free: f32,
    /// Outside the playable area.
    pub outside: f32,
    /// How much it is walked on, 0 to 1.
    pub trodden: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Length {
    /// 0 is lawn, 1 the tallest grass.
    pub long: f32,
    /// Metres.
    pub height: f32,
    /// Factor on the width of a blade.
    pub width: f32,
    /// Factor on the number of plants.
    pub share: f32,
    /// How far the tips are straw.
    pub dry: f32,
}

impl Wildness {
    pub fn of(safe: bool) -> Self {
        if safe {
            TOWN
        } else {
            WILDERNESS
        }
    }

    /// `fine`: 0 to 1, higher in the middle of a tuft.
    pub fn length(&self, layout: &Layout, at: Vec2, site: &Site, fine: f32) -> Length {
        let noise = |at, size, salt| layout.noise(at, size, salt);
        // Beside things, but not in one even strip.
        let uneven = 0.5 + 0.5 * smooth(0.25, 0.7, noise(at, 2.7, 61));
        let wild = 1.0 - smooth(0.1, BESIDE, site.free);
        let trodden = site.trodden * (1.0 - wild);
        // Everybody crosses the grass around the square.
        let common = smooth(-7.0, -1.0, site.square);

        let mut long = self.patches(layout, at) * (1.0 - 0.8 * common);
        // The path itself frays out over the last half metre.
        let edge = smooth(-2.6, -1.3, site.path) * (1.0 - smooth(-0.6, 0.0, site.path));
        long += PATH_EDGE * edge * uneven * (1.0 - 0.7 * common);
        long += BESIDE_THINGS * wild * uneven;
        long += 0.35 * smooth(0.5, 6.0, site.outside);
        let long = (long * (1.0 - 0.85 * trodden)).clamp(0.0, 1.0);

        let (lawn, tall) = self.heights;
        let on_way = smooth(-0.6, 0.1, site.square.max(site.path));
        let height = (lawn + (tall - lawn) * long) * (0.75 + 0.4 * fine) * (1.0 - 0.45 * on_way);
        Length {
            long,
            height: height.max(0.05),
            width: 0.9 + 0.35 * long,
            // Tall blades cover more: fewer of them, for the same cost.
            share: (0.8 + 0.6 * fine).min(1.0) * (1.0 - 0.25 * long) * (1.0 - 0.3 * trodden),
            dry: long * long * (0.1 + 0.8 * smooth(0.3, 0.75, noise(at, 11.0, 62))),
        }
    }

    /// 0 where the grass is short by itself, 1 where it is tall.
    fn patches(&self, layout: &Layout, at: Vec2) -> f32 {
        // Pushed around first, which makes the borders irregular, and turned
        // differently on each scale: otherwise the squares behind the noise
        // would show.
        let push = |salt| layout.noise(at, 3.1, salt) - 0.5;
        let pushed = at + Vec2::new(push(63), push(64)) * 3.5;
        let on = |angle: f32, size, salt| {
            layout.noise(Vec2::from_angle(angle).rotate(pushed), size, salt)
        };
        let noise = 0.42 * on(0.6, self.patch, 65)
            + 0.44 * on(1.1, self.clump, 66)
            + 0.14 * on(0.2, 1.9, 67);
        smooth(self.border.0, self.border.1, noise)
    }
}
