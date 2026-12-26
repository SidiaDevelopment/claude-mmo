//! The pictures of the particles, made up here: how much of a particle is seen
//! at each place. All lie side by side in one texture.

use std::f32::consts::TAU;

/// Pixels along the side of one picture.
pub(super) const SIDE: u32 = 128;
/// Pictures beside and below each other.
pub(super) const COLUMNS: u32 = 4;
pub(super) const ROWS: u32 = 7;
/// Down to 16 pixels for each picture. They end before their edges, so that
/// neighbours do not mix.
pub(super) const MIPS: u32 = 4;

/// The texture and its smaller versions, one byte for each pixel.
pub(super) fn atlas() -> Vec<Vec<u8>> {
    let (width, height) = (SIDE * COLUMNS, SIDE * ROWS);
    let mut pixels = Vec::with_capacity((width * height) as usize);
    for y in 0..height {
        for x in 0..width {
            let number = y / SIDE * COLUMNS + x / SIDE;
            let at = |v: u32| ((v % SIDE) as f32 + 0.5) / SIDE as f32 * 2.0 - 1.0;
            let value = picture(number, at(x), -at(y));
            pixels.push((value.clamp(0.0, 1.0) * 255.0).round() as u8);
        }
    }
    let mut levels = vec![pixels];
    for level in 1..MIPS {
        let row = (width >> (level - 1)) as usize;
        let larger = &levels[level as usize - 1];
        let smaller = (0..(height >> level) as usize).flat_map(|y| {
            (0..row / 2).map(move |x| {
                let first = y * 2 * row + x * 2;
                let four = [first, first + 1, first + row, first + row + 1];
                (four.map(|i| u32::from(larger[i])).iter().sum::<u32>() / 4) as u8
            })
        });
        let smaller = smaller.collect();
        levels.push(smaller);
    }
    levels
}

/// `x` to the right and `y` up, from -1 to 1. The numbers are those of
/// `ParticleSprite::pictures`.
fn picture(number: u32, x: f32, y: f32) -> f32 {
    let r = (x * x + y * y).sqrt();
    let edge = 1.0 - smooth(0.75, 0.92, x.abs().max(y.abs()));
    let seed = number as f32 * 17.3;
    // How far a picture that changes has come, from 0 to 1.
    let played = |first: u32| (number - first) as f32 / 7.0;
    edge * match number {
        // Blaze: a ball of fire whose flames roll upwards; it grows, and holes
        // eat into it until only shreds are left.
        12..=19 => {
            let s = played(12);
            let lumps = clouds(x * 1.9 + 31.0, y * 1.9 - s * 1.6 + 7.0);
            let fine = clouds(x * 4.5 - 11.0, y * 4.5 - s * 2.6 + 3.0);
            let ball = 1.0 - smooth(0.1, 0.5 + 0.35 * s, r + (lumps - 0.5) * (0.5 + 0.4 * s));
            let eaten = smooth(0.15 + 0.2 * s, 0.45 + 0.2 * s, 0.6 * fine + 0.4 * lumps);
            ball * (0.35 * (1.0 - s) + (0.65 + 0.35 * s) * eaten)
        }
        // Puff: smoke that billows out from a dense ball and thins.
        20..=27 => {
            let s = played(20);
            let lumps = clouds(x * 1.6 + 53.0 + s * 0.5, y * 1.6 - s * 0.9 - 19.0);
            let fine = clouds(x * 3.8 - 23.0, y * 3.8 - s * 1.5 + 41.0);
            let ball = 1.0 - smooth(0.1, 0.55 + 0.35 * s, r + (lumps - 0.5) * (0.45 + 0.5 * s));
            let thin = smooth(0.1 + 0.3 * s, 0.6 + 0.25 * s, fine);
            ball * (0.6 * (1.0 - s) + (0.4 + 0.6 * s) * thin)
        }
        // Dot: like light in mist.
        0 => (-r * r * 6.0).exp(),
        // Spark: a hot core.
        1 => (-r * r * 9.0).exp() + 0.6 * (-r * r * 40.0).exp(),
        2 => {
            let ray = |along: f32, across: f32| {
                (-along.abs() * 4.0).exp() * (-across * across * 900.0).exp()
            };
            (-r * r * 45.0).exp() + 0.25 * (-r * 7.0).exp() + ray(x, y) + ray(y, x)
        }
        // Smoke: a ball with a ragged edge and lumps in it.
        3..=5 => {
            let lumps = clouds(x * 1.7 + seed, y * 1.7 - seed);
            let fine = clouds(x * 4.0 - seed, y * 4.0 + seed);
            let ball = 1.0 - smooth(0.15, 0.9, r + (lumps - 0.5) * 0.75);
            ball * (0.55 + 0.45 * smooth(0.25, 0.75, fine))
        }
        // Ring: thin, so that it stays one when it is large.
        8 => (-((r - 0.6) / 0.06).powi(2)).exp(),
        // Shard: a splinter with straight edges and a point at each end, the
        // second one crooked.
        9 | 10 => {
            let lean = if number == 9 { 0.0 } else { 0.22 };
            let (x, y) = (x - lean * y, y + lean * 0.5);
            let wide = 0.2 * (1.0 - (y / 0.72).abs()).max(0.0) * if y > 0.0 { 1.0 } else { 0.7 };
            let inside = 1.0 - x.abs() / wide.max(1e-3);
            smooth(0.0, 0.35, inside) * (0.7 + 0.3 * smooth(0.0, 1.0, inside))
        }
        // Flare: two long rays, two short ones across them, and a core.
        11 => {
            let ray = |along: f32, across: f32, long: f32, thin: f32| {
                (-along.abs() * long).exp() * (-across * across * thin).exp()
            };
            let (d, e) = ((x + y) * 0.707, (x - y) * 0.707);
            (-r * r * 60.0).exp()
                + 0.3 * (-r * 6.0).exp()
                + ray(x, y, 2.6, 2500.0)
                + 0.8 * ray(y, x, 4.5, 2500.0)
                + 0.45 * (ray(d, e, 7.0, 1800.0) + ray(e, d, 7.0, 1800.0))
        }
        // Flame: round below, pointed above, with gaps.
        _ => {
            let sway = (clouds(y * 1.3 + seed, seed) - 0.5) * 0.7 * (y + 0.9);
            let up = (y + 0.85) / 1.7;
            let wide =
                0.6 * (up.clamp(0.0, 1.0) * 3.0).min(1.0).sqrt() * (1.0 - up).max(0.0).powf(0.6);
            let body = 1.0 - smooth(0.0, 1.0, (x - sway).abs() / wide.max(1e-3));
            let gaps = clouds(x * 2.6 + seed, y * 1.4 - seed);
            body * smooth(0.0, 0.12, up) * (0.45 + 0.55 * smooth(0.25, 0.7, gaps))
        }
    }
}

