//! The magic circles: four for the explosion spell, which hang stacked in
//! the air and so must not look alike, and one for the holy spell.
//!
//! Main lines are 6 to 10 pixels wide at 1024 (a half width of 0.006 to
//! 0.010 here), so that they survive being seen from afar.

use std::f32::consts::TAU;

use engine::Vec2;

use super::glyphs::{distance, Band, GLYPHS};
use super::sdf::{diamond, direction, fold, segment, smoothstep, Glow, Ink, CRISP};
use super::Paint;

/// The square from -1 to 1 with +Y up, from a place in the picture.
fn centred(uv: Vec2) -> Vec2 {
    Vec2::new(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0)
}

/// Nothing reaches the rim of the picture.
fn inside(p: Vec2) -> f32 {
    1.0 - smoothstep(0.94, 0.99, p.length())
}

const DEGREE: f32 = TAU / 360.0;

/// Outer double ring, 24 marks, a hexagram, an inner ring.
pub fn rune_circle_a() -> Paint {
    let band = Band::new(24, 0.762, 0.08, 0xA11CE);
    Box::new(move |uv| {
        let p = centred(uv);
        let mut ink = Ink::new(p);
        ink.ring(0.895, 0.008);
        ink.ring(0.845, 0.005);
        ink.ticks(72, 0.0, 0.857, 0.881, 0.003);
        ink.stroke(band.distance(p), 0.005);
        ink.ring(0.678, 0.007);
        // The hexagram: two triangles with their points on the ring.
        ink.star(6, 2, 0.672, 0.0, 0.008);
        ink.dots(6, 0.0, 0.452, 0.017);
        // Inside the hexagon the triangles leave in the middle.
        ink.ring(0.315, 0.007);
        ink.star(6, 1, 0.225, 30.0 * DEGREE, 0.005);
        ink.ring(0.09, 0.005);
        ink.disc(Vec2::ZERO, 0.028);
        ink.light(CRISP) * inside(p)
    })
}

/// Three thin rings, a pentagram in a pentagon, small circles on its points.
pub fn rune_circle_b() -> Paint {
    Box::new(move |uv| {
        let p = centred(uv);
        let mut ink = Ink::new(p);
        for radius in [0.895, 0.862, 0.829] {
            ink.ring(radius, 0.004);
        }
        ink.ticks(60, 0.0, 0.775, 0.812, 0.003);
        ink.ticks(12, 0.0, 0.745, 0.812, 0.005);
        ink.ring(0.72, 0.006);
        ink.star(5, 1, 0.72, 0.0, 0.006);
        ink.star(5, 2, 0.72, 0.0, 0.008);
        // Small circles sit on the points and hide what runs under them.
        let points = [0.0, 1.0, 2.0, 3.0, 4.0].map(|i| direction(TAU * i / 5.0) * 0.72);
        for point in points {
            ink.clear_disc(point, 0.068);
        }
        for point in points {
            ink.circle(point, 0.062, 0.006);
            ink.disc(point, 0.02);
        }
        // The pentagon the pentagram leaves in the middle, and one mark in it.
        ink.ring(0.205, 0.005);
        ink.stroke(distance(GLYPHS[14], p / 0.125) * 0.125, 0.007);
        ink.light(CRISP) * inside(p)
    })
}

/// A wide band of marks between two rings, an eight-pointed star of two
/// squares, a small circle with a cross.
pub fn rune_circle_c() -> Paint {
    let band = Band::new(16, 0.752, 0.122, 0xC0FFEE);
    Box::new(move |uv| {
        let p = centred(uv);
        let mut ink = Ink::new(p);
        ink.ring(0.895, 0.008);
        ink.ring(0.868, 0.003);
        ink.stroke(band.distance(p), 0.0065);
        ink.dots(16, TAU / 32.0, 0.752, 0.012);
        ink.ring(0.638, 0.003);
        ink.ring(0.612, 0.008);
        // Two squares, one turned by an eighth: every second of eight points.
        ink.star(8, 2, 0.604, 0.0, 0.008);
        ink.dots(8, TAU / 16.0, 0.54, 0.015);
        ink.ring(0.40, 0.005);
        ink.ticks(8, TAU / 16.0, 0.27, 0.37, 0.004);
        ink.ring(0.15, 0.007);
        ink.line(Vec2::new(-0.215, 0.0), Vec2::new(0.215, 0.0), 0.006);
        ink.line(Vec2::new(0.0, -0.215), Vec2::new(0.0, 0.215), 0.006);
        ink.light(CRISP) * inside(p)
    })
}

/// A focusing ring like the reticle of a scope: two rings, twelve long
/// spikes inwards, crosshair lines that stop before the centre.
pub fn rune_circle_d() -> Paint {
    Box::new(move |uv| {
        let p = centred(uv);
        let mut ink = Ink::new(p);
        ink.ring(0.885, 0.009);
        ink.ring(0.81, 0.005);
        ink.ticks(60, 0.0, 0.826, 0.862, 0.003);
        // Between the crosshair lines, three to a quarter.
        ink.spikes(12, 15.0 * DEGREE, 0.808, 0.41, 0.028);
        ink.ring(0.60, 0.004);
        // Crosshair with range marks, like a scope.
        ink.ticks(4, 0.0, 0.13, 0.76, 0.006);
        let (local, _) = fold(p, 4, 0.0);
        for (at, half_length) in [(0.25, 0.03), (0.37, 0.022), (0.49, 0.03)] {
            let mark = segment(
                local,
                Vec2::new(-half_length, at),
                Vec2::new(half_length, at),
            );
            ink.stroke(mark, 0.004);
        }
        ink.ring(0.055, 0.005);
        ink.light(CRISP) * inside(p)
    })
}

/// For the holy spell, softer and rounder: rings, a rosette of twelve
/// petals, a sun in the middle, four-pointed stars around.
pub fn holy_circle() -> Paint {
    const SOFT: Glow = Glow {
        near: (0.46, 0.016),
        far: (0.2, 0.06),
    };
    Box::new(move |uv| {
        let p = centred(uv);
        let mut ink = Ink::new(p);
        // The rosette: twelve circles through the centre.
        for petal in 0..12 {
            ink.circle(direction(TAU * petal as f32 / 12.0) * 0.285, 0.285, 0.005);
        }
        // Room for the sun.
        ink.clear_disc(Vec2::ZERO, 0.235);
        ink.ring(0.235, 0.005);
        ink.disc(Vec2::ZERO, 0.075);
        ink.ring(0.108, 0.004);
        ink.spikes(8, 0.0, 0.128, 0.215, 0.017);
        ink.spikes(8, TAU / 16.0, 0.128, 0.18, 0.014);

        ink.ring(0.625, 0.006);
        ink.ring(0.665, 0.003);
        // Four-pointed stars, long across the band, with dots between.
        let (local, _) = fold(p, 12, 0.0);
        let star = local - Vec2::new(0.0, 0.745);
        ink.fill(diamond(star, Vec2::new(0.015, 0.078)));
        ink.fill(diamond(star, Vec2::new(0.05, 0.015)));
        ink.dots(12, TAU / 24.0, 0.745, 0.011);
        ink.ring(0.835, 0.003);
        ink.ring(0.885, 0.007);
        ink.light(SOFT) * inside(p)
    })
}
