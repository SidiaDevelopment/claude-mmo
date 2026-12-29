//! How the boats move. A thread works it out a little ahead, because a second of it takes
//! tens of milliseconds, and nobody works it out while nobody looks that way.

use std::collections::VecDeque;
use std::thread::JoinHandle;

use engine::{Camera, Floating, Mat4, Quat, Vec3, Waves};

/// Places that are kept for each second. In between they lie on a line.
const RATE: f64 = 60.0;
/// The thread begins again when less than this is left, in seconds...
const LEFT: f64 = 0.3;
/// ...and then works out so many places.
const MORE: i64 = 36;
/// Seconds that a boat takes to where it should be after nobody has looked.
const BLEND: f64 = 1.0;
/// It goes on for so many seconds after somebody has looked away.
const AFTER: f64 = 3.0;
/// Closer than this it always goes on: one turns around quickly.
const NEAR: f32 = 30.0;
/// Around the middle of a boat, its mast and some room to turn into.
const ROOM: f32 = 12.0;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Pose {
    turn: Quat,
    place: Vec3,
}

impl Pose {
    fn of(at: Mat4) -> Self {
        let (_, turn, place) = at.to_scale_rotation_translation();
        Self { turn, place }
    }

    fn towards(self, other: Self, part: f32) -> Self {
        Self {
            turn: self.turn.slerp(other.turn, part),
            place: self.place.lerp(other.place, part),
        }
    }

    fn matrix(self) -> Mat4 {
        Mat4::from_rotation_translation(self.turn, self.place)
    }
}

struct Worked {
    boats: Vec<Floating>,
    first: i64,
    poses: Vec<Vec<Pose>>,
}

pub struct Adrift {
    /// As they are at the end of `poses`, or were when they were last worked out.
    boats: Vec<Floating>,
    /// Of all boats, `RATE` for each second; the number of the first one.
    poses: VecDeque<Vec<Pose>>,
    first: i64,
    working: Option<JoinHandle<Worked>>,
    /// Where they lie on calm water.
    calm: Vec<Mat4>,
    /// Where they were drawn last.
    drawn: Vec<Pose>,
    /// Since when they go from here to where they should be.
    from: Option<(f64, Vec<Pose>)>,
    /// When somebody last looked.
    looked: f64,
}

impl Adrift {
    /// `still`: where they lie as long as nothing is known.
    pub fn new(boats: Vec<Floating>, still: Vec<Mat4>) -> Self {
        Self {
            boats,
            poses: VecDeque::new(),
            first: 0,
            working: None,
            drawn: still.iter().copied().map(Pose::of).collect(),
            calm: still,
            from: None,
            looked: f64::NEG_INFINITY,
        }
    }

    /// Without waves.
    pub fn still(&self) -> Vec<Mat4> {
        self.calm.clone()
    }

    /// Works out at once how they lie at this time. That can take long.
    pub fn at_once(&mut self, waves: &Waves, time: f64) -> Vec<Mat4> {
        self.start_anew();
        self.working = None;
        self.drawn = follow(&mut self.boats, waves, time);
        self.places()
    }

    /// How they lie at this time, as far as it is known. `seen`: whether somebody may
    /// look at them.
    pub fn follow(&mut self, waves: &Waves, time: f64, seen: bool) -> Vec<Mat4> {
        // The clock was set back.
        if time < self.looked || time * RATE < self.first as f64 - 1.0 {
            self.start_anew();
        }
        if seen {
            self.looked = time;
        }
        if let Some(thread) = self.working.take_if(|thread| thread.is_finished()) {
            // Without an answer they lie still from now on.
            match thread.join() {
                Ok(worked) => self.learn(worked, time),
                Err(_) => self.boats.clear(),
            }
        }
        let wanted = time - self.looked <= AFTER;
        if wanted && self.working.is_none() && self.end() < time + LEFT && !self.boats.is_empty() {
            let mut boats = self.boats.clone();
            let waves = waves.clone();
            // Goes on where it ends, or now if that is over.
            let now = (time * RATE).floor() as i64;
            let first = match self.poses.len() as i64 {
                0 => now,
                count => now.max(self.first + count),
            };
            self.working = Some(std::thread::spawn(move || {
                let poses = (first..first + MORE)
                    .map(|i| follow(&mut boats, &waves, i as f64 / RATE))
                    .collect();
                Worked {
                    boats,
                    first,
                    poses,
                }
            }));
        }
        if let Some(poses) = self.known(time) {
            self.drawn = match &self.from {
                Some((since, from)) if time - since < BLEND => {
                    let part = ((time - since) / BLEND).clamp(0.0, 1.0) as f32;
                    let part = part * part * (3.0 - 2.0 * part);
                    let both = from.iter().zip(&poses);
                    both.map(|(from, to)| from.towards(*to, part)).collect()
                }
                _ => poses,
            };
        }
        self.places()
    }

    fn places(&self) -> Vec<Mat4> {
        self.drawn.iter().map(|pose| pose.matrix()).collect()
    }

    fn start_anew(&mut self) {
        self.poses.clear();
        self.from = None;
        self.looked = f64::NEG_INFINITY;
    }

    /// Until when it is known where they are.
    fn end(&self) -> f64 {
        match self.poses.len() as i64 {
            0 => f64::NEG_INFINITY,
            count => (self.first + count - 1) as f64 / RATE,
        }
    }

