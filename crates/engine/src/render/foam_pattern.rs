//! A picture of foam that repeats. Foam is a film full of holes of very different
//! sizes, so it is made that way: holes as large as fit into what is left between
//! the others, bent out of shape. The shader compares it with how much foam there
//! is, so that small holes open first and the film falls apart into threads.

use std::f32::consts::TAU;

use crate::grass::Random;

const SIDE: usize = 512;
#[cfg(test)]
const LEVELS: u32 = SIDE.ilog2() + 1;
/// Holes are placed in a smaller picture.
const COARSE: usize = 256;
/// Radius of the largest and the smallest holes, as part of the picture.
const LARGEST: f32 = 0.085;
const SMALLEST: f32 = 0.0065;
/// How steep a slope can be stored, in heights for each side of the picture.
const STEEPEST: f32 = 64.0;

/// All sizes, from the largest on. For each pixel: the height of the film, evenly
/// spread from 0 to 1, so that a share `a` of the picture is higher than `1 - a`;
/// its slope along both sides (`0.5 + slope / 128`); clouds, for thick and thin
/// places.
pub(super) fn pictures() -> Vec<Vec<u8>> {
    let clouds = noise(5, 5, 0xF0A3_0001);
    let rough = noise(7, 5, 0xF0A3_0002);
    let bend = [noise(4, 5, 0xF0A3_0003), noise(4, 5, 0xF0A3_0004)];
    let holes = holes(0xF0A3_0005);
    let film: Vec<f32> = (0..SIDE * SIDE)
        .map(|i| {
            let place = [i % SIDE, i / SIDE].map(|v| v as f32 / SIDE as f32);
            let x = place[0] + bend[0][i] * 0.035;
            let y = place[1] + bend[1][i] * 0.035;
            smooth_at(&holes, COARSE, x, y) + rough[i] * 0.016
        })
        .collect();
    let film = evenly(&film);
    let clouds = evenly(&clouds);
    let at = |x: usize, y: usize| film[y % SIDE * SIDE + x % SIDE];
    let mut pixels: Vec<[f32; 4]> = (0..SIDE * SIDE)
        .map(|i| {
            let (x, y) = (i % SIDE + SIDE, i / SIDE + SIDE);
            // Over four pixels: smaller bumps would only glitter.
            let across = (at(x + 2, y) - at(x - 2, y)) * SIDE as f32 / 4.0;
            let down = (at(x, y + 2) - at(x, y - 2)) * SIDE as f32 / 4.0;
            let stored = |slope: f32| 0.5 + slope / (2.0 * STEEPEST);
            [film[i], stored(across), stored(down), clouds[i]]
        })
        .collect();
    let mut levels = Vec::new();
    let mut side = SIDE;
    loop {
        let byte = |value: &f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
        levels.push(pixels.iter().flatten().map(byte).collect());
        if side == 1 {
            return levels;
        }
        pixels = super::water_pattern::half(&pixels, side);
        side /= 2;
    }
}

/// How far each place is from the edge of the nearest hole; inside of a hole less
/// than 0, and least in the middle of the largest.
fn holes(seed: u64) -> Vec<f32> {
    let mut random = Random(seed);
    let mut free = vec![1.0f32; COARSE * COARSE];
    let mut most = LARGEST;
    while most > SMALLEST {
        // The smaller they are, the more of them.
        let tries = (0.9 / (most * most)) as usize;
        for _ in 0..tries {
            let (x, y) = (random.part(), random.part());
            let side = COARSE as f32;
            let cell = |v: f32| (v * side) as usize % COARSE;
            let radius = (free[cell(y) * COARSE + cell(x)] * 0.97).min(most);
            if radius < most * 0.6 {
                continue;
            }
            let reach = ((radius + most) * side).ceil() as i32 + 1;
            let middle = [x, y].map(|v| (v * side) as i32);
            for row in middle[1] - reach..=middle[1] + reach {
                for column in middle[0] - reach..=middle[0] + reach {
                    let away = |v: i32, from: f32| (v as f32 + 0.5) / side - from;
                    let distance = away(column, x).hypot(away(row, y)) - radius;
                    let [i, j] = [column, row].map(|v| v.rem_euclid(COARSE as i32) as usize);
                    let known = &mut free[j * COARSE + i];
                    *known = known.min(distance);
                }
            }
        }
        most *= 0.72;
    }
    // Far from every hole is no more than a thick thread.
    free.iter().map(|v| v.min(SMALLEST)).collect()
}

