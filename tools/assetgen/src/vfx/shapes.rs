//! Glows, flares, lightning, the sword trail, the beam and the wave front.

use std::f32::consts::TAU;

use engine::Vec2;

use super::noise::gradient;
use super::sdf::{direction, segment, smoothstep};
use super::Paint;

fn centred(uv: Vec2) -> Vec2 {
    Vec2::new(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0)
}

/// A soft round glow.
pub fn glow(uv: Vec2) -> f32 {
    let r = centred(uv).length();
    (1.0 - r * r).max(0.0).powi(3)
}

/// A soft thin ring.
pub fn ring_soft(uv: Vec2) -> f32 {
    let r = centred(uv).length();
    let away = (r - 0.72).abs();
    let ring = (-(away / 0.03).powi(2)).exp() + 0.28 * (-away / 0.07).exp();
    ring.min(1.0) * (1.0 - smoothstep(0.88, 0.985, r))
}

/// One ray of a flare: brightest at the centre, thinner towards its end.
fn flare_ray(along: f32, across: f32, length: f32, width: f32) -> f32 {
    let t = along.abs() / length;
    if t >= 1.0 {
        return 0.0;
    }
    let width = width * (1.0 - 0.8 * t) + 0.0015;
    (1.0 - t).powi(2) * (-across.abs() / width).exp()
}

/// A bright point with long thin rays in four directions and shorter
/// diagonal ones.
pub fn flare(uv: Vec2) -> f32 {
    let p = centred(uv);
    let r = p.length();
    let diagonal = Vec2::new(p.x + p.y, p.x - p.y) * std::f32::consts::FRAC_1_SQRT_2;
    let core = 1.0 / (1.0 + (r / 0.04).powi(2));
    let halo = 0.3 * (-(r / 0.2).powi(2)).exp();
    let rays = flare_ray(p.x, p.y, 0.95, 0.014)
        + flare_ray(p.y, p.x, 0.95, 0.014)
        + 0.6 * flare_ray(diagonal.x, diagonal.y, 0.5, 0.01)
        + 0.6 * flare_ray(diagonal.y, diagonal.x, 0.5, 0.01);
    (core + halo + rays).min(1.0) * (1.0 - smoothstep(0.85, 0.98, r))
}

/// A burst of many thin rays of uneven length and brightness.
pub fn rays() -> Paint {
    struct Ray {
        toward: Vec2,
        length: f32,
        brightness: f32,
        width: f32,
    }
    let mut noise = crate::sounds::Noise(0x5EED_0001);
    let count = 96;
    let rays: Vec<Ray> = (0..count)
        .map(|i| {
            // Evenly around, then shaken, so that no gap is left empty.
            let angle = (i as f32 + noise.next() * 0.45) * TAU / count as f32;
            let long = noise.unit();
            Ray {
                toward: direction(angle),
                length: 0.34 + 0.6 * long.powf(1.5),
                brightness: 0.25 + 0.75 * noise.unit(),
                width: 0.006 + 0.012 * noise.unit(),
            }
        })
        .collect();
    Box::new(move |uv| {
        let p = centred(uv);
        let r = p.length();
        let mut sum = 0.9 * (-(r / 0.07).powi(2)).exp();
        for ray in &rays {
            let along = p.dot(ray.toward);
            let t = along / ray.length;
            if along <= 0.0 || t >= 1.0 {
                continue;
            }
            let across = p.perp_dot(ray.toward);
            let width = ray.width * (1.0 - 0.65 * t) + 0.0012;
            sum += ray.brightness * (1.0 - t).powf(1.5) * (-(across / width).powi(2)).exp();
        }
        // Many rays overlap near the centre: saturate softly.
        (1.0 - (-1.6 * sum).exp()) * (1.0 - smoothstep(0.9, 0.985, r))
    })
}

/// The sword trail. u from the blade (0) to the tail (1), v from the base
/// of the blade (0) to its tip (1).
pub fn slash(uv: Vec2) -> f32 {
    let (u, v) = (uv.x, uv.y);
    // The bright line of the tip sinks a little as the trail ages.
    let tip = 0.87 - 0.05 * u;
    let width = 0.026 * (1.0 - 0.55 * u) + 0.005;
    let line = (-((v - tip) / width).powi(2)).exp();
    let body = if v < tip {
        0.55 * smoothstep(0.03, tip, v).powf(2.3)
    } else {
        0.55 * (-((v - tip) / (width * 1.2)).powi(2)).exp()
    };
    // Streaks along the trail; towards the tail only the strongest stay.
    let streak = 0.5
        + 0.42 * gradient(Vec2::new(u * 3.0, v * 44.0), [3, 44], 5)
        + 0.25 * gradient(Vec2::new(u * 7.0, v * 110.0), [7, 110], 6);
    let keep = |threshold: f32| smoothstep(threshold - 0.22, threshold + 0.22, streak);
    let breaking = u * 1.15 - 0.2;
    let light = line * keep(breaking - 0.3) + body * keep(breaking);
    let along =
        (1.0 - u).powf(1.3) * smoothstep(0.002, 0.025, u) * (1.0 - smoothstep(0.9, 0.99, u));
    let across = smoothstep(0.01, 0.06, v) * (1.0 - smoothstep(0.95, 0.99, v));
    (light * along * across).min(1.0)
}

