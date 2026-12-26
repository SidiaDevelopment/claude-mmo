//! The running client: which screen is shown, and how network, game state,
//! input, drawing and UI work together. Everything a player can do goes
//! through [`Client::perform`], whether it comes from a button, a key or a
//! script.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Context as _;
use engine::{egui, CloudQuality, Context, KeyCode, Vec2, Vec3};
use gamedata::GameData;
use netclient::Event;
use protocol::{
    ChatChannel, ClientMsg, EnteredWorld, EntityId, LeaveReason, MapId, ServerMsg, TALK_RANGE,
};
use scenery::atmosphere::{Look, SkyTuning};
use scenery::clock::WorldTime;
use scenery::grass::GrassOptions;
use scenery::props::Props;
use scenery::scene::{Sceneries, Scenery};
use scenery::weather::{Control, Place, Shown};

use crate::account::SavedAccount;
use crate::controls::{Controls, Injected, IN_MENU, WHILE_LEAVING};
use crate::fps::FpsCounter;
use crate::game::cues::{Cue, Sound};
use crate::game::entities::Kind;
use crate::game::inventory::Potion;
use crate::game::log::Tone;
use crate::game::talk::Conversation;
use crate::game::{Destination, World};
use crate::hearing::{self, Hearing};
use crate::net::{Mode, NetEvent, Network};
use crate::performance::Performance;
use crate::preferences::{Preferences, PreferencesFile};
use crate::social::{Channel, Social};
use crate::sound::{Around, Sounds};
use crate::text;
use crate::ui::characters::{CharacterScreen, Waiting};
use crate::ui::hud::{self, Status};
use crate::ui::login::LoginScreen;
use crate::ui::menu::{Display, Graphics, GraphicsInUse, Settings};
use crate::ui::performance::{PerformanceWindow, Sources};
use crate::ui::{self, theme, Action, Dock, Panels};
use crate::view::actors::{Actors, Models};
use crate::view::backdrop::Backdrop;
use crate::view::camera::{Around as CameraAround, CameraOptions, OrbitCamera, Stage};
use crate::view::nameplates::Nameplates;
use crate::view::picking;
use crate::view::townsfolk;
use crate::view::vfx::Vfx;

/// Seconds after a conversation in which its keys do nothing else.
const KEYS_AFTER_TALK: f64 = 0.4;

/// Everything that exists only while a character is in the world.
pub struct InGame {
    pub world: World,
    pub camera: OrbitCamera,
    pub panels: Panels,
    scenery: Rc<Scenery>,
    hearing: Rc<Hearing>,
    actors: Actors,
    nameplates: Nameplates,
    /// Nameplates are not drawn.
    nameless: bool,
    /// Movement keys of the last frame, applied in the fixed steps.
    movement: Vec2,
    /// Until then the keys that a conversation uses do nothing else.
    talked_until: f64,
}

pub enum Screen {
    Login,
    Characters,
    InGame(Box<InGame>),
}

pub struct Client {
    pub data: Arc<GameData>,
    /// Where it was read from, for stories that change.
    data_dir: PathBuf,
    pub network: Network,
    pub screen: Screen,
    pub login: LoginScreen,
    pub characters: CharacterScreen,
    pub models: Models,
    pub sounds: Sounds,
    pub social: Social,
    /// Input from a script.
    pub injected: Injected,
    /// Direction (x, z) a script walks in, instead of the movement keys.
    pub autopilot: Option<[f32; 2]>,
    /// A text field had the keyboard at the end of the last frame.
    typing: bool,
    /// The player has quit: this frame is the last one.
    pub quitting: bool,
    /// Character of a saved login, to enter with when the list first arrives.
    enter_as: Option<String>,
    fps: FpsCounter,
    pub display: Display,
    pub graphics: Graphics,
    /// Every pass is timed, as with the performance window, but without showing it.
    pub measuring: bool,
    /// Only the world is drawn: no names, bars or windows.
    pub interface_hidden: bool,
    /// See [`GrassOptions`].
    pub wind_time: Option<f64>,
    graphics_in_use: GraphicsInUse,
    performance: Performance,
    performance_window: PerformanceWindow,
    /// The sky window is open (F4).
    sky_window: bool,
    sky: SkyTuning,
    pub weather: Control,
    /// Spent on the user interface in the last frame.
    ui_time: Duration,
    pub camera_options: CameraOptions,
    preferences: PreferencesFile,
    backdrop: Backdrop,
    sceneries: Sceneries,
    /// What is heard on each of the maps.
    hearing: HashMap<MapId, Rc<Hearing>>,
    /// Effects from `assets/vfx`, and what of them is playing.
    pub vfx: Vfx,
}

