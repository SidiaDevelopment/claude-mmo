//! The camera of the preview: it turns around a place, and is set so that what
//! it looks at is in the middle of the part of the window that the panels
//! leave free.

use engine::{Camera, Vec3};

use super::swing::TARGET_DISTANCE;

/// A way to look at an effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    /// The caster fills the view: a sword trail, an aura.
    Near,
    /// 8 m around the caster: a circle on the ground, a wave.
    Mid,
    /// The caster, the target and 20 m around them: an explosion.
    Far,
}

impl Preset {
    pub fn parse(text: &str) -> Result<Self, String> {
        match text {
            "near" => Ok(Self::Near),
            "mid" => Ok(Self::Mid),
            "far" => Ok(Self::Far),
            _ => Err(format!("\"{text}\" is not near, mid or far")),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Near => "Near",
            Self::Mid => "Mid",
            Self::Far => "Far",
        }
    }

    /// What it looks at, and the metres around that place that are to be seen.
    fn subject(self) -> (Vec3, f32) {
        match self {
            Self::Near => (Vec3::new(0.0, 1.15, 0.0), 2.3),
            Self::Mid => (Vec3::new(0.0, 2.0, 0.0), 8.5),
            Self::Far => (Vec3::new(0.0, 5.0, TARGET_DISTANCE * 0.75), 21.0),
        }
    }

    /// Degrees: from which side, and from how high.
    fn angles(self) -> (f32, f32) {
        match self {
            Self::Near => (28.0, 12.0),
            // From the side, so that the target does not stand in front.
            Self::Mid => (-70.0, 18.0),
            Self::Far => (-62.0, 14.0),
        }
    }
}

/// The size of the window and the part of it that is free, in the same unit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Room {
    pub window: [f32; 2],
    /// Left, top, right, bottom.
    pub free: [f32; 4],
}

impl Room {
    pub fn whole(width: f32, height: f32) -> Self {
        Self {
            window: [width, height],
            free: [0.0, 0.0, width, height],
        }
    }

    fn sound(&self) -> bool {
        let [left, top, right, bottom] = self.free;
        let numbers = self.window.iter().chain(&self.free);
        numbers.copied().all(f32::is_finite)
            && self.window[0] >= 1.0
            && self.window[1] >= 1.0
            && right - left >= 1.0
            && bottom - top >= 1.0
    }

    /// Where the middle of the free part is: -1 to 1 from the left to the
    /// right and from the bottom to the top of the window.
    pub fn middle(&self) -> [f32; 2] {
        if !self.sound() {
            return [0.0, 0.0];
        }
        let [left, top, right, bottom] = self.free;
        let [width, height] = self.window;
        [(left + right) / width - 1.0, 1.0 - (top + bottom) / height]
    }

    /// The tangent of the angle from the middle of the free part to its
    /// nearest edge, for a camera with this field of view.
    pub fn half_view(&self, fov_y: f32) -> f32 {
        let tan = (fov_y * 0.5).tan();
        if !self.sound() {
            return tan;
        }
        let [left, top, right, bottom] = self.free;
        let height = self.window[1];
        // The field of view is that of the height of the window.
        let down = (bottom - top) / height;
        let across = (right - left) / height;
        tan * down.min(across)
    }
}

/// A little farther than what just fits: the camera looks down on its
/// subject and a little past it, and nothing should touch a panel.
const MARGIN: f32 = 1.08;

/// From how far a ball of this radius fits into the free part.
pub fn distance_to_fit(radius: f32, fov_y: f32, room: &Room) -> f32 {
    let half = room.half_view(fov_y).max(1e-3);
    // The ball touches the edge of the view where the line of sight is a
    // tangent to it.
    (radius / half.atan().sin() * MARGIN).clamp(0.2, 900.0)
}

