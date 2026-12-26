//! Six magic circles in layers: every design is four pictures of the same
//! size, which an effect lays on top of each other and turns one by one.
//!
//! So that the layers can turn against each other, each one keeps to its own
//! band of radii (1 is the edge of the picture), glow included, and no line
//! runs on from one layer into the next:
//!
//! * `core`: a filled glowing disc of radius 0.20, its halo gone by 0.25,
//! * `inner`: 0.28 to 0.52,
//! * `middle`: 0.54 to 0.80,
//! * `outer`: a ring of its own, 0.87 to 0.98.
//!
//! From 0.80 to 0.87 every picture is black: the outer ring hangs free.
//!
//! A star whose lines would cross the band below it is cut off at a ring, so
//! that only its points stand on that ring.

use std::f32::consts::TAU;

use engine::Vec2;

use super::glyphs::Band;
use super::sdf::{direction, smoothstep, Glow, Ink, CRISP};
use super::Paint;

pub const LETTERS: [char; 6] = ['a', 'b', 'c', 'd', 'e', 'f'];

/// Radius of the filled disc of every core.
pub const CORE: f32 = 0.20;

/// The bands of radii of the four layers, from the core outwards.
pub const BANDS: [(f32, f32); 4] = [(0.0, 0.25), (0.28, 0.52), (0.54, 0.80), (0.87, 0.98)];

const NAMES: [[&str; 4]; 6] = [
    [
        "rune_a_core",
        "rune_a_inner",
        "rune_a_middle",
        "rune_a_outer",
    ],
    [
        "rune_b_core",
        "rune_b_inner",
        "rune_b_middle",
        "rune_b_outer",
    ],
    [
        "rune_c_core",
        "rune_c_inner",
        "rune_c_middle",
        "rune_c_outer",
    ],
    [
        "rune_d_core",
        "rune_d_inner",
        "rune_d_middle",
        "rune_d_outer",
    ],
    [
        "rune_e_core",
        "rune_e_inner",
        "rune_e_middle",
        "rune_e_outer",
    ],
    [
        "rune_f_core",
        "rune_f_inner",
        "rune_f_middle",
        "rune_f_outer",
    ],
];

/// One layer of a design.
pub struct Layer {
    pub name: &'static str,
    pub paint: Paint,
}

/// The four layers of design `index` (0 is a), from the core outwards.
pub fn layers(index: usize) -> [Layer; 4] {
    let paints = match index {
        0 => [a_core(), a_inner(), a_middle(), a_outer()],
        1 => [b_core(), b_inner(), b_middle(), b_outer()],
        2 => [c_core(), c_inner(), c_middle(), c_outer()],
        3 => [d_core(), d_inner(), d_middle(), d_outer()],
        4 => [e_core(), e_inner(), e_middle(), e_outer()],
        _ => [f_core(), f_inner(), f_middle(), f_outer()],
    };
    let mut place = 0;
    paints.map(|paint| {
        let layer = Layer {
            name: NAMES[index.min(5)][place],
            paint,
        };
        place += 1;
        layer
    })
}

/// The square from -1 to 1 with +Y up, from a place in the picture.
fn centred(uv: Vec2) -> Vec2 {
    Vec2::new(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0)
}

const DEGREE: f32 = TAU / 360.0;

/// Over this distance a layer fades to black at the limits of its band.
/// Strokes keep further away than this, so only their halo is cut.
const FADE: f32 = 0.008;

/// A drawing kept inside the band `place` of [`BANDS`].
fn layer(place: usize, draw: impl Fn(&mut Ink, Vec2) + Send + Sync + 'static) -> Paint {
    let (from, to) = BANDS[place];
    Box::new(move |uv| {
        let p = centred(uv);
        let r = p.length();
        let window = smoothstep(from, from + FADE, r) * (1.0 - smoothstep(to - FADE, to, r));
        if window <= 0.0 {
            return 0.0;
        }
        let mut ink = Ink::new(p);
        draw(&mut ink, p);
        ink.light(CRISP) * window
    })
}