impl Client {
    pub fn new(
        ctx: &Context,
        (data, data_dir): (Arc<GameData>, PathBuf),
        assets: &Path,
        network: Network,
        preferences: PreferencesFile,
    ) -> anyhow::Result<Self> {
        theme::apply(&ctx.egui());
        let chosen = preferences.preferences();
        let mut sounds = Sounds::load(ctx, assets).context("loading the sounds")?;
        sounds.muted = chosen.muted;
        sounds.music = chosen.music;
        sounds.effects = chosen.effects;
        let props = Props::load(ctx, assets).context("loading the world")?;
        let people = data.people.iter();
        let sitting = people.map(|people| (people.id, townsfolk::sitting(people)));
        let mut sceneries = Sceneries::new(props, sitting.collect());
        let backdrop = Backdrop::new(ctx, &mut sceneries, &data)?;
        // Now rather than when somebody walks through a portal.
        let mut hearing = HashMap::new();
        for map in &data.maps {
            let scenery = sceneries.get(ctx, map)?;
            hearing.insert(map.id, Rc::new(Hearing::new(map, &scenery)));
        }
        Ok(Self {
            models: Models::load(ctx, assets, &data).context("loading the models")?,
            sounds,
            backdrop,
            hearing,
            data,
            data_dir,
            network,
            screen: Screen::Login,
            login: LoginScreen::default(),
            characters: CharacterScreen::default(),
            social: Social::default(),
            injected: Injected::default(),
            autopilot: None,
            typing: false,
            quitting: false,
            enter_as: None,
            fps: FpsCounter::default(),
            display: chosen.display,
            graphics: chosen.graphics,
            measuring: false,
            interface_hidden: false,
            wind_time: None,
            graphics_in_use: GraphicsInUse::new(chosen.graphics.interface, ctx.display_info()),
            performance: Performance::default(),
            performance_window: PerformanceWindow::default(),
            sky_window: false,
            sky: SkyTuning::default(),
            weather: Control::default(),
            ui_time: Duration::ZERO,
            camera_options: chosen.camera,
            preferences,
            sceneries,
            vfx: Vfx::load(ctx, assets),
        })
    }

    /// Call when the client has closed, for a change of the last moment.
    pub fn save_preferences(&mut self) {
        self.preferences.save();
    }

    /// Logs in with a saved login. This happens only once: after that the player
    /// is asked, also after a logout.
    pub fn use_account(&mut self, account: Result<SavedAccount, String>) {
        let account = match account {
            Ok(account) => account,
            Err(why) => {
                tracing::error!("{why}");
                self.login.message = Some(why);
                return;
            }
        };
        // Stays filled in if the login fails.
        self.login.fill(&account.user, &account.password);
        self.enter_as = account.character;
        self.network
            .start(&account.user, &account.password, Mode::LogIn);
    }

    pub fn in_game(&self) -> Option<&InGame> {
        match &self.screen {
            Screen::InGame(game) => Some(game),
            _ => None,
        }
    }

    pub fn in_game_mut(&mut self) -> Option<&mut InGame> {
        match &mut self.screen {
            Screen::InGame(game) => Some(game),
            _ => None,
        }
    }

    pub fn fixed_update(&mut self, ctx: &mut Context) {
        // First, so that the step builds on the newest acknowledgement.
        self.network.tick();
        self.receive(ctx);
        let autopilot = self.autopilot;
        if let Screen::InGame(game) = &mut self.screen {
            let dir = autopilot.unwrap_or_else(|| game.camera.to_world(game.movement));
            let inputs = game.world.step(dir);
            if !inputs.is_empty() {
                self.network.send_moves(&inputs);
            }
        }
    }

