//! Third-person camera that orbits the player. Out in the world the wheel only
//! changes the distance. Closer than that there are two portraits, the upper
//! body and the face: the camera glides from one to the next and turns around
//! what it shows.

use std::ops::RangeInclusive;

use collision::CollisionWorld;
use engine::{Camera, Ray, Vec2, Vec3};
use gamedata::Obstacle;
use scenery::raycast;

/// In the world; the portraits are closer.
const MIN_DISTANCE: f32 = 3.0;
const MAX_DISTANCE: f32 = 25.0;
/// What is left of the distance after one step of the wheel.
const ZOOM_STEP: f32 = 0.88;
/// Steps of the wheel from the nearest distance to the upper body, from there to
/// the face, and back by one portrait.
const TO_BODY: f32 = 1.0;
const TO_FACE: f32 = 2.0;
const BACK: f32 = 1.0;
/// While the camera is farther than this from its portrait, it does not listen
/// to the wheel: a quick turn of it stops at each.
const ARRIVED: f32 = 0.12;
/// How fast it glides there: it has done 95 % after about 0.3 s.
const GLIDE: f32 = 15.0;
/// How far the camera looks down: from a little upwards to almost straight
/// down; in the portraits less, or one would only see hair.
const PITCH: (f32, f32) = (-0.35, 1.45);
const PITCH_BODY: (f32, f32) = (-0.35, 0.95);
const PITCH_FACE: (f32, f32) = (-0.3, 0.5);
/// The wider the picture, the more it bends what is close, so portraits have
/// a field of view of their own, in degrees. For the body only if the chosen
/// one is wider.
const FOV_BODY: f32 = 60.0;
const FOV_FACE: f32 = 42.0;
/// Half the height of the picture where the character stands, as a part of how
/// tall it is: head to waist, and head and shoulders.
const HALF_BODY: f32 = 0.33;
const HALF_FACE: f32 = 0.165;
/// Space kept between the camera and what blocks its view.
const CLEARANCE: f32 = 0.35;
/// And between the camera and the ground: a little more than what the corners
/// of the picture need in front of the near plane.
const ABOVE_GROUND: f32 = 0.25;
/// Nearer than this it never gets, however narrow it is.
const NEAREST: f32 = 0.25;
/// The character begins to fade at the first distance from the camera to its
/// body, and is gone at the second. Portraits are taken from farther away.
const FADING: (f32, f32) = (0.6, 0.35);

/// What the camera shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    World,
    Body,
    Face,
}

/// What the player can choose about the view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraOptions {
    /// Out in the world the camera looks at the point this many metres above
    /// the character's feet and turns around it: it is the middle of the
    /// picture from every side.
    pub height: f32,
    /// Vertical field of view in degrees.
    pub fov: f32,
    /// How close the wheel goes.
    pub close_up: Stage,
    /// Explosions and heavy blows shake the camera.
    pub shake: bool,
}

impl CameraOptions {
    pub const HEIGHT: RangeInclusive<f32> = 0.0..=4.0;
    pub const FOV: RangeInclusive<f32> = 40.0..=100.0;
}

impl Default for CameraOptions {
    fn default() -> Self {
        Self {
            height: 1.5,
            fov: 60.0,
            close_up: Stage::Face,
            shake: true,
        }
    }
}

/// Measures of the character that the camera looks at, in metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Build {
    pub stature: f32,
    /// Heights of what the portraits are turned around: the base of the neck,
    /// and between eyes and chin.
    pub neck: f32,
    pub face: f32,
}

impl Build {
    /// `chest`, `head`: how high these joints are. The one of the head is at
    /// the jaw.
    pub fn new(stature: f32, chest: f32, head: f32) -> Self {
        Self {
            stature,
            neck: chest + (head - chest) * 0.65,
            face: head + (stature - head) * 0.4,
        }
    }
}

/// What the camera has to respect.
pub struct Around<'a> {
    pub obstacles: &'a [Obstacle],
    /// The height of the ground at x and z.
    pub ground: &'a dyn Fn(f32, f32) -> f32,
    pub build: Build,
}

