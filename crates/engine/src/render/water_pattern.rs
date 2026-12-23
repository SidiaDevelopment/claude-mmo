//! A picture that repeats, for everything on the water that is smaller than its
//! waves: slopes of ripples, and the web of light that they throw on the ground.

use std::f32::consts::TAU;

use crate::grass::Random;

const SIDE: usize = 256;
#[cfg(test)]
const LEVELS: u32 = SIDE.ilog2() + 1;
const RIPPLES: usize = 56;
/// Of the web, along one side.
const CELLS: usize = 14;

/// All sizes, from the largest on. For each pixel the slope along both sides
/// (`0.5 + slope / 8`), the web, and the square of the slope (`/ 32`); on average the
/// square is 1.
pub(super) fn pictures() -> Vec<Vec<u8>> {
    let slopes = ripples();
    let foam = web();
    let mut pixels: Vec<[f32; 4]> = slopes
        .iter()
        .zip(&foam)
        .map(|([x, y], foam)| {
            let square = (x * x + y * y) / 32.0;
            [0.5 + x / 8.0, 0.5 + y / 8.0, *foam, square]
        })
        .collect();
    let mut side = SIDE;
    let mut levels = Vec::new();
    loop {
        let byte = |value: &f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
        levels.push(pixels.iter().flatten().map(byte).collect());
        if side == 1 {
            return levels;
        }
        pixels = half(&pixels, side);
        side /= 2;
    }
}

/// The same picture with half as many pixels on each side.
pub(super) fn half(pixels: &[[f32; 4]], side: usize) -> Vec<[f32; 4]> {
    let half = side / 2;
    (0..half * half)
        .map(|i| {
            let first = i / half * 2 * side + i % half * 2;
            let four = [first, first + 1, first + side, first + side + 1];
            std::array::from_fn(|channel| {
                four.iter().map(|i| pixels[*i][channel]).sum::<f32>() * 0.25
            })
        })
        .collect()
}

/// A sum of waves of all directions that fit into the picture a whole number of
/// times.
fn ripples() -> Vec<[f32; 2]> {
    let mut random = Random(0x5EA0_0001);
    let table: Vec<f32> = (0..SIDE)
        .map(|i| (i as f32 / SIDE as f32 * TAU).cos())
        .collect();
    let mut slopes = vec![[0.0f32; 2]; SIDE * SIDE];
    for _ in 0..RIPPLES {
        // From 4 to 40 of them side by side, more of the long ones.
        let count = 4.0 * 10f32.powf(random.part().powf(1.3));
        let (sin, cos) = (random.part() * TAU).sin_cos();
        let (x, y) = ((count * cos).round() as i32, (count * sin).round() as i32);
        let length = (x as f32).hypot(y as f32).max(1.0);
        let steep = length.powf(-0.35);
        let slope = [x as f32 / length * steep, y as f32 / length * steep];
        let begin = (random.part() * SIDE as f32) as i32;
        for (i, sum) in slopes.iter_mut().enumerate() {
            let (px, py) = ((i % SIDE) as i32, (i / SIDE) as i32);
            let at = (px * x + py * y + begin).rem_euclid(SIDE as i32) as usize;
            sum[0] += slope[0] * table[at];
            sum[1] += slope[1] * table[at];
        }
    }
    let square: f32 = slopes.iter().map(|[x, y]| x * x + y * y).sum();
    let factor = (slopes.len() as f32 / square).sqrt();
    for slope in &mut slopes {
        *slope = slope.map(|s| s * factor);
    }
    slopes
}

/// Bright where two cells of random points meet, wide and narrow in turn.
fn web() -> Vec<f32> {
    let layer = |cells: usize, seed: u64| {
        let mut random = Random(seed);
        let points: Vec<[f32; 2]> = (0..cells * cells)
            .map(|_| [random.part(), random.part()])
            .collect();
        let mut picture = Vec::with_capacity(SIDE * SIDE);
        for i in 0..SIDE * SIDE {
            let scale = cells as f32 / SIDE as f32;
            let (x, y) = (
                ((i % SIDE) as f32 + 0.5) * scale,
                ((i / SIDE) as f32 + 0.5) * scale,
            );
            let (mut first, mut second) = (9.0f32, 9.0f32);
            for row in -1..=1 {
                for column in -1..=1 {
                    let cell = [x.floor() as i32 + column, y.floor() as i32 + row];
                    let [wx, wy] = cell.map(|c| c.rem_euclid(cells as i32) as usize);
                    let [px, py] = points[wy * cells + wx];
                    let distance = (cell[0] as f32 + px - x).hypot(cell[1] as f32 + py - y);
                    if distance < first {
                        (first, second) = (distance, first);
                    } else {
                        second = second.min(distance);
                    }
                }
            }
            picture.push(1.0 - ((second - first) * 1.9).min(1.0));
        }
        picture
    };
    let (large, small) = (layer(CELLS, 0x5EA0_0002), layer(CELLS * 3, 0x5EA0_0003));
    let both = large.iter().zip(&small);
    // Small bubbles in the lines of the large ones.
    both.map(|(a, b)| (a * (0.62 + 0.38 * b) + 0.22 * b * b).min(1.0))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_repeats_and_keeps_its_mean() {
        let levels = pictures();
        assert_eq!(levels.len(), LEVELS as usize);
        assert_eq!(levels[0].len(), SIDE * SIDE * 4);
        let last = levels.last().unwrap();
        assert!(
            last[0].abs_diff(128) <= 1 && last[1].abs_diff(128) <= 1,
            "level"
        );
        assert!(last[3].abs_diff(8) <= 1, "a mean square of 1");
        assert!((40..160).contains(&last[2]), "foam: {}", last[2]);
        // The step over the edge is no larger than those inside.
        let at = |x: usize, y: usize| i32::from(levels[0][(y * SIDE + x) * 4]);
        let step = |x: usize, next: usize| -> i32 {
            (0..SIDE).map(|y| (at(x, y) - at(next, y)).abs()).sum()
        };
        assert!(step(SIDE - 1, 0) < 2 * step(100, 101));
    }
}
