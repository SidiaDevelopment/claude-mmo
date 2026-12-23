//! What bad weather sounds like: loops of light rain, heavy rain and wind, made as
//! those of the [`sea`](crate::sea), and thunder, near and far.

use std::f32::consts::TAU;

use crate::sea::{ease, repeat, since, swell, Filter};
use crate::sounds::{normalize, Noise, Track};

const RAIN_RATE: u32 = 22_050;
const WIND_RATE: u32 = 11_025;
const THUNDER_RATE: u32 = 22_050;

pub fn all() -> Vec<(&'static str, Track)> {
    vec![
        ("ambient_rain_light", rain(false)),
        ("ambient_rain_heavy", rain(true)),
        ("ambient_wind", wind()),
        ("thunder_near_1", near(0x7A0D_0001)),
        ("thunder_near_2", near(0x7A0D_0002)),
        ("thunder_far_1", far(0x7A0D_0003)),
        ("thunder_far_2", far(0x7A0D_0004)),
    ]
}

/// A drop that is heard by itself.
struct Drop {
    start: f32,
    pitch: f32,
    strength: f32,
}

/// Many drops at once are noise; some near ones stand out of it.
fn rain(heavy: bool) -> Track {
    const SECONDS: f32 = 24.0;
    let mut random = Noise(if heavy { 0x4A17_0002 } else { 0x4A17_0001 });
    // How many near drops in a second.
    let near = if heavy { 34.0 } else { 26.0 };
    let mut drops: Vec<Vec<Drop>> = Vec::new();
    // By the tenth of a second, so that not all are looked at for each sample.
    let parts = (SECONDS * 10.0) as usize;
    drops.resize_with(parts, Vec::new);
    for _ in 0..(SECONDS * near) as usize {
        let start = random.unit() * SECONDS * 0.99999;
        drops[(start * 10.0) as usize % parts].push(Drop {
            start,
            pitch: 700.0 + 1900.0 * random.unit(),
            strength: random.unit().powi(3),
        });
    }
    let (mut body, mut hiss) = (Filter::default(), Filter::default());
    let (mut soft, mut rumble) = ([0.0f32; 3], 0.0);
    let seed = if heavy { 0x4A17_0012 } else { 0x4A17_0011 };
    repeat(SECONDS, RAIN_RATE, seed, |t, noise| {
        let wave = |n: f32, begin: f32| (TAU * (n * t / SECONDS + begin)).sin();
        // It comes in waves, but not in step.
        let swells = 1.0 + 0.10 * wave(3.0, 0.1) + 0.07 * wave(7.0, 0.5);
        let (low, _) = body.step(noise, 620.0, 1.5, RAIN_RATE);
        let (_, high) = hiss.step(noise, 2000.0, 1.1, RAIN_RATE);
        let now = (t * 10.0) as usize % parts;
        let mut plinks = 0.0;
        for part in [now, (now + parts - 1) % parts] {
            for drop in &drops[part] {
                let t = since(t, drop.start, SECONDS);
                if t < 0.09 {
                    let ring = (TAU * drop.pitch * t).sin() * swell(t, 0.002, 0.011);
                    plinks += ring * drop.strength;
                }
            }
        }
        let sum = if heavy {
            (low * 0.95 + high * 0.42) * swells + plinks * 0.07
        } else {
            (low * 0.32 + high * 0.40) * swells + plinks * 0.12
        };
        rumble += (sum - rumble) * 0.02;
        // Three simple ones: [`Filter`] rings so near to the highest frequency.
        let mut out = sum - rumble;
        for soft in &mut soft {
            *soft += (out - *soft) * 0.52;
            out = *soft;
        }
        out
    })
}