/// The obstacles of a map as high as their tops are above height 0, wherever the
/// ground is that they stand on: what rays are compared with.
pub fn raised(obstacles: &[Obstacle], collision: &CollisionWorld) -> Vec<Obstacle> {
    let ground = |[x, z]: [f32; 2]| collision.height_at(x, z);
    let raise = |obstacle: &Obstacle| {
        let mut obstacle = obstacle.clone();
        match &mut obstacle {
            Obstacle::Box { center, height, .. } | Obstacle::Cylinder { center, height, .. } => {
                *height += ground(*center);
            }
        }
        obstacle
    };
    obstacles.iter().map(raise).collect()
}

pub struct OrbitCamera {
    /// Horizontal direction the camera looks in, in the protocol's yaw
    /// convention: 0 looks along +Z.
    pub yaw: f32,
    /// How far the camera looks down, radians. Portraits may show less of it.
    pub pitch: f32,
    /// In the world.
    pub distance: f32,
    pub stage: Stage,
    /// Steps of the wheel towards the next stage (positive) or the last one.
    turned: f32,
    /// Where it is between the stages: 0, 1 and 2 are those, and how fast it
    /// moves there.
    focus: f32,
    speed: f32,
    /// Follows `distance`.
    zoom: f32,
    /// Point looked at, from the character, and angle by which the view is
    /// turned to the right of `yaw`; both to make room for windows.
    off: Vec3,
    aside: f32,
    /// Where a script wants it to be, for pictures of the scenery: it looks from there
    /// and does not follow anybody.
    pub fixed: Option<Camera>,
    /// Windows are open that need it.
    room: bool,
    /// How much closer it is because something is in the way.
    pulled: f32,
}

/// All that differs from stage to stage.
#[derive(Clone, Copy)]
struct Shot {
    height: f32,
    distance: f32,
    pitch: f32,
    fov: f32,
}

impl Shot {
    fn blend(self, to: Self, part: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * part;
        Self {
            height: mix(self.height, to.height),
            // By its ratio, as the wheel zooms.
            distance: mix(self.distance.ln(), to.distance.ln()).exp(),
            pitch: mix(self.pitch, to.pitch),
            fov: mix(self.fov, to.fov),
        }
    }
}

impl OrbitCamera {
    pub fn new(yaw: f32) -> Self {
        Self {
            yaw,
            // High enough to see a monster close in front of the character.
            pitch: 0.78,
            distance: 10.0,
            stage: Stage::World,
            turned: 0.0,
            focus: 0.0,
            speed: 0.0,
            zoom: 10.0,
            off: Vec3::ZERO,
            aside: 0.0,
            fixed: None,
            room: false,
            pulled: 0.0,
        }
    }

    /// With a distance it is out in the world.
    pub fn set(&mut self, yaw: f32, pitch: Option<f32>, distance: Option<f32>) {
        self.yaw = yaw;
        if let Some(distance) = distance {
            self.distance = distance.clamp(MIN_DISTANCE, MAX_DISTANCE);
            self.go_to(Stage::World);
        }
        self.pitch = pitch.unwrap_or(self.pitch).clamp(PITCH.0, PITCH.1);
    }

    pub fn go_to(&mut self, stage: Stage) {
        self.stage = stage;
        self.turned = 0.0;
    }

    /// `orbit`: mouse movement right and down as angles. Right turns the view
    /// to the right, down tilts it down. `scroll`: positive zooms in.
    pub fn control(&mut self, orbit: Vec2, scroll: f32, options: &CameraOptions) {
        self.yaw = (self.yaw - orbit.x).rem_euclid(std::f32::consts::TAU);
        if orbit.y != 0.0 {
            // From what is seen, not from an angle that this stage does not have.
            let (low, high) = pitches(self.stage);
            self.pitch = (self.pitch.clamp(low, high) + orbit.y).clamp(low, high);
        }
        self.stage = self.stage.min(options.close_up);
        if scroll != 0.0 {
            self.scroll(scroll, options.close_up);
        }
    }