    pub fn frame(&mut self, ctx: &mut Context) {
        self.receive(ctx);
        let now = ctx.elapsed();
        // The effects leave the clock of the particles where their last frame
        // was; chimneys, fires and blows of this frame begin now.
        ctx.set_particle_time(Some(now));
        self.fps.frame(now);
        self.performance.frame(
            ctx.frame_dt(),
            ctx.cpu_times(),
            self.ui_time,
            &ctx.render_stats(),
        );
        let shown = self.weather(ctx, now);
        let grass = GrassOptions {
            level: self.graphics.grass,
            wind_time: self.wind_time,
            scene: self.graphics.scene,
            sky: self.sky,
            weather: shown,
            world_time: self.world_time(now),
        };
        let ui_began;
        let egui = ctx.egui();
        theme::fit(&egui);
        let mut actions = Vec::new();
        let mut cues = Vec::new();
        let mut ears = None;
        match &mut self.screen {
            Screen::Login => {
                self.backdrop.show(ctx, grass);
                self.vfx.outside_the_world(ctx, now);
                ui_began = Instant::now();
                actions.extend(self.login.show(&egui, self.network.progress()));
            }
            Screen::Characters => {
                self.backdrop.show(ctx, grass);
                self.vfx.outside_the_world(ctx, now);
                ui_began = Instant::now();
                actions.extend(self.characters.show(&egui, &self.data));
            }
            Screen::InGame(game) => {
                let only = if game.world.leaving.is_some() {
                    Some(WHILE_LEAVING)
                } else {
                    game.panels.menu.map(|_| IN_MENU)
                };
                if only.is_some() || !egui.text_edit_focused() {
                    // Tab selects monsters here; it must not walk through
                    // buttons. And nobody writes behind the menu.
                    egui.memory_mut(|m| {
                        if let Some(id) = m.focused() {
                            m.surrender_focus(id);
                        }
                    });
                }
                let controls =
                    Controls::read(ctx, &mut self.injected, self.typing && only.is_none(), only);
                if controls.pressed(KeyCode::KeyM) {
                    self.sounds.muted = !self.sounds.muted;
                    let state = if self.sounds.muted { "off" } else { "on" };
                    let line = format!("Sound {state}.");
                    game.world.log.add(Tone::Info, line, now);
                }
                self.social.expire(now);
                game.nameless = self.interface_hidden;
                game.frame(
                    ctx,
                    (&self.models, &mut self.vfx),
                    &self.camera_options,
                    grass,
                    &controls,
                    &mut actions,
                );
                ui_began = Instant::now();
                if controls.pressed(KeyCode::F3) {
                    self.display.performance = !self.display.performance;
                }
                if controls.pressed(KeyCode::F4) {
                    self.sky_window = !self.sky_window;
                }
                let status = Status {
                    dock: game.panels.dock,
                    ping: self.network.ping(),
                    fps: self.fps.average().filter(|_| self.display.show_fps),
                    quests: self.display.quest_tracker,
                };
                if !self.interface_hidden && !game.panels.only_options(&game.world) {
                    hud::show(&egui, &game.world, &self.social, &status, now, &mut actions);
                }
                if !self.interface_hidden {
                    let lighting = self.graphics.scene.lighting;
                    game.panels.draw(
                        &egui,
                        &game.world,
                        &self.social,
                        &mut Settings {
                            sounds: &mut self.sounds,
                            display: &mut self.display,
                            camera: &mut self.camera_options,
                            graphics: &mut self.graphics,
                            graphics_in_use: &self.graphics_in_use,
                        },
                        now,
                        &mut actions,
                    );
                    self.graphics.scene.follow_lighting(lighting);
                }
                cues = game.world.take_cues();
                let forward = game.camera.to_world(Vec2::Y);
                let forward = Vec3::new(forward[0], 0.0, forward[1]);
                ears = Some((game.world.own_drawn, forward));
            }
        }
        self.typing = egui.text_edit_focused();
        if !matches!(self.screen, Screen::InGame(_)) {
            ctx.set_cursor_captured(false);
            if ctx.input().key_pressed(KeyCode::F3) {
                self.display.performance = !self.display.performance;
            }
            if ctx.input().key_pressed(KeyCode::F4) {
                self.sky_window = !self.sky_window;
            }
        }
        self.show_performance(ctx, now);
        if self.sky_window {
            let thick = self.graphics.scene.clouds != CloudQuality::Off;
            let look = self
                .in_game()
                .map(|game| Look::of(&game.world.map.scene.look));
            let look = look.unwrap_or_else(|| Look::of(&Default::default()));
            let own = look.cloud_cover(thick);
            let weather = &mut self.weather.window;
            ui::sky::show(&egui, &mut self.sky_window, &mut self.sky, own, weather);
        }
        if self.weather.window {
            let place = match &self.screen {
                Screen::InGame(game) => Some(game.place(now)),
                _ => None,
            };
            let options = &mut self.graphics.scene;
            ui::weather::show(&egui, &mut self.weather, options, place, now);
        }
        self.ui_time = ui_began.elapsed();
        if clicked_something(&egui) {
            cues.push(Cue::here(Sound::Click));
        }
        for action in actions {
            self.perform(action, now);
        }
        self.sounds.play(ctx, &cues, ears);
        let blows = self.in_game().map(|game| game.actors.blows());
        let blows = blows.unwrap_or_default();
        let around = match &self.screen {
            Screen::InGame(game) => {
                let ears = game.world.own_drawn;
                let scenery = &game.scenery;
                let sea = game.hearing.at_sea(scenery, ears, &shown);
                Some(Around {
                    ears,
                    sea,
                    weather: hearing::weather_at(scenery, ears, &shown),
                    thunder: self.weather.thunder(),
                    effects: self.vfx.heard(),
                    sources: game.hearing.sources(),
                    now: hearing::now(scenery, &shown, sea.as_ref()),
                    blows: &blows,
                })
            }
            _ => None,
        };
        self.sounds.around(ctx, around);
        self.send_requests(now);
        let chosen = Preferences {
            muted: self.sounds.muted,
            music: self.sounds.music,
            effects: self.sounds.effects,
            display: self.display,
            graphics: self.graphics,
            camera: self.camera_options,
        };
        self.preferences.update(chosen, now);
        ctx.set_effects(self.graphics.effects);
        ctx.set_vsync(self.display.vsync);
        ctx.set_frame_interval(self.display.frame_limit.interval());
        if self.quitting {
            ctx.exit();
        }
    }

