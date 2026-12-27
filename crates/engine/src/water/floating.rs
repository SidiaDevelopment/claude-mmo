//! Things that float: a boat, a barrel. A small calculation of its own, not a
//! physics engine: the hull is a box that the water carries at several places.

use glam::{Mat3, Mat4, Quat, Vec2, Vec3};

use super::{Sea, Waves};

const GRAVITY: f32 = 9.81;
/// Seconds of one step. Always the same, so that the frame rate changes nothing.
const STEP: f64 = 1.0 / 120.0;
/// After a longer gap it does not go on from where it was...
const LONGEST: f64 = 6.0;
/// It is drawn back to where it belongs, as by a second rope that is hardly tight:
/// so strongly for each metre, and for each radian.
const HOME: f32 = 0.2;
const HOME_TURN: f32 = 0.3;
/// ...but begins this long before, at rest. By then it has forgotten how it
/// began, so that it is where it would have been anyway.
const BEFORE: f64 = 12.0;
/// Places along the hull and across it where the water carries it.
const ALONG: usize = 5;
const ACROSS: usize = 3;

/// The shape of something that floats, as a box. It faces +Z, as models do.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hull {
    /// Metres along X.
    pub width: f32,
    /// From its bottom to where water would run in. More than that carries
    /// nothing.
    pub height: f32,
    /// Metres along Z.
    pub length: f32,
    /// How deep it lies in calm water. Its weight follows from that.
    pub draft: f32,
    /// How quickly it stops rocking: 1 is a boat, 3 a raft.
    pub damping: f32,
}

impl Hull {
    /// From the middle of the box up to where the calm water is.
    fn water_line(&self) -> f32 {
        self.draft - 0.5 * self.height
    }

    /// That of a model whose origin is on its water line, with places on that line
    /// where the water carries it: empty nodes of the model, see
    /// [`load_gltf_marks`](crate::load_gltf_marks). The hull rocks as if these were
    /// its outermost supports.
    pub fn on_floats(floats: impl IntoIterator<Item = Vec3>, draft: f32, height: f32) -> Self {
        let furthest = floats
            .into_iter()
            .fold(Vec3::ZERO, |most, float| most.max(float.abs()));
        // The outermost places are not at the very ends, see `go_on`.
        let whole = |most: f32, count: usize| 2.0 * most / (1.0 - 1.0 / count as f32);
        Self {
            width: whole(furthest.x, ACROSS),
            length: whole(furthest.z, ALONG),
            height,
            draft,
            damping: 1.0,
        }
    }
}

impl Default for Hull {
    /// A rowing boat.
    fn default() -> Self {
        Self {
            width: 1.5,
            height: 0.7,
            length: 4.0,
            draft: 0.25,
            damping: 1.0,
        }
    }
}

/// A rope from a post to the hull.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mooring {
    /// Where it is tied, in the world.
    pub post: Vec3,
    /// Where it is fixed to the hull, in the model: (0, 0.4, 2) is the bow.
    pub on_hull: Vec3,
    /// Its length in metres.
    pub rope: f32,
}

/// Something that floats on [`Waves`]. Ask for its place in every frame:
///
/// ```no_run
/// # use engine::{Floating, Hull, Vec3, Context};
/// # fn frame(ctx: &mut Context, boat: &mut Floating) {
/// if let Some(waves) = ctx.water_waves() {
///     let transform = boat.follow(&waves, ctx.water_clock());
/// }
/// # }
/// ```
///
/// It follows from the waves and the time alone: players with the same clock see
/// it in nearly the same place, whenever they came and however fast their
/// computers are. (In a storm they only agree roughly.)
#[derive(Debug, Clone)]
pub struct Floating {
    hull: Hull,
    mooring: Option<Mooring>,
    home: Vec3,
    yaw: f32,
    /// Whole steps since time 0.
    step: Option<i64>,
    last: Body,
    body: Body,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Body {
    /// Of the middle of the box.
    place: Vec3,
    turn: Quat,
    speed: Vec3,
    spin: Vec3,
}

impl Floating {
    /// Something that stays around a place on the map when the sea is calm, turned as
    /// models are: `yaw` 0 faces +Z.
    pub fn new(hull: Hull, x: f32, z: f32, yaw: f32) -> Self {
        let number = |value: f32| if value.is_finite() { value } else { 0.0 };
        let height = number(hull.height).max(0.05);
        let hull = Hull {
            width: number(hull.width).max(0.1),
            height,
            length: number(hull.length).max(0.1),
            // Lighter things tremble, heavier ones sink.
            draft: number(hull.draft).clamp(0.03, height * 0.9),
            damping: number(hull.damping).clamp(0.05, 10.0),
        };
        let body = Body {
            place: Vec3::ZERO,
            turn: Quat::IDENTITY,
            speed: Vec3::ZERO,
            spin: Vec3::ZERO,
        };
        Self {
            hull,
            mooring: None,
            home: Vec3::new(number(x), 0.0, number(z)),
            yaw: number(yaw),
            step: None,
            last: body,
            body,
        }
    }

