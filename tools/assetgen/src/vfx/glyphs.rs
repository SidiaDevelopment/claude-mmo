//! Invented rune-like marks for the bands of the magic circles. None is a
//! letter of a real alphabet; each is two to four strokes.
//!
//! A mark is drawn in a box of about -0.4 to 0.4 in x and -0.7 to 0.7 in y.

use engine::Vec2;

use super::sdf::{arc, segment, to_sector};

pub enum Stroke {
    Line([f32; 2], [f32; 2]),
    /// Centre, radius, from and to in degrees counter-clockwise from +X.
    Arc([f32; 2], f32, f32, f32),
    Dot([f32; 2]),
}

use Stroke::{Arc, Dot, Line};

/// How much wider than a line a dot is, in the units of the box.
const DOT: f32 = 0.055;

pub const GLYPHS: [&[Stroke]; 20] = [
    // A staff with a belly and a dot below it.
    &[
        Line([-0.3, -0.7], [-0.3, 0.7]),
        Arc([-0.3, 0.25], 0.45, -90.0, 90.0),
        Dot([0.3, -0.55]),
    ],
    // A circle on a stalk.
    &[
        Arc([0.0, 0.32], 0.34, 0.0, 360.0),
        Line([0.0, -0.02], [0.0, -0.7]),
    ],
    // A bar, a stalk and a cup at its foot.
    &[
        Line([-0.35, 0.7], [0.35, 0.7]),
        Line([0.0, 0.7], [0.0, -0.35]),
        Arc([0.0, -0.35], 0.35, 180.0, 360.0),
    ],
    // A bent hook with a dot.
    &[
        Line([-0.35, -0.7], [0.1, 0.7]),
        Line([0.1, 0.7], [0.35, 0.0]),
        Dot([0.2, -0.55]),
    ],
    // An open circle crossed by a staff.
    &[
        Arc([0.0, 0.0], 0.4, 45.0, 315.0),
        Line([0.0, -0.7], [0.0, 0.7]),
    ],
    // A zigzag with a dot.
    &[
        Line([-0.35, 0.7], [0.35, 0.2]),
        Line([0.35, 0.2], [-0.35, -0.3]),
        Line([-0.35, -0.3], [0.35, -0.7]),
        Dot([-0.3, 0.2]),
    ],
    // Two caps joined by a stalk.
    &[
        Arc([0.0, 0.35], 0.35, 0.0, 180.0),
        Arc([0.0, -0.35], 0.35, 180.0, 360.0),
        Line([0.0, 0.35], [0.0, -0.35]),
    ],
    // Two uneven posts with a tie and a dot.
    &[
        Line([-0.3, 0.7], [-0.3, -0.2]),
        Line([0.3, 0.2], [0.3, -0.7]),
        Line([-0.3, -0.2], [0.3, 0.2]),
        Dot([-0.3, -0.6]),
    ],
    // A small circle on a stalk with a slanted bar.
    &[
        Arc([0.0, 0.46], 0.24, 0.0, 360.0),
        Line([0.0, 0.22], [0.0, -0.7]),
        Line([-0.3, -0.45], [0.3, -0.15]),
    ],
    // A cross of two slants between two dots.
    &[
        Line([-0.35, 0.45], [0.35, -0.45]),
        Line([0.35, 0.45], [-0.35, -0.45]),
        Dot([0.0, 0.64]),
        Dot([0.0, -0.64]),
    ],
    // Two arcs back to back around a dot.
    &[
        Arc([-0.75, 0.0], 0.6, -60.0, 60.0),
        Arc([0.75, 0.0], 0.6, 120.0, 240.0),
        Dot([0.0, 0.0]),
    ],
    // A staff with a drooping arc at the head and a rising one at the foot.
    &[
        Line([0.0, 0.7], [0.0, -0.7]),
        Arc([0.0, 0.7], 0.4, 200.0, 340.0),
        Arc([0.0, -0.7], 0.4, 20.0, 160.0),
    ],
    // A triangle with a mast.
    &[
        Line([-0.35, -0.6], [0.35, -0.6]),
        Line([0.35, -0.6], [0.0, 0.1]),
        Line([0.0, 0.1], [-0.35, -0.6]),
        Line([0.0, 0.1], [0.0, 0.7]),
    ],
    // A lightning stroke with a dot.
    &[
        Line([0.0, 0.7], [0.3, 0.3]),
        Line([0.3, 0.3], [-0.3, -0.3]),
        Line([-0.3, -0.3], [0.0, -0.7]),
        Dot([-0.28, 0.45]),
    ],
    // A cup pierced by a staff, with a dot.
    &[
        Arc([0.0, 0.15], 0.36, 180.0, 360.0),
        Line([0.0, 0.7], [0.0, -0.7]),
        Dot([0.36, 0.55]),
    ],
    // A bar, a circle under it and a tail.
    &[
        Line([-0.35, 0.7], [0.35, 0.7]),
        Arc([0.0, 0.15], 0.3, 0.0, 360.0),
        Line([0.0, -0.15], [0.0, -0.7]),
    ],
    // A bow with an arrow head and a dot.
    &[
        Arc([0.15, 0.0], 0.55, 110.0, 250.0),
        Line([-0.05, 0.5], [0.35, 0.0]),
        Line([0.35, 0.0], [-0.05, -0.5]),
        Dot([-0.12, 0.0]),
    ],
    // A crook with a short leg and a dot under it.
    &[
        Line([-0.33, -0.7], [-0.33, 0.33]),
        Arc([0.0, 0.33], 0.33, 0.0, 180.0),
        Line([0.33, 0.33], [0.33, -0.15]),
        Dot([0.33, -0.58]),
    ],
    // Three slants, the middle one longest.
    &[
        Line([-0.15, 0.4], [0.35, 0.7]),
        Line([-0.35, -0.2], [0.35, 0.22]),
        Line([-0.35, -0.7], [0.15, -0.4]),
    ],
    // A curl on a stalk around a dot.
    &[
        Arc([0.0, 0.3], 0.36, -90.0, 180.0),
        Line([0.0, -0.06], [0.0, -0.7]),
        Dot([0.0, 0.3]),
    ],
];