    /// Before the world is entered the clock of this computer has to do.
    fn world_time(&self, now: f64) -> Option<WorldTime> {
        let seconds = match &self.screen {
            Screen::InGame(game) => {
                let world = &game.world;
                world.has_world_time().then(|| world.server_time(now))?
            }
            _ if self.network.is_showcase() => return None,
            _ => wall_clock(),
        };
        let day_minutes = self.data.game.world.day_minutes;
        Some(WorldTime {
            seconds,
            day_minutes,
        })
    }

    /// Outside the world it is always fair. So it is without a calculated sky,
    /// which could not get dark.
    fn weather(&mut self, ctx: &Context, now: f64) -> Shown {
        let scene = &self.graphics.scene;
        match &self.screen {
            Screen::InGame(game) if scene.calculated_sky(ctx) => self.weather.advance(
                game.place(now),
                scene.weather,
                scene.lightning,
                now,
                ctx.frame_dt(),
            ),
            _ => {
                self.weather.leave();
                Shown::default()
            }
        }
    }

    /// For scripts, as the button in the weather window.
    pub fn next_front(&mut self, now: f64) {
        if let Screen::InGame(game) = &self.screen {
            self.weather.next_front(game.place(now));
        }
    }

    fn show_performance(&mut self, ctx: &mut Context, now: f64) {
        let renewed = self.performance.renew(now, || self.network.traffic());
        let open = self.display.performance;
        ctx.set_detailed_stats(open || self.measuring);
        if !open {
            self.performance_window.clear();
            return;
        }
        if renewed || self.performance_window.is_empty() {
            let sources = Sources {
                stats: &ctx.render_stats(),
                display: &ctx.display_info(),
                post: ctx.post_times(),
                particles: ctx.particle_count(),
                lights: ctx.local_light_stats(),
                clouds: ctx.cloud_time(),
                water: ctx.water_time(),
                lighting: ctx.surroundings_stats(),
                corrections: self.in_game().map(|game| game.world.me.corrections()),
            };
            self.performance_window
                .renew(&mut self.performance, &sources);
        }
        // The options page leaves the right edge free, whatever is behind it.
        let tracker = self.display.quest_tracker && !self.interface_hidden;
        let right_is_free = self.in_game().is_none_or(|game| {
            let quests = tracker && !game.world.quests_sorted(true).is_empty();
            (game.panels.dock.is_none() && !quests) || game.panels.only_options(&game.world)
        });
        self.performance_window.show(&ctx.egui(), right_is_free);
    }