/// The filled disc all designs share, `body` bright, with a sign drawn on it
/// in full brightness.
fn core(body: f32, sign: impl Fn(&mut Ink, Vec2) + Send + Sync + 'static) -> Paint {
    const HALO: Glow = Glow {
        near: (0.5, 0.012),
        far: (0.25, 0.03),
    };
    Box::new(move |uv| {
        let p = centred(uv);
        let r = p.length();
        if r >= BANDS[0].1 {
            return 0.0;
        }
        let mut disc = Ink::new(p);
        disc.disc(Vec2::ZERO, CORE);
        let light = disc.light(HALO) * (1.0 - smoothstep(CORE, BANDS[0].1, r));
        // The sign only shows on the disc, and never darkens it.
        let mut ink = Ink::new(p);
        sign(&mut ink, p);
        let on_disc = 1.0 - smoothstep(CORE - 0.006, CORE, r);
        let shade = body + (1.0 - body) * ink.light(CRISP);
        light * (1.0 - on_disc + on_disc * shade)
    })
}

// ---------------------------------------------------------------- a
// The classic: a hexagram around a band of writing.

/// A disc with a brighter rim.
fn a_core() -> Paint {
    core(0.86, |ink, _| ink.ring(0.186, 0.009))
}

/// Sixteen marks between two rings.
fn a_inner() -> Paint {
    let band = Band::new(16, 0.405, 0.082, 0xA11CE);
    layer(1, move |ink, p| {
        ink.ring(0.31, 0.006);
        ink.ring(0.498, 0.004);
        ink.stroke(band.distance(p), 0.0055);
    })
}

/// The points of a hexagram between two rings, a small circle in each gap.
fn a_middle() -> Paint {
    layer(2, |ink, _| {
        ink.star(6, 2, 0.775, 0.0, 0.007);
        ink.clear_disc(Vec2::ZERO, 0.572);
        ink.ring(0.565, 0.007);
        ink.ring(0.775, 0.004);
        for gap in 0..6 {
            let at = direction(TAU * (gap as f32 + 0.5) / 6.0) * 0.672;
            ink.circle(at, 0.042, 0.005);
            ink.disc(at, 0.014);
        }
    })
}

/// A line of small writing between a thin and a strong circle.
fn a_outer() -> Paint {
    let band = Band::new(64, 0.927, 0.029, 0xA0A0A);
    layer(3, move |ink, p| {
        ink.ring(0.893, 0.003);
        ink.ring(0.962, 0.006);
        ink.stroke(band.distance(p), 0.003);
    })
}

// ---------------------------------------------------------------- b
// The pentagram with small circles on its points.

/// A disc with a small pentagram on it.
fn b_core() -> Paint {
    core(0.8, |ink, _| {
        ink.star(5, 2, 0.15, 0.0, 0.006);
        ink.ring(0.165, 0.004);
    })
}

/// Two pentagons as a ten-pointed star on a ring with ticks.
fn b_inner() -> Paint {
    layer(1, |ink, _| {
        ink.ring(0.31, 0.006);
        ink.ticks(30, 0.0, 0.325, 0.352, 0.003);
        ink.star(10, 2, 0.488, 18.0 * DEGREE, 0.005);
        ink.dots(5, 36.0 * DEGREE, 0.488, 0.015);
    })
}

/// The points of a pentagram in a pentagon, a small circle on each, pieces
/// of a ring between the circles.
fn b_middle() -> Paint {
    layer(2, |ink, _| {
        ink.star(5, 2, 0.715, 0.0, 0.007);
        ink.star(5, 1, 0.715, 0.0, 0.005);
        ink.clear_disc(Vec2::ZERO, 0.572);
        ink.ring(0.565, 0.006);
        ink.arcs(5, 36.0 * DEGREE, 0.775, 29.0 * DEGREE, 0.004);
        ink.diamonds(5, 36.0 * DEGREE, 0.69, Vec2::new(0.02, 0.045));
        // The circles hide what runs under them.
        let points = [0.0, 1.0, 2.0, 3.0, 4.0].map(|i| direction(TAU * i / 5.0) * 0.715);
        for point in points {
            ink.clear_disc(point, 0.064);
        }
        for point in points {
            ink.circle(point, 0.057, 0.005);
            ink.disc(point, 0.02);
        }
    })
}