/// Around what the camera turns and from where.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Orbit {
    pub look_at: Vec3,
    /// Metres. `None`: so far that the preset fits into the free part.
    pub distance: Option<f32>,
    /// Degrees above the horizon.
    pub pitch: f32,
    /// Degrees around: 0 is in front of the caster, on +Z.
    pub angle: f32,
    pub preset: Preset,
}

impl Orbit {
    pub fn of(preset: Preset) -> Self {
        let (look_at, _) = preset.subject();
        let (angle, pitch) = preset.angles();
        Self {
            look_at,
            distance: None,
            pitch,
            angle,
            preset,
        }
    }

    pub fn distance(&self, fov_y: f32, room: &Room) -> f32 {
        let (_, radius) = self.preset.subject();
        self.distance
            .unwrap_or_else(|| distance_to_fit(radius, fov_y, room))
    }

    /// The mouse was dragged by so many points.
    pub fn turn(&mut self, dx: f32, dy: f32) {
        self.angle = (self.angle - dx * 0.3).rem_euclid(360.0);
        self.pitch = (self.pitch + dy * 0.25).clamp(-8.0, 88.0);
    }

    /// Nearer for a positive number; `now` is the distance as it is.
    pub fn zoom(&mut self, by: f32, now: f32) {
        self.distance = Some((now * (-by * 0.0025).exp()).clamp(0.4, 400.0));
    }

    /// Moves what it looks at with the picture, by so many points of a window
    /// that is `height` points high.
    pub fn pan(&mut self, dx: f32, dy: f32, height: f32, fov_y: f32, distance: f32) {
        let (_, right, up) = self.axes();
        let metres = 2.0 * distance * (fov_y * 0.5).tan() / height.max(1.0);
        let moved = self.look_at + (up * dy - right * dx) * metres;
        let most = Vec3::new(200.0, 80.0, 200.0);
        self.look_at = moved.clamp(Vec3::new(-200.0, -5.0, -200.0), most);
    }

    /// The way the camera looks, its right and its up.
    fn axes(&self) -> (Vec3, Vec3, Vec3) {
        let (sin, cos) = self.angle.to_radians().sin_cos();
        let (high, level) = self.pitch.to_radians().sin_cos();
        let ahead = -Vec3::new(sin * level, high, cos * level);
        let right = ahead.cross(Vec3::Y).try_normalize().unwrap_or(Vec3::X);
        (ahead, right, right.cross(ahead))
    }

