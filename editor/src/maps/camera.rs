//! The eye that looks at a map: it turns around a place, flies, and looks from above.

use engine::{Camera, Ray, Vec2, Vec3};

use crate::effects::{distance_to_fit, Room};

/// Metres between the eye and what it looks at.
const DISTANCES: (f32, f32) = (1.0, 3000.0);
/// How far a ray is followed over the ground.
pub const FAR: f32 = 6000.0;
/// Metres in a second for each metre of distance, and at least.
const FLYING: f32 = 0.55;
const SLOWEST: f32 = 7.0;
const HURRY: f32 = 3.5;
/// Never lower above the ground than this.
const FEET: f32 = 0.35;
/// Looking straight down is no direction for a camera that has an up.
const STEEPEST: f32 = 89.4;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    pub look_at: Vec3,
    pub distance: f32,
    /// Degrees around: at 0 the eye is on the side of +z, as on a map with north above.
    pub angle: f32,
    /// Degrees above the horizon.
    pub pitch: f32,
    /// From above. The angle and the pitch to go back to.
    pub top: Option<(f32, f32)>,
}

impl View {
    /// All of a map between these corners.
    pub fn of_map(min: [f32; 2], max: [f32; 2], height: f32, room: &Room) -> Self {
        let middle = Vec3::new((min[0] + max[0]) / 2.0, height, (min[1] + max[1]) / 2.0);
        let radius = Vec2::new(max[0] - min[0], max[1] - min[1]).length() * 0.42;
        Self {
            look_at: middle,
            distance: distance_to_fit(radius, Camera::default().fov_y, room),
            angle: 0.0,
            pitch: 48.0,
            top: None,
        }
    }

    /// Ahead, right and up.
    fn axes(&self) -> (Vec3, Vec3, Vec3) {
        let (sin, cos) = self.angle.to_radians().sin_cos();
        let (high, level) = self.pitch.to_radians().sin_cos();
        let ahead = -Vec3::new(sin * level, high, cos * level);
        let right = Vec3::new(cos, 0.0, -sin);
        (ahead, right, right.cross(ahead))
    }

    pub fn eye(&self) -> Vec3 {
        self.look_at - self.axes().0 * self.distance
    }

    /// The mouse was dragged by so many points: turns around what is looked at.
    pub fn orbit(&mut self, by: Vec2) {
        self.leave_top();
        self.angle = (self.angle - by.x * 0.3).rem_euclid(360.0);
        self.pitch = (self.pitch + by.y * 0.25).clamp(-20.0, STEEPEST);
    }

    /// Turns the head: the eye stays where it is.
    pub fn look(&mut self, by: Vec2) {
        self.leave_top();
        let eye = self.eye();
        self.angle = (self.angle - by.x * 0.18).rem_euclid(360.0);
        self.pitch = (self.pitch + by.y * 0.18).clamp(-60.0, STEEPEST);
        self.look_at = eye + self.axes().0 * self.distance;
    }

    /// Moves the map with the mouse. `height`: of the window, in points.
    pub fn pan(&mut self, by: Vec2, height: f32) {
        let fov = Camera::default().fov_y;
        let metres = 2.0 * self.distance * (fov * 0.5).tan() / height.max(1.0);
        let (ahead, right, up) = self.axes();
        // Over the ground, not through the air.
        let level = if self.pitch > 25.0 {
            let on = Vec3::new(ahead.x, 0.0, ahead.z).normalize_or(Vec3::NEG_Z);
            on / self.pitch.to_radians().sin().max(0.4)
        } else {
            up
        };
        self.look_at += (level * by.y - right * by.x) * metres;
    }

    /// Nearer for a positive number of points of the wheel, towards a place.
    pub fn zoom(&mut self, by: f32, towards: Option<Vec3>) {
        let before = self.distance;
        self.distance = (before * (-by * 0.0022).exp()).clamp(DISTANCES.0, DISTANCES.1);
        let part = 1.0 - self.distance / before;
        if let Some(place) = towards {
            let aside = place - self.look_at;
            self.look_at += Vec3::new(aside.x, 0.0, aside.z) * part;
        }
    }

    /// `way`: right, up and ahead, each -1 to 1.
    pub fn fly(&mut self, way: Vec3, seconds: f32, hurry: bool) {
        if way == Vec3::ZERO {
            return;
        }
        let (ahead, right, up) = self.axes();
        let speed = (self.distance * FLYING).max(SLOWEST) * if hurry { HURRY } else { 1.0 };
        // From above one flies over the map, not into it.
        let ahead = if self.top.is_some() { up } else { ahead };
        let by = right * way.x + Vec3::Y * way.y + ahead * way.z;
        self.look_at += by.normalize_or_zero() * speed * seconds;
    }