    fn scroll(&mut self, scroll: f32, closest: Stage) {
        // Windows keep it out in the world.
        let moving = !self.room && (self.focus - self.stage as u8 as f32).abs() > ARRIVED;
        if moving {
            return;
        }
        if self.turned * scroll < 0.0 {
            self.turned = 0.0;
        }
        let mut left = scroll;
        if self.stage == Stage::World {
            let wanted = self.distance * ZOOM_STEP.powf(scroll);
            self.distance = wanted.clamp(MIN_DISTANCE, MAX_DISTANCE);
            if wanted > MIN_DISTANCE || self.room {
                return;
            }
            left = (wanted / MIN_DISTANCE).ln() / ZOOM_STEP.ln();
        }
        self.turned += left;
        let next = match self.stage {
            Stage::World if self.turned >= TO_BODY - 1e-3 => Stage::Body,
            Stage::Body if self.turned >= TO_FACE => Stage::Face,
            Stage::Body if self.turned <= -BACK => Stage::World,
            Stage::Face if self.turned <= -BACK => Stage::Body,
            stage => stage,
        };
        if next != self.stage && next <= closest {
            self.go_to(next);
        }
    }

    /// World direction (x, z) of a movement given as (right, forward).
    pub fn to_world(&self, movement: Vec2) -> [f32; 2] {
        let (sin, cos) = self.yaw.sin_cos();
        // Facing +Z with Y up, right is -X.
        [
            sin * movement.y - cos * movement.x,
            cos * movement.y + sin * movement.x,
        ]
    }

    /// Moves the picture to the left by the angle `aside`, and its centre from
    /// the character by `off`. Movement keys and turning are not affected.
    pub fn make_room(&mut self, off: Vec3, aside: f32, dt: f32) {
        let part = 1.0 - (-8.0 * dt).exp();
        self.off += (off - self.off) * part;
        self.aside += (aside - self.aside) * part;
        self.room = aside != 0.0;
    }

    /// The camera for a character standing at `feet`. Turning counts at once,
    /// everything else follows smoothly.
    pub fn place(
        &mut self,
        feet: Vec3,
        options: &CameraOptions,
        around: &Around,
        dt: f32,
    ) -> Camera {
        if let Some(fixed) = &self.fixed {
            return *fixed;
        }
        self.zoom = approach(self.zoom, self.distance, dt);
        // Two people do not fit into a portrait.
        let stage = if self.room { Stage::World } else { self.stage };
        self.glide(stage as u8 as f32, dt);
        let shot = self.shot(options, &around.build);

        let target = feet + self.off + Vec3::Y * shot.height;
        let (sin, cos) = self.yaw.sin_cos();
        let level = shot.pitch.cos();
        let back = Vec3::new(-sin * level, shot.pitch.sin(), -cos * level);
        let free = free_distance(target, back, shot.distance, around);
        // Closer at once, so nothing is ever seen from inside; back smoothly.
        let pulled = shot.distance - free;
        self.pulled = if pulled >= self.pulled {
            pulled
        } else {
            approach(self.pulled, pulled, dt)
        };
        let distance = (shot.distance - self.pulled).clamp(NEAREST, shot.distance);
        let mut position = target + back * distance;
        // For somebody who looks at the feet from below.
        let ground = (around.ground)(position.x, position.z);
        position.y = position.y.max(ground + ABOVE_GROUND);

        let (sin, cos) = (self.yaw - self.aside).sin_cos();
        let ahead = Vec3::new(sin * level, -shot.pitch.sin(), cos * level);
        Camera {
            fov_y: shot.fov.to_radians(),
            ..Camera::look_at(position, position + ahead * distance)
        }
    }

    /// A spring without a swing: it starts and ends softly, also if the wheel
    /// turns back on the way.
    fn glide(&mut self, to: f32, dt: f32) {
        let away = self.focus - to;
        let push = self.speed + GLIDE * away;
        let fading = (-GLIDE * dt).exp();
        self.focus = to + (away + push * dt) * fading;
        self.speed = (self.speed - GLIDE * push * dt) * fading;
    }

