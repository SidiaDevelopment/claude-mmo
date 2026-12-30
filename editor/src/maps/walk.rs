//! Walking a map from the ground as in the game, without a server: the steps, the camera
//! and the body are those of the crate `character`, and what blocks is worked out from the
//! map as it is in the editor now.
//!
//! The view for editing, what is chosen and the tools are left alone meanwhile, so that
//! all is as before when it ends.

use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::Duration;

use assets::{load, Assets, Files};
use character::body::{self, standing, PlayerModel, STRIDE};
use character::camera::{raised, visible_part, Around, Build, CameraOptions, OrbitCamera};
use character::controls::{Held, ORBIT_SPEED};
use character::motion::{turned, Motion};
use character::steps::{heading, to_glam, to_wire, Steps};
use collision::{CollisionWorld, Touch};
use engine::egui::{self, pos2, vec2, Align2, Color32, FontId, Key, Modifiers, PointerButton};
use engine::egui::{MouseWheelUnit, Rect, Ui};
use engine::{Color, Context, FixedTimestep, Vec2, Vec3};
use gamedata::map::file::MapFile;
use gamedata::map::pictures::Pictures;
use gamedata::map::place::Blocker;
use gamedata::map::problem::At;
use gamedata::{MapDef, Obstacle};
use protocol::{TICK_DT, TICK_HZ};
use scenery::land::Land;

use super::camera::{in_room, Lens};
use super::doc::{Doc, Item};
use super::lines::Lines;
use super::overlay::{self, Overlays, CHOSEN};
use super::shapes::{self, Place};
use super::stage::Stage;
use super::{names, view, Maps};
use crate::shell::BAD;

/// Until its model is read, and for tests.
const BUILD: Build = Build {
    stature: 1.83,
    neck: 1.45,
    face: 1.66,
};
/// More than so many steps are not caught up after something took long.
const MOST_STEPS: u32 = 5;
/// How long the window works in one frame for the thread that reads the model.
const READING: Duration = Duration::from_millis(2);
/// Seconds between two pictures of a script, however long they take.
const SCRIPTED: f32 = 1.0 / 60.0;
/// Pixels of a wheel without steps that count as one line, as in the game.
const LINE: f32 = 40.0;

/// Whose obstacle it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Owner {
    Thing(u32),
    /// By its place in the list.
    Wall(usize),
}

/// So far around the character what blocks is worked out, in metres: of a large map that is
/// quick enough to be done again on the way.
const AROUND: f32 = 160.0;
/// So far from the middle of that it is done again.
const ONWARDS: f32 = 90.0;

/// What blocks, for one state of the map.
struct Ground {
    /// The middle of the part of the map that this is about. None: it is about all of it.
    middle: Option<Place>,
    /// The state that this is about.
    map: Arc<MapFile>,
    pictures: Pictures,
    collision: CollisionWorld,
    /// The obstacles for the camera.
    raised: Vec<Obstacle>,
    /// Of each obstacle.
    owners: Vec<Owner>,
}

/// What [`Ground`] is worked out from, which takes a moment.
struct Plan {
    middle: Option<Place>,
    map: Arc<MapFile>,
    pictures: Pictures,
    def: MapDef,
    owners: Vec<Owner>,
}

impl Plan {
    /// `at`: where the character is.
    fn of(doc: &Doc, stage: &Stage, at: Place) -> Self {
        let whole = &stage.def;
        let is_large = (0..2).any(|i| whole.max[i] - whole.min[i] > 3.0 * AROUND);
        let middle = is_large.then_some(at);
        let is_near = |blocker: &Blocker| {
            let (center, reach) = match &blocker.obstacle {
                Obstacle::Box {
                    center,
                    half_extents: [x, z],
                    ..
                } => (center, x.hypot(*z)),
                Obstacle::Cylinder { center, radius, .. } => (center, *radius),
            };
            middle.is_none_or(|at| (0..2).all(|i| (center[i] - at[i]).abs() < AROUND + reach))
        };
        let hard = stage.blockers.iter().filter(|blocker| !blocker.soft);
        let hard: Vec<&Blocker> = hard.filter(|blocker| is_near(blocker)).collect();
        let part = middle.map(|at| MapDef {
            min: [0, 1].map(|i| whole.min[i].max(at[i] - AROUND)),
            max: [0, 1].map(|i| whole.max[i].min(at[i] + AROUND)),
            obstacle: hard.iter().map(|b| b.obstacle.clone()).collect(),
            ..whole.clone()
        });
        Self {
            middle,
            map: doc.map.clone(),
            pictures: doc.ground.clone(),
            def: part.unwrap_or_else(|| whole.clone()),
            owners: hard.iter().map(|b| owner(&doc.map, b)).collect(),
        }
    }