/// Distance from `p` (in the units of the box) to the centre lines of a mark.
pub fn distance(glyph: &[Stroke], p: Vec2) -> f32 {
    glyph
        .iter()
        .map(|stroke| match *stroke {
            Line(a, b) => segment(p, a.into(), b.into()),
            Arc(center, radius, from, to) => arc(p, center.into(), radius, from, to),
            Dot(at) => (p - Vec2::from(at)).length() - DOT,
        })
        .fold(f32::INFINITY, f32::min)
}

/// Marks standing around a circle, their heads outwards.
pub struct Band {
    glyphs: Vec<usize>,
    radius: f32,
    /// Size of one unit of a mark's box.
    size: f32,
}

impl Band {
    /// Picks `count` marks by a fixed random sequence, never the same one
    /// twice in a row.
    pub fn new(count: usize, radius: f32, size: f32, seed: u32) -> Self {
        let mut state = seed.max(1);
        let mut glyphs: Vec<usize> = Vec::with_capacity(count);
        while glyphs.len() < count {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let pick = (state >> 8) as usize % GLYPHS.len();
            let first = glyphs.first().copied();
            let closes_on_itself = glyphs.len() + 1 == count && first == Some(pick);
            if glyphs.last() != Some(&pick) && !closes_on_itself {
                glyphs.push(pick);
            }
        }
        Self {
            glyphs,
            radius,
            size,
        }
    }

    /// Distance from `p` to the centre lines of the nearest marks.
    pub fn distance(&self, p: Vec2) -> f32 {
        let count = self.glyphs.len() as i64;
        let step = std::f32::consts::TAU / count as f32;
        let nearest = (p.x.atan2(p.y) / step).round() as i64;
        // The neighbours too, so that their halos do not end at a border.
        (nearest - 1..=nearest + 1)
            .map(|place| {
                let local = to_sector(p, place as f32 * step);
                let in_box = (local - Vec2::new(0.0, self.radius)) / self.size;
                let glyph = GLYPHS[self.glyphs[place.rem_euclid(count) as usize]];
                distance(glyph, in_box) * self.size
            })
            .fold(f32::INFINITY, f32::min)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_mark_has_two_to_four_strokes_inside_its_box() {
        for (index, glyph) in GLYPHS.iter().enumerate() {
            assert!((2..=4).contains(&glyph.len()), "mark {index}");
            // Far outside the box nothing is near.
            for corner in [[-0.9, 1.2], [0.9, 1.2], [-0.9, -1.2], [0.9, -1.2]] {
                assert!(distance(glyph, corner.into()) > 0.3, "mark {index}");
            }
        }
    }

    #[test]
    fn a_band_is_the_same_every_time_and_never_repeats_a_mark() {
        let band = Band::new(24, 0.7, 0.08, 7);
        assert_eq!(band.glyphs, Band::new(24, 0.7, 0.08, 7).glyphs);
        for i in 0..24 {
            assert_ne!(band.glyphs[i], band.glyphs[(i + 1) % 24]);
        }
        assert!(band.glyphs.iter().all(|&g| g < GLYPHS.len()));
    }
}