/// Between the pixels of a picture that repeats.
fn smooth_at(picture: &[f32], side: usize, x: f32, y: f32) -> f32 {
    let split = |v: f32| {
        let v = v * side as f32 - 0.5;
        let whole = v.floor();
        ((whole as i32).rem_euclid(side as i32) as usize, v - whole)
    };
    let ((i, a), (j, b)) = (split(x), split(y));
    let at = |i: usize, j: usize| picture[j % side * side + i % side];
    let row = |j| at(i, j) * (1.0 - a) + at(i + 1, j) * a;
    row(j) * (1.0 - b) + row(j + 1) * b
}

/// Clouds of several sizes, about from -1 to 1; `cells` of the largest on a side.
fn noise(cells: usize, sizes: usize, seed: u64) -> Vec<f32> {
    let mut random = Random(seed);
    let mut sum = vec![0.0f32; SIDE * SIDE];
    let mut strength = 1.0;
    for size in 0..sizes {
        let cells = cells << size;
        let values: Vec<f32> = (0..cells * cells)
            .map(|_| (random.part() * TAU).sin())
            .collect();
        for (i, sum) in sum.iter_mut().enumerate() {
            let split = |v: usize| {
                let v = v as f32 / SIDE as f32 * cells as f32;
                let part = v.fract();
                (v as usize, part * part * (3.0 - 2.0 * part))
            };
            let ((x, a), (y, b)) = (split(i % SIDE), split(i / SIDE));
            let at = |x: usize, y: usize| values[y % cells * cells + x % cells];
            let row = |y| at(x, y) * (1.0 - a) + at(x + 1, y) * a;
            *sum += (row(y) * (1.0 - b) + row(y + 1) * b) * strength;
        }
        strength *= 0.55;
    }
    sum
}

/// Replaces each value by the share of values that are lower.
fn evenly(values: &[f32]) -> Vec<f32> {
    let mut order: Vec<u32> = (0..values.len() as u32).collect();
    order.sort_unstable_by(|a, b| values[*a as usize].total_cmp(&values[*b as usize]));
    let mut shares = vec![0.0; values.len()];
    for (rank, i) in order.into_iter().enumerate() {
        shares[i as usize] = (rank as f32 + 0.5) / values.len() as f32;
    }
    shares
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn foam_covers_as_much_as_it_is_asked_for_and_repeats() {
        let levels = pictures();
        assert_eq!(levels.len(), LEVELS as usize);
        let first = &levels[0];
        assert_eq!(first.len(), SIDE * SIDE * 4);
        for share in [0.1, 0.5, 0.9] {
            let least = ((1.0 - share) * 255.0) as u8;
            let covered = first.chunks(4).filter(|p| p[0] > least).count();
            let covered = covered as f32 / (SIDE * SIDE) as f32;
            assert!((covered - share).abs() < 0.01, "{covered} of {share}");
        }
        let last = levels.last().unwrap();
        assert!(last.iter().all(|v| v.abs_diff(128) <= 2), "{last:?}");
        let at = |x: usize, y: usize| i32::from(first[(y * SIDE + x) * 4]);
        let step = |x: usize, next: usize| -> i32 {
            (0..SIDE).map(|y| (at(x, y) - at(next, y)).abs()).sum()
        };
        let inside: i32 = (100..110).map(|x| step(x, x + 1)).sum::<i32>() / 10;
        assert!(step(SIDE - 1, 0) < 2 * inside, "no seam");
    }
}
