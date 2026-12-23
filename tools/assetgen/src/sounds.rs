//! Sound effects and background tracks, computed sample by sample.

use std::f32::consts::TAU;

pub struct Track {
    /// Samples per second.
    pub rate: u32,
    /// -1 to 1
    pub samples: Vec<f32>,
}

const RATE: u32 = 44_100;
/// Background tracks are long and have no sharp sounds: half the size.
const AMBIENT_RATE: u32 = 22_050;
const AMBIENT_SECONDS: f32 = 24.0;

pub fn all() -> Vec<(&'static str, Track)> {
    vec![
        ("sword_hit", sword_hit()),
        ("skill_cast", skill_cast()),
        ("hurt", hurt()),
        ("death", death()),
        ("loot", loot()),
        ("level_up", level_up()),
        ("coin", coin()),
        ("click", click()),
        ("portal", portal()),
        ("ambient_field", ambient_field()),
        ("ambient_town", ambient_town()),
    ]
}

impl Track {
    /// 16 bit mono PCM.
    pub fn to_wav(&self) -> Vec<u8> {
        let size = self.samples.len() as u32 * 2;
        let mut out = Vec::with_capacity(44 + size as usize);
        out.extend(b"RIFF");
        out.extend((36 + size).to_le_bytes());
        out.extend(b"WAVEfmt ");
        out.extend(16u32.to_le_bytes());
        out.extend(1u16.to_le_bytes()); // PCM
        out.extend(1u16.to_le_bytes()); // channels
        out.extend(self.rate.to_le_bytes());
        out.extend((self.rate * 2).to_le_bytes()); // bytes per second
        out.extend(2u16.to_le_bytes()); // bytes per frame
        out.extend(16u16.to_le_bytes()); // bits per sample
        out.extend(b"data");
        out.extend(size.to_le_bytes());
        for s in &self.samples {
            out.extend(((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
        }
        out
    }
}

/// White noise with a fixed sequence, so the files are the same every time.
pub struct Noise(pub u32);

impl Noise {
    pub fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32 * 2.0 - 1.0
    }

    /// 0 to 1
    pub fn unit(&mut self) -> f32 {
        self.next() * 0.5 + 0.5
    }
}

/// Keeps what is around a frequency.
#[derive(Default)]
struct BandPass {
    low: f32,
    band: f32,
}

impl BandPass {
    fn step(&mut self, input: f32, frequency: f32, width: f32) -> f32 {
        let f = 2.0 * (std::f32::consts::PI * frequency / RATE as f32).sin();
        self.low += f * self.band;
        let high = input - self.low - width * self.band;
        self.band += f * high;
        self.band * width
    }
}

/// Renders an effect, sets its loudest point to `peak` and fades out the last
/// few milliseconds, so it cannot end with a click.
fn effect(seconds: f32, peak: f32, mut sample: impl FnMut(f32) -> f32) -> Track {
    let count = (seconds * RATE as f32) as usize;
    let mut samples: Vec<f32> = (0..count).map(|i| sample(i as f32 / RATE as f32)).collect();
    let fade = (0.012 * RATE as f32) as usize;
    for (i, s) in samples.iter_mut().rev().take(fade).enumerate() {
        *s *= i as f32 / fade as f32;
    }
    normalize(&mut samples, peak);
    Track {
        rate: RATE,
        samples,
    }
}

pub fn normalize(samples: &mut [f32], peak: f32) {
    let loudest = samples.iter().fold(0.0f32, |max, s| max.max(s.abs()));
    if loudest > 0.0 {
        samples.iter_mut().for_each(|s| *s *= peak / loudest);
    }
}

fn sine(frequency: f32, t: f32) -> f32 {
    (TAU * frequency * t).sin()
}

/// Rises within `attack` seconds, then falls to a third every `decay` seconds.
fn pluck(t: f32, attack: f32, decay: f32) -> f32 {
    if t < 0.0 {
        0.0
    } else if t < attack {
        t / attack
    } else {
        (-(t - attack) / decay).exp()
    }
}

/// A bell-like tone starting at `start`.
fn chime(t: f32, start: f32, frequency: f32, decay: f32) -> f32 {
    let t = t - start;
    if t < 0.0 {
        return 0.0;
    }
    sine(frequency, t) * pluck(t, 0.004, decay)
        + 0.35 * sine(frequency * 2.0, t) * pluck(t, 0.003, decay * 0.6)
        + 0.15 * sine(frequency * 3.01, t) * pluck(t, 0.002, decay * 0.35)
}

/// A dull impact with a short metallic ring.
fn sword_hit() -> Track {
    let mut noise = Noise(0x1234_5678);
    let mut filter = BandPass::default();
    effect(0.38, 0.85, |t| {
        let crack = filter.step(noise.next(), 2600.0, 0.9) * pluck(t, 0.001, 0.028) * 2.2;
        let thump =
            (TAU * (62.0 * t + 6.0 * (1.0 - (-t * 30.0).exp()))).sin() * pluck(t, 0.002, 0.07);
        let ring = [
            (1870.0, 0.10),
            (2790.0, 0.075),
            (4130.0, 0.05),
            (5420.0, 0.03),
        ]
        .iter()
        .map(|(f, decay)| sine(*f, t) * pluck(t, 0.001, *decay))
        .sum::<f32>();
        crack + 0.9 * thump + 0.16 * ring
    })
}

/// A rising shimmer that opens into an airy burst.
fn skill_cast() -> Track {
    let mut noise = Noise(0x0BAD_CAFE);
    let mut filter = BandPass::default();
    let mut phase = 0.0;
    effect(0.75, 0.7, |t| {
        let sweep = 260.0 + 900.0 * (t / 0.35).min(1.0).powi(2);
        phase += sweep / RATE as f32;
        let swell = (t / 0.30).min(1.0) * pluck(t, 0.30, 0.14);
        let tone = (TAU * phase).sin()
            + 0.5 * (TAU * phase * 1.5).sin()
            + 0.3 * (TAU * phase * 2.01).sin();
        let air = filter.step(noise.next(), sweep * 2.6, 0.35) * swell * 2.5;
        let sparkle = chime(t, 0.28, 1568.0, 0.13) + chime(t, 0.33, 2093.0, 0.12);
        tone * swell * 0.5 + air + 0.35 * sparkle
    })
}

/// A short, low "uh" with a slap.
fn hurt() -> Track {
    let mut noise = Noise(0x00C0_FFEE);
    let (mut slap, mut mouth, mut nose) = (
        BandPass::default(),
        BandPass::default(),
        BandPass::default(),
    );
    let mut phase = 0.0f32;
    effect(0.30, 0.75, |t| {
        let pitch = 175.0 - 210.0 * t;
        phase = (phase + pitch / RATE as f32).fract();
        // A sawtooth through two resonances sounds like a voice.
        let voice = phase * 2.0 - 1.0;
        let open = mouth.step(voice, 640.0 - 500.0 * t, 0.22) + 0.6 * nose.step(voice, 1150.0, 0.2);
        let impact = slap.step(noise.next(), 900.0, 1.0) * pluck(t, 0.001, 0.022);
        open * pluck(t, 0.012, 0.085) * 1.6 + impact * 1.3
    })
}

/// A falling groan and a heavy thud.
fn death() -> Track {
    let mut noise = Noise(0x00DE_AD01);
    let (mut mouth, mut ground) = (BandPass::default(), BandPass::default());
    let mut phase = 0.0f32;
    effect(1.15, 0.8, |t| {
        let pitch = 150.0 * (-t * 1.1).exp() + 5.0 * sine(6.0, t);
        phase = (phase + pitch / RATE as f32).fract();
        let voice = mouth.step(phase * 2.0 - 1.0, 520.0 - 260.0 * t, 0.25);
        let after = t - 0.62;
        let fall = pluck(after, 0.002, 0.10);
        let thud =
            sine(58.0, after.max(0.0)) * fall + ground.step(noise.next(), 240.0, 0.9) * fall * 1.4;
        voice * pluck(t, 0.04, 0.26) * 1.5 + 1.1 * thud
    })
}

/// Two quick bright notes upwards.
fn loot() -> Track {
    effect(0.42, 0.6, |t| {
        chime(t, 0.0, 784.0, 0.09) + chime(t, 0.085, 1174.7, 0.13)
    })
}

/// A small fanfare: a major chord, note by note, then held.
fn level_up() -> Track {
    let notes = [
        (0.0, 523.25),
        (0.12, 659.25),
        (0.24, 783.99),
        (0.36, 1046.5),
    ];
    effect(1.70, 0.75, |t| {
        let run: f32 = notes
            .iter()
            .map(|(start, f)| chime(t, *start, *f, 0.30))
            .sum();
        let held: f32 = [523.25, 659.25, 783.99, 1318.5]
            .iter()
            .map(|f| sine(*f, t) + 0.5 * sine(f * 1.003, t))
            .sum();
        run + 0.30 * held * pluck(t - 0.42, 0.05, 0.34)
    })
}

/// Two coins falling onto each other.
fn coin() -> Track {
    effect(0.36, 0.55, |t| {
        [(0.0, 1.0), (0.055, 1.12), (0.12, 0.94)]
            .iter()
            .map(|(start, pitch)| {
                let t = t - start;
                [
                    (3150.0, 0.055),
                    (4870.0, 0.045),
                    (6690.0, 0.030),
                    (8230.0, 0.018),
                ]
                .iter()
                .map(|(f, decay)| sine(f * pitch, t.max(0.0)) * pluck(t, 0.001, *decay))
                .sum::<f32>()
            })
            .sum()
    })
}

fn click() -> Track {
    effect(0.06, 0.45, |t| {
        sine(1250.0 - 5000.0 * t, t) * pluck(t, 0.001, 0.009)
            + 0.5 * sine(420.0, t) * pluck(t, 0.001, 0.012)
    })
}

/// A deep whoosh that swells, passes and dies away, with a wavering tone.
fn portal() -> Track {
    let mut noise = Noise(0x7777_1234);
    let (mut wind, mut hiss) = (BandPass::default(), BandPass::default());
    effect(1.40, 0.75, |t| {
        let swell = (-((t - 0.50) / 0.26).powi(2)).exp();
        let n = noise.next();
        let air = wind.step(n, 180.0 + 1300.0 * swell, 0.45) * 2.6
            + hiss.step(n, 2500.0 + 2000.0 * swell, 0.6) * 0.5;
        let hum = sine(110.0, t)
            + 0.7 * sine(164.8, t) * sine(7.0, t)
            + 0.4 * sine(329.6 + 3.0 * sine(5.0, t), t);
        air * swell + 0.35 * hum * (-((t - 0.65) / 0.35).powi(2)).exp()
    })
}

/// Background tracks repeat without a seam: everything in them either has a
/// whole number of periods or wraps around the end.
struct Loop {
    samples: Vec<f32>,
}

impl Loop {
    fn new() -> Self {
        let count = (AMBIENT_SECONDS * AMBIENT_RATE as f32) as usize;
        Self {
            samples: vec![0.0; count],
        }
    }

    /// Adds a sound of a given length starting at `start` seconds.
    fn add(&mut self, start: f32, seconds: f32, mut sample: impl FnMut(f32) -> f32) {
        let rate = AMBIENT_RATE as f32;
        let first = (start * rate) as usize;
        let len = self.samples.len();
        for i in 0..(seconds * rate) as usize {
            self.samples[(first + i) % len] += sample(i as f32 / rate);
        }
    }

    /// Soft wind: noise whose highs are filtered out, in slow gusts. The
    /// filter runs through the loop twice, so its state matches at the seam.
    fn wind(&mut self, volume: f32, smoothing: f32, seed: u32) {
        let mut noise = Noise(seed);
        let source: Vec<f32> = self.samples.iter().map(|_| noise.next()).collect();
        let (mut a, mut b, mut deep) = (0.0f32, 0.0f32, 0.0f32);
        for pass in 0..2 {
            for (i, n) in source.iter().enumerate() {
                a += (n - a) * smoothing;
                b += (a - b) * smoothing;
                // Without the very low part, which only rumbles.
                deep += (b - deep) * 0.004;
                if pass == 1 {
                    let share = i as f32 / source.len() as f32;
                    let gust = 0.6 + 0.25 * sine(3.0, share) + 0.15 * sine(7.0, share + 0.03);
                    self.samples[i] += (b - deep) * gust * volume;
                }
            }
        }
    }

    fn finish(mut self, peak: f32) -> Track {
        normalize(&mut self.samples, peak);
        Track {
            rate: AMBIENT_RATE,
            samples: self.samples,
        }
    }
}

/// A soft tone that fades in and out, slightly detuned against itself.
fn pad(t: f32, seconds: f32, frequency: f32) -> f32 {
    let envelope = (t / seconds * std::f32::consts::PI).sin().powi(2);
    let body =
        sine(frequency * 0.998, t) + sine(frequency * 1.002, t) + 0.3 * sine(frequency * 2.0, t);
    body * envelope
}

/// Wind over grass, birds, and slow open chords.
fn ambient_field() -> Track {
    let mut out = Loop::new();
    out.wind(1.5, 0.10, 0x5EED_0001);
    let chords = [
        [146.8, 220.0, 293.7],
        [130.8, 196.0, 329.6],
        [174.6, 220.0, 349.2],
        [130.8, 196.0, 293.7],
    ];
    for (i, chord) in chords.iter().enumerate() {
        for f in chord {
            out.add(i as f32 * 6.0, 9.0, |t| 0.035 * pad(t, 9.0, *f));
        }
    }
    let mut random = Noise(0x0000_B17D);
    for start in [1.3, 4.9, 6.1, 10.4, 13.8, 15.0, 19.2, 21.7] {
        let base = 2500.0 + 1300.0 * random.unit();
        let volume = 0.025 + 0.035 * random.unit();
        let calls = 2 + (random.unit() * 3.0) as u32;
        for call in 0..calls {
            let mut phase = 0.0;
            out.add(start + call as f32 * 0.17, 0.11, move |t| {
                let bend = base * (1.0 + 0.16 * (t * 58.0).sin() - 0.9 * t);
                phase += bend / AMBIENT_RATE as f32;
                (TAU * phase).sin() * (t / 0.11 * std::f32::consts::PI).sin() * volume
            });
        }
    }
    out.finish(0.5)
}

/// A calm tune on a plucked instrument over a warm drone.
fn ambient_town() -> Track {
    let mut out = Loop::new();
    out.wind(0.45, 0.06, 0x5EED_0002);
    // One bar is 3 s, six notes each. 0 is a rest.
    let bars: [([f32; 2], [f32; 6]); 8] = [
        ([130.8, 196.0], [261.6, 329.6, 392.0, 523.3, 392.0, 329.6]),
        ([110.0, 164.8], [220.0, 329.6, 440.0, 523.3, 440.0, 0.0]),
        ([87.3, 174.6], [349.2, 440.0, 523.3, 440.0, 349.2, 261.6]),
        ([98.0, 146.8], [392.0, 493.9, 587.3, 493.9, 392.0, 0.0]),
        ([130.8, 196.0], [659.3, 523.3, 392.0, 329.6, 392.0, 523.3]),
        ([110.0, 164.8], [440.0, 523.3, 659.3, 523.3, 440.0, 0.0]),
        ([87.3, 174.6], [349.2, 523.3, 440.0, 349.2, 293.7, 349.2]),
        ([98.0, 146.8], [392.0, 293.7, 246.9, 293.7, 392.0, 0.0]),
    ];
    for (i, (drone, notes)) in bars.iter().enumerate() {
        let start = i as f32 * 3.0;
        for f in drone {
            out.add(start, 4.5, |t| 0.045 * pad(t, 4.5, *f));
        }
        for (n, f) in notes.iter().enumerate().filter(|(_, f)| **f > 0.0) {
            let accent = if n == 0 { 0.13 } else { 0.09 };
            out.add(start + n as f32 * 0.5, 2.2, |t| {
                let tone = sine(*f, t) * pluck(t, 0.006, 0.45)
                    + 0.4 * sine(f * 2.0, t) * pluck(t, 0.004, 0.22)
                    + 0.2 * sine(f * 3.0, t) * pluck(t, 0.003, 0.10);
                tone * accent * (1.0 - t / 2.2)
            });
        }
    }
    out.finish(0.5)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effects_are_audible_and_end_quietly() {
        for (name, track) in all() {
            let peak = track.samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            assert!((0.4..=0.9).contains(&peak), "{name}: peak {peak}");
            assert!(track.samples.iter().all(|s| s.is_finite()), "{name}");
            let last = track.samples[track.samples.len() - 1];
            assert!(
                name.starts_with("ambient") || last.abs() < 0.01,
                "{name}: {last}"
            );
        }
    }

    #[test]
    fn loops_have_no_seam() {
        for (name, track) in [("field", ambient_field()), ("town", ambient_town())] {
            let step = |i: usize| {
                let next = track.samples[(i + 1) % track.samples.len()];
                (next - track.samples[i]).abs()
            };
            let last = track.samples.len() - 1;
            let usual = (0..last).map(step).fold(0.0f32, f32::max);
            assert!(step(last) <= usual, "{name}: {} > {usual}", step(last));
        }
    }

    #[test]
    fn wav_header_matches_the_data() {
        let track = Track {
            rate: 8000,
            samples: vec![0.0, 1.0, -1.0],
        };
        let wav = track.to_wav();
        assert_eq!(wav.len(), 44 + 6);
        assert_eq!(&wav[40..44], &6u32.to_le_bytes());
        assert_eq!(&wav[44..], &[0, 0, 0xff, 0x7f, 0x01, 0x80]);
    }
}
