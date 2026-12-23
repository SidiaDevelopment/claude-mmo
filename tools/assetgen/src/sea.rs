//! What the sea sounds like at a calm beach: three loops of filtered noise that
//! are heard together, each as loud as its place is near.
//!
//! They repeat without a seam: all envelopes go around the end, and the filters
//! run through the loop twice, so that they end as they began.

use std::f32::consts::{PI, TAU};

use crate::sounds::{normalize, Noise, Track};

/// None of them has anything high in it, so few samples are enough.
const SURF_RATE: u32 = 16_000;
const DEEP_RATE: u32 = 11_025;

pub fn all() -> Vec<(&'static str, Track)> {
    vec![
        ("ambient_surf", surf()),
        ("ambient_sea", sea()),
        ("ambient_lapping", lapping()),
    ]
}

/// Splits a sound at a frequency; that may change from sample to sample.
#[derive(Default)]
pub struct Filter {
    low: f32,
    band: f32,
}

impl Filter {
    /// What is below the frequency, and what is around it.
    pub fn step(&mut self, input: f32, frequency: f32, damping: f32, rate: u32) -> (f32, f32) {
        let f = 2.0 * (PI * frequency / rate as f32).sin();
        self.low += f * self.band;
        let high = input - self.low - damping * self.band;
        self.band += f * high;
        (self.low, self.band * damping)
    }
}

/// `sample` gets the time in seconds and noise that is the same in both rounds.
pub fn repeat(
    seconds: f32,
    rate: u32,
    seed: u32,
    mut sample: impl FnMut(f32, f32) -> f32,
) -> Track {
    let mut noise = Noise(seed);
    let count = (seconds * rate as f32) as usize;
    let source: Vec<f32> = (0..count).map(|_| noise.next()).collect();
    let mut round = || -> Vec<f32> {
        let samples = source.iter().enumerate();
        samples
            .map(|(i, n)| sample(i as f32 / rate as f32, *n))
            .collect()
    };
    round();
    let mut samples = round();
    normalize(&mut samples, 0.6);
    Track { rate, samples }
}

/// Seconds since `start`, in a loop.
pub fn since(t: f32, start: f32, seconds: f32) -> f32 {
    (t - start).rem_euclid(seconds)
}

/// 0 to 1 within `length` seconds, without a corner at either end.
pub fn ease(t: f32, length: f32) -> f32 {
    0.5 - 0.5 * (PI * (t / length).clamp(0.0, 1.0)).cos()
}

/// Swells, then dies away to a third every `decay` seconds.
pub fn swell(t: f32, attack: f32, decay: f32) -> f32 {
    ease(t, attack) * (-(t - attack).max(0.0) / decay).exp()
}

/// Seconds from each wave on the sand to the next, and how strong it is.
const WASHES: [(f32, f32); 6] = [
    (7.2, 0.85),
    (9.1, 1.0),
    (6.6, 0.7),
    (8.4, 0.95),
    (9.6, 0.8),
    (7.1, 0.9),
];

/// Waves that wash up the sand and draw back.
fn surf() -> Track {
    let seconds: f32 = WASHES.iter().map(|(pause, _)| pause).sum();
    let (mut body, mut back, mut soft) = (Filter::default(), Filter::default(), Filter::default());
    repeat(seconds, SURF_RATE, 0x5EA0_0001, |t, noise| {
        let (mut up, mut down, mut start) = (0.0, 0.0, 0.0);
        for (pause, strength) in WASHES {
            let t = since(t, start, seconds);
            up += strength * swell(t, 2.4, 1.5);
            // The water runs back through the sand, softly and for longer.
            down += strength * ease(t - 2.6, 1.8) * swell(t, 2.4, 2.8);
            start += pause;
        }
        // The fuller the wave, the brighter; never so much that it hisses.
        let (wave, _) = body.step(noise, 260.0 + 900.0 * up, 1.3, SURF_RATE);
        let (_, sand) = back.step(noise, 1500.0 - 500.0 * down, 1.1, SURF_RATE);
        let sum = wave * (0.10 + up) + sand * down * 0.22;
        soft.step(sum, 2200.0, 1.4, SURF_RATE).0
    })
}

