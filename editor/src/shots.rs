//! The pictures that the command line asks for: one of the editor, or one of
//! an effect at each of several times. No window is shown for them.

use std::path::{Path, PathBuf};

use engine::ScreenshotError;

/// Frames to wait before a picture: egui needs some to measure its panels.
pub const FRAMES_BEFORE_PICTURE: u32 = 8;
/// Frames between going to a time of an effect and its picture.
const FRAMES_TO_SETTLE: u32 = 4;

/// A time of an effect from the command line: seconds, not negative.
pub fn parse_time(text: &str) -> Result<f64, String> {
    let time: Option<f64> = text.trim().parse().ok();
    time.filter(|time| time.is_finite() && (0.0..=3600.0).contains(time))
        .ok_or_else(|| format!("\"{text}\" is not a time in seconds, like 0.25"))
}

/// A place from the command line: `X,Y,Z` in metres.
pub fn parse_place(text: &str) -> Result<[f32; 3], String> {
    let wrong = || format!("\"{text}\" is not a place like 0,1.5,6");
    let parts: Vec<&str> = text.split(',').collect();
    let [x, y, z] = parts.as_slice() else {
        return Err(wrong());
    };
    let number = |part: &str| {
        let value: Option<f32> = part.trim().parse().ok();
        value.filter(|v| v.is_finite() && v.abs() <= 1000.0)
    };
    match (number(x), number(y), number(z)) {
        (Some(x), Some(y), Some(z)) => Ok([x, y, z]),
        _ => Err(wrong()),
    }
}

/// The file for the picture of an effect at a time: `explosion_04.15.png`,
/// with as many digits for every time, so that a folder lists them in order.
pub fn picture_name(effect: &str, time: f64) -> String {
    format!("{effect}_{time:05.2}.png")
}

#[derive(Debug, Default, PartialEq)]
enum Plan {
    #[default]
    Nothing,
    /// One picture of the editor as it is; of an effect in its middle, unless
    /// a time was given.
    One { path: PathBuf, middle: bool },
    /// One picture for each time.
    Many { files: Vec<(f64, PathBuf)> },
}

#[derive(Debug, Default)]
pub struct Shots {
    plan: Plan,
    /// The number of the time that is shown or to be shown next.
    next: usize,
    /// The effect was not told yet to go there.
    to_show: bool,
    /// Frames since it was.
    settled: u32,
    /// A picture was asked for and has not arrived.
    waiting: bool,
    done: bool,
    error: Option<String>,
}

impl Shots {
    /// What the options ask for. `at`: whether a time was given.
    pub fn plan(
        picture: Option<PathBuf>,
        folder: Option<PathBuf>,
        times: &[f64],
        effect: Option<&str>,
        at: bool,
    ) -> Result<Self, String> {
        let plan = match (picture, folder, times.is_empty()) {
            (None, None, true) => Plan::Nothing,
            (Some(path), None, true) => Plan::One {
                path,
                middle: effect.is_some() && !at,
            },
            (Some(_), _, _) => return Err("--picture cannot be used with --times".into()),
            (None, Some(_), true) => return Err("--pictures needs --times".into()),
            (None, None, false) => return Err("--times needs --pictures FOLDER".into()),
            (None, Some(folder), false) => {
                let effect = effect.ok_or("--times needs --effect")?;
                if at {
                    return Err("--at cannot be used with --times".into());
                }
                let file = |time: &f64| (*time, folder.join(picture_name(effect, *time)));
                Plan::Many {
                    files: times.iter().map(file).collect(),
                }
            }
        };
        Ok(Self {
            plan,
            to_show: true,
            ..Self::default()
        })
    }

    /// Pictures are wanted: the window stays hidden.
    pub fn wanted(&self) -> bool {
        self.plan != Plan::Nothing
    }