    fn ground(self) -> Ground {
        let collision = CollisionWorld::new(&self.def);
        Ground {
            middle: self.middle,
            map: self.map,
            pictures: self.pictures,
            raised: raised(&self.def.obstacle, &collision),
            collision,
            owners: self.owners,
        }
    }
}

impl Ground {
    fn is_around(&self, at: Vec3) -> bool {
        self.middle
            .is_none_or(|middle| (at.x - middle[0]).hypot(at.z - middle[1]) < ONWARDS)
    }

    fn is_of(&self, doc: &Doc) -> bool {
        Arc::ptr_eq(&self.map, &doc.map) && self.pictures.is(&doc.ground)
    }
}

fn owner(map: &MapFile, blocker: &Blocker) -> Owner {
    if let Some(n) = blocker.thing {
        return Owner::Thing(n);
    }
    let (Obstacle::Box { center, .. } | Obstacle::Cylinder { center, .. }) = &blocker.obstacle;
    let mut walls = map.walls.iter();
    let place = walls.position(|wall| !wall.is_soft() && wall.center() == *center);
    Owner::Wall(place.unwrap_or_default())
}

pub(super) struct Walk {
    ground: Ground,
    /// A thread works out the next one.
    next: Option<Receiver<Ground>>,
    /// Components were changed outside of the editor: the ground may be another one.
    pub stale: bool,
    steps: Steps,
    clock: FixedTimestep,
    pub camera: OrbitCamera,
    /// Where it is in this picture.
    drawn: Vec3,
    /// The direction (x, z) of the newest step.
    dir: [f32; 2],
    pub touched: Option<Touch>,
    keys: Vec<Key>,
    /// By a script, instead of keys.
    pub scripted: Held,
    /// The right mouse button went down in the scene.
    turning: bool,
    /// How far the mouse itself moved, which goes on while the cursor is held. None
    /// without a window.
    mouse: Option<Vec2>,
    frame: u64,
    /// Seconds since the picture before.
    seconds: f32,
    motion: Option<Motion>,
    yaw: f32,
    #[cfg(test)]
    pub inputs: Vec<[f32; 2]>,
}

impl Walk {
    fn let_go(&mut self) {
        self.keys.clear();
        self.turning = false;
    }

    fn held(&self) -> Held {
        let any = |a, b| self.keys.contains(&a) || self.keys.contains(&b);
        Held {
            forward: self.scripted.forward || any(Key::W, Key::ArrowUp),
            back: self.scripted.back || any(Key::S, Key::ArrowDown),
            left: self.scripted.left || any(Key::A, Key::ArrowLeft),
            right: self.scripted.right || any(Key::D, Key::ArrowRight),
        }
    }

    fn go_on(&mut self, seconds: f32) {
        self.seconds = seconds;
        let time = Duration::from_secs_f32(seconds.max(0.0));
        for _ in 0..self.clock.advance(time) {
            let dir = self.camera.to_world(self.held().movement());
            let yaw = heading(dir).unwrap_or(self.steps.yaw());
            self.steps.step(&self.ground.collision, dir, yaw);
            self.dir = dir;
            #[cfg(test)]
            self.inputs.push(dir);
        }
        let at = to_wire(self.steps.position());
        let radius = self.steps.radius();
        self.touched = self.ground.collision.touched(at, self.dir, radius);
        self.drawn = self.steps.between(self.clock.alpha());
    }

    fn look(&mut self, build: Build, room: &crate::effects::Room) -> engine::Camera {
        let collision = &self.ground.collision;
        let around = Around {
            obstacles: &self.ground.raised,
            ground: &|x, z| collision.height_at(x, z),
            build,
        };
        let options = CameraOptions::default();
        let camera = self
            .camera
            .place(self.drawn, &options, &around, self.seconds);
        in_room(camera, room)
    }

    /// After the newest step.
    pub fn position(&self) -> Vec3 {
        self.steps.position()
    }

    /// Where the character is drawn.
    pub fn drawn(&self) -> Vec3 {
        self.drawn
    }

    /// Metres per second over the ground, as the newest step was.
    pub fn speed(&self) -> f32 {
        let (now, before) = (self.steps.position(), self.steps.previous());
        (now.x - before.x).hypot(now.z - before.z) / TICK_DT
    }