    fn learn(&mut self, worked: Worked, time: f64) {
        self.boats = worked.boats;
        if time > self.end() {
            // They have waited for this, and are somewhere else by now.
            self.from = Some((time, self.drawn.clone()));
        }
        if self.poses.is_empty() || worked.first != self.first + self.poses.len() as i64 {
            self.poses.clear();
            self.first = worked.first;
        }
        self.poses.extend(worked.poses);
    }

    /// `None` if nothing is known: they stay where they were drawn.
    fn known(&mut self, time: f64) -> Option<Vec<Pose>> {
        if time > self.end() {
            return None;
        }
        let at = time * RATE;
        while self.poses.len() > 2 && ((self.first + 1) as f64) < at {
            self.poses.pop_front();
            self.first += 1;
        }
        let (a, b) = (self.poses.front()?, self.poses.get(1));
        let part = (at - self.first as f64).clamp(0.0, 1.0) as f32;
        let b = b.unwrap_or(a);
        Some(a.iter().zip(b).map(|(a, b)| a.towards(*b, part)).collect())
    }
}

fn follow(boats: &mut [Floating], waves: &Waves, time: f64) -> Vec<Pose> {
    let boats = boats.iter_mut();
    boats
        .map(|boat| Pose::of(boat.follow(waves, time)))
        .collect()
}

/// Whether something of a boat may be in view, or soon.
pub fn may_be_seen(camera: &Camera, aspect: f32, boat: Vec3) -> bool {
    let way = boat - camera.position;
    let away = way.length();
    if away < NEAR {
        return true;
    }
    let ahead = (camera.target - camera.position).normalize_or(Vec3::NEG_Z);
    // From the middle of the picture to its corner.
    let corner = ((camera.fov_y * 0.5).tan() * aspect.hypot(1.0)).atan();
    (way / away).dot(ahead).clamp(-1.0, 1.0).acos() < corner + (ROOM / away).asin()
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::{Hull, Water};

    fn waves() -> Waves {
        let water = Water {
            level: 2.0,
            ..Water::default()
        };
        water.waves(Default::default())
    }

    fn adrift() -> Adrift {
        let boat = Floating::new(Hull::default(), 5.0, 60.0, 0.4);
        Adrift::new(vec![boat], vec![Mat4::from_translation(Vec3::Y * 2.0)])
    }

    /// Until the thread has nothing to do any more.
    fn wait(adrift: &mut Adrift, waves: &Waves, time: f64) -> Mat4 {
        loop {
            let at = adrift.follow(waves, time, true)[0];
            match &adrift.working {
                None => return at,
                Some(_) => std::thread::sleep(std::time::Duration::from_millis(1)),
            }
        }
    }

    #[test]
    fn they_lie_where_they_would_without_a_thread() {
        let waves = waves();
        let mut adrift = adrift();
        let mut same = Floating::new(Hull::default(), 5.0, 60.0, 0.4);
        for i in 0..240 {
            let time = 100.0 + i as f64 / 97.0;
            let at = wait(&mut adrift, &waves, time);
            let expected = same.follow(&waves, time);
            // The first second goes there from where it lay still.
            if i > 100 {
                let off = at.w_axis.distance(expected.w_axis);
                assert!(off < 0.002, "{off} at {time}");
            }
        }
    }

    #[test]
    fn nothing_is_worked_out_while_nobody_looks() {
        let waves = waves();
        let mut adrift = adrift();
        assert_eq!(adrift.follow(&waves, 50.0, false).len(), 1);
        assert!(adrift.working.is_none());
        wait(&mut adrift, &waves, 60.0);
        let before = adrift.follow(&waves, 60.6, false)[0];
        adrift.working = None;
        adrift.follow(&waves, 70.0, false);
        assert!(adrift.working.is_none(), "long after somebody looked");
        // And no jump when somebody looks again.
        let after = wait(&mut adrift, &waves, 70.01);
        let held = adrift.follow(&waves, 70.01, true)[0];
        assert!(after.w_axis.distance(held.w_axis) < 1e-3);
        assert!(before.w_axis.distance(after.w_axis) < 0.3);
        let soon = wait(&mut adrift, &waves, 70.02);
        assert!(after.w_axis.distance(soon.w_axis) < 0.02);
    }

    #[test]
    fn a_clock_that_was_set_back_is_followed() {
        let waves = waves();
        let mut adrift = adrift();
        wait(&mut adrift, &waves, 500.0);
        wait(&mut adrift, &waves, 20.0);
        let mut at = Mat4::IDENTITY;
        for i in 0..=30 {
            at = wait(&mut adrift, &waves, 20.0 + i as f64 * 0.1);
        }
        let expected = Floating::new(Hull::default(), 5.0, 60.0, 0.4).follow(&waves, 23.0);
        assert!(at.w_axis.distance(expected.w_axis) < 0.05);
    }

    #[test]
    fn only_what_is_behind_the_camera_and_away_is_not_seen() {
        let camera = Camera::look_at(Vec3::Y * 8.0, Vec3::new(0.0, 0.0, 9.0));
        let sees = |z: f32| may_be_seen(&camera, 1.8, Vec3::Z * z);
        assert!(sees(70.0));
        assert!(sees(-15.0), "close by");
        assert!(!sees(-70.0));
    }
}