    pub fn frame(&mut self, middle: Vec3, radius: f32, room: &Room) {
        self.look_at = middle;
        let fits = distance_to_fit(radius.max(1.0), Camera::default().fov_y, room);
        self.distance = fits.clamp(4.0, DISTANCES.1);
    }

    pub fn toggle_top(&mut self) {
        match self.top.take() {
            Some((angle, pitch)) => (self.angle, self.pitch) = (angle, pitch),
            None => {
                self.top = Some((self.angle, self.pitch));
                (self.angle, self.pitch) = (0.0, STEEPEST);
            }
        }
    }

    /// It is turned from above to any other direction.
    fn leave_top(&mut self) {
        self.top = None;
    }

    /// Keeps the eye above the ground.
    pub fn stay_above(&mut self, ground: impl Fn(f32, f32) -> f32) {
        let most = Vec3::new(4000.0, 600.0, 4000.0);
        self.look_at = self.look_at.clamp(-most, most);
        let eye = self.eye();
        let lowest = ground(eye.x, eye.z) + FEET;
        if eye.y < lowest {
            self.look_at.y += lowest - eye.y;
        }
    }

    /// How many times farther than on foot one has to see from here. `height`: of the eye
    /// above the ground.
    pub fn reach(height: f32) -> f32 {
        (height / 16.0).clamp(1.0, 24.0)
    }

    /// Whether the eye is so high that of a large map nothing is built any more: what is
    /// built reaches 440 m.
    pub fn is_afar(height: f32) -> bool {
        height > 450.0
    }

    /// What is looked at is in the middle of the free part of the window.
    pub fn camera(&self, room: &Room) -> Camera {
        let usual = Camera::default();
        let (ahead, right, up) = self.axes();
        let position = self.eye();
        let tan = (usual.fov_y * 0.5).tan();
        let [across, down] = room.middle();
        let aspect = room.window[0] / room.window[1].max(1.0);
        let aim = ahead - right * (across * tan * aspect) - up * (down * tan);
        Camera {
            up: if self.pitch > 80.0 { up } else { Vec3::Y },
            near: (self.distance * 0.01).clamp(0.1, 1.0),
            far: (self.distance * 3.0).max(3000.0),
            ..Camera::look_at(position, position + aim * self.distance)
        }
    }
}

/// A camera of the game, for the free part of the window: what the window of the game
/// would show from its top to its bottom is seen there.
pub fn in_room(camera: Camera, room: &Room) -> Camera {
    let [_, top, _, bottom] = room.free;
    let part = ((bottom - top) / room.window[1].max(1.0)).clamp(0.2, 1.0);
    let tan = (camera.fov_y * 0.5).tan() / part;
    let ahead = (camera.target - camera.position).normalize_or(Vec3::NEG_Z);
    let right = ahead.cross(camera.up).normalize_or(Vec3::X);
    let up = right.cross(ahead);
    let [across, down] = room.middle();
    let aspect = room.window[0] / room.window[1].max(1.0);
    let aim = ahead - right * (across * tan * aspect) - up * (down * tan);
    Camera {
        fov_y: 2.0 * tan.atan(),
        target: camera.position + aim * camera.position.distance(camera.target),
        ..camera
    }
}

/// The camera of a frame and the size of the window in points: from the map to the picture
/// and back.
#[derive(Debug, Clone, Copy)]
pub struct Lens {
    pub camera: Camera,
    pub window: Vec2,
}

impl Lens {
    pub fn new(camera: Camera, room: &Room) -> Self {
        Self {
            camera,
            window: Vec2::new(room.window[0], room.window[1]),
        }
    }

    /// None behind the camera. A place beside the window has a place as well.
    pub fn on_window(&self, place: Vec3) -> Option<Vec2> {
        let view = self.camera.view();
        let before = view.transform_point3(place);
        if before.z > -self.camera.near {
            return None;
        }
        let aspect = self.window.x / self.window.y.max(1.0);
        let at = self.camera.projection(aspect).project_point3(before);
        let part = Vec2::new(at.x * 0.5 + 0.5, 0.5 - at.y * 0.5);
        let place = part * self.window;
        place.is_finite().then_some(place)
    }

    /// The part of a line that is before the camera.
    pub fn line(&self, from: Vec3, to: Vec3) -> Option<[Vec2; 2]> {
        let view = self.camera.view();
        let edge = -self.camera.near * 1.01;
        let (a, b) = (view.transform_point3(from).z, view.transform_point3(to).z);
        let cut = |from: Vec3, to: Vec3, a: f32, b: f32| from.lerp(to, (edge - a) / (b - a));
        let (from, to) = match (a <= edge, b <= edge) {
            (true, true) => (from, to),
            (true, false) => (from, cut(from, to, a, b)),
            (false, true) => (cut(from, to, a, b), to),
            (false, false) => return None,
        };
        Some([self.on_window(from)?, self.on_window(to)?])
    }

    pub fn ray(&self, at: Vec2) -> Ray {
        self.camera.screen_to_ray(at, self.window)
    }