/// Gusts, each with a little howling around an edge.
fn wind() -> Track {
    const SECONDS: f32 = 32.0;
    let (mut low, mut howl, mut soft) = (Filter::default(), Filter::default(), Filter::default());
    let mut rumble = 0.0;
    repeat(SECONDS, WIND_RATE, 0x71BD_0001, |t, noise| {
        let wave = |n: f32, begin: f32| (TAU * (n * t / SECONDS + begin)).sin();
        let gust = 0.55 + 0.25 * wave(3.0, 0.0) + 0.14 * wave(5.0, 0.35) + 0.06 * wave(11.0, 0.7);
        let (body, _) = low.step(noise, 180.0 + 380.0 * gust, 1.3, WIND_RATE);
        // A narrow band that wanders: the higher, the stronger it blows.
        let pitch = 330.0 + 260.0 * gust + 40.0 * wave(9.0, 0.2);
        let (_, tone) = howl.step(noise, pitch, 0.10, WIND_RATE);
        let sum = body * (0.3 + 0.8 * gust) + tone * 1.6 * gust * gust;
        rumble += (sum - rumble) * 0.02;
        soft.step(sum - rumble, 1300.0, 1.4, WIND_RATE).0
    })
}

/// Rolls that follow one another: when, how strong, how long.
fn rolls(random: &mut Noise, first: f32, count: u32, seconds: f32) -> Vec<(f32, f32, f32)> {
    (0..count)
        .map(|n| {
            let part = n as f32 / count as f32;
            let start = first + part * seconds + 0.25 * random.unit();
            let strength = (0.45 + 0.55 * random.unit()) * (1.0 - 0.75 * part);
            (start, strength, 0.35 + 0.55 * random.unit())
        })
        .collect()
}

fn thunder(seconds: f32, peak: f32, mut sample: impl FnMut(f32) -> f32) -> Track {
    let count = (seconds * THUNDER_RATE as f32) as usize;
    let times = (0..count).map(|i| i as f32 / THUNDER_RATE as f32);
    let mut samples: Vec<f32> = times
        // Its loudest moments are pressed together, as by ears.
        .map(|t| (sample(t) * 1.4).tanh() * ease(seconds - t, 1.5))
        .collect();
    normalize(&mut samples, peak);
    Track {
        rate: THUNDER_RATE,
        samples,
    }
}

/// A tearing crack, then a rumble that rolls away.
fn near(seed: u32) -> Track {
    const SECONDS: f32 = 7.5;
    let mut random = Noise(seed);
    // The channel is crooked: its parts arrive one after the other.
    let cracks: Vec<(f32, f32)> = (0..9)
        .map(|n| {
            let start = 0.02 + 0.055 * n as f32 + 0.05 * random.unit();
            (start, (0.4 + 0.6 * random.unit()) * (1.0 - 0.07 * n as f32))
        })
        .collect();
    let rolls = rolls(&mut random, 0.45, 9, 5.0);
    let mut noise = Noise(seed ^ 0x00FF_00FF);
    let (mut tear, mut boom, mut deep) = (Filter::default(), Filter::default(), Filter::default());
    let mut tremble = 0.0;
    thunder(SECONDS, 0.8, move |t| {
        let n = noise.next();
        let mut crack = 0.0;
        for (start, strength) in &cracks {
            crack += strength * swell(t - start, 0.004, 0.045);
        }
        let mut roll = 0.0;
        for (start, strength, length) in &rolls {
            roll += strength * swell(t - start, 0.12, *length);
        }
        let fall = (-t / 0.5).exp();
        let (low, band) = tear.step(n, 700.0 + 1900.0 * fall, 1.1, THUNDER_RATE);
        let (thump, _) = boom.step(n, 95.0 + 160.0 * fall, 1.0, THUNDER_RATE);
        let (rumble, _) = deep.step(n, 130.0, 1.2, THUNDER_RATE);
        let sum = (0.5 * low + band) * crack * 1.1
            + thump * 3.2 * swell(t - 0.03, 0.03, 0.5)
            + rumble * 3.0 * roll;
        tremble += (sum - tremble) * 0.008;
        sum - tremble
    })
}

