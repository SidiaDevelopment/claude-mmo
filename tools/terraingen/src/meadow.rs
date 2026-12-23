//! The shape of the meadow, put together from a few smooth hills.
//!
//! Only `+ - * /`, `sqrt` and `floor` are used: they give the same result on
//! every computer, and so the same file.

use anyhow::Context;

/// Half the side of the map. The range must agree with `[terrain]` in
/// `data/maps/meadow.toml`: with it, height 0 is exactly one third of white.
const HALF: f64 = 64.0;
const LOWEST: f64 = -4.0;
const HIGHEST: f64 = 8.0;
/// Half a metre between two samples: a player is 0.8 m wide.
const SAMPLES: usize = 257;

type Point = [f64; 2];

/// A place that is level, with the height the hills have in its middle.
struct Pad {
    middle: Point,
    /// Level up to here, from the middle...
    half: Point,
    /// ...and as the hills are from this far outside.
    around: f64,
}

/// Where something stands or appears.
const PADS: [Pad; 9] = [
    // Spawn, the portal, the place where one arrives and most of the ruins.
    pad([7.5, 4.0], [13.0, 17.0], 8.5),
    // The other ruins.
    pad([-12.0, 10.0], [4.5, 2.0], 4.0),
    pad([-6.0, -14.0], [2.5, 2.5], 6.0),
    pad([18.0, 14.0], [2.5, 2.5], 6.0),
    pad([30.0, -8.0], [1.6, 1.6], 5.0),
    // Monsters that do not live on the top of a hill or in the hollow.
    pad([-30.0, -22.0], [3.0, 3.0], 8.0),
    pad([48.0, 6.0], [3.0, 3.0], 8.0),
    pad([-50.0, 4.0], [1.0, 1.0], 6.0),
    pad([50.0, 50.0], [4.0, 4.0], 7.0),
];

const fn pad(middle: Point, half: Point, around: f64) -> Pad {
    Pad {
        middle,
        half,
        around,
    }
}

/// Height in metres.
fn height(at: Point) -> f64 {
    let mut height = hills(at);
    for pad in &PADS {
        let outside = |i: usize| ((at[i] - pad.middle[i]).abs() - pad.half[i]).max(0.0);
        let distance = length([outside(0), outside(1)]);
        let level = 1.0 - smooth(distance / pad.around);
        height += (pad_height(pad) - height) * level;
    }
    // Level where the map meets the ground around it, which is flat.
    let to_edge = HALF - at[0].abs().max(at[1].abs());
    height * smooth((to_edge - 1.5) / 9.0)
}

fn pad_height(pad: &Pad) -> f64 {
    // The first one is the middle of the map, at the height of everything flat.
    if pad.half[0] > 10.0 {
        0.0
    } else {
        hills(pad.middle)
    }
}

fn hills(at: Point) -> f64 {
    let rolling = 1.1 * (noise(at, 19.0, 1) - 0.5) + 1.1 * (noise(at, 27.0, 2) - 0.35);
    // The two high ones, wolves on the first; the path goes over the third.
    let knolls = hill(at, [36.0, -30.0], [25.0, 21.5], 3.0, 6.5)
        + hill(at, [-32.0, 5.0], [16.5, 21.0], 1.0, 5.4)
        + hill(at, [0.0, -28.0], [17.0, 13.0], 1.0, 2.3);
    let low = hill(at, [-28.0, 31.0], [16.0, 15.0], 4.0, 1.7)
        + hill(at, [28.0, 23.0], [14.0, 13.0], 4.0, 0.9);
    rolling + knolls - low + bank(at)
}

/// A hill with this height and a level top; `reach` is where it ends, along x
/// and z. Its side is an even slope with
/// round ends.
fn hill(at: Point, middle: Point, reach: Point, top: f64, height: f64) -> f64 {
    let apart = [at[0] - middle[0], at[1] - middle[1]];
    let distance = length(apart);
    let ratio = length([apart[0] / reach[0], apart[1] / reach[1]]);
    // How far the edge is in this direction.
    let edge = if ratio > 1e-9 {
        distance / ratio
    } else {
        reach[0]
    };
    height * (1.0 - even((distance - top) / (edge - top)))
}

/// Too steep to climb, seen from the path to the east of it. Behind the edge
/// the ground sinks gently, and one can walk around both ends.
fn bank(at: Point) -> f64 {
    const FOOT: f64 = -14.5;
    const MIDDLE: f64 = -44.0;
    let along = (at[1] - MIDDLE) / 11.0;
    // Curved, and here and there it juts out.
    let bends =
        3.4 * (noise([0.0, at[1]], 5.0, 3) - 0.5) + 1.2 * (noise([0.0, at[1]], 2.2, 4) - 0.5);
    let from_foot = FOOT - 2.0 * along * along + bends - at[0];
    let ratio = length([along, from_foot.max(0.0) / 19.0]);
    2.9 * smooth(from_foot / 2.3) * (1.0 - smooth((ratio - 0.3) / 0.7))
}