    /// How many points a metre has there.
    pub fn scale_at(&self, place: Vec3) -> f32 {
        let ahead = (self.camera.target - self.camera.position).normalize_or(Vec3::NEG_Z);
        let far = (place - self.camera.position).dot(ahead).max(0.1);
        self.window.y / (2.0 * far * (self.camera.fov_y * 0.5).tan())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_camera_of_the_game_shows_the_same_between_the_panels() {
        let room = Room {
            window: [1920.0, 1080.0],
            free: [320.0, 90.0, 1560.0, 810.0],
        };
        let game = Camera::look_at(Vec3::new(3.0, 6.0, -8.0), Vec3::new(3.0, 1.5, 0.0));
        let lens = Lens::new(in_room(game, &room), &room);
        let middle = lens.on_window(game.target).unwrap();
        // The camera is turned, not its picture moved: that is a little beside it.
        assert!(middle.distance(Vec2::new(940.0, 450.0)) < 4.0, "{middle}");
        // Two thirds of the height show what all of it would.
        let part = (lens.camera.fov_y * 0.5).tan() / (game.fov_y * 0.5).tan();
        assert!((part - 1080.0 / 720.0).abs() < 1e-3);
    }

    fn view() -> View {
        View {
            look_at: Vec3::new(10.0, 2.0, -5.0),
            distance: 30.0,
            angle: 35.0,
            pitch: 40.0,
            top: None,
        }
    }

    fn room() -> Room {
        Room {
            window: [1920.0, 1080.0],
            free: [320.0, 60.0, 1560.0, 760.0],
        }
    }

    #[test]
    fn what_is_looked_at_is_in_the_middle_of_the_free_part() {
        for pitch in [10.0, 40.0, STEEPEST] {
            let view = View { pitch, ..view() };
            let lens = Lens::new(view.camera(&room()), &room());
            let at = lens.on_window(view.look_at).unwrap();
            assert!(at.distance(Vec2::new(940.0, 410.0)) < 12.0, "{at}");
            // And back again.
            let ray = lens.ray(at);
            let hit = ray.intersect_ground(view.look_at.y).unwrap();
            assert!(hit.distance(view.look_at) < 0.2, "{hit}");
        }
    }

    #[test]
    fn looking_around_leaves_the_eye_where_it_is() {
        let mut view = view();
        let eye = view.eye();
        view.look(Vec2::new(120.0, -40.0));
        assert!(view.eye().distance(eye) < 1e-3);
        assert!(view.look_at.distance(super::tests::view().look_at) > 1.0);
        let mut view = super::tests::view();
        view.orbit(Vec2::new(120.0, -40.0));
        assert_eq!(view.look_at, super::tests::view().look_at);
        assert!(view.eye().distance(eye) > 1.0);
    }

    #[test]
    fn the_view_from_above_goes_back() {
        let mut view = view();
        view.toggle_top();
        assert!(view.pitch > 89.0 && view.angle == 0.0);
        // North is above: -z is up in the picture, +x to the right.
        let lens = Lens::new(view.camera(&room()), &room());
        let at = |x: f32, z: f32| {
            let place = view.look_at + Vec3::new(x, 0.0, z);
            lens.on_window(place).unwrap()
        };
        assert!(at(0.0, -5.0).y < at(0.0, 5.0).y && at(5.0, 0.0).x > at(-5.0, 0.0).x);
        view.fly(Vec3::Z, 0.1, false);
        assert!(view.look_at.z < -5.0 && (view.look_at.y - 2.0).abs() < 0.1);
        view.toggle_top();
        assert_eq!((view.angle, view.pitch), (35.0, 40.0));
    }

    #[test]
    fn the_wheel_goes_to_the_mouse_and_the_eye_stays_above_ground() {
        let mut view = view();
        let place = Vec3::new(20.0, 0.0, 5.0);
        let before = view.look_at.distance(place);
        view.zoom(200.0, Some(place));
        assert!(view.distance < 30.0 && view.look_at.distance(place) < before);
        view.pitch = -20.0;
        view.stay_above(|_, _| 3.0);
        assert!(view.eye().y >= 3.3);
    }

    #[test]
    fn lines_end_where_the_camera_is() {
        let view = view();
        let lens = Lens::new(view.camera(&room()), &room());
        let behind = view.eye() + (view.eye() - view.look_at);
        assert_eq!(lens.on_window(behind), None);
        assert!(lens.line(view.look_at, behind).is_some());
        assert!(lens.line(behind, behind + Vec3::X).is_none());
        // A metre there is as long as is said.
        let long = lens
            .on_window(view.look_at)
            .unwrap()
            .distance(lens.on_window(view.look_at + view.axes().1).unwrap());
        assert!((long / lens.scale_at(view.look_at) - 1.0).abs() < 0.02);
    }
}