    fn shot(&self, options: &CameraOptions, build: &Build) -> Shot {
        let pitch = |stage| {
            let (low, high) = pitches(stage);
            self.pitch.clamp(low, high)
        };
        let portrait = |height, half: f32, fov: f32, stage| Shot {
            height,
            distance: half * build.stature / (fov.to_radians() * 0.5).tan(),
            pitch: pitch(stage),
            fov,
        };
        let world = Shot {
            height: options.height,
            distance: self.zoom,
            pitch: pitch(Stage::World),
            fov: options.fov,
        };
        let fov = options.fov.min(FOV_BODY);
        let body = portrait(build.neck, HALF_BODY, fov, Stage::Body);
        let face = portrait(build.face, HALF_FACE, FOV_FACE, Stage::Face);
        if self.focus < 1.0 {
            world.blend(body, self.focus.max(0.0))
        } else {
            body.blend(face, (self.focus - 1.0).min(1.0))
        }
    }
}

fn pitches(stage: Stage) -> (f32, f32) {
    match stage {
        Stage::World => PITCH,
        Stage::Body => PITCH_BODY,
        Stage::Face => PITCH_FACE,
    }
}

/// How far from `target` towards `back` the camera can be, up to `wanted`.
fn free_distance(target: Vec3, back: Vec3, wanted: f32, around: &Around) -> f32 {
    let ray = Ray {
        origin: target,
        direction: back,
    };
    let wall = raycast::first_obstacle(&ray, around.obstacles);
    let wanted = wanted.min(wall.map_or(f32::INFINITY, |d| d - CLEARANCE));
    // Who looks at a point close to the ground may be as close to it.
    let ground = |at: Vec3| (around.ground)(at.x, at.z);
    let above = (target.y - ground(target)).clamp(0.0, ABOVE_GROUND);
    let is_free = |distance: f32| {
        let at = target + back * distance;
        at.y >= ground(at) + above - 1e-4
    };
    // Also a hill in between is in the way.
    const SAMPLES: u8 = 24;
    let sample = |i: u8| wanted * f32::from(i) / f32::from(SAMPLES);
    let Some(blocked) = (1..=SAMPLES).find(|i| !is_free(sample(*i))) else {
        return wanted.max(NEAREST);
    };
    let (mut free, mut blocked) = (sample(blocked - 1), sample(blocked));
    for _ in 0..10 {
        let middle = (free + blocked) * 0.5;
        if is_free(middle) {
            free = middle;
        } else {
            blocked = middle;
        }
    }
    free.max(NEAREST)
}

/// How much of a character is to be seen from a camera at `eye`: 1, or less if
/// that is so close that one would look into it.
pub fn visible_part(eye: Vec3, feet: Vec3, stature: f32) -> f32 {
    // The line from the knees to the middle of the head.
    let up = (eye.y - feet.y).clamp(stature * 0.25, stature * 0.9);
    let distance = eye.distance(feet + Vec3::Y * up);
    let (from, to) = FADING;
    ((distance - to) / (from - to)).clamp(0.0, 1.0)
}