    /// The same, tied to something.
    pub fn moored(mut self, mooring: Mooring) -> Self {
        let finite = mooring.post.is_finite() && mooring.on_hull.is_finite();
        self.mooring = (finite && mooring.rope.is_finite()).then_some(mooring);
        self
    }

    pub fn hull(&self) -> Hull {
        self.hull
    }

    pub fn mooring(&self) -> Option<Mooring> {
        self.mooring
    }

    /// Where it is at this time: what to draw its model with, whose origin is in
    /// its middle, on the line where the water is when it is calm. `time`: that of the [`Water`](super::Water), in
    /// seconds.
    pub fn follow(&mut self, waves: &Waves, time: f64) -> Mat4 {
        let time = if time.is_finite() { time } else { 0.0 };
        // It is drawn between two steps.
        let wanted = (time / STEP).floor() as i64 + 1;
        let steps = |seconds: f64| (seconds / STEP) as i64;
        let from = match self.step {
            Some(step) if (0..=steps(LONGEST)).contains(&(wanted - step)) => step,
            _ => {
                let from = wanted - steps(BEFORE);
                self.rest(waves, from as f64 * STEP);
                from
            }
        };
        if from < wanted {
            let mut now = waves.at(from as f64 * STEP);
            for step in from..wanted {
                let then = waves.at((step + 1) as f64 * STEP);
                self.last = self.body;
                self.go_on(&now, &then);
                now = then;
            }
        }
        self.step = Some(wanted);
        let part = (time / STEP - (wanted - 1) as f64).clamp(0.0, 1.0) as f32;
        let place = self.last.place.lerp(self.body.place, part);
        let turn = self.last.turn.slerp(self.body.turn, part);
        Mat4::from_rotation_translation(turn, place)
            * Mat4::from_translation(Vec3::Y * self.hull.water_line())
    }

    /// Whether [`follow`](Self::follow) only has to go on from the last time. Otherwise it
    /// works out the last seconds first, which takes many milliseconds.
    pub fn goes_on(&self, time: f64) -> bool {
        let wanted = (time / STEP).floor() as i64 + 1;
        let longest = (LONGEST / STEP) as i64;
        let since = self.step.map(|step| wanted - step);
        since.is_some_and(|since| (0..=longest).contains(&since))
    }

    /// Lies still where it belongs.
    fn rest(&mut self, waves: &Waves, time: f64) {
        let surface = waves.height_at(self.home.x, self.home.z, time);
        let up = surface - self.hull.draft + 0.5 * self.hull.height;
        self.body = Body {
            place: self.home + Vec3::Y * up,
            turn: Quat::from_rotation_y(self.yaw),
            speed: Vec3::ZERO,
            spin: Vec3::ZERO,
        };
        self.last = self.body;
    }