    /// The time at which the effect is to stand from this frame on, when
    /// that changes. `length` is that of the effect.
    pub fn time_to_show(&mut self, length: Option<f64>) -> Option<f64> {
        if !self.to_show {
            return None;
        }
        let time = match &self.plan {
            Plan::Nothing => None,
            Plan::One { middle: false, .. } => None,
            Plan::One { middle: true, .. } => Some(length.unwrap_or(0.0) * 0.5),
            Plan::Many { files } => files.get(self.next).map(|(time, _)| *time),
        };
        self.to_show = false;
        self.settled = 0;
        time
    }

    /// Call once in every frame, after it was built: the file to save a
    /// picture of this frame to, when it is time for one.
    /// `ready`: what is to be seen is there. A map takes some seconds.
    pub fn due(&mut self, frames: u32, ready: bool) -> Option<PathBuf> {
        self.settled += 1;
        if self.waiting || self.done || !ready {
            return None;
        }
        let path = match &self.plan {
            Plan::Nothing => None,
            Plan::One { path, .. } => (frames >= FRAMES_BEFORE_PICTURE).then(|| path.clone()),
            Plan::Many { files } => {
                let ready = frames >= FRAMES_BEFORE_PICTURE
                    && !self.to_show
                    && self.settled >= FRAMES_TO_SETTLE;
                let file = files.get(self.next).filter(|_| ready);
                file.map(|(_, path)| path.clone())
            }
        };
        self.waiting = path.is_some();
        path
    }

    /// A picture was written, or not. `true` when there is nothing left to do.
    pub fn saved(&mut self, path: &Path, result: Result<(), ScreenshotError>) -> bool {
        self.waiting = false;
        match result {
            Err(error) => {
                self.error = Some(format!("{}: {error}", path.display()));
                self.done = true;
            }
            Ok(()) => {
                println!("picture written: {}", path.display());
                self.next += 1;
                self.to_show = true;
                self.done = match &self.plan {
                    Plan::Many { files } => self.next >= files.len(),
                    _ => true,
                };
            }
        }
        self.done
    }