    pub fn perform(&mut self, action: Action, now: f64) {
        let leaving = self.in_game().is_some_and(|g| g.world.leaving.is_some());
        if leaving && !action.allowed_while_leaving() {
            return;
        }
        match action {
            Action::LogIn {
                username,
                password,
                mode,
            } => {
                self.login.message = None;
                self.network.start(&username, &password, mode);
            }
            Action::Disconnect => {
                self.enter_as = None;
                self.network.disconnect();
                self.screen = Screen::Login;
            }
            Action::QuitNow => self.quitting = true,
            Action::CreateCharacter(name) => {
                self.request(&ClientMsg::CreateCharacter { name }, Waiting::Create);
            }
            Action::EnterWorld(character_id) => {
                self.request(&ClientMsg::EnterWorld { character_id }, Waiting::Enter);
            }
            Action::Social(request) => {
                let result = self.social.ask(request, now);
                self.explain(result, now);
            }
            Action::Say(line) => {
                let result = self.social.say(&line);
                self.explain(result, now);
            }
            Action::SetChannel(channel) => {
                self.social.channel = Channel(Some(channel));
                if let Some(game) = self.in_game_mut() {
                    game.panels.chat.focus();
                }
            }
            other => {
                if let Some(game) = self.in_game_mut() {
                    game.perform(other, now);
                }
            }
        }
    }

    /// Shows why something social was not even asked for.
    fn explain(&mut self, result: Result<(), String>, now: f64) {
        if let (Err(why), Some(game)) = (result, self.in_game_mut()) {
            game.world.refuse(why, now);
        }
    }

    fn request(&mut self, msg: &ClientMsg, waiting: Waiting) {
        self.characters.message = None;
        self.characters.waiting = Some(waiting);
        self.send(msg);
    }

    fn send(&mut self, msg: &ClientMsg) {
        // A closed connection is reported by `receive` with its reason.
        if let Err(error) = self.network.send(msg) {
            tracing::warn!(%error, "message not sent");
        }
    }

    fn send_requests(&mut self, now: f64) {
        let requests = self
            .in_game_mut()
            .map(|game| game.world.take_requests())
            .unwrap_or_default();
        for request in requests {
            self.send(&ClientMsg::Game(request));
        }
        for request in self.social.take_requests() {
            // A closed connection is reported by `receive` with its reason.
            if let Err(error) = self.network.send_social(&request) {
                tracing::warn!(%error, "social request not sent");
                let why = "That could not be sent. Try again in a moment.".to_owned();
                self.explain(Err(why), now);
            }
        }
    }

    // --- From the server ----------------------------------------------------

    fn receive(&mut self, ctx: &mut Context) {
        while let Some(event) = self.network.poll() {
            let now = ctx.elapsed();
            match event {
                NetEvent::Failed(why) => self.login.message = Some(why),
                NetEvent::Connected => {
                    self.login.logged_in();
                    self.show_characters(None);
                }
                NetEvent::Session(Event::Msg(msg)) => self.on_message(ctx, msg),
                NetEvent::Session(Event::Move(update)) => {
                    self.performance.server_update();
                    if let Some(game) = self.in_game_mut() {
                        game.world.on_moves(&update, now);
                    }
                }
                NetEvent::Session(Event::Closed(reason)) => {
                    self.login.message = Some(text::close_reason(&reason));
                    self.screen = Screen::Login;
                }
                NetEvent::Session(Event::Social(event)) => {
                    let problem = self.social.on_event(event, now);
                    self.explain(problem.map_or(Ok(()), Err), now);
                }
            }
        }
    }

    fn show_characters(&mut self, message: Option<String>) {
        self.screen = Screen::Characters;
        self.request(&ClientMsg::ListCharacters, Waiting::List);
        self.characters.message = message;
    }

    fn on_message(&mut self, ctx: &mut Context, msg: ServerMsg) {
        let now = ctx.elapsed();
        match msg {
            ServerMsg::Characters { list } => {
                self.characters.set_list(list);
                let name = self.enter_as.take();
                if let Some(id) = name.and_then(|name| self.characters.select(&name)) {
                    self.perform(Action::EnterWorld(id), now);
                }
            }
            ServerMsg::CharacterCreated { character } => self.characters.created(character),
            ServerMsg::WorldRequestFailed { error } => {
                self.characters.failed(&error);
                if let Some(game) = self.in_game_mut() {
                    game.world.leaving = None;
                    game.world.refuse(text::world_error(&error), now);
                }
            }
            ServerMsg::EnteredWorld(entered) => self.enter(ctx, *entered),
            ServerMsg::LeftWorld { reason } => {
                let to = self.in_game().and_then(|g| g.world.leaving).map(|l| l.to);
                match (&reason, to) {
                    (LeaveReason::Requested, Some(Destination::Login)) => {
                        self.network.disconnect();
                        self.screen = Screen::Login;
                        self.login.logged_out();
                    }
                    // The last picture stays the one of the world.
                    (LeaveReason::Requested, Some(Destination::Desktop)) => self.quitting = true,
                    _ => self.show_characters(text::leave_reason(&reason).map(str::to_owned)),
                }
            }
            ServerMsg::Game(event) => {
                if let Some(game) = self.in_game_mut() {
                    game.on_event(event, now);
                    if game.world.take_reload() {
                        self.read_stories(now);
                    }
                }
            }
            // The reason follows with the end of the session.
            ServerMsg::Kicked { .. } => {}
            ServerMsg::HelloOk | ServerMsg::HelloRejected { .. } | ServerMsg::Pong { .. } => {}
        }
    }