    pub fn draw(&mut self, ctx: &mut Context, land: &Land, player: &PlayerModel) {
        self.yaw = turned(self.yaw, self.steps.yaw(), self.seconds);
        let at = self.drawn;
        ctx.set_grass_pushers([(at, body::IN_GRASS)]);
        let Some(whole) = player.whole.get() else {
            return;
        };
        let motion = self
            .motion
            .get_or_insert_with(|| Motion::new(&whole, at, 0, false));
        motion.advance(STRIDE, at, false, 0, self.seconds);
        let part = visible_part(ctx.camera().position, at, player.build.stature);
        if let Some(model) = player.shown(part) {
            let place = standing(land, at, self.yaw, Vec2::ZERO);
            ctx.draw_animated(&model, motion.animator(), place, Color::WHITE);
        }
    }
}

impl Maps {
    /// Where one begins to walk: at what is chosen, or in the middle of the view.
    fn walk_from(&self) -> Place {
        let chosen = self.doc().zip(self.stage()).and_then(|(doc, stage)| {
            let places = doc.chosen.iter().filter_map(|item| match item {
                Item::Spawn => Some(doc.map.spawn.at),
                Item::Of(at) => overlay::place_of(stage, &doc.map.entry(*at)?),
            });
            shapes::middle(places)
        });
        if let Some(at) = chosen {
            return at;
        }
        let looked_at = || self.doc().and_then(|doc| doc.view).map(|view| view.look_at);
        let at = self.ground_in_middle().or_else(looked_at);
        at.map_or([0.0; 2], |at| [at.x, at.z])
    }

    pub(super) fn toggle_walk(&mut self) {
        if self.walk.is_some() {
            self.stop_walk();
        } else {
            self.start_walk(None);
        }
    }

    /// `at`: instead of the place that follows from the view.
    pub(super) fn start_walk(&mut self, at: Option<Place>) {
        if self.is_bench() {
            return;
        }
        // It is the map as it is now: nothing is half done or only held over it.
        self.finish_change();
        self.ghost = None;
        self.now();
        let at = at.unwrap_or_else(|| self.walk_from());
        let player = &self.store.base.data.game.player;
        let (speed, radius) = (player.move_speed, player.radius);
        let Some((doc, stage)) = self.doc().zip(self.stage()) else {
            return;
        };
        let ground = Plan::of(doc, stage, at).ground();
        let there = ground.collision.ground_at(at);
        let Some(place) = ground.collision.nearest_free(there, radius) else {
            self.note = "There is no room to stand on this map.".to_owned();
            return;
        };
        let place = to_glam(place);
        let angle = doc
            .view
            .map_or(0.0, |view| view.top.map_or(view.angle, |(angle, _)| angle));
        // The eye of the view looks back to where its angle points.
        let yaw = (angle + 180.0).to_radians();
        self.hover = view::Hover::default();
        self.pointer = None;
        self.walk = Some(Box::new(Walk {
            ground,
            next: None,
            stale: false,
            steps: Steps::new(place, yaw, speed, radius),
            clock: FixedTimestep::new(f64::from(TICK_HZ), MOST_STEPS),
            camera: OrbitCamera::new(yaw),
            drawn: place,
            dir: [0.0; 2],
            touched: None,
            keys: Vec::new(),
            scripted: Held::default(),
            turning: false,
            mouse: None,
            frame: 0,
            seconds: 0.0,
            motion: None,
            yaw,
            #[cfg(test)]
            inputs: Vec::new(),
        }));
    }

    pub(super) fn stop_walk(&mut self) {
        if self.walk.take().is_some() {
            // The next picture is that of the view again.
            self.look_from_here();
        }
    }

    /// What the character stands on is that of the map now, also after its file was read
    /// again.
    fn follow_ground(&mut self) {
        if let Some(walk) = &mut self.walk {
            match walk.next.as_ref().map(Receiver::try_recv) {
                Some(Ok(ground)) => {
                    walk.ground = ground;
                    walk.next = None;
                }
                Some(Err(TryRecvError::Empty)) => return,
                Some(Err(TryRecvError::Disconnected)) => walk.next = None,
                None => {}
            }
        }
        let Some((doc, stage)) = self.doc().zip(self.stage()) else {
            return;
        };
        let fits = |walk: &Walk| {
            !walk.stale && walk.ground.is_of(doc) && walk.ground.is_around(walk.position())
        };
        // Until it is worked out one goes on over what was there before.
        let Some(walk) = self.walk.as_ref().filter(|walk| !fits(walk)) else {
            return;
        };
        if !stage.is_exact(doc) {
            return;
        }
        let at = walk.position();
        let plan = Plan::of(doc, stage, [at.x, at.z]);
        if let Some(walk) = &mut self.walk {
            walk.stale = false;
            if plan.middle.is_none() {
                walk.ground = plan.ground();
                return;
            }
            let (give, take) = channel();
            // Nobody waits for it any more if the walk is over.
            std::thread::spawn(move || drop(give.send(plan.ground())));
            walk.next = Some(take);
        }
    }