    /// One step from one moment to the next.
    fn go_on(&mut self, now: &Sea, then: &Sea) {
        let hull = &self.hull;
        let body = &mut self.body;
        let dt = STEP as f32;
        let axes = Mat3::from_quat(body.turn);
        // All forces are for one kilogram.
        let mut force = Vec3::NEG_Y * GRAVITY;
        let mut torque = Vec3::ZERO;
        let count = (ALONG * ACROSS) as f32;
        // How quickly it would go up and down on its own.
        let bounce = (GRAVITY / hull.draft).sqrt();
        let part = |i: usize, of: usize| (i as f32 + 0.5) / of as f32 - 0.5;
        for i in 0..ALONG * ACROSS {
            let local = Vec3::new(
                part(i % ACROSS, ACROSS) * hull.width,
                -0.5 * hull.height,
                part(i / ACROSS, ALONG) * hull.length,
            );
            let arm = axes * local;
            let at = body.place + arm;
            let surface = now.height(at.x, at.z);
            let under = (surface - at.y).clamp(0.0, hull.height);
            if under <= 0.0 {
                continue;
            }
            // The water pushes at a right angle to its surface.
            let rises = (then.height(at.x, at.z) - surface) / dt;
            let normal = now.normal(at.x, at.z);
            let push = normal * (GRAVITY * under / hull.draft / count);
            // And it takes along what moves in it: strongly up and down, less to
            // the sides, hardly forwards.
            let speed = body.speed + body.spin.cross(arm);
            let slip = Vec3::Y * rises - speed;
            let share = (under / hull.draft).min(1.5) * hull.damping / count;
            let across = axes.x_axis * slip.dot(axes.x_axis);
            let drag = Vec3::Y * slip.y * (0.7 * bounce)
                + Vec3::new(across.x, 0.0, across.z) * 0.8
                + Vec3::new(slip.x, 0.0, slip.z) * 0.25;
            let here = push + drag * share;
            force += here;
            torque += arm.cross(here);
        }
        // Its weight is a little below its middle, which keeps it upright.
        let low = axes.y_axis * (-0.15 * hull.height);
        torque += low.cross(Vec3::NEG_Y * GRAVITY);

        let away = self.home - body.place;
        force += Vec3::new(away.x, 0.0, away.z).clamp_length_max(5.0) * HOME;
        let ahead = Quat::from_rotation_y(self.yaw) * Vec3::Z;
        let turned = axes.z_axis.cross(ahead).y;

        if let Some(mooring) = &self.mooring {
            let arm = axes * (mooring.on_hull + Vec3::Y * hull.water_line());
            let way = mooring.post - (body.place + arm);
            let length = way.length();
            let more = length - mooring.rope.max(0.0);
            if more > 0.0 && length > 1e-4 {
                let along = way / length;
                let leaves = -(body.speed + body.spin.cross(arm)).dot(along);
                // It only pulls, and softly enough not to jerk.
                let pull = (more * 25.0 + leaves * 7.0).clamp(0.0, 40.0);
                force += along * pull;
                torque += arm.cross(along * pull) * 0.5;
            }
        }

        // How hard it is to turn around each axis, for one kilogram, with the
        // water that turns with it.
        let size = Vec3::new(hull.width, hull.height, hull.length);
        let square = size * size / 12.0 * 1.3;
        let inertia = Vec3::new(
            square.y + square.z,
            square.x + square.z,
            square.x + square.y,
        );
        let turning = axes * ((axes.transpose() * torque) / inertia);
        body.speed += force * dt;
        body.spin += (turning + Vec3::Y * (turned * HOME_TURN)) * dt;
        body.spin *= 1.0 / (1.0 + 0.6 * hull.damping * dt);
        // Nothing that floats is this fast; only against nonsense.
        body.speed = body.speed.clamp_length_max(15.0);
        body.spin = body.spin.clamp_length_max(6.0);
        body.place += body.speed * dt;
        body.turn = (Quat::from_scaled_axis(body.spin * dt) * body.turn).normalize();
    }