    /// The server has other stories than before. Only where stories are written.
    fn read_stories(&mut self, now: f64) {
        let read = self.data.read_stories(&self.data_dir);
        let line = match read {
            Ok(stories) => {
                let mut data = (*self.data).clone();
                data.stories = stories;
                self.data = Arc::new(data);
                (Tone::Info, "The stories were read again.")
            }
            Err(error) => {
                tracing::error!("cannot read the stories again: {error}");
                (
                    Tone::Problem,
                    "The stories have changed, but the files here are wrong.",
                )
            }
        };
        let data = self.data.clone();
        if let Some(game) = self.in_game_mut() {
            game.world.data = data;
            game.world.log.add(line.0, line.1, now);
        }
    }

    /// A character has entered the world, or the next map: then this comes
    /// without a `LeftWorld` before it.
    fn enter(&mut self, ctx: &Context, entered: EnteredWorld) {
        let now = ctx.elapsed();
        self.characters.waiting = None;
        // A script's walk was on the old map.
        self.autopilot = self.autopilot.map(|_| [0.0, 0.0]);
        let listed = |id| self.characters.list.iter().find(|c| c.id == id);
        let name = listed(entered.character_id).map_or_else(|| "You".into(), |c| c.name.clone());
        let yaw = entered.yaw;
        let game = World::new(self.data.clone(), name, entered)
            .and_then(|world| Ok((self.sceneries.get(ctx, &world.map)?, world)));
        let (scenery, mut world) = match game {
            Ok(game) => game,
            Err(error) => {
                tracing::error!("{error:#}");
                self.network.disconnect();
                self.screen = Screen::Login;
                self.login.message = Some(format!("{error:#}"));
                return;
            }
        };
        world.estimate_time(wall_clock(), now);
        let hearing = self.hearing.entry(world.map.id);
        let hearing = hearing.or_insert_with(|| Rc::new(Hearing::new(&world.map, &scenery)));
        let hearing = hearing.clone();
        if let Screen::InGame(game) = &mut self.screen {
            let before = std::mem::replace(&mut game.world, world);
            game.world.follow(before, now);
            game.scenery = scenery;
            game.hearing = hearing;
            game.actors = Actors::default();
            game.nameplates = Nameplates::default();
            game.camera.yaw = yaw;
            return;
        }
        self.social.begin(&world.name);
        let mut game = InGame {
            scenery,
            hearing,
            camera: OrbitCamera::new(yaw),
            panels: Panels::new(),
            actors: Actors::default(),
            nameplates: Nameplates::default(),
            nameless: false,
            movement: Vec2::ZERO,
            talked_until: 0.0,
            world,
        };
        game.world.announce_map(now);
        self.screen = Screen::InGame(Box::new(game));
    }
}

/// Seconds since 1970 on the clock of this computer.
fn wall_clock() -> f64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0.0, |time| time.as_secs_f64())
}

/// A button was pressed in this frame.
fn clicked_something(egui: &egui::Context) -> bool {
    egui.output(|o| {
        let clicked =
            |e: &egui::output::OutputEvent| matches!(e, egui::output::OutputEvent::Clicked(_));
        o.events.iter().any(clicked)
    })
}

impl InGame {
    fn on_event(&mut self, event: protocol::GameEvent, now: f64) {
        let shops = self.world.shop.is_some();
        self.world.on_event(event, now);
        if !shops {
            self.show_bag_with_shop();
        }
        if self.world.trade.open.is_some() {
            self.panels.need_inventory();
        }
    }