    /// The keys while walking.
    pub(super) fn walk_keys(&mut self, ctx: &egui::Context) {
        let Some(walk) = &mut self.walk else {
            return;
        };
        let frame = ctx.cumulative_frame_nr();
        // Another workspace was shown: keys may have been let go there.
        if std::mem::replace(&mut walk.frame, frame) + 1 < frame || !ctx.input(|i| i.focused) {
            walk.let_go();
        }
        if ctx.text_edit_focused() {
            walk.let_go();
            return;
        }
        // The arrows are for walking, not for the slider that was clicked last.
        if let Some(id) = ctx.memory(|memory| memory.focused()) {
            ctx.memory_mut(|memory| memory.surrender_focus(id));
        }
        for event in ctx.input(|input| input.events.clone()) {
            let egui::Event::Key {
                key,
                physical_key,
                pressed,
                modifiers,
                ..
            } = event
            else {
                continue;
            };
            // By their place on the keyboard, as in the game.
            let key = physical_key.unwrap_or(key);
            walk.keys.retain(|held| *held != key);
            if pressed && !modifiers.command {
                walk.keys.push(key);
            }
        }
        let pressed = |modifiers, key| ctx.input_mut(|input| input.consume_key(modifiers, key));
        if pressed(Modifiers::COMMAND, Key::S) {
            self.save_open();
        }
        let stop = pressed(Modifiers::NONE, Key::P);
        if pressed(Modifiers::NONE, Key::Escape) || stop {
            self.stop_walk();
        }
    }

    /// Keys do nothing while something is asked.
    pub(super) fn walk_waits(&mut self) {
        if let Some(walk) = &mut self.walk {
            walk.let_go();
        }
    }

    /// Reads the mouse itself, and holds the cursor while the camera is turned.
    pub(super) fn prepare_walk(&mut self, ctx: &mut Context) {
        let turning = self.walk.as_ref().is_some_and(|walk| walk.turning);
        ctx.set_cursor_captured(turning);
        self.read_player(ctx);
        let Some(walk) = &mut self.walk else {
            return;
        };
        walk.mouse = Some(ctx.input().mouse_delta());
    }

    /// The model of who walks is read by a thread, as soon as a map is there: then it is
    /// there when somebody begins to walk.
    fn read_player(&mut self, ctx: &Context) {
        let (None, false, Some(assets)) = (&self.player, self.no_player, &self.assets) else {
            return;
        };
        let Some(coming) = &self.player_comes else {
            let is_there = self
                .stage()
                .is_some_and(|stage| !stage.is_busy(true, false));
            if self.walk.is_some() || is_there && !self.is_bench() {
                let files = Files::new(assets);
                self.player_comes = Some(load(move |gpu| Ok(PlayerModel::make(gpu, &files)?)));
            }
            return;
        };
        let Some(made) = coming.serve(ctx, Some(READING)) else {
            return;
        };
        self.player_comes = None;
        let model = made.and_then(|made| Ok(PlayerModel::of(made, &Assets::new(assets))?));
        match model {
            Ok(model) => self.player = Some(model),
            Err(error) => {
                self.no_player = true;
                self.note = format!("The character cannot be drawn: {error:#}");
            }
        }
    }

    /// The scene while somebody walks in it.
    pub(super) fn walk_on(&mut self, ui: &mut Ui, response: &egui::Response, rect: Rect) {
        self.follow_ground();
        let scripted = self.script.is_some();
        let (room, build) = (
            self.room,
            self.player.as_ref().map_or(BUILD, |model| model.build),
        );
        let Some(walk) = &mut self.walk else {
            return;
        };
        let held = response.is_pointer_button_down_on();
        let down = ui.input(|i| i.focused && i.pointer.button_down(PointerButton::Secondary));
        walk.turning = held && down;
        let (moved, scale) = ui.input(|i| (i.pointer.delta(), i.pixels_per_point()));
        let moved = walk.mouse.take().unwrap_or(Vec2::new(moved.x, moved.y));
        let orbit = if walk.turning { moved } else { Vec2::ZERO };
        let scroll = if response.contains_pointer() {
            ui.input(|i| i.events.iter().map(|event| wheel(event, scale)).sum())
        } else {
            0.0
        };
        let options = CameraOptions::default();
        walk.camera.control(orbit * ORBIT_SPEED, scroll, &options);
        let seconds = if scripted {
            SCRIPTED
        } else {
            ui.input(|i| i.unstable_dt)
        };
        walk.go_on(seconds);
        self.lens = Lens::new(walk.look(build, &room), &room);
        ui.ctx().request_repaint();

        let painter = ui.painter_at(rect);
        if self.show.blocks {
            self.walk_overlay(&painter, rect);
        }
        self.messages(ui, &painter, rect);
        self.read_out(&painter, rect);
        // Seen from the corner of the eye: this is not the view for editing.
        let line = egui::Stroke::new(2.0, CHOSEN);
        painter.rect_stroke(rect, 0.0, line, egui::StrokeKind::Inside);
    }