    /// Where its middle is on the map, as of the last [`follow`](Self::follow).
    pub fn place(&self) -> Vec2 {
        Vec2::new(self.body.place.x, self.body.place.z)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Water;

    fn waves(sea_state: f32, waves: f32) -> Waves {
        let water = Water {
            level: 2.0,
            sea_state,
            waves,
            ..Water::default()
        };
        water.waves(Vec2::X)
    }

    fn boat() -> Floating {
        Floating::new(Hull::default(), 0.0, 0.0, 0.3)
    }

    fn up(transform: Mat4) -> Vec3 {
        transform.transform_vector3(Vec3::Y)
    }

    #[test]
    fn it_rests_on_flat_water() {
        let mut boat = boat();
        let flat = waves(0.0, 0.0);
        let mut at = Mat4::IDENTITY;
        for i in 0..600 {
            at = boat.follow(&flat, f64::from(i) / 60.0);
        }
        let line = at.transform_point3(Vec3::ZERO);
        let expected = Vec3::new(0.0, 2.0, 0.0);
        assert!((line - expected).length() < 0.01, "{line}");
        assert!(up(at).y > 0.9999);
        // Pushed under and turned over, it comes back.
        boat.body.place.y -= 0.5;
        boat.body.turn *= Quat::from_rotation_x(0.5) * Quat::from_rotation_z(0.6);
        for i in 600..1800 {
            at = boat.follow(&flat, f64::from(i) / 60.0);
        }
        assert!((at.transform_point3(Vec3::ZERO).y - 2.0).abs() < 0.02);
        assert!(up(at).y > 0.999, "{}", up(at));
    }

    #[test]
    fn it_goes_on_only_shortly_after_the_last_time() {
        let mut boat = boat();
        assert!(!boat.goes_on(100.0), "it was never anywhere");
        boat.follow(&waves(0.5, 1.0), 100.0);
        assert!(boat.goes_on(100.0) && boat.goes_on(100.5));
        assert!(!boat.goes_on(99.0) && !boat.goes_on(101.0 + LONGEST));
    }

    #[test]
    fn it_follows_the_swell() {
        let waves = waves(0.5, 1.0);
        let mut boat = boat();
        let mut furthest: f32 = 0.0;
        let (mut low, mut high) = (9.0f32, -9.0f32);
        for i in 0..3600 {
            let time = f64::from(i) / 60.0;
            let at = boat.follow(&waves, time).transform_point3(Vec3::ZERO);
            let wanted = waves.height_at(at.x, at.z, time);
            furthest = furthest.max((at.y - wanted).abs());
            (low, high) = (low.min(at.y), high.max(at.y));
        }
        assert!(high - low > 0.5, "it goes up and down: {}", high - low);
        assert!(furthest < 0.22, "with the water: {furthest}");
    }

    #[test]
    fn it_survives_any_frame_rate_and_always_ends_at_the_same_place() {
        let waves = waves(1.0, 1.0);
        let mooring = Mooring {
            post: Vec3::new(0.0, 3.0, 5.0),
            on_hull: Vec3::new(0.0, 0.35, 2.0),
            rope: 3.0,
        };
        let run = |rate: f64| {
            let mut boat = boat().moored(mooring);
            let mut at = Mat4::IDENTITY;
            for i in 0..=(20.0 * rate) as i64 {
                at = boat.follow(&waves, i as f64 / rate);
                let place = at.transform_point3(Vec3::ZERO);
                assert!(place.is_finite() && up(at).y > 0.2, "{rate}: {place}");
                assert!(place.length() < 14.0, "{rate}: {place}");
            }
            at
        };
        let [slow, usual, fast] = [5.0, 60.0, 500.0].map(run);
        assert!(slow.abs_diff_eq(usual, 1e-4), "{slow} {usual}");
        assert!(fast.abs_diff_eq(usual, 1e-4), "{fast} {usual}");
    }

    #[test]
    fn who_comes_later_sees_it_in_the_same_place() {
        let mooring = Mooring {
            post: Vec3::new(0.0, 3.0, 5.0),
            on_hull: Vec3::new(0.0, 0.35, 2.0),
            rope: 3.0,
        };
        let waves = waves(0.3, 1.0);
        let mut boat = boat().moored(mooring);
        for i in 0..=1800 {
            boat.follow(&waves, f64::from(i) / 60.0);
        }
        let early = boat.follow(&waves, 30.0);
        let mut late = Floating::new(Hull::default(), 0.0, 0.0, 0.3).moored(mooring);
        let late = late.follow(&waves, 30.0);
        let [a, b] = [late, early].map(|t| t.transform_point3(Vec3::ZERO));
        assert!(a.distance(b) < 0.3, "{a} {b}");
    }

    #[test]
    fn a_hull_from_the_marks_of_a_model() {
        let floats = [(0.36, 1.54), (-0.36, 1.54), (0.4, -1.55), (-0.4, -1.55)];
        let floats = floats.map(|(x, z)| Vec3::new(x, 0.0, z));
        let hull = Hull::on_floats(floats, 0.2, 0.6);
        assert!((hull.width - 1.2).abs() < 1e-4 && (hull.length - 3.875).abs() < 1e-3);
    }

    #[test]
    fn the_rope_holds_it() {
        let waves = waves(0.4, 1.0);
        let mooring = Mooring {
            post: Vec3::new(1.0, 2.6, 3.5),
            on_hull: Vec3::new(0.0, 0.35, 2.0),
            rope: 1.5,
        };
        let mut boat = Floating::new(Hull::default(), 0.0, 0.0, 0.0).moored(mooring);
        for i in 0..7200 {
            let at = boat.follow(&waves, f64::from(i) / 60.0);
            let length = at.transform_point3(mooring.on_hull).distance(mooring.post);
            assert!(length < 1.5 + 0.6, "after {i} frames: {length}");
        }
    }

    #[test]
    fn a_jump_of_the_clock_and_nonsense_do_no_harm() {
        let waves = waves(0.6, 1.0);
        let nonsense = Hull {
            width: f32::NAN,
            height: -1.0,
            length: 0.0,
            draft: f32::INFINITY,
            damping: f32::NAN,
        };
        let mut thing = Floating::new(nonsense, f32::NAN, 0.0, f32::NAN);
        for time in [0.0, 1.0, 1e9, 1e9 + 0.01, 5.0, f64::NAN, 4.9] {
            assert!(thing.follow(&waves, time).is_finite(), "{time}");
            assert!(boat().follow(&waves, time).is_finite());
        }
        // The same time twice is the same picture.
        let mut boat = boat();
        let first = boat.follow(&waves, 33.3);
        assert_eq!(first, boat.follow(&waves, 33.3));
    }
}