    fn perform(&mut self, action: Action, now: f64) {
        let world = &mut self.world;
        match action {
            Action::ToggleAttack => world.toggle_attack(now),
            Action::UseSkill(index) => world.use_skill(index, now),
            Action::Interact => {
                world.interact(now);
            }
            Action::UsePotion(potion) => world.use_potion(potion, now),
            Action::Respawn => world.respawn(),
            Action::Menu(page) => self.panels.menu = page,
            Action::Leave(to) => {
                world.leave(to);
                self.panels.menu = None;
            }
            Action::StayInWorld => {
                world.stay();
            }
            Action::Item(op) => world.item(op),
            Action::OpenShop(who) | Action::TalkTo(who) => world.talk_to(who, now),
            Action::TalkOn => world.talk_on(now),
            Action::TalkChoose(option) => {
                world.choose(option);
            }
            Action::TalkLeave => {
                world.leave_talk();
            }
            Action::QuestAnswer { story, accept } => world.answer_quest(story, accept),
            Action::CloseShop => world.shop = None,
            Action::Buy { item, quantity } => world.buy(item, quantity, now),
            Action::Sell { item, quantity } => world.sell(item, quantity, now),
            Action::TradeInvite(target) => world.trade_invite(target, now),
            Action::TradeAnswer { from, accept } => world.trade_answer(from, accept, now),
            Action::TradeToggle(item) => world.trade_toggle(item, now),
            Action::TradeGold(gold) => world.trade_gold(gold, now),
            Action::TradeConfirm(version) => world.trade_confirm(version, now),
            Action::TradeCancel => world.trade_cancel(),
            Action::TradeDismiss => world.trade.ended = None,
            Action::Toggle(dock) => self.panels.toggle(dock),
            // Carried out by the client.
            Action::LogIn { .. }
            | Action::Disconnect
            | Action::QuitNow
            | Action::CreateCharacter(_)
            | Action::EnterWorld(_)
            | Action::Social(_)
            | Action::Say(_)
            | Action::SetChannel(_) => {}
        }
    }

    fn show_bag_with_shop(&mut self) {
        if self.world.shop.is_some() {
            self.panels.need_inventory();
        }
    }

    /// Input, camera and the 3D scene of one frame.
    fn frame(
        &mut self,
        ctx: &mut Context,
        (models, vfx): (&Models, &mut Vfx),
        options: &CameraOptions,
        grass: GrassOptions,
        controls: &Controls,
        actions: &mut Vec<Action>,
    ) {
        let now = ctx.elapsed();
        self.keys(controls, now, actions);
        self.world.expire(now);
        self.world.me.smooth(ctx.frame_dt());

        self.camera
            .control(controls.orbit, controls.scroll, options);
        if self.world.dead {
            // Nobody stands there for a portrait.
            self.camera.go_to(Stage::World);
        }
        let position = self.world.me.drawn_position(ctx.alpha());
        let position = self.world.on_ground(position);
        self.world.own_drawn = position;
        let (off, aside) = self.room_for_windows(ctx, options, position, now);
        self.camera.make_room(off, aside, ctx.frame_dt());
        let ground = |x, z| self.world.collision.height_at(x, z);
        let around = CameraAround {
            obstacles: &self.world.obstacles,
            ground: &ground,
            build: models.build(),
        };
        let camera = self
            .camera
            .place(position, options, &around, ctx.frame_dt());
        ctx.set_camera(camera);
        if let Some(click) = controls.click {
            let hit = picking::entity_at(ctx, models, &self.world, click, now);
            tracing::debug!(%click, ?hit, "click into the world");
            if let Some(id) = hit {
                self.click(id, now, actions);
            }
        }

        let time = self.world.server_time(now);
        // Nothing gives way to somebody whom the camera does not follow.
        let subject = self.camera.fixed.as_ref().map_or(position, |c| c.position);
        self.scenery.draw(ctx, subject, grass, time);
        let world = &self.world;
        self.actors
            .draw(ctx, models, &self.scenery, world, position, (vfx, now));
        // After everything that moves a point of an effect. What shakes is the
        // camera of this picture, not the one that the player turns.
        let shake = vfx.update(ctx, now, camera.position, self.scenery.particles());
        if options.shake {
            ctx.set_camera(shake.apply(camera));
        }
        if !self.nameless {
            self.nameplates.draw(
                ctx,
                (models, &self.actors),
                (&self.world, self.scenery.open()),
                position,
                grass.scene.view,
            );
        }
    }