fn approach(from: f32, to: f32, dt: f32) -> f32 {
    from + (to - from) * (1.0 - (-14.0 * dt).exp())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::FRAC_PI_2;

    const BUILD: Build = Build {
        stature: 1.83,
        neck: 1.45,
        face: 1.66,
    };

    fn flat(_: f32, _: f32) -> f32 {
        0.0
    }

    fn around(obstacles: &[Obstacle]) -> Around<'_> {
        Around {
            obstacles,
            ground: &flat,
            build: BUILD,
        }
    }

    /// Where a point is in the picture: -1 at the left and top, 1 at the right
    /// and bottom.
    fn seen(camera: &Camera, point: Vec3) -> Vec2 {
        let size = Vec2::new(2560.0, 1440.0);
        let at = camera.world_to_screen(point, size).visible().unwrap();
        at / size * 2.0 - 1.0
    }

    /// At a portrait, and arrived there.
    fn at_stage(stage: Stage, yaw: f32, pitch: f32) -> OrbitCamera {
        let mut orbit = OrbitCamera::new(yaw);
        orbit.set(yaw, Some(pitch), None);
        orbit.go_to(stage);
        orbit.place(Vec3::ZERO, &CameraOptions::default(), &around(&[]), 5.0);
        orbit
    }

    fn close(a: [f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-5 && (a[1] - b[1]).abs() < 1e-5
    }

    #[test]
    fn movement_follows_the_view() {
        let forward = Vec2::new(0.0, 1.0);
        let right = Vec2::new(1.0, 0.0);
        let mut camera = OrbitCamera::new(0.0);
        assert!(close(camera.to_world(forward), [0.0, 1.0]));
        assert!(close(camera.to_world(right), [-1.0, 0.0]));
        camera.yaw = FRAC_PI_2;
        assert!(close(camera.to_world(forward), [1.0, 0.0]));
        assert!(close(camera.to_world(right), [0.0, 1.0]));
    }

    #[test]
    fn right_on_the_keyboard_is_right_on_the_screen() {
        for yaw in [0.0, 1.0, 2.5, 4.0] {
            let mut orbit = OrbitCamera::new(yaw);
            let camera = orbit.place(Vec3::ZERO, &CameraOptions::default(), &around(&[]), 1.0);
            let [x, z] = orbit.to_world(Vec2::new(1.0, 0.0));
            let size = Vec2::new(800.0, 600.0);
            let here = camera.world_to_screen(Vec3::ZERO, size).visible().unwrap();
            let there = camera.world_to_screen(Vec3::new(x, 0.0, z), size);
            assert!(there.visible().unwrap().x > here.x + 10.0);
        }
    }

    #[test]
    fn the_chosen_height_stays_in_the_middle() {
        let size = Vec2::new(1280.0, 720.0);
        let feet = Vec3::new(12.0, 0.0, -7.0);
        for yaw in [0.0, 2.0, 5.0] {
            for pitch in [0.05, 0.4, 0.78, 1.2, PITCH.1] {
                for distance in [MIN_DISTANCE, 10.0, MAX_DISTANCE] {
                    for (height, fov) in [(0.3, 40.0), (1.5, 60.0), (4.0, 100.0)] {
                        let mut orbit = OrbitCamera::new(0.0);
                        orbit.set(yaw, Some(pitch), Some(distance));
                        let options = CameraOptions {
                            height,
                            fov,
                            ..CameraOptions::default()
                        };
                        let camera = orbit.place(feet, &options, &around(&[]), 1.0);
                        let target = feet + Vec3::Y * height;
                        let at = camera.world_to_screen(target, size).visible().unwrap();
                        let off = (at - size * 0.5).length();
                        assert!(off < 0.5, "{yaw} {pitch} {distance} {height}: {at}");
                    }
                }
            }
        }
    }

    #[test]
    fn room_for_windows_is_made_at_the_right() {
        let size = Vec2::new(1280.0, 720.0);
        for yaw in [0.0, 2.0, 5.0] {
            let mut orbit = OrbitCamera::new(yaw);
            orbit.make_room(Vec3::ZERO, 0.35, 10.0);
            let camera = orbit.place(Vec3::ZERO, &CameraOptions::default(), &around(&[]), 1.0);
            let at = camera.world_to_screen(Vec3::Y, size).visible().unwrap();
            assert!((150.0..500.0).contains(&at.x), "{at}");
        }
    }

    #[test]
    fn camera_is_behind_the_view_direction_and_above_ground() {
        let mut orbit = OrbitCamera::new(0.0);
        orbit.control(Vec2::new(0.0, -9.0), 0.0, &CameraOptions::default());
        assert_eq!(orbit.pitch, PITCH.0);
        let camera = orbit.place(Vec3::ZERO, &CameraOptions::default(), &around(&[]), 1.0);
        assert!(camera.position.z < 0.0 && camera.position.y > 0.0);
    }

    #[test]
    fn a_monster_close_in_front_is_seen_over_the_head() {
        let camera =
            OrbitCamera::new(0.0).place(Vec3::ZERO, &CameraOptions::default(), &around(&[]), 1.0);
        let head = Vec3::Y * 1.9;
        let to = head - camera.position;
        // Where the line of sight over the head is 2 m farther on.
        let height = head.y + to.y / to.z * 2.0;
        assert!(height < 0.2, "{height}");
    }

    #[test]
    fn an_obstacle_behind_pulls_the_camera_in() {
        let wall = Obstacle::Box {
            center: [0.0, -4.0],
            half_extents: [5.0, 1.0],
            height: 10.0,
            rotation: 0.0,
        };
        let mut orbit = OrbitCamera::new(0.0);
        let camera = orbit.place(
            Vec3::ZERO,
            &CameraOptions::default(),
            &around(&[wall]),
            0.016,
        );
        assert!(camera.position.z > -3.0, "{}", camera.position);
        for _ in 0..200 {
            orbit.place(Vec3::ZERO, &CameraOptions::default(), &around(&[]), 0.016);
        }
        assert!(orbit.pulled < 0.01);
    }

    #[test]
    fn a_wider_field_of_view_shows_more() {
        let size = Vec2::new(1280.0, 720.0);
        let from_middle = |fov| {
            let options = CameraOptions {
                height: 0.0,
                fov,
                ..CameraOptions::default()
            };
            let camera = OrbitCamera::new(0.0).place(Vec3::ZERO, &options, &around(&[]), 1.0);
            let at = camera.world_to_screen(Vec3::X, size).visible().unwrap();
            (at.x - 640.0).abs()
        };
        assert!(from_middle(40.0) > from_middle(60.0));
        assert!(from_middle(60.0) > from_middle(100.0));
    }

    fn turn(orbit: &mut OrbitCamera, steps: f32, options: &CameraOptions) -> Stage {
        orbit.control(Vec2::ZERO, steps, options);
        orbit.place(Vec3::ZERO, options, &around(&[]), 5.0);
        orbit.stage
    }

    #[test]
    fn the_wheel_goes_from_the_world_to_the_face_and_back() {
        use Stage::{Body, Face, World};
        let options = CameraOptions::default();
        let mut orbit = OrbitCamera::new(0.0);
        assert_eq!(turn(&mut orbit, 1.0, &options), World);
        assert!((orbit.distance - 8.8).abs() < 1e-3);
        // Down to the nearest distance, not through it.
        while orbit.distance > MIN_DISTANCE {
            assert_eq!(turn(&mut orbit, 1.0, &options), World);
        }
        assert!([0.0, 1.0]
            .iter()
            .any(|_| turn(&mut orbit, 1.0, &options) == Body));
        assert_eq!(turn(&mut orbit, 1.0, &options), Body);
        assert_eq!(turn(&mut orbit, 1.0, &options), Face);
        assert_eq!(turn(&mut orbit, 9.0, &options), Face);
        assert_eq!(turn(&mut orbit, -1.0, &options), Body);
        assert_eq!(turn(&mut orbit, 1.0, &options), Body);
        assert_eq!(turn(&mut orbit, -1.0, &options), World, "turned back");
        assert_eq!(orbit.distance, MIN_DISTANCE);
        turn(&mut orbit, -100.0, &options);
        assert_eq!(orbit.distance, MAX_DISTANCE);
        // One spin of the wheel passes no stage.
        assert_eq!(turn(&mut orbit, 100.0, &options), Body);
    }

    #[test]
    fn a_spin_of_the_wheel_waits_for_the_glide() {
        let options = CameraOptions::default();
        let mut orbit = OrbitCamera::new(0.0);
        orbit.set(0.0, None, Some(MIN_DISTANCE));
        orbit.place(Vec3::ZERO, &options, &around(&[]), 5.0);
        let mut arrived = Vec::new();
        for frame in 0..100 {
            let before = orbit.stage;
            orbit.control(Vec2::ZERO, 0.5, &options);
            orbit.place(Vec3::ZERO, &options, &around(&[]), 0.01);
            if orbit.stage != before {
                arrived.push(frame);
            }
        }
        assert_eq!(arrived.len(), 2);
        assert!((20..60).contains(&(arrived[1] - arrived[0])), "{arrived:?}");
    }

    #[test]
    fn close_ups_can_be_switched_off() {
        for (close_up, stage) in [(Stage::World, Stage::World), (Stage::Body, Stage::Body)] {
            let options = CameraOptions {
                close_up,
                ..CameraOptions::default()
            };
            let mut orbit = OrbitCamera::new(0.0);
            for _ in 0..30 {
                turn(&mut orbit, 1.0, &options);
            }
            assert_eq!(orbit.stage, stage);
            // Also if one is there already.
            let mut orbit = at_stage(Stage::Face, 0.0, 0.0);
            assert_eq!(turn(&mut orbit, 0.0, &options), stage);
        }
    }

    #[test]
    fn the_glide_is_smooth_and_short_and_turning_is_not_delayed() {
        let options = CameraOptions::default();
        let mut orbit = OrbitCamera::new(0.0);
        orbit.set(0.0, Some(0.4), Some(MIN_DISTANCE));
        let mut last = orbit.place(Vec3::ZERO, &options, &around(&[]), 5.0);
        orbit.go_to(Stage::Body);
        let mut before = 0.0;
        for frame in 0..60 {
            let camera = orbit.place(Vec3::ZERO, &options, &around(&[]), 0.01);
            let moved = camera.position.distance(last.position);
            // Neither a jump nor a jerk.
            assert!(moved < 0.15 && (moved - before).abs() < 0.06, "{moved}");
            (last, before) = (camera, moved);
            if frame == 35 {
                assert!(orbit.focus > 0.95);
            }
        }
        orbit.control(Vec2::new(-1.0, 0.0), 0.0, &options);
        let camera = orbit.place(Vec3::ZERO, &options, &around(&[]), 0.001);
        let ahead = (camera.target - camera.position).with_y(0.0).normalize();
        assert!(ahead.distance(Vec3::new(1f32.sin(), 0.0, 1f32.cos())) < 1e-3);
    }

    /// The points that count, measured in the model itself: the top, the jaw
    /// and the hips.
    fn model() -> (Build, f32, f32) {
        let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        let path = assets.join(crate::body::MODEL);
        let model = engine::load_animated_gltf(path).unwrap();
        let top = model.mesh.bounds().unwrap().1.y;
        let animator = engine::Animator::new(&model.rig);
        let joint = |name: &str| animator.joint(name).unwrap().w_axis.y;
        let build = Build::new(top, joint("chest"), joint("head"));
        (build, joint("head"), joint("hips"))
    }

    #[test]
    fn portraits_show_head_to_waist_and_head_and_shoulders() {
        let (build, jaw, hips) = model();
        assert!((1.3..1.5).contains(&build.neck) && (1.6..1.72).contains(&build.face));
        let around = Around {
            build,
            ..around(&[])
        };
        for (fov, yaw) in [(60.0, 0.0), (60.0, 1.6), (100.0, 3.1), (40.0, 4.7)] {
            let options = CameraOptions {
                fov,
                ..CameraOptions::default()
            };
            let mut orbit = at_stage(Stage::Body, yaw, 0.0);
            let camera = orbit.place(Vec3::ZERO, &options, &around, 5.0);
            let y = |camera: &Camera, height: f32| seen(camera, Vec3::Y * height).y;
            assert!((-0.85..-0.5).contains(&y(&camera, build.stature)));
            assert!(y(&camera, build.face) < -1.0 / 3.0, "in the upper third");
            assert!((0.4..1.0).contains(&y(&camera, hips + 0.1)));

            orbit.go_to(Stage::Face);
            let camera = orbit.place(Vec3::ZERO, &options, &around, 5.0);
            assert!((-0.9..-0.4).contains(&y(&camera, build.stature)));
            assert!((0.2..0.6).contains(&y(&camera, jaw)));
            // Nothing of it is faded, and nothing is cut off: the hair and the
            // shoulders reach less than 0.35 m from the middle.
            for pitch in [-1.0, 0.0, 2.0] {
                orbit.set(yaw, Some(pitch), None);
                let camera = orbit.place(Vec3::ZERO, &options, &around, 5.0);
                assert_eq!(
                    visible_part(camera.position, Vec3::ZERO, build.stature),
                    1.0
                );
                let away = camera.position.with_y(0.0).length();
                assert!(away - 0.35 > camera.near * 1.5, "{away}");
            }
        }
    }

    #[test]
    fn looking_down_from_far_comes_back_after_a_portrait() {
        let options = CameraOptions::default();
        let mut orbit = OrbitCamera::new(0.0);
        orbit.set(0.0, Some(1.3), Some(MIN_DISTANCE));
        orbit.go_to(Stage::Face);
        let camera = orbit.place(Vec3::ZERO, &options, &around(&[]), 5.0);
        let down = (camera.position - camera.target).normalize().y.asin();
        assert!((down - PITCH_FACE.1).abs() < 1e-3);
        orbit.go_to(Stage::World);
        let camera = orbit.place(Vec3::ZERO, &options, &around(&[]), 5.0);
        let down = (camera.position - camera.target).normalize().y.asin();
        assert!((down - 1.3).abs() < 1e-3);
        // The mouse moves on from what is seen.
        orbit.go_to(Stage::Face);
        orbit.control(Vec2::new(0.0, -0.1), 0.0, &options);
        assert!((orbit.pitch - (PITCH_FACE.1 - 0.1)).abs() < 1e-5);
    }

    #[test]
    fn windows_move_it_back_out() {
        let options = CameraOptions::default();
        let mut orbit = at_stage(Stage::Body, 0.0, 0.2);
        orbit.make_room(Vec3::ZERO, 0.35, 10.0);
        let camera = orbit.place(Vec3::ZERO, &options, &around(&[]), 5.0);
        assert!(camera.position.length() > MIN_DISTANCE);
        orbit.make_room(Vec3::ZERO, 0.0, 10.0);
        let camera = orbit.place(Vec3::ZERO, &options, &around(&[]), 5.0);
        assert!(camera.position.with_y(0.0).length() < 1.2);
    }

    #[test]
    fn looking_up_it_comes_closer_instead_of_going_underground() {
        let slope = |_: f32, z: f32| if z < -4.0 { (-4.0 - z) * 0.8 } else { 0.0 };
        for ground in [&flat as &dyn Fn(f32, f32) -> f32, &slope] {
            for distance in [MIN_DISTANCE, 10.0, MAX_DISTANCE] {
                for pitch in [-1.0, -0.2, 0.0, 0.1, 0.5] {
                    for height in [0.0, 1.5] {
                        let mut orbit = OrbitCamera::new(0.0);
                        orbit.set(0.0, Some(pitch), Some(distance));
                        let around = Around {
                            ground,
                            ..around(&[])
                        };
                        let options = CameraOptions {
                            height,
                            ..CameraOptions::default()
                        };
                        let camera = orbit.place(Vec3::ZERO, &options, &around, 0.016);
                        let at = camera.position;
                        let above = at.y - ground(at.x, at.z);
                        assert!(above > ABOVE_GROUND - 0.01, "{distance} {pitch}: {above}");
                        if height > 1.0 {
                            let body = seen(&camera, Vec3::Y * height);
                            assert!(body.length() < 1e-2, "{body}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn who_is_too_close_to_be_seen_fades() {
        let part = |x: f32, y: f32| visible_part(Vec3::new(x, y, 0.0), Vec3::ZERO, 1.8);
        assert_eq!(part(1.0, 1.4), 1.0);
        assert_eq!(part(0.2, 1.4), 0.0);
        assert_eq!(part(0.0, 1.5), 0.0);
        assert_eq!(part(0.0, 2.4), 1.0);
        let mut last = 1.0;
        for i in 0..40 {
            let now = part(0.7 - i as f32 * 0.01, 1.4);
            assert!(now <= last && last - now < 0.05);
            last = now;
        }
    }
}