/// Three thin circles, ticks in the inner gap, dots in the outer one.
fn b_outer() -> Paint {
    layer(3, |ink, _| {
        ink.ring(0.892, 0.003);
        ink.ring(0.928, 0.003);
        ink.ring(0.964, 0.004);
        ink.ticks(90, 0.0, 0.899, 0.921, 0.002);
        ink.dots(30, 0.0, 0.946, 0.007);
    })
}

// ---------------------------------------------------------------- c
// Two squares as an eight-pointed star in a wide ring of writing.

/// A disc with a bright rim and a small square on its point.
fn c_core() -> Paint {
    core(0.82, |ink, _| {
        ink.ring(0.188, 0.007);
        ink.star(4, 1, 0.13, 0.0, 0.006);
    })
}

/// Two squares, one turned by an eighth, around two thin rings.
fn c_inner() -> Paint {
    layer(1, |ink, _| {
        ink.ring(0.305, 0.004);
        ink.ring(0.33, 0.003);
        ink.star(8, 2, 0.49, 0.0, 0.0065);
        ink.dots(8, TAU / 16.0, 0.458, 0.012);
    })
}

/// A wide band of sixteen large marks with dots between them.
fn c_middle() -> Paint {
    let band = Band::new(16, 0.67, 0.098, 0xC0FFEE);
    layer(2, move |ink, p| {
        ink.ring(0.565, 0.007);
        ink.ring(0.587, 0.003);
        ink.ring(0.753, 0.003);
        ink.ring(0.775, 0.007);
        ink.stroke(band.distance(p), 0.006);
        ink.dots(16, TAU / 32.0, 0.67, 0.011);
    })
}

/// A strong circle outside a thin one, diamonds and dots between.
fn c_outer() -> Paint {
    layer(3, |ink, _| {
        ink.ring(0.893, 0.003);
        ink.ring(0.96, 0.007);
        ink.diamonds(32, 0.0, 0.925, Vec2::new(0.011, 0.021));
        ink.dots(32, TAU / 64.0, 0.925, 0.006);
    })
}

// ---------------------------------------------------------------- d
// Clockwork: a dial of arcs, ticks and segments.

/// A disc with a crosshair that stops before the middle.
fn d_core() -> Paint {
    core(0.8, |ink, _| {
        ink.ticks(4, 0.0, 0.07, 0.2, 0.005);
        ink.ring(0.07, 0.004);
    })
}

/// A ring of teeth, four strong arcs with dots in their gaps.
fn d_inner() -> Paint {
    layer(1, |ink, _| {
        ink.ring(0.31, 0.004);
        ink.spikes(12, 0.0, 0.312, 0.405, 0.022);
        ink.arcs(4, 0.0, 0.49, 33.0 * DEGREE, 0.008);
        ink.arcs(4, 0.0, 0.452, 20.0 * DEGREE, 0.003);
        ink.dots(4, 45.0 * DEGREE, 0.49, 0.014);
    })
}

/// The face of a dial: ticks under the rim, four bars with range marks,
/// heavy arcs between them.
fn d_middle() -> Paint {
    layer(2, |ink, _| {
        ink.ring(0.565, 0.004);
        ink.ring(0.775, 0.005);
        ink.ticks(72, 0.0, 0.738, 0.768, 0.0025);
        ink.ticks(12, 0.0, 0.712, 0.768, 0.005);
        ink.ticks(4, 0.0, 0.57, 0.7, 0.006);
        ink.arcs(4, 0.0, 0.612, 4.5 * DEGREE, 0.004);
        ink.arcs(4, 0.0, 0.655, 3.2 * DEGREE, 0.004);
        ink.arcs(4, 45.0 * DEGREE, 0.65, 31.0 * DEGREE, 0.011);
        ink.arcs(4, 45.0 * DEGREE, 0.607, 22.0 * DEGREE, 0.003);
    })
}

