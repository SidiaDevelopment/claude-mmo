//! Filming: a camera that glides along poses, an hour and a weather that change
//! gradually on the way, and the pictures of all frames in a video file. With a
//! fixed step (`film_rate`) the film is smooth however long a frame takes.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::thread::JoinHandle;
use std::time::Duration;

use engine::{Camera, Cloudscape, Context, FilmFrame, Ray, Vec3};

use crate::client::Client;
use crate::game::World;
use crate::view::clock::TimeOfDay;
use crate::view::raycast;
use crate::weather::schedule::{blended, soaked};
use crate::weather::{lerp, Look, Numbers, State};

/// Frames that wait for ffmpeg. One at 2560x1440 has 15 MB.
const WAITING: usize = 8;
/// Nearer to the ground than this, in metres, or to a thing: worth a warning.
const LOW: f32 = 1.0;
const NARROW: f32 = 0.4;

const DAY: f32 = 24.0 * 3600.0;

/// Where the camera is so many seconds after the flight began.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub at: f32,
    pub from: Vec3,
    pub to: Vec3,
    /// Degrees.
    pub fov: f32,
}

impl Pose {
    fn numbers(&self) -> [f32; 7] {
        let (a, b) = (self.from, self.to);
        [a.x, a.y, a.z, b.x, b.y, b.z, self.fov]
    }

    fn camera(&self) -> Camera {
        Camera {
            fov_y: self.fov.to_radians(),
            ..Camera::look_at(self.from, self.to)
        }
    }
}

/// Between the poses, without a jolt at any of them. `poses` are in the order of time.
fn pose_at(poses: &[Pose], time: f32) -> Option<Pose> {
    let (first, last) = (poses.first()?, poses.last()?);
    if time <= first.at {
        return Some(*first);
    }
    if time >= last.at {
        return Some(*last);
    }
    let i = poses.iter().rposition(|p| p.at <= time)?;
    let (a, b) = (&poses[i], &poses[i + 1]);
    // How fast it is at a pose: as from the one before to the one after.
    let speed = |i: usize| {
        let before = &poses[i.saturating_sub(1)];
        let after = &poses[(i + 1).min(poses.len() - 1)];
        let (x, y) = (before.numbers(), after.numbers());
        let seconds = after.at - before.at;
        x.into_iter().zip(y).map(move |(x, y)| (y - x) / seconds)
    };
    let seconds = b.at - a.at;
    let t = (time - a.at) / seconds;
    let (t2, t3) = (t * t, t * t * t);
    let mut out = [0.0; 7];
    let ends = a.numbers().into_iter().zip(b.numbers());
    let speeds = speed(i).zip(speed(i + 1));
    for ((out, (a, b)), (from, to)) in out.iter_mut().zip(ends).zip(speeds) {
        *out = (2.0 * t3 - 3.0 * t2 + 1.0) * a
            + (t3 - 2.0 * t2 + t) * seconds * from
            + (3.0 * t2 - 2.0 * t3) * b
            + (t3 - t2) * seconds * to;
    }
    let [x, y, z, to_x, to_y, to_z, fov] = out;
    Some(Pose {
        at: time,
        from: Vec3::new(x, y, z),
        to: Vec3::new(to_x, to_y, to_z),
        fov,
    })
}

/// Between the hours, without a jolt at any of them, never back, and slowly at both ends.
/// `hours` are in the order of time.
fn hour_at(hours: &[(f32, f32)], time: f32) -> Option<f32> {
    let (first, last) = (hours.first()?, hours.last()?);
    if time <= first.0 {
        return Some(first.1);
    }
    if time >= last.0 {
        return Some(last.1);
    }
    let i = hours.iter().rposition(|h| h.0 <= time)?;
    let slope = |i: usize| {
        let (a, b) = (hours.get(i)?, hours.get(i + 1)?);
        Some((b.1 - a.1) / (b.0 - a.0))
    };
    // The harmonic mean of before and after: never so fast that it would go too far.
    let speed = |i: usize| match (i.checked_sub(1).and_then(slope), slope(i)) {
        (Some(a), Some(b)) if a > 0.0 && b > 0.0 => 2.0 * a * b / (a + b),
        _ => 0.0,
    };
    let (a, b) = (hours[i], hours[i + 1]);
    let seconds = b.0 - a.0;
    let t = (time - a.0) / seconds;
    let (t2, t3) = (t * t, t * t * t);
    Some(
        a.1 + (3.0 * t2 - 2.0 * t3) * (b.1 - a.1)
            + (t3 - 2.0 * t2 + t) * seconds * speed(i)
            + (t3 - t2) * seconds * speed(i + 1),
    )
}

