//! Chance, noise and curves.

pub type P = [f64; 2];

pub fn smooth(from: f64, to: f64, v: f64) -> f64 {
    let t = ((v - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub fn mix(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

pub fn far(a: P, b: P) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// Numbers that look random and are the same for the same seed.
pub struct Chance(u64);

impl Chance {
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x1234_5678_9abc_def1)
    }

    pub fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }

    pub fn range(&mut self, from: f64, to: f64) -> f64 {
        mix(from, to, self.next())
    }

    pub fn one<T: Copy>(&mut self, of: &[T]) -> T {
        of[((self.next() * of.len() as f64) as usize).min(of.len() - 1)]
    }
}

fn corner(seed: u64, x: i64, z: i64) -> [f64; 2] {
    let mut chance = Chance::new(seed ^ (x as u64).rotate_left(17) ^ (z as u64).rotate_left(41));
    let (sin, cos) = (chance.next() * std::f64::consts::TAU).sin_cos();
    [sin, cos]
}

/// Smooth hills and valleys that are `size` metres apart: about -1 to 1.
pub fn noise(seed: u64, at: P, size: f64) -> f64 {
    let (x, z) = (at[0] / size, at[1] / size);
    let (i, j) = (x.floor(), z.floor());
    let (u, v) = (x - i, z - j);
    let at = |di: i64, dj: i64| {
        let [a, b] = corner(seed, i as i64 + di, j as i64 + dj);
        a * (u - di as f64) + b * (v - dj as f64)
    };
    let fade = |t: f64| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let near = mix(at(0, 0), at(1, 0), fade(u));
    let next = mix(at(0, 1), at(1, 1), fade(u));
    mix(near, next, fade(v)) * 1.5
}

/// A soft line through points, in steps of about a metre.
pub fn curve(points: &[P]) -> Vec<P> {
    let mut line = Vec::new();
    let get = |i: isize| points[i.clamp(0, points.len() as isize - 1) as usize];
    for i in 0..points.len() as isize - 1 {
        let (a, b, c, d) = (get(i - 1), get(i), get(i + 1), get(i + 2));
        let length = far(b, c);
        // Short pieces between long ones would swing: the bend goes by the length.
        let slope = |p: P, q: P, r: P| {
            let (l, m) = (far(p, q).max(1e-6), far(q, r).max(1e-6));
            [0, 1].map(|k| {
                let (before, after) = ((q[k] - p[k]) / l, (r[k] - q[k]) / m);
                (before * m + after * l) / (l + m) * length
            })
        };
        let (from, to) = (
            if i == 0 {
                [c[0] - b[0], c[1] - b[1]]
            } else {
                slope(a, b, c)
            },
            if i + 2 >= points.len() as isize {
                [c[0] - b[0], c[1] - b[1]]
            } else {
                slope(b, c, d)
            },
        );
        let steps = length.ceil().max(1.0) as usize;
        for s in 0..steps {
            let t = s as f64 / steps as f64;
            let (t2, t3) = (t * t, t * t * t);
            line.push([0, 1].map(|k| {
                (2.0 * t3 - 3.0 * t2 + 1.0) * b[k]
                    + (t3 - 2.0 * t2 + t) * from[k]
                    + (3.0 * t2 - 2.0 * t3) * c[k]
                    + (t3 - t2) * to[k]
            }));
        }
    }
    line.extend(points.last());
    line
}