/// A broken thin circle, a strong one, fine and coarse ticks between.
fn d_outer() -> Paint {
    layer(3, |ink, _| {
        ink.arcs(8, 0.0, 0.893, 17.0 * DEGREE, 0.004);
        ink.ring(0.962, 0.006);
        ink.ticks(120, 0.0, 0.918, 0.944, 0.002);
        ink.ticks(24, 0.0, 0.905, 0.948, 0.004);
    })
}

// ---------------------------------------------------------------- e
// A flower: petals of arcs that overlap.

/// A plain disc, the brightest of the six.
fn e_core() -> Paint {
    core(1.0, |_, _| {})
}

/// The arcs of `count` circles through the centre, outside `from` only:
/// each is a petal with its tip at `tip`.
fn petals(ink: &mut Ink, count: usize, turn: f32, tip: f32, from: f32, half: f32) {
    for petal in 0..count {
        let toward = direction(turn + TAU * petal as f32 / count as f32);
        ink.circle(toward * (tip * 0.5), tip * 0.5, half);
    }
    ink.clear_disc(Vec2::ZERO, from);
}

/// Eight wide petals on a ring, a dot on every tip.
fn e_inner() -> Paint {
    layer(1, |ink, _| {
        petals(ink, 8, 0.0, 0.492, 0.317, 0.005);
        ink.ring(0.31, 0.006);
        ink.dots(8, 0.0, 0.492, 0.014);
    })
}

/// Twelve petals that overlap to a lattice, a diamond in every tip.
fn e_middle() -> Paint {
    layer(2, |ink, _| {
        petals(ink, 12, 0.0, 0.775, 0.572, 0.0055);
        ink.ring(0.565, 0.006);
        ink.diamonds(12, 0.0, 0.722, Vec2::new(0.012, 0.027));
    })
}

/// A string of beads between two thin circles.
fn e_outer() -> Paint {
    layer(3, |ink, _| {
        ink.ring(0.893, 0.003);
        ink.ring(0.962, 0.003);
        ink.circles(48, 0.0, 0.9275, 0.019, 0.003);
        ink.dots(48, TAU / 96.0, 0.9275, 0.006);
    })
}

// ---------------------------------------------------------------- f
// A triangle with three satellites around a wheel of crescents.

/// A disc with a triangle on it.
fn f_core() -> Paint {
    core(0.8, |ink, _| {
        ink.star(3, 1, 0.165, 0.0, 0.006);
        ink.disc(Vec2::ZERO, 0.03);
    })
}

/// Six crescents, all open the same way round, between two thin rings.
fn f_inner() -> Paint {
    layer(1, |ink, _| {
        ink.ring(0.308, 0.004);
        ink.ring(0.498, 0.004);
        ink.crescents(6, 0.0, 0.403, 0.07, (Vec2::new(0.036, 0.008), 0.062));
        ink.dots(6, 30.0 * DEGREE, 0.403, 0.011);
    })
}

/// The points of a double triangle on a ring, a satellite circle in each of
/// the three gaps.
fn f_middle() -> Paint {
    layer(2, |ink, _| {
        ink.star(3, 1, 0.775, 0.0, 0.007);
        ink.star(3, 1, 0.66, 0.0, 0.004);
        ink.clear_disc(Vec2::ZERO, 0.572);
        ink.ring(0.565, 0.007);
        ink.arcs(6, 30.0 * DEGREE, 0.775, 9.0 * DEGREE, 0.004);
        ink.dots(6, 30.0 * DEGREE, 0.72, 0.012);
        for gap in 0..3 {
            let at = direction(TAU * (gap as f32 + 0.5) / 3.0) * 0.675;
            ink.clear_disc(at, 0.097);
            ink.circle(at, 0.09, 0.006);
            ink.circle(at, 0.055, 0.003);
            ink.disc(at, 0.022);
        }
    })
}