/// Only what is low comes so far, and it comes slowly.
fn far(seed: u32) -> Track {
    const SECONDS: f32 = 10.0;
    let mut random = Noise(seed);
    let rolls = rolls(&mut random, 0.5, 11, 7.0);
    let mut noise = Noise(seed ^ 0x00FF_00FF);
    let (mut deep, mut soft) = (Filter::default(), Filter::default());
    let mut tremble = 0.0;
    thunder(SECONDS, 0.7, move |t| {
        let n = noise.next();
        let mut roll = 0.0;
        for (start, strength, length) in &rolls {
            roll += strength * swell(t - start, 0.35, *length);
        }
        let begun = ease(t, 0.8);
        let (rumble, _) = deep.step(n, 85.0 + 60.0 * roll, 1.1, THUNDER_RATE);
        let sum = rumble * 3.0 * (roll + 0.12 * begun * (-t / 4.0).exp());
        tremble += (sum - tremble) * 0.006;
        soft.step(sum - tremble, 260.0, 1.4, THUNDER_RATE).0
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn level(samples: &[f32]) -> f32 {
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
    }

    /// The part of a sound above a frequency.
    fn above(track: &Track, frequency: f32) -> f32 {
        let mut filter = Filter::default();
        let high = track.samples.iter().map(|s| {
            let (low, band) = filter.step(*s, frequency, 1.4, track.rate);
            s - low - band
        });
        level(&high.collect::<Vec<_>>()) / level(&track.samples)
    }

    #[test]
    fn loops_have_no_seam_and_no_clicks() {
        for (name, track) in all().into_iter().filter(|(n, _)| n.starts_with("ambient")) {
            let s = &track.samples;
            assert!(s.len() as f32 / track.rate as f32 >= 20.0, "{name}");
            // A filter that has run away leaves nothing but silence.
            assert!(s.iter().all(|s| s.is_finite()), "{name}");
            assert!(level(s) > 0.05, "{name}: {}", level(s));
            let steps = s.windows(2).map(|w| (w[1] - w[0]).powi(2));
            let usual = (steps.sum::<f32>() / s.len() as f32).sqrt();
            let seam = (s[0] - s[s.len() - 1]).abs();
            assert!(seam < 4.0 * usual, "{name}: {seam}, usually {usual}");
            let part = track.rate as usize / 4;
            let (end, begin) = (level(&s[s.len() - part..]), level(&s[..part]));
            assert!((0.5..2.0).contains(&(end / begin)), "{name}: {end} {begin}");
            let moment = track.rate as usize / 20;
            let levels: Vec<f32> = s.chunks(moment).map(level).collect();
            let jump = levels.windows(2).map(|w| w[1] - w[0]);
            assert!(jump.fold(0.0f32, f32::max) < 0.17, "{name}");
        }
    }

    #[test]
    fn heavy_rain_is_fuller_than_light_rain_and_wind_has_no_hiss() {
        let (light, heavy) = (above(&rain(false), 1500.0), above(&rain(true), 1500.0));
        assert!(heavy < light, "{heavy} {light}");
        // Neither is shrill.
        assert!(above(&rain(false), 3500.0) < 0.6);
        assert!(above(&wind(), 1500.0) < 0.3);
    }

    #[test]
    fn thunder_cracks_near_and_rumbles_far_away() {
        for (name, track) in all().into_iter().filter(|(n, _)| n.starts_with("thunder")) {
            let s = &track.samples;
            let peak = s.iter().fold(0.0f32, |max, s| max.max(s.abs()));
            assert!((0.6..=0.85).contains(&peak), "{name}: {peak}");
            assert!(s[s.len() - 1].abs() < 0.01 && s[0].abs() < 0.05, "{name}");
            let second = track.rate as usize;
            let (first, last) = (level(&s[..second]), level(&s[s.len() - second..]));
            if name.contains("near") {
                assert!(first > 6.0 * last, "{name}: {first} {last}");
                assert!(above(&track, 700.0) > 0.1, "{name}");
            } else {
                assert!(level(&s[second..3 * second]) > first, "{name} swells");
                assert!(above(&track, 700.0) < 0.05, "{name}");
            }
        }
    }
}