struct Change<T> {
    began: f64,
    seconds: f64,
    from: T,
    to: T,
}

impl<T> Change<T> {
    /// From 0 to 1, and whether it is over.
    fn part(&self, now: f64) -> (f32, bool) {
        let passed = now - self.began;
        (blended(passed, self.seconds), passed >= self.seconds)
    }
}

/// Seconds after midnight, from one hour on to another, over midnight if need be.
fn second_at(from: f32, to: f32, part: f32) -> f32 {
    let way = (to - from).rem_euclid(DAY);
    (from + way * part).rem_euclid(DAY)
}

fn evenly(from: f64, to: f64, passed: f64, seconds: f64) -> f64 {
    if passed >= seconds {
        return to;
    }
    from + (to - from) * (passed / seconds).max(0.0)
}

struct Recorder {
    /// `None`: the last frame has been taken.
    frames: Option<SyncSender<FilmFrame>>,
    writer: Option<JoinHandle<Result<u32, String>>>,
}

/// All that goes on while the steps of the script go by.
#[derive(Default)]
pub struct Film {
    rate: Option<u32>,
    poses: Vec<Pose>,
    /// When the flight began, and where the camera was in the frame before.
    began: Option<f64>,
    last: Option<Vec3>,
    warned: bool,
    hour: Option<Change<f32>>,
    /// Seconds since the flight began, and which hour it is then.
    hours: Vec<(f32, f32)>,
    weather: Option<Change<(Numbers, f32)>>,
    /// Seconds since the front began.
    front: Option<Change<f64>>,
    /// Metres per second.
    cloud_speed: Option<f32>,
    recorder: Option<Recorder>,
}

impl Film {
    /// Frames for each second of the game's time; `None`: as they come.
    pub fn set_rate(&mut self, ctx: &mut Context, rate: Option<u32>) {
        self.rate = rate;
        ctx.set_frame_step(rate.map(|rate| Duration::from_secs_f64(1.0 / f64::from(rate))));
        ctx.set_hidden_frame_interval(Duration::from_millis(if rate.is_some() { 1 } else { 16 }));
    }

    /// The first one after a flight begins another. The camera waits at it.
    pub fn add_pose(&mut self, client: &mut Client, pose: Pose) -> Result<(), String> {
        let game = client.in_game_mut().ok_or("not in the world")?;
        self.begin_another();
        match self.poses.last() {
            None => game.camera.fixed = Some(pose.camera()),
            Some(last) if last.at >= pose.at => {
                return Err("a pose must be later than the one before".into());
            }
            Some(_) => {}
        }
        self.poses.push(pose);
        Ok(())
    }

    /// Which hour it is at a moment of the next flight. For light that changes much in
    /// some minutes and little in others.
    pub fn add_hour(&mut self, client: &Client, at: f32, hour: f32) -> Result<(), String> {
        if !matches!(client.graphics.scene.time, TimeOfDay::At { .. }) {
            return Err("`time hour` comes first".into());
        }
        self.begin_another();
        if self.hours.last().is_some_and(|l| l.0 >= at || l.1 >= hour) {
            return Err("an hour must be later than the one before".into());
        }
        self.hours.push((at, hour));
        Ok(())
    }

    /// What is said after a flight is about the next one.
    fn begin_another(&mut self) {
        if self.began.take().is_some() {
            self.poses.clear();
            self.hours.clear();
        }
    }

