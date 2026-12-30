//! What the editor does by itself before a picture is taken of it: where the camera is,
//! what is chosen, what is dragged. Also measures how long pictures of a map take.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::Instant;

use engine::egui::{self, pos2, Pos2};
use gamedata::map::problem::At;
use ids::{AreaId, ObjectId, PersonId, SpotId};

use super::doc::Item;
use super::gizmo::Tool;
use super::{Dialog, Lower, Maps};
use crate::shell::Command;

#[derive(clap::Args, Default)]
pub struct MapOptions {
    /// Start in the maps workspace with this map, by the name of its file
    #[arg(long, value_name = "KEY")]
    pub map: Option<String>,
    /// Maps: what is done before the picture, one step after the other, like
    /// "camera 0,0 60 30 45; hour 18; choose instance 45; tool turn". README.md lists the
    /// steps
    #[arg(long, value_name = "STEPS", requires = "map", hide = true)]
    pub map_script: Option<String>,
}

impl MapOptions {
    pub fn wanted(&self) -> bool {
        self.map.is_some()
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Act {
    /// Look at x, z from so many metres, turned and raised by degrees.
    Camera([f32; 2], f32, f32, f32),
    /// Metres above the ground of what is looked at.
    Raise(f32),
    Top,
    All,
    Frame,
    Hour(f32),
    Choose(Item),
    Also(Item),
    Tool(Tool),
    Show(String, bool),
    /// A component held over a place.
    Ghost(String, [f32; 2]),
    Place(String, [f32; 2]),
    Move([f32; 2]),
    Delete,
    /// What a brush does, with its radius, strength and softness.
    Brush(String, [f32; 3]),
    /// Goes over these places with it, a little in every picture, and says how long the
    /// pictures took. The second number: pictures for each metre.
    Stroke(Vec<[f32; 2]>, f32),
    /// The same, from this far on.
    Stroking(Vec<[f32; 2]>, f32, f32),
    NoBrush,
    Undo,
    Redo,
    /// Makes the whole picture anew.
    Again,
    /// Mouse at a place of the window.
    Mouse(Pos2),
    Components(String),
    Problems,
    Days,
    Edit(String),
    Tree(String),
    Inspector(f32),
    Save,
    /// The question for a new map.
    NewMap(String),
    /// Makes it without a question.
    Make(String),
    /// Chooses the group of a thing.
    Group(u32),
    Wait(u32),
    /// Walks from x, z, or from where the view looks; with the camera turned, raised and so
    /// many metres away.
    Walk(Option<[f32; 2]>, Option<[f32; 3]>),
    NoWalk,
    /// The keys for walking that are held from now on: letters of "wasd".
    Hold(String),
    /// How long the pictures take after something has ended.
    After(&'static str, u32),
    /// Another map or component, by its file below the maps.
    Open(String),
    /// From now on pictures of the window at every step of loading go into this folder.
    Watch(PathBuf),
    /// The next step comes after so many pictures, whatever is still going on then.
    Soon(u32),
    /// What the map needs is given up, as when its tab is closed. It is still shown, and so
    /// begins again.
    Close,
    /// Draw so many pictures while turning, and say how long they took.
    Measure(u32),
    /// The same while the chosen are dragged.
    Drag(u32),
    /// The same while the view goes by so many metres along x and z.
    Fly([f32; 2], u32),
}

/// So many pictures are looked at after a drag or a stroke: also those of the check a moment
/// later.
const AFTER: u32 = 90;

pub struct Script {
    acts: VecDeque<Act>,
    /// Pictures still to come before the next step.
    wait: u32,
    mouse: Option<Pos2>,
    measured: Vec<f32>,
    last: Option<Instant>,
    total: u32,
    watch: Option<Watch>,
}

/// Takes pictures while maps are loaded.
struct Watch {
    folder: PathBuf,
    /// What was made then, and whether half of it was done.
    last: (&'static str, bool),
    count: u32,
}

impl Watch {
    /// The file for a picture of this moment, if it is another than those before.
    fn picture(&mut self, progress: assets::Progress) -> Option<PathBuf> {
        let assets::Progress { what, done, of } = progress;
        let now = (what, of > 0 && done * 2 >= of);
        if now == self.last {
            return None;
        }
        self.last = now;
        self.count += 1;
        let what = what.to_lowercase();
        let name = format!("{:02}-{what}-{done}-of-{of}.png", self.count);
        Some(self.folder.join(name))
    }
}

fn numbers<const N: usize>(words: &[&str]) -> Option<[f32; N]> {
    let numbers = words.iter().flat_map(|word| word.split(','));
    let numbers: Option<Vec<f32>> = numbers.map(|n| n.trim().parse().ok()).collect();
    numbers?.try_into().ok()
}

fn item(words: &[&str]) -> Option<Item> {
    let [kind, number] = words else {
        return (words == ["spawn"]).then_some(Item::Spawn);
    };
    let n: u32 = number.parse().ok()?;
    let id = || u16::try_from(n).ok();
    let i = n as usize;
    Some(Item::Of(match *kind {
        "instance" => At::Thing(n),
        "area" => At::Area(AreaId(id()?)),
        "object" => At::Object(ObjectId(id()?)),
        "spot" => At::Spot(SpotId(id()?)),
        "person" => At::Person(PersonId(id()?)),
        "wall" => At::Wall(i),
        "monsters" => At::Spawner(i),
        "portal" => At::Portal(i),
        "npc" => At::Npc(i),
        "water" => At::Water(i),
        "bridge" => At::Bridge(i),
        _ => return None,
    }))
}

/// The place so many metres along a line. None: behind its end.
fn along(places: &[[f32; 2]], mut far: f32) -> Option<[f32; 2]> {
    for ends in places.windows(2) {
        let way = [ends[1][0] - ends[0][0], ends[1][1] - ends[0][1]];
        let long = way[0].hypot(way[1]);
        if far <= long {
            let part = far / long.max(1e-6);
            return Some([0, 1].map(|i| ends[0][i] + part * way[i]));
        }
        far -= long;
    }
    None
}

impl Act {
    fn parse(text: &str) -> Option<Self> {
        let words: Vec<&str> = text.split_whitespace().collect();
        let (first, rest) = words.split_first()?;
        Some(match *first {
            "camera" => {
                let [x, z, distance, angle, pitch] = numbers(rest)?;
                Self::Camera([x, z], distance, angle, pitch)
            }
            "raise" => Self::Raise(numbers::<1>(rest)?[0]),
            "top" => Self::Top,
            "all" => Self::All,
            "frame" => Self::Frame,
            "hour" => Self::Hour(numbers::<1>(rest)?[0]),
            "choose" => Self::Choose(item(rest)?),
            "also" => Self::Also(item(rest)?),
            "tool" => Self::Tool(match rest {
                ["move"] => Tool::Move,
                ["turn"] => Tool::Turn,
                ["size"] => Tool::Scale,
                _ => return None,
            }),
            "show" | "hide" => Self::Show(rest.join(" "), *first == "show"),
            "ghost" | "place" => {
                let (name, at) = rest.split_first()?;
                let (name, at) = ((*name).to_owned(), numbers(at)?);
                if *first == "ghost" {
                    Self::Ghost(name, at)
                } else {
                    Self::Place(name, at)
                }
            }
            "move" => Self::Move(numbers(rest)?),
            "delete" => Self::Delete,
            "brush" => match rest {
                ["off"] => Self::NoBrush,
                [name @ .., radius, strength, softness] => {
                    Self::Brush(name.join(" "), numbers(&[radius, strength, softness])?)
                }
                _ => return None,
            },
            "stroke" => {
                let (pace, places) = rest.split_first()?;
                let places: Option<Vec<_>> = places.iter().map(|at| numbers(&[at])).collect();
                let places = places.filter(|places| places.len() > 1)?;
                Self::Stroke(places, numbers::<1>(&[pace])?[0])
            }
            "undo" => Self::Undo,
            "redo" => Self::Redo,
            "again" => Self::Again,
            "mouse" => {
                let [x, y] = numbers(rest)?;
                Self::Mouse(pos2(x, y))
            }
            "components" => Self::Components(rest.join(" ")),
            "problems" => Self::Problems,
            "days" => Self::Days,
            "edit" => Self::Edit(rest.join(" ")),
            "tree" => Self::Tree(rest.join(" ")),
            "inspector" => Self::Inspector(numbers::<1>(rest)?[0]),
            "save" => Self::Save,
            "new-map" => Self::NewMap(rest.join(" ")),
            "make" => Self::Make(rest.join(" ")),
            "group" => Self::Group(rest.first()?.parse().ok()?),
            "walk" => match rest {
                [] => Self::Walk(None, None),
                ["off"] => Self::NoWalk,
                [at] => Self::Walk(Some(numbers(&[at])?), None),
                [at, camera @ ..] => Self::Walk(Some(numbers(&[at])?), Some(numbers(camera)?)),
            },
            "hold" => {
                let keys = rest.concat();
                if !keys.chars().all(|key| "wasd".contains(key)) {
                    return None;
                }
                Self::Hold(keys)
            }
            "open" => Self::Open(rest.join(" ")),
            "soon" => Self::Soon(numbers::<1>(rest)?[0] as u32),
            "close" => Self::Close,
            "watch" => Self::Watch(PathBuf::from(rest.join(" "))),
            "wait" => Self::Wait(numbers::<1>(rest)?[0] as u32),
            "measure" => Self::Measure(numbers::<1>(rest)?[0] as u32),
            "fly" => {
                let [by, frames] = rest else {
                    return None;
                };
                Self::Fly(numbers(&[by])?, frames.parse().ok()?)
            }
            "drag" => Self::Drag(numbers::<1>(rest)?[0] as u32),
            _ => return None,
        })
    }
}

impl Script {
    /// The steps are divided by ";". A file with them: "@FILE".
    pub fn parse(text: &str) -> Result<Self, String> {
        let read;
        let text = match text.strip_prefix('@') {
            Some(file) => {
                read =
                    std::fs::read_to_string(Path::new(file)).map_err(|e| format!("{file}: {e}"))?;
                &read
            }
            None => text,
        };
        let steps = text.split([';', '\n']).map(str::trim);
        let acts = steps
            .filter(|step| !step.is_empty())
            .map(|step| Act::parse(step).ok_or_else(|| format!("\"{step}\" is no step for a map")));
        Ok(Self {
            acts: acts.collect::<Result<_, _>>()?,
            wait: 3,
            mouse: None,
            measured: Vec::new(),
            last: None,
            total: 0,
            watch: None,
        })
    }

    pub fn is_done(&self) -> bool {
        self.acts.is_empty() && self.wait == 0
    }

    fn say_measured(&mut self, what: &str) {
        let mut all = std::mem::take(&mut self.measured);
        all.sort_by(f32::total_cmp);
        let mean = all.iter().sum::<f32>() / all.len().max(1) as f32;
        let at = |part: f32| all[((all.len() - 1) as f32 * part) as usize];
        if !all.is_empty() {
            println!(
                "{what}: {} pictures, mean {mean:.1} ms, half below {:.1}, 95 of 100 below \
                 {:.1}, slowest {:.1}",
                all.len(),
                at(0.5),
                at(0.95),
                at(1.0),
            );
        }
        self.last = None;
    }
}

impl Maps {
    /// The next step, unless the scene or the window still needs a moment.
    pub(super) fn run_script(&mut self, ctx: &egui::Context) {
        let Some(mut script) = self.script.take() else {
            return;
        };
        ctx.request_repaint();
        if let Some(mouse) = script.mouse {
            ctx.input_mut(|input| {
                input.events.push(egui::Event::PointerMoved(mouse));
            });
        }
        // What looks at the loading does not wait for its end.
        if let Some(watch) = script.acts.pop_front_if(|act| matches!(act, Act::Watch(_))) {
            self.act(&mut script, watch);
        }
        match script.acts.front_mut() {
            Some(Act::Soon(0)) => {
                script.acts.pop_front();
                if let Some(act) = script.acts.pop_front() {
                    self.act(&mut script, act);
                }
            }
            Some(Act::Soon(pictures)) => {
                *pictures -= 1;
                self.script = Some(script);
                return;
            }
            _ => {}
        }
        if let Some((watch, now)) = script.watch.as_mut().zip(self.loading()) {
            self.pictures.extend(watch.picture(now));
        }
        // What is measured is not interrupted.
        let measures = script.last.is_some()
            || matches!(
                script.acts.front(),
                Some(Act::Stroking(..) | Act::After(..))
            );
        let busy = !measures
            && (self.is_busy()
                || self.store.doing().is_some()
                || self.store.checked.is_none()
                || self.thumbs.as_ref().is_some_and(super::Thumbs::is_drawing));
        if busy {
            script.wait = script.wait.max(4);
        } else if script.wait > 0 {
            script.wait -= 1;
        } else if let Some(act) = script.acts.pop_front() {
            self.act(&mut script, act);
        }
        self.script = Some(script);
    }

    fn component_called(&self, name: &str) -> Option<ids::AssetId> {
        let mut all = self.store.base.components.iter();
        all.find(|c| c.name == name).map(|c| c.id)
    }

    fn act(&mut self, script: &mut Script, act: Act) {
        script.wait = 2;
        let place = |maps: &Self, at: [f32; 2]| {
            let height = maps.stage().map_or(0.0, |s| s.height(at[0], at[1]));
            engine::Vec3::new(at[0], height, at[1])
        };
        match act {
            Act::Camera(at, distance, angle, pitch) => {
                let look_at = place(self, at) + engine::Vec3::Y;
                if let Some(doc) = self.doc_mut() {
                    doc.view = Some(super::View {
                        look_at,
                        distance,
                        angle,
                        pitch,
                        top: None,
                    });
                }
            }
            Act::Raise(by) => {
                if let Some(view) = self.doc_mut().and_then(|doc| doc.view.as_mut()) {
                    view.look_at.y += by;
                }
            }
            Act::Top => self.toggle_top(),
            Act::All => self.frame_map(),
            Act::Frame => self.frame_chosen(),
            Act::Hour(hour) => self.hour = hour,
            Act::Choose(item) => {
                if let Some(doc) = self.doc_mut() {
                    doc.choose(vec![item]);
                }
                self.tree.reveal = Some(item);
            }
            Act::Also(item) => {
                if let Some(doc) = self.doc_mut() {
                    let mut chosen = doc.chosen.clone();
                    chosen.push(item);
                    doc.choose(chosen);
                }
            }
            Act::Tool(tool) => self.tool = tool,
            Act::Show(name, on) if name == "everything" => {
                for (show, ..) in self.show.all() {
                    *show = on;
                }
            }
            Act::Show(name, on) => {
                let mut all = self.show.all().into_iter();
                match all.find(|(_, _, _, short)| *short == name) {
                    Some((show, ..)) => *show = on,
                    None => println!("nothing called {name} can be shown"),
                }
            }
            Act::Ghost(name, at) => match self.component_called(&name) {
                Some(id) => {
                    self.hold_over(id, at, true);
                    self.pointer = Some(place(self, at));
                }
                None => println!("there is no component {name}"),
            },
            Act::Place(name, at) => {
                let id = self.component_called(&name);
                let thing = id.and_then(|id| super::acts::instance(&self.store, id, at, 0.0));
                match thing {
                    Some(thing) => self.place(thing),
                    None => println!("there is no component {name}"),
                }
            }
            Act::Move(by) => self.nudge(by, 0.0),
            Act::Undo => self.run(&Command::Undo),
            Act::Redo => self.run(&Command::Redo),
            Act::Again => {
                if let Some(stage) = self.stages.get_mut(&self.open) {
                    stage.forget();
                }
            }
            Act::NoBrush => self.brushes.mode = None,
            Act::Brush(name, [radius, strength, softness]) => {
                self.hold_brush(&name, radius, strength, softness);
            }
            Act::Stroke(places, pace) => {
                self.begin_stroke(place(self, places[0]), false);
                script.acts.push_front(Act::Stroking(places, pace, 0.0));
            }
            Act::Stroking(places, pace, far) => {
                let now = Instant::now();
                if let Some(last) = script.last.replace(now) {
                    script.measured.push((now - last).as_secs_f32() * 1000.0);
                }
                script.wait = 0;
                match along(&places, far) {
                    Some(at) => {
                        self.pointer = Some(place(self, at));
                        self.stroke_to(at, 1.0 / 60.0);
                        let next = far + 1.0 / pace.max(0.01);
                        script.acts.push_front(Act::Stroking(places, pace, next));
                    }
                    None => {
                        script.say_measured("with the brush");
                        self.finish_change();
                        script.last = Some(Instant::now());
                        script.acts.push_front(Act::After("after the brush", AFTER));
                    }
                }
            }
            Act::Delete => self.delete(),
            Act::Mouse(at) => script.mouse = Some(at),
            Act::Components(search) => {
                self.lower = Lower::Components;
                match self.component_called(&search) {
                    Some(id) => self.shelf.choose(id),
                    None => self.shelf.search_for(&search),
                }
            }
            Act::Problems => self.lower = Lower::Problems,
            Act::Edit(name) => match self.component_called(&name) {
                Some(id) => self.edit = Some(id),
                None => println!("there is no component {name}"),
            },
            Act::Days => self.lower = Lower::Days,
            Act::Tree(search) => self.tree.search_for(&search),
            Act::Inspector(to) => self.inspector.scrolled = Some(to),
            Act::Save => self.run(&Command::Save),
            Act::NewMap(name) => {
                self.dialog = Some(Dialog::New(super::fresh::Dialog::named(&name)));
            }
            Act::Make(name) => self.make_map(&super::fresh::Wish {
                key: super::fresh::key_of(&name),
                name,
                side: 80.0,
                spacing: 0.5,
            }),
            Act::Group(n) => {
                if let Some(doc) = self.doc_mut() {
                    doc.choose(super::acts::with_group(&doc.map, n, None));
                }
                self.tree.reveal = Some(Item::Of(At::Thing(n)));
            }
            Act::Walk(at, camera) => {
                self.start_walk(at);
                if let (Some(walk), Some([angle, pitch, far])) = (&mut self.walk, camera) {
                    let turn = (angle + 180.0).to_radians();
                    walk.camera.set(turn, Some(pitch.to_radians()), Some(far));
                }
            }
            Act::NoWalk => self.stop_walk(),
            Act::Hold(keys) => match &mut self.walk {
                Some(walk) => {
                    walk.scripted = character::controls::Held {
                        forward: keys.contains('w'),
                        back: keys.contains('s'),
                        left: keys.contains('a'),
                        right: keys.contains('d'),
                    }
                }
                None => println!("nobody walks"),
            },
            Act::Wait(frames) => script.wait = frames,
            Act::After(what, left) => {
                script.wait = 0;
                let now = Instant::now();
                if let Some(last) = script.last.replace(now) {
                    script.measured.push((now - last).as_secs_f32() * 1000.0);
                }
                if left > 0 {
                    script.acts.push_front(Act::After(what, left - 1));
                } else {
                    let first = script.measured.iter().take(6);
                    let first: Vec<String> = first.map(|ms| format!("{ms:.1}")).collect();
                    println!("{what}, the first: {}", first.join(" "));
                    script.say_measured(what);
                }
            }
            Act::Watch(folder) => {
                script.watch = Some(Watch {
                    folder,
                    last: ("", false),
                    count: 0,
                });
            }
            // Handled before anything is waited for.
            Act::Soon(_) => {}
            Act::Close => {
                if let Some(path) = self.current_path() {
                    self.discard(&path);
                }
            }
            Act::Open(name) => {
                let path = self.store.maps().join(&name);
                let map = name.strip_suffix(".map").filter(|_| self.is_bench());
                if let Some(map) = map {
                    self.leaves = Some((map.to_owned(), None));
                } else if self.open_path(&path) {
                    self.opened = Some(path);
                } else {
                    println!("there is no {name}");
                }
            }
            Act::Fly([_, _], 0) => {
                script.say_measured("while flying");
            }
            Act::Fly(by, left) => {
                script.wait = 0;
                let now = Instant::now();
                if let Some(last) = script.last.replace(now) {
                    script.measured.push((now - last).as_secs_f32() * 1000.0);
                }
                let step = by.map(|by| by / left as f32);
                if let Some(view) = self.doc_mut().and_then(|doc| doc.view.as_mut()) {
                    view.look_at += engine::Vec3::new(step[0], 0.0, step[1]);
                }
                let rest = [by[0] - step[0], by[1] - step[1]];
                script.acts.push_front(Act::Fly(rest, left - 1));
            }
            Act::Measure(count) | Act::Drag(count) => {
                let drags = matches!(act, Act::Drag(_));
                let now = Instant::now();
                if let Some(last) = script.last.replace(now) {
                    script.measured.push((now - last).as_secs_f32() * 1000.0);
                } else {
                    script.total = count;
                }
                script.wait = 0;
                if drags {
                    self.drag_a_little(script.total, count);
                } else if let Some(walk) = &mut self.walk {
                    walk.camera.yaw += 0.5f32.to_radians();
                } else if let Some(view) = self.doc_mut().and_then(|doc| doc.view.as_mut()) {
                    view.angle = (view.angle + 0.5).rem_euclid(360.0);
                }
                if count > 1 {
                    let next = if drags {
                        Act::Drag(count - 1)
                    } else {
                        Act::Measure(count - 1)
                    };
                    script.acts.push_front(next);
                } else {
                    let what = if drags {
                        "while dragging"
                    } else if self.walk.is_some() {
                        "while walking"
                    } else {
                        "while turning"
                    };
                    script.say_measured(what);
                    self.finish_change();
                    if drags {
                        script.last = Some(Instant::now());
                        script.acts.push_front(Act::After("after dragging", AFTER));
                    }
                }
            }
        }
    }

    /// Takes a brush by what is written on its button.
    fn hold_brush(&mut self, name: &str, radius: f32, strength: f32, softness: f32) {
        use super::brush::{Mode, Paint, Shape};
        let is = |shown: &str| shown.eq_ignore_ascii_case(name);
        if let Some((paint, ..)) = Paint::ALL.into_iter().find(|(_, shown, _)| is(shown)) {
            self.brushes.mode = Some(Mode::Paint);
            self.brushes.paint = paint;
        } else if let Some((shape, ..)) = Shape::ALL.into_iter().find(|(_, shown, _)| is(shown)) {
            self.brushes.mode = Some(Mode::Shape);
            self.brushes.shape = shape;
        } else {
            println!("there is no brush {name}");
        }
        if let Some(tip) = self.brushes.tip() {
            *tip = super::brush::Tip {
                radius,
                strength,
                softness,
            };
        }
    }

    /// Pulls the chosen in a circle, as the handles do.
    fn drag_a_little(&mut self, total: u32, left: u32) {
        let turn = left as f32 / total.max(1) as f32 * std::f32::consts::TAU;
        let by = [turn.sin() * 2.0, 2.0 - turn.cos() * 2.0];
        self.measured_drag(by);
    }

    fn measured_drag(&mut self, by: [f32; 2]) {
        self.gestures = self.gestures.max(1);
        let tag = self.gestures;
        // It counts as held, so that nothing settles in between.
        self.drag.get_or_insert(super::view::Drag::Orbit);
        if let Some(doc) = self.doc_mut() {
            let chosen = doc.chosen.clone();
            doc.since_start(tag, |map| {
                super::shapes::change(map, &chosen, |entry| super::shapes::move_entry(entry, by))
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_are_read() {
        let script = Script::parse(
            "camera 0,-3 60 30 45; choose instance 45;hour 18.5; brush no grass 2 1 0.5; \
             stroke 4 0,0 3,0",
        )
        .unwrap();
        assert_eq!(
            script.acts,
            [
                Act::Camera([0.0, -3.0], 60.0, 30.0, 45.0),
                Act::Choose(Item::Of(At::Thing(45))),
                Act::Hour(18.5),
                Act::Brush("no grass".to_owned(), [2.0, 1.0, 0.5]),
                Act::Stroke(vec![[0.0, 0.0], [3.0, 0.0]], 4.0),
            ]
        );
        let walk = Script::parse("walk; walk 1,2; walk 1,2 90 30 8; hold wd; hold; walk off");
        assert_eq!(
            walk.unwrap().acts,
            [
                Act::Walk(None, None),
                Act::Walk(Some([1.0, 2.0]), None),
                Act::Walk(Some([1.0, 2.0]), Some([90.0, 30.0, 8.0])),
                Act::Hold("wd".to_owned()),
                Act::Hold(String::new()),
                Act::NoWalk,
            ]
        );
        for wrong in ["camera 1", "choose cat 3", "dance", "hold x", "walk 1"] {
            assert!(Script::parse(wrong).is_err());
        }
    }
}