fn length(v: Point) -> f64 {
    (v[0] * v[0] + v[1] * v[1]).sqrt()
}

/// 0 up to 0, 1 from 1 on, without a bend in between.
fn smooth(part: f64) -> f64 {
    let t = part.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The same, but straight between its ends: not steeper than 1.33.
fn even(part: f64) -> f64 {
    const ENDS: f64 = 0.25;
    let t = part.clamp(0.0, 1.0);
    let end = |t: f64| t * t / (2.0 * ENDS * (1.0 - ENDS));
    if t < ENDS {
        end(t)
    } else if t > 1.0 - ENDS {
        1.0 - end(1.0 - t)
    } else {
        (t - ENDS / 2.0) / (1.0 - ENDS)
    }
}

/// 0 to 1, with hills and dips of about `size` metres.
fn noise(at: Point, size: f64, salt: u32) -> f64 {
    let place = at.map(|v| v / size);
    let corner = place.map(f64::floor);
    let part = [0, 1].map(|i| {
        let t: f64 = place[i] - corner[i];
        t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
    });
    let value = |dx: i32, dz: i32| random(corner[0] as i32 + dx, corner[1] as i32 + dz, salt);
    let mix = |a: f64, b: f64, t: f64| a + (b - a) * t;
    mix(
        mix(value(0, 0), value(1, 0), part[0]),
        mix(value(0, 1), value(1, 1), part[0]),
        part[1],
    )
}

fn random(x: i32, z: i32, salt: u32) -> f64 {
    let mut h = salt.wrapping_mul(0x9e37_79b9)
        ^ (x as u32).wrapping_mul(0x27d4_eb2d)
        ^ (z as u32).wrapping_mul(0x1656_67b1);
    h = (h ^ (h >> 15)).wrapping_mul(0x85eb_ca6b);
    h = (h ^ (h >> 13)).wrapping_mul(0xc2b2_ae35);
    f64::from((h ^ (h >> 16)) >> 8) / f64::from(1u32 << 24)
}

/// The picture with the heights, 16 bits per pixel.
pub fn height_file() -> anyhow::Result<Vec<u8>> {
    let place = |i: usize| i as f64 / (SAMPLES - 1) as f64 * 2.0 * HALF - HALF;
    let mut pixels = Vec::with_capacity(SAMPLES * SAMPLES * 2);
    for j in 0..SAMPLES {
        for i in 0..SAMPLES {
            let height = height([place(i), place(j)]);
            let part = (height - LOWEST) / (HIGHEST - LOWEST);
            anyhow::ensure!(
                (0.0..=1.0).contains(&part),
                "{height} m is outside the range"
            );
            let value = (part * 65535.0 + 0.5).floor() as u16;
            pixels.extend(value.to_be_bytes());
        }
    }
    let size = u32::try_from(SAMPLES).context("too many samples")?;
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, size, size);
    encoder.set_color(png::ColorType::Grayscale);
    encoder.set_depth(png::BitDepth::Sixteen);
    encoder.set_compression(png::Compression::High);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&pixels)?;
    writer.finish()?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_in_the_repository_is_what_this_program_writes() {
        let file = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../data/maps/meadow.height.png"
        );
        assert!(std::fs::read(file).unwrap() == height_file().unwrap());
    }

    /// A comfortable walk everywhere, or grass gives way to earth.
    #[test]
    fn only_the_bank_is_steep() {
        let mut steepest = (0.0, [0.0; 2]);
        for i in 0..256 * 256 {
            let at = [i % 256, i / 256].map(|v| f64::from(v) * 0.5 - 63.75);
            if (at[0] + 15.0).abs() < 7.0 && (at[1] + 44.0).abs() < 13.0 {
                continue;
            }
            let rise = |step: Point| {
                height([at[0] + step[0], at[1] + step[1]])
                    - height([at[0] - step[0], at[1] - step[1]])
            };
            let slope = length([rise([0.5, 0.0]), rise([0.0, 0.5])]);
            if slope > steepest.0 {
                steepest = (slope, at);
            }
        }
        assert!(steepest.0 < 0.64, "{steepest:?}");
    }

    #[test]
    fn the_edge_and_the_middle_are_at_height_0() {
        for i in -64..=64 {
            let along = f64::from(i);
            for at in [[along, 64.0], [along, -63.0], [64.0, along], [-63.0, along]] {
                assert_eq!(height(at), 0.0, "{at:?}");
            }
        }
        for at in [
            [0.0, 0.0],
            [0.0, 8.0],
            [0.0, 14.0],
            [8.0, -6.0],
            [20.0, 0.0],
        ] {
            assert_eq!(height(at), 0.0, "{at:?}");
        }
    }
}
