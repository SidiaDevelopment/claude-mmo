//! Where somebody is on a line of points, and how far beside it.

type Point = [f32; 2];

/// The direction of a line is taken over this many metres before and behind, so that
/// whoever walks beside it goes round its corners in a curve.
const AROUND: f32 = 0.4;
/// How far beside the line one may still be this many metres before its end: that
/// share of them.
const TO_THE_END: f32 = 0.3;
/// Metres per second to the side, at most; how fast this speed changes, per second; and
/// how much slower it gets with every metre that is left to go. So they drift aside.
pub(super) const SIDEWAYS: f32 = 0.45;
const DRIFT: f32 = 1.0;
const SLOWS: f32 = 2.0;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Track {
    /// The place on the line, between point `next` and the one before it.
    pub on_line: Point,
    pub next: usize,
    /// Metres to the right of it; to the left below 0.
    pub aside: f32,
    /// Metres per second to the right just now.
    drift: f32,
}

impl Track {
    pub fn start(line: &[Point]) -> Self {
        Self {
            on_line: line.first().copied().unwrap_or_default(),
            next: 1.min(line.len().saturating_sub(1)),
            aside: 0.0,
            drift: 0.0,
        }
    }

    /// The same place on the line the other way round.
    pub fn reversed(self, points: usize) -> Self {
        Self {
            next: points.saturating_sub(self.next),
            aside: -self.aside,
            drift: -self.drift,
            ..self
        }
    }

    /// Where the body is.
    pub fn body(&self, line: &[Point]) -> Point {
        if self.aside == 0.0 {
            return self.on_line;
        }
        let [x, z] = self.direction(line);
        let [at_x, at_z] = self.on_line;
        // Facing +z, +x is on the left.
        [at_x - z * self.aside, at_z + x * self.aside]
    }

    /// Of length 1, or 0 on a line without length.
    pub fn direction(&self, line: &[Point]) -> Point {
        let ahead = line.get(self.next..).unwrap_or_default();
        let behind = line.get(..self.next).unwrap_or_default();
        let to = along(self.on_line, ahead.iter(), AROUND).0;
        let from = along(self.on_line, behind.iter().rev(), AROUND).0;
        let [x, z] = [to[0] - from[0], to[1] - from[1]];
        let length = x.hypot(z);
        if length > 1e-4 {
            [x / length, z / length]
        } else {
            [0.0; 2]
        }
    }

    /// Metres to the end of the line, or `most` if it is farther.
    pub fn rest(&self, line: &[Point], most: f32) -> f32 {
        let ahead = line.get(self.next..).unwrap_or_default();
        most - along(self.on_line, ahead.iter(), most).1
    }

    /// Goes on along the line and drifts for some seconds towards `aside` metres beside
    /// it. At the end one is on it.
    pub fn go(&mut self, line: &[Point], metres: f32, aside: f32, seconds: f32) {
        let mut left = metres;
        while let Some(goal) = line.get(self.next) {
            let (at, rest) = along(self.on_line, [goal].into_iter(), left);
            self.on_line = at;
            left = rest;
            if at != *goal || self.next + 1 >= line.len() {
                break;
            }
            self.next += 1;
        }
        let left = aside - self.aside;
        let wanted = (left * SLOWS).clamp(-SIDEWAYS, SIDEWAYS);
        self.drift += (wanted - self.drift).clamp(-DRIFT * seconds, DRIFT * seconds);
        self.aside += self.drift * seconds;
        if left.abs() < 0.01 && self.drift.abs() < 0.05 && seconds > 0.0 {
            (self.aside, self.drift) = (aside, 0.0);
        }
        if self.aside != 0.0 {
            // Farther beside the line than 2 m is nobody.
            let most = self.rest(line, 2.0 / TO_THE_END) * TO_THE_END;
            self.aside = self.aside.clamp(-most, most);
        }
    }

    pub fn is_at_end(&self, line: &[Point]) -> bool {
        line.last().is_none_or(|end| *end == self.on_line)
    }
}

/// From a place over points, at most so many metres: where to, and what is left of them.
fn along<'a>(from: Point, points: impl Iterator<Item = &'a Point>, metres: f32) -> (Point, f32) {
    let (mut at, mut left) = (from, metres);
    for goal in points {
        let way = distance(at, *goal);
        if way > left {
            let share = left / way;
            let part = |i: usize| at[i] + (goal[i] - at[i]) * share;
            return ([part(0), part(1)], 0.0);
        }
        (at, left) = (*goal, left - way);
    }
    (at, left)
}

pub(super) fn distance(a: Point, b: Point) -> f32 {
    (b[0] - a[0]).hypot(b[1] - a[1])
}

/// From a place to the straight piece between two others.
pub(super) fn from_leg(p: Point, a: Point, b: Point) -> f32 {
    let [x, z] = [b[0] - a[0], b[1] - a[1]];
    let square = x * x + z * z;
    let share = if square > 0.0 {
        (((p[0] - a[0]) * x + (p[1] - a[1]) * z) / square).clamp(0.0, 1.0)
    } else {
        0.0
    };
    distance(p, [a[0] + x * share, a[1] + z * share])
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINE: [Point; 4] = [[0.0, 0.0], [0.0, 4.0], [1.0, 6.0], [5.0, 6.0]];

    #[test]
    fn right_is_right_in_every_direction() {
        for (to, right) in [
            ([0.0, 4.0], [-0.3, 1.0]),
            ([0.0, -4.0], [0.3, -1.0]),
            // Towards +x (yaw 90 degrees), +z is on the right.
            ([4.0, 0.0], [1.0, 0.3]),
        ] {
            let line = [[0.0, 0.0], to];
            let mut track = Track::start(&line);
            track.aside = 0.3;
            track.go(&line, 1.0, 0.3, 0.0);
            assert!(distance(track.body(&line), right) < 1e-4, "{to:?}");
        }
    }

    #[test]
    fn who_turns_round_stays_where_they_are() {
        let mut track = Track::start(&LINE);
        track.aside = 0.4;
        track.go(&LINE, 4.2, 0.4, 0.0);
        let mut back = LINE;
        back.reverse();
        let turned = track.reversed(LINE.len());
        assert!(distance(track.body(&LINE), turned.body(&back)) < 1e-4);
        assert!((turned.rest(&back, 100.0) - 4.2).abs() < 1e-4);
    }

    #[test]
    fn beside_a_line_one_walks_without_jumps_and_ends_on_it() {
        let mut track = Track::start(&LINE);
        let mut last = track.body(&LINE);
        let (mut most, mut drift) = (0f32, 0.0);
        while !track.is_at_end(&LINE) {
            track.go(&LINE, 0.05, 0.3, 0.05);
            // Not from one moment to the next.
            assert!((track.drift - drift).abs() <= DRIFT * 0.05 + 1e-4);
            drift = track.drift;
            let body = track.body(&LINE);
            assert!(distance(last, body) < 0.09, "{}", distance(last, body));
            most = most.max(track.aside);
            last = body;
        }
        assert!((0.29..0.33).contains(&most), "{most}");
        assert_eq!((track.aside, last), (0.0, LINE[3]));
    }

    #[test]
    fn a_line_of_one_point_is_no_way() {
        let line = [[2.0, 3.0]];
        let mut track = Track::start(&line);
        assert!(track.is_at_end(&line));
        track.go(&line, 1.0, 0.5, 1.0);
        assert_eq!(track.body(&line), [2.0, 3.0]);
        assert!(Track::start(&[]).is_at_end(&[]));
    }
}