/// Three lines of writing between two circles, parted by three studs.
fn f_outer() -> Paint {
    let band = Band::new(36, 0.9275, 0.029, 0xF00F);
    layer(3, move |ink, p| {
        ink.stroke(band.distance(p), 0.003);
        let studs = [0.0, 1.0, 2.0].map(|i| direction(TAU * i / 3.0) * 0.9275);
        for stud in studs {
            ink.clear_disc(stud, 0.05);
        }
        for stud in studs {
            ink.circle(stud, 0.023, 0.003);
            ink.disc(stud, 0.01);
        }
        ink.ring(0.893, 0.003);
        ink.ring(0.962, 0.005);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As a byte in the file would be.
    fn byte(value: f32) -> u8 {
        (value.clamp(0.0, 1.0) * 255.0).round() as u8
    }

    /// The place in a picture at `radius` and `angle` around its centre.
    fn at(radius: f32, angle: f32) -> Vec2 {
        let p = direction(angle) * radius;
        Vec2::new((p.x + 1.0) * 0.5, (1.0 - p.y) * 0.5)
    }

    /// Every layer with the band of radii it has to keep to.
    fn all_layers() -> Vec<(Layer, (f32, f32))> {
        (0..LETTERS.len())
            .flat_map(|design| layers(design).into_iter().zip(BANDS))
            .collect()
    }

    /// Radii from 0 to the corner of the picture, 0.002 apart, and 720
    /// directions.
    fn rings() -> impl Iterator<Item = (f32, f32)> {
        (0..=710).flat_map(|r| (0..720).map(move |a| (r as f32 * 0.002, a as f32 * TAU / 720.0)))
    }

    #[test]
    fn every_layer_is_named_after_its_design_and_place() {
        for (index, letter) in LETTERS.iter().enumerate() {
            let names = layers(index).map(|layer| layer.name);
            for (name, place) in names.iter().zip(["core", "inner", "middle", "outer"]) {
                assert_eq!(*name, format!("rune_{letter}_{place}"));
            }
        }
    }

    #[test]
    fn every_layer_stays_inside_its_band_glow_included() {
        for (layer, (from, to)) in all_layers() {
            let mut brightest = 0.0f32;
            for (radius, angle) in rings() {
                let value = (layer.paint)(at(radius, angle));
                assert!(value.is_finite(), "{} at {radius}", layer.name);
                if radius < from - 1e-4 || radius > to + 1e-4 {
                    assert_eq!(byte(value), 0, "{} at radius {radius}", layer.name);
                } else {
                    brightest = brightest.max(value);
                }
            }
            assert!(brightest > 0.95, "{}: brightest {brightest}", layer.name);
        }
    }

    /// The outer ring is attached to nothing.
    #[test]
    fn between_the_middle_and_the_outer_ring_every_picture_is_black() {
        for (layer, _) in all_layers() {
            for (radius, angle) in rings() {
                if (0.80..=0.87).contains(&radius) {
                    let value = (layer.paint)(at(radius, angle));
                    assert_eq!(byte(value), 0, "{} at radius {radius}", layer.name);
                }
            }
        }
    }

    #[test]
    fn every_core_is_a_filled_disc_with_a_halo_that_ends() {
        for index in 0..LETTERS.len() {
            let [core, ..] = layers(index);
            for (radius, angle) in rings() {
                let value = (core.paint)(at(radius, angle));
                if radius <= CORE - 0.004 {
                    assert!(value >= 0.78, "{} at {radius}: {value}", core.name);
                } else if radius >= CORE + 0.004 {
                    assert!(value < 0.6, "{} at {radius}: {value}", core.name);
                }
                if radius >= 0.25 {
                    assert_eq!(byte(value), 0, "{} at {radius}", core.name);
                }
            }
        }
    }

    /// Something in each of them tells how far it has turned: along some
    /// circle around the centre it is bright in places and dark in others.
    #[test]
    fn turning_the_inner_and_the_middle_layer_shows() {
        for index in 0..LETTERS.len() {
            let [_, inner, middle, _] = layers(index);
            for (layer, (from, to)) in [(inner, BANDS[1]), (middle, BANDS[2])] {
                let shows = (0..100).any(|step| {
                    let radius = from + (to - from) * step as f32 / 100.0;
                    let values =
                        (0..720).map(|a| (layer.paint)(at(radius, a as f32 * TAU / 720.0)));
                    let (low, high) =
                        values.fold((1.0f32, 0.0f32), |(low, high), v| (low.min(v), high.max(v)));
                    low < 0.1 && high > 0.9
                });
                assert!(shows, "{}", layer.name);
            }
        }
    }
}