    /// The camera begins to fly, and with a file each frame goes into it.
    pub fn fly(&mut self, file: Option<&Path>, now: f64) -> Result<(), String> {
        if self.poses.len() < 2 {
            return Err("at least two poses come first".into());
        }
        if let Some(file) = file {
            let rate = self.rate.ok_or("`film_rate` comes first")?;
            let (sender, receiver) = sync_channel(WAITING);
            let file = file.to_owned();
            self.recorder = Some(Recorder {
                frames: Some(sender),
                writer: Some(std::thread::spawn(move || write(&file, rate, &receiver))),
            });
        }
        (self.began, self.last, self.warned) = (Some(now), None, false);
        Ok(())
    }

    /// Seconds since the flight began.
    pub fn flown(&self, now: f64) -> Result<f64, String> {
        let began = self.began.ok_or("`fly` or `film` comes first")?;
        Ok(now - began)
    }

    /// Whether the camera has arrived and the file is written.
    pub fn ended(&mut self, now: f64) -> Result<bool, String> {
        if self.flown(now)? < f64::from(self.poses.last().map_or(0.0, |p| p.at)) {
            return Ok(false);
        }
        let Some(recorder) = &mut self.recorder else {
            return Ok(true);
        };
        recorder.frames = None;
        if recorder.writer.as_ref().is_some_and(|w| !w.is_finished()) {
            return Ok(false);
        }
        let writer = self.recorder.take().and_then(|r| r.writer);
        let result = writer.map_or(Ok(Ok(0)), JoinHandle::join);
        let frames = result.map_err(|_| "writing the film failed")??;
        println!("film: {frames} frames");
        Ok(true)
    }

    pub fn change_hour(
        &mut self,
        client: &Client,
        hour: f32,
        seconds: Duration,
        now: f64,
    ) -> Result<(), String> {
        let TimeOfDay::At { second, .. } = client.graphics.scene.time else {
            return Err("`time hour` comes first".into());
        };
        self.hour = Some(Change {
            began: now,
            seconds: seconds.as_secs_f64(),
            from: second as f32,
            to: hour * 3600.0,
        });
        Ok(())
    }

    /// `wet`: how wet the ground gets; by itself as after a long time of that weather.
    pub fn change_weather(
        &mut self,
        client: &Client,
        state: State,
        seconds: Duration,
        wet: Option<f32>,
        now: f64,
    ) {
        let shown = client.weather.shown();
        let numbers = Numbers {
            // Only the lightning of the script.
            lightning: 0.0,
            ..state.numbers()
        };
        let wet = wet.unwrap_or_else(|| soaked(1.0, numbers.rain, 1e6));
        self.weather = Some(Change {
            began: now,
            seconds: seconds.as_secs_f64(),
            from: (shown.numbers, shown.wetness),
            to: (numbers, wet),
        });
    }

    /// The hour or the weather was set at once.
    pub fn forget_hour(&mut self) {
        self.hour = None;
        self.hours.clear();
    }

    pub fn forget_weather(&mut self) {
        self.weather = None;
    }

    /// Evenly: a line of clouds does not get slower on its way.
    pub fn move_front(
        &mut self,
        client: &Client,
        since: f64,
        seconds: Duration,
        now: f64,
    ) -> Result<(), String> {
        let passage = client.weather.frozen.passage;
        let (.., from) = passage.ok_or("`weather_front` comes first")?;
        self.front = Some(Change {
            began: now,
            seconds: seconds.as_secs_f64(),
            from,
            to: since,
        });
        Ok(())
    }

    pub fn forget_front(&mut self) {
        self.front = None;
    }

    pub fn set_cloud_speed(&mut self, speed: Option<f32>) {
        self.cloud_speed = speed;
    }

    /// Call in each frame after the client has said how its sky looks. A front whose
    /// minutes go by in seconds needs clouds as fast as itself: else they do not come
    /// with it, but grow where they are. Their shadows would cross the town in a tenth
    /// of a second and flicker, so they throw none: the front itself dims the sun.
    pub fn move_clouds(&self, client: &Client, ctx: &mut Context) {
        let (Some(speed), Some(clouds)) = (self.cloud_speed, ctx.cloudscape()) else {
            return;
        };
        let shown = client.weather.shown();
        let toward = shown
            .front
            .map_or_else(|| shown.wind_direction(), |front| front.toward);
        ctx.set_cloudscape(Some(Cloudscape {
            velocity: Some(toward * speed),
            shadows: 0.0,
            ..clouds
        }));
    }