    /// After the window is gone: whether everything that was asked for is there.
    pub fn result(&self) -> Result<(), String> {
        match &self.error {
            Some(error) => Err(format!("the picture could not be saved: {error}")),
            None if self.wanted() && !self.done => {
                Err("the window was closed before the picture was taken".into())
            }
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_and_places_are_read() {
        assert_eq!(parse_time("0.25"), Ok(0.25));
        assert_eq!(parse_time(" 4 "), Ok(4.0));
        for wrong in ["", "soon", "-1", "nan", "inf", "1e9"] {
            assert!(parse_time(wrong).is_err(), "{wrong}");
        }
        assert_eq!(parse_place("0,1.5,-6"), Ok([0.0, 1.5, -6.0]));
        assert_eq!(parse_place(" 1 , 2 , 3 "), Ok([1.0, 2.0, 3.0]));
        for wrong in ["", "1,2", "1,2,3,4", "a,b,c", "1,nan,3", "1,2,1e9"] {
            assert!(parse_place(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn pictures_are_named_so_that_they_sort() {
        assert_eq!(picture_name("explosion", 0.2), "explosion_00.20.png");
        assert_eq!(picture_name("explosion", 4.15), "explosion_04.15.png");
        assert_eq!(picture_name("holy_wave", 12.0), "holy_wave_12.00.png");
    }

    #[test]
    fn what_does_not_fit_together_is_refused() {
        let file = || Some(PathBuf::from("a.png"));
        let folder = || Some(PathBuf::from("shots"));
        let plan = |picture, folder, times: &[f64], effect, at| {
            Shots::plan(picture, folder, times, effect, at).map(|shots| shots.wanted())
        };
        assert_eq!(plan(None, None, &[], None, false), Ok(false));
        assert_eq!(plan(file(), None, &[], None, false), Ok(true));
        assert_eq!(plan(file(), None, &[], Some("fire"), true), Ok(true));
        assert_eq!(
            plan(None, folder(), &[0.5, 1.0], Some("fire"), false),
            Ok(true)
        );
        assert!(plan(file(), folder(), &[0.5], Some("fire"), false).is_err());
        assert!(plan(file(), None, &[0.5], Some("fire"), false).is_err());
        assert!(plan(None, folder(), &[], Some("fire"), false).is_err());
        assert!(plan(None, None, &[0.5], Some("fire"), false).is_err());
        assert!(plan(None, folder(), &[0.5], None, false).is_err());
        assert!(plan(None, folder(), &[0.5], Some("fire"), true).is_err());
    }

    #[test]
    fn one_picture_of_the_editor_after_some_frames() {
        let path = PathBuf::from("editor.png");
        let mut shots = Shots::plan(Some(path.clone()), None, &[], None, false).unwrap();
        for frame in 1..FRAMES_BEFORE_PICTURE {
            assert_eq!(shots.due(frame, true), None);
        }
        assert_eq!(shots.due(FRAMES_BEFORE_PICTURE, true), Some(path.clone()));
        assert_eq!(shots.due(FRAMES_BEFORE_PICTURE + 1, true), None);
        assert!(shots.result().is_err());
        assert!(shots.saved(&path, Ok(())));
        assert_eq!(shots.result(), Ok(()));
    }

    #[test]
    fn a_picture_of_an_effect_is_of_its_middle_unless_a_time_was_given() {
        let path = || Some(PathBuf::from("effect.png"));
        let mut shots = Shots::plan(path(), None, &[], Some("fire"), false).unwrap();
        assert_eq!(shots.time_to_show(Some(3.0)), Some(1.5));
        assert_eq!(shots.time_to_show(Some(3.0)), None);
        let mut shots = Shots::plan(path(), None, &[], Some("fire"), true).unwrap();
        assert_eq!(shots.time_to_show(Some(3.0)), None);
    }

    #[test]
    fn one_picture_for_each_time_each_after_the_effect_went_there() {
        let folder = PathBuf::from("shots");
        let times = [0.2, 1.0];
        let mut shots =
            Shots::plan(None, Some(folder.clone()), &times, Some("fire"), false).unwrap();
        let mut frame = 0;
        let mut written = Vec::new();
        let mut shown = Vec::new();
        let mut ended = false;
        while !ended && frame < 200 {
            frame += 1;
            if let Some(time) = shots.time_to_show(Some(2.0)) {
                shown.push((frame, time));
            }
            if let Some(path) = shots.due(frame, true) {
                written.push((frame, path.clone()));
                // The picture arrives while the same time is still shown.
                assert_eq!(shots.due(frame + 1, true), None);
                ended = shots.saved(&path, Ok(()));
            }
        }
        assert!(ended);
        assert_eq!(shots.result(), Ok(()));
        let names: Vec<_> = written.iter().map(|(_, path)| path.clone()).collect();
        assert_eq!(
            names,
            [folder.join("fire_00.20.png"), folder.join("fire_01.00.png")]
        );
        assert_eq!(
            shown.iter().map(|(_, time)| *time).collect::<Vec<_>>(),
            times
        );
        // Each picture some frames after its time was set.
        for ((set, _), (taken, _)) in shown.iter().zip(&written) {
            assert!(taken - set >= FRAMES_TO_SETTLE - 1, "{set} {taken}");
        }
        assert!(written[0].0 >= FRAMES_BEFORE_PICTURE);
    }

    #[test]
    fn a_picture_that_cannot_be_written_ends_it_with_an_error() {
        let folder = Some(PathBuf::from("shots"));
        let mut shots = Shots::plan(None, folder, &[0.2, 1.0], Some("fire"), false).unwrap();
        shots.time_to_show(Some(2.0));
        let path = (1..40)
            .find_map(|frame| shots.due(frame, true))
            .expect("a picture");
        let error = ScreenshotError::Io(std::io::Error::other("full"));
        assert!(shots.saved(&path, Err(error)));
        assert!(shots.result().is_err());
    }
}