    /// The camera for this window. It looks a little past what it turns
    /// around, so that that is in the middle of the free part and not behind
    /// a panel.
    pub fn camera(&self, room: &Room) -> Camera {
        let fov_y = Camera::default().fov_y;
        let distance = self.distance(fov_y, room);
        let (ahead, right, up) = self.axes();
        let position = self.look_at - ahead * distance;
        let tan = (fov_y * 0.5).tan();
        let [across, down] = room.middle();
        let aspect = if room.sound() {
            room.window[0] / room.window[1]
        } else {
            1.0
        };
        let aim = ahead - right * (across * tan * aspect) - up * (down * tan);
        Camera::look_at(position, position + aim * distance)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FOV: f32 = std::f32::consts::FRAC_PI_3;

    /// Where a place is in the picture: -1 to 1 across and up.
    fn seen(camera: &Camera, aspect: f32, place: Vec3) -> [f32; 2] {
        let at = camera.view_projection(aspect).project_point3(place);
        [at.x, at.y]
    }

    #[test]
    fn a_ball_fits_the_smaller_side_of_the_free_part() {
        let whole = Room::whole(1920.0, 1080.0);
        let distance = distance_to_fit(2.0, FOV, &whole);
        assert!((distance - 4.0 * MARGIN).abs() < 1e-3, "{distance}");
        // Half as high: twice as far, about.
        let low = Room {
            window: [1920.0, 1080.0],
            free: [0.0, 0.0, 1920.0, 540.0],
        };
        let far = distance_to_fit(2.0, FOV, &low);
        assert!(far > distance * 1.8 && far < distance * 2.2, "{far}");
        // Narrow: the width counts.
        let narrow = Room {
            window: [1920.0, 1080.0],
            free: [0.0, 0.0, 270.0, 1080.0],
        };
        assert!(distance_to_fit(2.0, FOV, &narrow) > distance * 3.5);
        // Nonsense is the whole window.
        let broken = Room {
            window: [0.0, f32::NAN],
            free: [5.0, 5.0, 1.0, 1.0],
        };
        assert!((distance_to_fit(2.0, FOV, &broken) - distance).abs() < 1e-3);
        assert_eq!(broken.middle(), [0.0, 0.0]);
    }

    #[test]
    fn what_it_turns_around_is_in_the_middle_of_the_free_part() {
        let room = Room {
            window: [1920.0, 1080.0],
            free: [320.0, 40.0, 1520.0, 800.0],
        };
        let [across, down] = room.middle();
        assert!((across - -0.0417).abs() < 1e-3 && (down - 0.2222).abs() < 1e-3);
        for preset in [Preset::Near, Preset::Mid, Preset::Far] {
            let orbit = Orbit::of(preset);
            let camera = orbit.camera(&room);
            let at = seen(&camera, 1920.0 / 1080.0, orbit.look_at);
            assert!((at[0] - across).abs() < 0.02, "{at:?}");
            assert!((at[1] - down).abs() < 0.02, "{at:?}");
        }
        // Without panels it is the middle of the window.
        let orbit = Orbit::of(Preset::Near);
        let camera = orbit.camera(&Room::whole(1280.0, 720.0));
        let at = seen(&camera, 1280.0 / 720.0, orbit.look_at);
        assert!(at[0].abs() < 1e-4 && at[1].abs() < 1e-4);
    }

    #[test]
    fn the_presets_show_all_of_their_subject() {
        let room = Room {
            window: [1920.0, 1080.0],
            free: [320.0, 40.0, 1520.0, 800.0],
        };
        let aspect = 1920.0 / 1080.0;
        let [left, bottom] = [320.0 / 960.0 - 1.0, 1.0 - 800.0 / 540.0];
        let [right, top] = [1520.0 / 960.0 - 1.0, 1.0 - 40.0 / 540.0];
        for preset in [Preset::Near, Preset::Mid, Preset::Far] {
            let orbit = Orbit::of(preset);
            let camera = orbit.camera(&room);
            let (middle, radius) = preset.subject();
            for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
                for side in [-0.95, 0.95] {
                    let at = seen(&camera, aspect, middle + axis * radius * side);
                    assert!(at[0] > left && at[0] < right, "{preset:?} {at:?}");
                    assert!(at[1] > bottom && at[1] < top, "{preset:?} {at:?}");
                }
            }
        }
        // The far one has the caster and the target in it.
        let (middle, radius) = Preset::Far.subject();
        assert!(middle.distance(Vec3::ZERO) < radius);
        assert!(middle.distance(Vec3::new(0.0, 0.0, TARGET_DISTANCE)) < radius);
    }

    #[test]
    fn the_mouse_turns_zooms_and_moves() {
        let mut orbit = Orbit::of(Preset::Near);
        let before = orbit;
        orbit.turn(100.0, -2000.0);
        assert!((orbit.angle - (before.angle - 30.0).rem_euclid(360.0)).abs() < 1e-3);
        assert_eq!(orbit.pitch, -8.0);
        orbit.zoom(400.0, 10.0);
        assert!(orbit.distance.is_some_and(|d| d < 5.0 && d > 3.0));
        orbit.zoom(-1e9, 10.0);
        assert_eq!(orbit.distance, Some(400.0));
        orbit.pan(0.0, 100.0, 1000.0, FOV, 10.0);
        assert!(orbit.look_at.y > before.look_at.y + 0.5);
        assert_eq!(Preset::parse("far"), Ok(Preset::Far));
        assert!(Preset::parse("wide").is_err());
    }
}