    /// Where and when it is, for the weather.
    fn place(&self, now: f64) -> Place<'_> {
        Place {
            map: self.world.map.id,
            sky: &self.world.map.scene.look.weather,
            time: self.world.server_time(now),
        }
    }

    /// While a trade or a shop covers the middle of the window, the player and
    /// whom they deal with belong into the free part at the left: how far from
    /// the player to look, and how far to turn the view aside.
    fn room_for_windows(
        &self,
        ctx: &Context,
        options: &CameraOptions,
        position: Vec3,
        now: f64,
    ) -> (Vec3, f32) {
        let world = &self.world;
        let trade = world.trade.open.as_ref();
        let partner = match (trade, &world.shop) {
            (Some(trade), _) => world.player_named(&trade.name).map(|(_, e)| e),
            (None, Some(shop)) => world.entities.get(&shop.npc),
            (None, None) if world.trade.ended.is_some() => None,
            _ => return (Vec3::ZERO, 0.0),
        };
        let off = partner.map_or(Vec3::ZERO, |e| (world.drawn(e, now).0 - position) * 0.5);
        let window = ctx.viewport();
        let part = ui::free_middle(window.x);
        let half_view = (options.fov.to_radians() * 0.5).tan() * window.x / window.y;
        (off, (part * half_view).atan())
    }

    fn keys(&mut self, controls: &Controls, now: f64, actions: &mut Vec<Action>) {
        self.movement = controls.movement();
        if controls.pressed(KeyCode::Escape) {
            // While it is open a conversation is in front of everything.
            if self.panels.menu.is_some() || !self.world.leave_talk() {
                self.panels.escape(&mut self.world);
            }
        }
        if controls.pressed(KeyCode::Tab) {
            self.world.select_next_monster(now);
        }
        for (key, dock) in [
            (KeyCode::KeyI, Dock::Inventory),
            (KeyCode::KeyO, Dock::Social),
            (KeyCode::KeyL, Dock::Quests),
            (KeyCode::KeyH, Dock::Help),
        ] {
            if controls.pressed(key) {
                actions.push(Action::Toggle(dock));
            }
        }
        if controls.pressed(KeyCode::KeyR) {
            actions.push(Action::Respawn);
        }
        // A conversation has the keys that would fight, drink or pick up, and
        // for a moment after its end as well: the last press may be one too many.
        if self.world.talk.as_ref().is_some_and(Conversation::is_open) {
            self.talked_until = now + KEYS_AFTER_TALK;
            actions.extend(talk_key(controls));
            return;
        }
        if controls.pressed(KeyCode::Enter) {
            self.panels.chat.focus();
        }
        if now < self.talked_until {
            return;
        }
        for (key, action) in [
            (KeyCode::KeyF, Action::ToggleAttack),
            (KeyCode::KeyE, Action::Interact),
            (KeyCode::Digit5, Action::UsePotion(Potion::Health)),
            (KeyCode::Digit6, Action::UsePotion(Potion::Mana)),
        ] {
            if controls.pressed(key) {
                actions.push(action);
            }
        }
        for (key, hotkey) in [
            (KeyCode::Digit1, 1),
            (KeyCode::Digit2, 2),
            (KeyCode::Digit3, 3),
            (KeyCode::Digit4, 4),
        ] {
            if controls.pressed(key) {
                actions.extend(self.world.skills.with_hotkey(hotkey).map(Action::UseSkill));
            }
        }
    }

    /// Selects someone, picks up loot, or talks to somebody who is near.
    fn click(&mut self, id: EntityId, now: f64, actions: &mut Vec<Action>) {
        let Some(entity) = self.world.entities.get(&id) else {
            return;
        };
        let near = self.world.distance_to(entity) <= TALK_RANGE;
        let selected = entity.is_targetable();
        // Whoever cannot be selected is told to come closer instead.
        let talks = self.world.has_words(entity) && (near || !selected);
        let already = self.world.talk.as_ref().is_some_and(|t| t.with == id);
        if matches!(entity.kind, Kind::Loot { .. }) {
            self.world.pick_up(id, now);
            return;
        }
        if selected {
            self.world.select(Some(id));
        }
        if talks && !already {
            actions.push(Action::TalkTo(id));
        }
    }
}

/// What the keys do in a conversation.
fn talk_key(controls: &Controls) -> Option<Action> {
    let digits = [
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
        KeyCode::Digit6,
        KeyCode::Digit7,
        KeyCode::Digit8,
        KeyCode::Digit9,
    ];
    let digit = (0..).zip(digits).find(|(_, key)| controls.pressed(*key));
    if let Some((option, _)) = digit {
        return Some(Action::TalkChoose(option));
    }
    let on = [KeyCode::KeyE, KeyCode::Space, KeyCode::Enter];
    let on = on.iter().any(|key| controls.pressed(*key));
    on.then_some(Action::TalkOn)
}

/// For buttons that start a whisper.
pub fn whisper_to(name: &str) -> Action {
    Action::SetChannel(ChatChannel::Whisper {
        to: name.to_owned(),
    })
}
