//! Noise that repeats without a seam, and the four noise pictures.

use std::f32::consts::TAU;

use engine::Vec2;

use super::sdf::smoothstep;

fn hash(x: i32, y: i32, seed: u32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1)
        ^ (y as u32).wrapping_mul(0x85EB_CA77)
        ^ seed.wrapping_mul(0xC2B2_AE3D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^ (h >> 15)
}

/// 0 to 1
fn unit(h: u32) -> f32 {
    (h >> 8) as f32 / (1 << 24) as f32
}

/// Gradient noise, about -1 to 1, that repeats every `period` cells: the
/// lattice is wrapped, so `p` and `p + period` give the same value.
pub fn gradient(p: Vec2, period: [i32; 2], seed: u32) -> f32 {
    let cell = p.floor();
    let inside = p - cell;
    let (cx, cy) = (cell.x as i32, cell.y as i32);
    let corner = |dx: i32, dy: i32| {
        let h = hash(
            (cx + dx).rem_euclid(period[0]),
            (cy + dy).rem_euclid(period[1]),
            seed,
        );
        let (sin, cos) = (unit(h) * TAU).sin_cos();
        Vec2::new(cos, sin).dot(inside - Vec2::new(dx as f32, dy as f32))
    };
    let fade = |t: f32| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let (fx, fy) = (fade(inside.x), fade(inside.y));
    let top = corner(0, 0) + (corner(1, 0) - corner(0, 0)) * fx;
    let bottom = corner(0, 1) + (corner(1, 1) - corner(0, 1)) * fx;
    (top + (bottom - top) * fy) * 1.5
}

/// Layers of [`gradient`] over a picture (`uv` 0 to 1), each twice as fine
/// and half as strong as the one before. `period` cells across the picture
/// in the coarsest layer; repeats from 0 to 1.
pub fn layered(uv: Vec2, period: [i32; 2], layers: u32, seed: u32) -> f32 {
    let (mut sum, mut weight, mut total) = (0.0, 1.0, 0.0);
    for layer in 0..layers {
        let cells = [period[0] << layer, period[1] << layer];
        let at = uv * Vec2::new(cells[0] as f32, cells[1] as f32);
        sum += gradient(at, cells, seed.wrapping_add(layer)) * weight;
        total += weight;
        weight *= 0.5;
    }
    sum / total
}

/// Distances to the nearest and the second nearest of points scattered one
/// to a cell, `cells` cells across the picture, in cells. Repeats from 0 to 1.
pub fn cells(uv: Vec2, cells: i32, seed: u32) -> (f32, f32) {
    let p = uv * cells as f32;
    let cell = p.floor();
    let (mut first, mut second) = (f32::INFINITY, f32::INFINITY);
    for dy in -1..=1 {
        for dx in -1..=1 {
            let (x, y) = (cell.x as i32 + dx, cell.y as i32 + dy);
            let (wx, wy) = (x.rem_euclid(cells), y.rem_euclid(cells));
            let point = Vec2::new(
                x as f32 + unit(hash(wx, wy, seed)),
                y as f32 + unit(hash(wx, wy, seed ^ 0x5bd1_e995)),
            );
            let distance = (point - p).length();
            if distance < first {
                (first, second) = (distance, first);
            } else if distance < second {
                second = distance;
            }
        }
    }
    (first, second)
}

/// A sideways push that itself repeats, so pushed noise still does.
fn push(uv: Vec2, period: [i32; 2], seed: u32) -> Vec2 {
    Vec2::new(
        layered(uv, period, 3, seed),
        layered(uv, period, 3, seed ^ 0x1234_5678),
    )
}

/// Soft billowing clouds.
pub fn cloud(uv: Vec2) -> f32 {
    let pushed = uv + push(uv, [3, 3], 11) * 0.09;
    layered(pushed, [4, 4], 5, 21)
}

/// Tongues of flame: features three times as long in y as in x.
pub fn fire(uv: Vec2) -> f32 {
    let pushed = uv + push(uv, [4, 2], 31) * Vec2::new(0.05, 0.02);
    let n = layered(pushed, [9, 3], 5, 41);
    // Ridges give the licking edges; the plain noise the dark gaps.
    let ridge = 1.0 - layered(pushed, [6, 2], 4, 51).abs() * 2.2;
    smoothstep(-0.35, 0.45, n * 0.75 + ridge * 0.2 - 0.1)
}

/// Bright borders between cells.
pub fn cell_edges(uv: Vec2) -> f32 {
    let pushed = uv + push(uv, [4, 4], 61) * 0.035;
    let (first, second) = cells(pushed, 7, 71);
    let gap = second - first;
    let edge = 1.0 - smoothstep(0.0, 0.11, gap);
    let glow = (1.0 - smoothstep(0.0, 0.6, gap)).powi(2);
    let (first, second) = cells(pushed, 14, 81);
    let fine = 1.0 - smoothstep(0.0, 0.1, second - first);
    edge + glow * 0.3 + fine * 0.18
}

/// Long streaks along y.
pub fn streaks(uv: Vec2) -> f32 {
    let wide = gradient(uv * Vec2::new(24.0, 1.0), [24, 1], 91);
    let middle = gradient(uv * Vec2::new(56.0, 2.0), [56, 2], 92);
    let fine = gradient(uv * Vec2::new(120.0, 3.0), [120, 3], 93);
    smoothstep(-0.25, 0.75, wide * 0.45 + middle * 0.6 + fine * 0.35)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gradient_repeats_after_its_period() {
        for i in 0..50 {
            let p = Vec2::new(i as f32 * 0.37, i as f32 * 0.91);
            let here = gradient(p, [5, 3], 1);
            let there = gradient(p + Vec2::new(5.0, 3.0), [5, 3], 1);
            assert!((here - there).abs() < 1e-3, "{here} {there}");
            assert!(here.abs() <= 1.1);
        }
    }

    #[test]
    fn cells_repeat_across_the_picture() {
        for i in 0..50 {
            let uv = Vec2::new(i as f32 * 0.013, i as f32 * 0.019);
            let (a, b) = cells(uv, 7, 3);
            let (c, d) = cells(uv + Vec2::ONE, 7, 3);
            assert!((a - c).abs() < 1e-3 && (b - d).abs() < 1e-3);
            assert!(a <= b);
        }
    }
}