    /// Call in each frame, after the step of the script and before the client draws.
    pub fn frame(&mut self, client: &mut Client, ctx: &mut Context) {
        let now = ctx.elapsed();
        self.change_light(client, now);
        self.go_on_with_front(client, now);
        self.move_camera(client, ctx, now);
    }

    fn change_light(&mut self, client: &mut Client, now: f64) {
        if let Some(change) = &self.hour {
            let (part, over) = change.part(now);
            if let TimeOfDay::At { second, .. } = &mut client.graphics.scene.time {
                *second = second_at(change.from, change.to, part).round() as u32;
            }
            if over {
                self.hour = None;
            }
        }
        if let Some(hour) = self
            .began
            .and_then(|began| hour_at(&self.hours, (now - began) as f32))
        {
            if let TimeOfDay::At { second, .. } = &mut client.graphics.scene.time {
                *second = (hour * 3600.0).round() as u32;
            }
        }
        if let Some(change) = &self.weather {
            let (part, over) = change.part(now);
            let ((from, dry), (to, wet)) = (&change.from, &change.to);
            client.weather.frozen.blend = Some((lerp(from, to, part), dry + (wet - dry) * part));
            if over {
                self.weather = None;
            }
        }
    }

    fn go_on_with_front(&mut self, client: &mut Client, now: f64) {
        let Some(change) = &self.front else {
            return;
        };
        let passed = now - change.began;
        if let Some((.., since)) = &mut client.weather.frozen.passage {
            *since = evenly(change.from, change.to, passed, change.seconds);
        }
        if passed >= change.seconds {
            self.front = None;
        }
    }

    fn move_camera(&mut self, client: &mut Client, ctx: &mut Context, now: f64) {
        let (Some(began), Some(game)) = (self.began, client.in_game_mut()) else {
            return;
        };
        let time = (now - began) as f32;
        let over = self.poses.last().is_none_or(|last| time >= last.at);
        let Some(pose) = pose_at(&self.poses, time) else {
            return;
        };
        // Whoever has set the camera since then with `eye` keeps it.
        if over && self.recorder.is_none() {
            return;
        }
        game.camera.fixed = Some(pose.camera());
        if let Some(why) = trouble(&game.world, self.last, pose.from).filter(|_| !self.warned) {
            println!("film: at {time:.1} s the camera {why}");
            self.warned = true;
        }
        self.last = Some(pose.from);
        let recorder = self.recorder.as_ref().filter(|_| !over);
        if let Some(frames) = recorder.and_then(|r| r.frames.clone()) {
            ctx.film_frame(frames);
        }
    }
}

/// What is wrong with where the camera is, so that nobody has to look for it.
fn trouble(world: &World, last: Option<Vec3>, eye: Vec3) -> Option<String> {
    let height = eye.y - world.collision.height_at(eye.x, eye.z);
    if height < LOW {
        return Some(format!("is only {height:.1} m above the ground"));
    }
    let way = eye - last?;
    let ray = Ray {
        origin: eye,
        direction: way.try_normalize()?,
    };
    let free = raycast::first_obstacle(&ray, &world.obstacles)?;
    (free < NARROW).then(|| format!("runs into something at {eye:.1}"))
}