/// A beam of energy along y; repeats in y.
pub fn beam(uv: Vec2) -> f32 {
    let away = (uv.x * 2.0 - 1.0).abs();
    let core = (-(away / 0.1).powi(2)).exp();
    let soft = 0.5 * (-(away / 0.36).powi(2)).exp();
    let wide = 0.5 + 0.5 * gradient(uv * Vec2::new(9.0, 2.0), [9, 2], 7);
    let fine = 0.5 + 0.5 * gradient(uv * Vec2::new(22.0, 5.0), [22, 5], 8);
    let light = core * (0.82 + 0.18 * fine) + soft * (0.25 + 0.9 * wide + 0.5 * fine);
    light.min(1.0) * (1.0 - smoothstep(0.7, 0.97, away))
}

/// The cross-section of an expanding wave front; repeats in x. The sharp
/// leading edge is near v = 1, the long tail runs towards v = 0.
pub fn wave(uv: Vec2) -> f32 {
    let (u, v) = (uv.x, uv.y);
    let edge = 0.885 + 0.012 * gradient(Vec2::new(u * 9.0, 0.5), [9, 1], 9);
    let behind = edge - v;
    let light = if behind < 0.0 {
        (-(behind / 0.017).powi(2)).exp()
    } else {
        let streak = 0.5
            + 0.45 * gradient(Vec2::new(u * 70.0, v * 3.0), [70, 3], 10)
            + 0.3 * gradient(Vec2::new(u * 160.0, v * 5.0), [160, 5], 11);
        let tail = 0.62 * (-behind / 0.2).exp() + 0.38 * (-behind / 0.022).exp();
        let streaked = tail * (0.3 + 1.3 * streak.clamp(0.0, 1.0));
        let blend = smoothstep(0.0, 0.07, behind);
        tail + (streaked - tail) * blend
    };
    light.min(1.0) * smoothstep(0.01, 0.4, v) * (1.0 - smoothstep(0.95, 0.99, v))
}

/// A jagged line from `from` to `to`: the middle of every piece is pushed
/// aside, again and again, by less each time.
fn jagged(noise: &mut crate::sounds::Noise, from: Vec2, to: Vec2, rough: f32) -> Vec<Vec2> {
    let mut points = vec![from, to];
    let mut push = (to - from).length() * rough;
    for _ in 0..6 {
        let mut finer = Vec::with_capacity(points.len() * 2);
        for pair in points.windows(2) {
            let along = pair[1] - pair[0];
            let aside = Vec2::new(-along.y, along.x).normalize_or_zero();
            finer.push(pair[0]);
            finer.push((pair[0] + pair[1]) * 0.5 + aside * (noise.next() * push));
        }
        finer.push(to);
        points = finer;
        push *= 0.52;
    }
    points
}

/// A bolt of lightning from the top of the picture to the bottom, with a few
/// thinner branches that leave it downwards. Every seed is another bolt.
pub fn lightning(seed: u32) -> Paint {
    struct Stroke {
        a: Vec2,
        b: Vec2,
        width: f32,
        brightness: f32,
    }
    let mut noise = crate::sounds::Noise(seed);
    let mut strokes = Vec::new();
    let top = Vec2::new(0.25 * noise.next(), 0.84);
    let bottom = Vec2::new(0.3 * noise.next(), -0.84);
    let trunk = jagged(&mut noise, top, bottom, 0.22);
    for pair in trunk.windows(2) {
        strokes.push(Stroke {
            a: pair[0],
            b: pair[1],
            width: 0.011,
            brightness: 1.0,
        });
    }
    for _ in 0..5 {
        let start = trunk[4 + (noise.unit() * (trunk.len() - 16) as f32) as usize];
        let side = if noise.next() < 0.0 { -1.0 } else { 1.0 };
        // Downwards, 25 to 65 degrees off to one side.
        let toward = direction((180.0 + side * (25.0 + 40.0 * noise.unit())).to_radians());
        let mut end = start + toward * (0.22 + 0.3 * noise.unit());
        end = end.clamp(Vec2::splat(-0.8), Vec2::splat(0.8));
        let branch = jagged(&mut noise, start, end, 0.25);
        let count = (branch.len() - 1) as f32;
        for (i, pair) in branch.windows(2).enumerate() {
            // A branch thins out and dims towards its end.
            let left = 1.0 - i as f32 / count;
            strokes.push(Stroke {
                a: pair[0],
                b: pair[1],
                width: 0.003 + 0.005 * left,
                brightness: 0.25 + 0.5 * left,
            });
        }
    }
    Box::new(move |uv| {
        let p = centred(uv);
        let mut light = 0.0f32;
        for stroke in &strokes {
            let away = segment(p, stroke.a, stroke.b);
            if away > 0.2 {
                continue;
            }
            let core = (-(away / stroke.width).powi(2)).exp();
            let halo = 0.22 * (-away / 0.035).exp();
            light = light.max(stroke.brightness * (core + halo));
        }
        let edge = p.x.abs().max(p.y.abs());
        light.min(1.0) * (1.0 - smoothstep(0.86, 0.98, edge))
    })
}
