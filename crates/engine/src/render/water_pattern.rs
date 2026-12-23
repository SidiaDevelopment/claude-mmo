//! A picture that repeats, for everything on the water that is smaller than its
//! waves: slopes of ripples, and the web of light that they throw on the ground. The best
//! quality has a web of its own in every frame, see `water_light.rs`.

use std::f32::consts::TAU;

use crate::grass::Random;

const SIDE: usize = 256;
#[cfg(test)]
const LEVELS: u32 = SIDE.ilog2() + 1;
const RIPPLES: usize = 56;
/// That bend the light of the web.
const WAVES: usize = 14;

/// All sizes, from the largest on. For each pixel the slope along both sides
/// (`0.5 + slope / 8`), the web (0.25 is as bright as without it), and the square of the slope (`/ 32`); on average the
/// square is 1.
pub(super) fn pictures() -> Vec<Vec<u8>> {
    let slopes = ripples();
    let light = web();
    let mut pixels: Vec<[f32; 4]> = slopes
        .iter()
        .zip(&light)
        .map(|([x, y], light)| {
            let square = (x * x + y * y) / 32.0;
            [0.5 + x / 8.0, 0.5 + y / 8.0, *light, square]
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

/// The light on the ground below small waves, a quarter where it is as bright as
/// without them. Rays go down through a smooth surface that bends them; where many
/// of them meet there is a line. That is how the real web comes about, so it has the
/// same round meshes, pointed corners and double lines.
fn web() -> Vec<f32> {
    /// Rays for each pixel, along each side.
    const RAYS: usize = 3;
    /// How far they are moved, as a part of the picture: the most light is in the
    /// lines a little behind the first focus.
    const BEND: f32 = 0.020;
    let mut random = Random(0x5EA0_0002);
    let waves: Vec<[f32; 5]> = (0..WAVES)
        .map(|_| {
            let count = 2.5 + 4.5 * random.part();
            let (sin, cos) = (random.part() * TAU).sin_cos();
            let (x, y) = ((count * cos).round(), (count * sin).round());
            let length = x.hypot(y).max(1.0);
            [x, y, x / length, y / length, random.part()]
        })
        .collect();
    let factor = BEND * (2.0 / WAVES as f32).sqrt() * SIDE as f32;
    // Slopes at the pixels; between them they are smooth enough for a straight line.
    let table: Vec<f32> = (0..4096).map(|i| (i as f32 / 4096.0 * TAU).sin()).collect();
    let side = SIDE * RAYS;
    let mut picture = vec![0.0f32; SIDE * SIDE];
    let share = 0.25 / (RAYS * RAYS) as f32;
    for ray in 0..side * side {
        let at = [ray % side, ray / side].map(|v| (v as f32 + 0.5) / side as f32);
        let mut moved = [0.0f32; 2];
        for [x, y, along_x, along_y, begin] in &waves {
            let turns = at[0] * x + at[1] * y + begin;
            let sine = table[((turns - turns.floor()) * 4096.0) as usize & 4095];
            moved[0] += along_x * sine;
            moved[1] += along_y * sine;
        }
        let [x, y] = [0, 1].map(|i| at[i] * SIDE as f32 + moved[i] * factor - 0.5);
        let (left, top) = (x.floor(), y.floor());
        let (right, down) = (x - left, y - top);
        for (dx, dy, part) in [
            (0, 0, (1.0 - right) * (1.0 - down)),
            (1, 0, right * (1.0 - down)),
            (0, 1, (1.0 - right) * down),
            (1, 1, right * down),
        ] {
            let x = (left as i32 + dx).rem_euclid(SIDE as i32) as usize;
            let y = (top as i32 + dy).rem_euclid(SIDE as i32) as usize;
            picture[y * SIDE + x] += part * share;
        }
    }
    picture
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
        assert!((40..160).contains(&last[2]), "light: {}", last[2]);
        // The step over the edge is no larger than those inside.
        let at = |x: usize, y: usize| i32::from(levels[0][(y * SIDE + x) * 4]);
        let step = |x: usize, next: usize| -> i32 {
            (0..SIDE).map(|y| (at(x, y) - at(next, y)).abs()).sum()
        };
        assert!(step(SIDE - 1, 0) < 2 * step(100, 101));
    }
}