/// The broad, low sound of much water far out, with slow swells.
fn sea() -> Track {
    const SECONDS: f32 = 36.0;
    let (mut low, mut middle, mut soft) = (Filter::default(), Filter::default(), Filter::default());
    let mut rumble = 0.0;
    repeat(SECONDS, DEEP_RATE, 0x5EA0_0002, |t, noise| {
        // Whole numbers of swells that never meet in the same way.
        let wave = |n: f32, begin: f32| (TAU * (n * t / SECONDS + begin)).sin();
        let slow = 0.72 + 0.16 * wave(3.0, 0.0) + 0.12 * wave(5.0, 0.4);
        let near = 0.5 + 0.3 * wave(4.0, 0.2) + 0.2 * wave(7.0, 0.7);
        let (deep, _) = low.step(noise, 190.0, 1.4, DEEP_RATE);
        let (_, water) = middle.step(noise, 420.0, 1.6, DEEP_RATE);
        let sum = deep * slow + 0.8 * water * near;
        // Without what only makes loudspeakers tremble.
        rumble += (sum - rumble) * 0.02;
        soft.step(sum - rumble, 700.0, 1.4, DEEP_RATE).0
    })
}

struct Lap {
    start: f32,
    pitch: f32,
    strength: f32,
}

/// Small waves against posts and planks: now and then a soft, round glug.
fn lapping() -> Track {
    const SECONDS: f32 = 40.0;
    let mut random = Noise(0x5EA0_0003);
    let mut laps = Vec::new();
    let mut start = 0.4;
    while start < SECONDS - 0.5 {
        // One wave meets several posts, one shortly after the other.
        let strength = 0.5 + 0.5 * random.unit();
        for n in 0..1 + (random.unit() * 3.0) as u32 {
            laps.push(Lap {
                start: start + n as f32 * (0.22 + 0.2 * random.unit()),
                pitch: 210.0 + 190.0 * random.unit(),
                strength: strength * (1.0 - 0.22 * n as f32),
            });
        }
        start += 1.5 + 1.9 * random.unit();
    }
    let (mut water, mut calm, mut soft) = (Filter::default(), Filter::default(), Filter::default());
    repeat(SECONDS, DEEP_RATE, 0x5EA0_0004, |t, noise| {
        let (mut splash, mut glug) = (0.0, 0.0);
        for lap in &laps {
            let t = since(t, lap.start, SECONDS);
            if t > 3.0 {
                continue;
            }
            splash += lap.strength * swell(t, 0.16, 0.24);
            // Air under water: the tone rises as the bubble closes.
            let turns = lap.pitch * (t + 0.35 * t * t);
            glug += lap.strength * (TAU * turns).sin() * swell(t, 0.07, 0.09);
        }
        let (_, wet) = water.step(noise, 320.0 + 260.0 * splash.min(1.0), 0.9, DEEP_RATE);
        let (still, _) = calm.step(noise, 330.0, 1.4, DEEP_RATE);
        let sum = wet * splash + 0.16 * glug + 0.10 * still;
        soft.step(sum, 900.0, 1.4, DEEP_RATE).0
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn level(samples: &[f32]) -> f32 {
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
    }

    #[test]
    fn long_enough_and_without_a_seam() {
        for ((name, track), least) in all().into_iter().zip([40.0, 30.0, 30.0]) {
            let s = &track.samples;
            assert!(s.len() as f32 / track.rate as f32 >= least, "{name}");
            let steps = s.windows(2).map(|w| (w[1] - w[0]).powi(2));
            let usual = (steps.sum::<f32>() / s.len() as f32).sqrt();
            let seam = (s[0] - s[s.len() - 1]).abs();
            assert!(seam < 4.0 * usual, "{name}: {seam}, usually {usual}");
            // As loud after the seam as before it.
            let part = track.rate as usize / 4;
            let (end, begin) = (level(&s[s.len() - part..]), level(&s[..part]));
            assert!((0.5..2.0).contains(&(end / begin)), "{name}: {end} {begin}");
        }
    }

    #[test]
    fn soft_and_without_hiss() {
        for (name, track) in all() {
            let mut filter = Filter::default();
            let high = track.samples.iter().map(|s| {
                let (low, band) = filter.step(*s, 1800.0, 1.4, track.rate);
                s - low - band
            });
            let high: Vec<f32> = high.collect();
            let part = level(&high) / level(&track.samples);
            println!("{name}: {part} of it is high");
            assert!(part < 0.45, "{name}: {part} of it is high");
            // Nothing sudden: no moment is far louder than the one before it.
            let moment = track.rate as usize / 20;
            let levels: Vec<f32> = track.samples.chunks(moment).map(level).collect();
            let jump = levels.windows(2).map(|w| w[1] - w[0]);
            let jump = jump.fold(0.0f32, f32::max);
            println!("{name}: at most {jump} louder");
            assert!(jump < 0.17, "{name}: {jump}");
        }
    }

    #[test]
    fn washes_come_every_six_to_ten_seconds() {
        assert!(WASHES.iter().all(|(s, _)| (6.0..=10.0).contains(s)));
    }
}