    /// What blocks, and nothing that could be chosen.
    fn walk_overlay(&self, painter: &egui::Painter, rect: Rect) {
        let Some((doc, stage)) = self.doc().zip(self.stage()) else {
            return;
        };
        let mut show = Overlays::default();
        for (on, ..) in show.all() {
            *on = false;
        }
        show.blocks = true;
        let view = overlay::View {
            store: &self.store,
            map: &doc.map,
            stage,
            show: &show,
            chosen: &[],
            walkers: None,
            folk: Vec::new(),
            grid: self.snap.grid,
        };
        let mut lines = Lines::new(&self.lens, rect.expand(20.0));
        view.draw(&mut lines);
        // The invisible walls have signs in the view for editing only.
        lines.paint(painter);
    }

    /// The name of what holds the character up.
    pub(super) fn blocked_by(&self) -> Option<String> {
        let (walk, doc) = (self.walk.as_ref()?, self.doc()?);
        Some(match walk.touched? {
            Touch::Obstacle(i) => match walk.ground.owners.get(i)? {
                Owner::Thing(n) => {
                    let item = Item::Of(At::Thing(*n));
                    let name = names::item(&self.store, &doc.map, item);
                    format!("{name} (number {n})")
                }
                Owner::Wall(i) => format!("Invisible wall {}", i + 1),
            },
            Touch::Slope => "Ground that is too steep".to_owned(),
            Touch::Water => "Water that is too deep".to_owned(),
            Touch::Border => "The edge of the map".to_owned(),
        })
    }

    fn read_out(&self, painter: &egui::Painter, rect: Rect) {
        let Some(walk) = &self.walk else {
            return;
        };
        let at = walk.position();
        let blocked = self.blocked_by();
        let light = Color32::from_gray(235);
        let rows = [
            ("Place", format!("{:.1}, {:.1}", at.x, at.z), light),
            ("Height", format!("{:.2} m", at.y), light),
            ("Speed", format!("{:.1} m/s", walk.speed()), light),
            match blocked {
                Some(name) => ("Blocked by", name, BAD),
                None => ("Blocked by", "\u{2013}".to_owned(), light),
            },
        ];
        let font = FontId::proportional(13.5);
        let texts = rows.map(|(title, value, color)| {
            let value = painter.layout_no_wrap(value, font.clone(), color);
            (title, value, color)
        });
        let wide = texts
            .iter()
            .map(|(_, v, _)| v.size().x)
            .fold(90.0, f32::max);
        let (row, side) = (20.0, 12.0);
        let corner = rect.min + vec2(14.0, 14.0);
        let size = vec2(84.0 + wide + side * 2.0, row * 4.0 + 14.0);
        let back = Color32::from_black_alpha(175);
        painter.rect_filled(Rect::from_min_size(corner, size), 5.0, back);
        for (i, (title, value, color)) in texts.into_iter().enumerate() {
            let y = corner.y + 7.0 + row * (i as f32 + 0.5);
            let left = corner.x + side;
            let grey = Color32::from_gray(165);
            painter.text(
                pos2(left, y),
                Align2::LEFT_CENTER,
                title,
                font.clone(),
                grey,
            );
            let at = pos2(left + 84.0, y - value.size().y * 0.5);
            painter.galley(at, value, color);
        }
    }

    pub(super) fn walk_button(&mut self, ui: &mut Ui) {
        let button = egui::Button::new("Walk").selected(self.walk.is_some());
        let button = ui.add(button.min_size(vec2(52.0, 24.0)));
        if button.on_hover_text("Key P").clicked() {
            self.toggle_walk();
        }
    }
}

/// Lines that the wheel was turned.
fn wheel(event: &egui::Event, scale: f32) -> f32 {
    match event {
        egui::Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta,
            ..
        } => delta.y * scale / LINE,
        egui::Event::MouseWheel { delta, .. } => delta.y,
        _ => 0.0,
    }
}