/// Gives the frames to ffmpeg, which is on the search path. The file is nearly without
/// loss: it is there to be cut.
fn write(file: &Path, rate: u32, frames: &Receiver<FilmFrame>) -> Result<u32, String> {
    let first = frames.recv().map_err(|_| "the film has no frames")?;
    if let Some(folder) = file.parent().filter(|f| !f.as_os_str().is_empty()) {
        std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    }
    let mut command = Command::new("ffmpeg");
    command
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
        .args(["-f", "rawvideo", "-pix_fmt", "rgb0"])
        .args(["-s", &format!("{}x{}", first.width, first.height)])
        .args(["-r", &rate.to_string(), "-i", "pipe:0"])
        .args(["-vf", "scale=out_color_matrix=bt709:out_range=tv"])
        .args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "8"])
        .args(["-pix_fmt", "yuv420p", "-colorspace", "bt709"])
        .args(["-color_primaries", "bt709", "-color_trc", "bt709"])
        .arg(PathBuf::from(file))
        .stdin(Stdio::piped())
        .stdout(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut ffmpeg = command
        .spawn()
        .map_err(|e| format!("cannot start ffmpeg: {e}"))?;
    let mut pipe = ffmpeg.stdin.take().ok_or("ffmpeg takes no pictures")?;
    let size = (first.width, first.height);
    let mut count = 0;
    let mut written = Ok(());
    for frame in std::iter::once(first).chain(frames.iter()) {
        if (frame.width, frame.height) != size {
            written = Err("the window has changed its size".to_owned());
            break;
        }
        if let Err(error) = pipe.write_all(&frame.rgba) {
            written = Err(format!("ffmpeg has stopped: {error}"));
            break;
        }
        count += 1;
    }
    drop(pipe);
    let status = ffmpeg.wait().map_err(|e| e.to_string())?;
    written?;
    if !status.success() {
        return Err(format!("ffmpeg ended with {status}"));
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pose(at: f32, x: f32) -> Pose {
        Pose {
            at,
            from: Vec3::new(x, 2.0, 0.0),
            to: Vec3::new(x, 2.0, 9.0),
            fov: 50.0,
        }
    }

    #[test]
    fn the_camera_goes_through_every_pose_and_never_jumps() {
        let poses = [
            pose(0.0, 0.0),
            pose(2.0, 4.0),
            pose(3.0, 5.0),
            pose(6.0, 5.0),
        ];
        let x = |time| pose_at(&poses, time).unwrap().from.x;
        for p in &poses {
            assert!((x(p.at) - p.from.x).abs() < 1e-4);
        }
        assert_eq!((x(-1.0), x(9.0)), (0.0, 5.0));
        let steps: Vec<f32> = (0..600).map(|i| x(i as f32 * 0.01)).collect();
        let speeds: Vec<f32> = steps.windows(2).map(|w| w[1] - w[0]).collect();
        for pair in speeds.windows(2) {
            assert!((pair[1] - pair[0]).abs() < 2e-3, "{pair:?}");
        }
        assert_eq!(pose_at(&[], 1.0), None);
    }

    #[test]
    fn the_same_speed_all_along_a_straight_way() {
        let poses = [pose(0.0, 0.0), pose(1.0, 1.0), pose(3.0, 3.0)];
        for time in [0.3, 1.0, 1.7, 2.9] {
            assert!((pose_at(&poses, time).unwrap().from.x - time).abs() < 1e-5);
        }
    }

    #[test]
    fn the_hour_goes_through_all_that_are_given_and_never_back() {
        let hours = [(1.0, 5.4), (3.0, 5.8), (6.0, 5.9), (9.0, 6.4)];
        let at = |time| hour_at(&hours, time).unwrap();
        for (time, hour) in hours {
            assert!((at(time) - hour).abs() < 1e-5);
        }
        assert_eq!((at(0.0), at(20.0)), (5.4, 6.4));
        let all: Vec<f32> = (0..1000).map(|i| at(i as f32 * 0.01)).collect();
        for pair in all.windows(2) {
            assert!((-1e-5..5e-3).contains(&(pair[1] - pair[0])), "{pair:?}");
        }
        assert_eq!(hour_at(&[], 1.0), None);
    }

    #[test]
    fn a_front_goes_on_at_the_same_speed_and_stops_there() {
        let at = |passed| evenly(50.0, 190.0, passed, 7.0);
        assert_eq!([at(-1.0), at(0.0), at(1.0)], [50.0, 50.0, 70.0]);
        assert_eq!([at(3.5), at(7.0), at(9.0)], [120.0, 190.0, 190.0]);
        assert_eq!(evenly(50.0, 190.0, 0.0, 0.0), 190.0);
    }

    #[test]
    fn the_hour_goes_forward_also_over_midnight() {
        let hours = |from: f32, to: f32, part| second_at(from * 3600.0, to * 3600.0, part) / 3600.0;
        assert_eq!(hours(8.0, 12.0, 0.5), 10.0);
        assert_eq!(hours(22.0, 2.0, 0.75), 1.0);
        assert_eq!(hours(22.0, 2.0, 0.0), 22.0);
    }
}