fn smooth(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Noise with details of several sizes, about 0.5 on average.
fn clouds(x: f32, y: f32) -> f32 {
    let mut sum = 0.0;
    let (mut size, mut weight) = (1.0, 0.5);
    for i in 0..4 {
        // Turned a little each time, or the grid would be seen.
        let (sin, cos) = (i as f32 * TAU * 0.13).sin_cos();
        sum += weight * noise((x * cos - y * sin) * size, (x * sin + y * cos) * size);
        size *= 2.03;
        weight *= 0.5;
    }
    sum / (1.0 - weight * 2.0 + weight)
}

/// Random at whole numbers, smooth in between.
fn noise(x: f32, y: f32) -> f32 {
    let (left, below) = (x.floor(), y.floor());
    let random = |dx: i32, dy: i32| {
        let n = (left as i32 + dx)
            .wrapping_mul(374_761_393)
            .wrapping_add((below as i32 + dy).wrapping_mul(668_265_263));
        let n = (n ^ ((n as u32) >> 13) as i32).wrapping_mul(1_274_126_177);
        ((n as u32) >> 16) as f32 / 65535.0
    };
    let (u, v) = (smooth(0.0, 1.0, x - left), smooth(0.0, 1.0, y - below));
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    mix(
        mix(random(0, 0), random(1, 0), u),
        mix(random(0, 1), random(1, 1), u),
        v,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ParticleSprite::{Blaze, Dot, Flame, Flare, Puff, Ring, Shard, Smoke, Spark, Star};

    #[test]
    fn every_picture_shows_something_and_ends_before_its_edge() {
        let all = [
            Dot, Smoke, Flame, Spark, Star, Ring, Shard, Flare, Blaze, Puff,
        ];
        let last = all.map(|s| s.pictures().end);
        assert_eq!(last.iter().max(), Some(&(COLUMNS * ROWS)));
        let atlas = atlas();
        assert_eq!(atlas.len(), MIPS as usize);
        for (level, pixels) in atlas.iter().enumerate() {
            let side = SIDE >> level;
            assert_eq!(pixels.len() as u32, side * side * COLUMNS * ROWS);
            for number in 0..COLUMNS * ROWS {
                let mut brightest = 0;
                for i in 0..side * side {
                    let (x, y) = (i % side, i / side);
                    let column = number % COLUMNS * side + x;
                    let row = number / COLUMNS * side + y;
                    let value = pixels[(row * side * COLUMNS + column) as usize];
                    brightest = brightest.max(value);
                    if [x, y].iter().any(|v| *v == 0 || *v == side - 1) {
                        assert!(value < 12, "picture {number}, level {level}: {value}");
                    }
                }
                assert!(brightest > 90, "picture {number}, level {level}");
            }
        }
    }
}
