//! The running client: which screen is shown, and how network, game state,
//! input, drawing and UI work together. Everything a player can do goes
//! through [`Client::perform`], whether it comes from a button, a key or a
//! script.

use std::path::PathBuf;
use std::sync::Arc;

use engine::{Context, KeyCode, Vec2};
use gamedata::GameData;
use netclient::Event;
use protocol::{ClientMsg, EnteredWorld, LeaveReason, ServerMsg};

use crate::controls::{Controls, Injected};
use crate::game::World;
use crate::net::{NetEvent, Network};
use crate::text;
use crate::ui::characters::{CharacterScreen, Waiting};
use crate::ui::hud::{self, Status};
use crate::ui::inventory::InventoryWindow;
use crate::ui::login::LoginScreen;
use crate::ui::{help, theme, Action};
use crate::view::actors::{Actors, Models};
use crate::view::backdrop::Backdrop;
use crate::view::camera::OrbitCamera;
use crate::view::nameplates::Nameplates;
use crate::view::picking;
use crate::view::scenery::Scenery;

/// Everything that exists only while a character is in the world.
pub struct InGame {
    pub world: World,
    pub camera: OrbitCamera,
    pub inventory: InventoryWindow,
    scenery: Scenery,
    actors: Actors,
    nameplates: Nameplates,
    /// Movement keys of the last frame, applied in the fixed steps.
    movement: Vec2,
}

pub enum Screen {
    Login,
    Characters,
    InGame(Box<InGame>),
}

pub struct Client {
    pub data: Arc<GameData>,
    pub network: Network,
    pub screen: Screen,
    pub login: LoginScreen,
    pub characters: CharacterScreen,
    pub models: Models,
    pub help_open: bool,
    /// Input from a script.
    pub injected: Injected,
    /// Direction (x, z) a script walks in, instead of the movement keys.
    pub autopilot: Option<[f32; 2]>,
    backdrop: Backdrop,
    assets: PathBuf,
}

impl Client {
    pub fn new(
        ctx: &Context,
        data: Arc<GameData>,
        assets: PathBuf,
        network: Network,
    ) -> Result<Self, engine::ModelError> {
        theme::apply(&ctx.egui());
        let backdrop = Backdrop::new(ctx, &assets, &data)?;
        Ok(Self {
            models: Models::load(ctx, &assets, &data)?,
            data,
            backdrop,
            network,
            screen: Screen::Login,
            login: LoginScreen::default(),
            characters: CharacterScreen::default(),
            help_open: true,
            injected: Injected::default(),
            autopilot: None,
            assets,
        })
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
        let egui = ctx.egui();
        let mut actions = Vec::new();
        match &mut self.screen {
            Screen::Login => {
                self.backdrop.show(ctx);
                actions.extend(self.login.show(&egui, self.network.progress()));
            }
            Screen::Characters => {
                self.backdrop.show(ctx);
                actions.extend(self.characters.show(&egui, &self.data));
            }
            Screen::InGame(game) => {
                // Tab selects monsters here; it must not walk through buttons.
                egui.memory_mut(|m| {
                    if let Some(id) = m.focused() {
                        m.surrender_focus(id);
                    }
                });
                let controls = Controls::read(ctx, &mut self.injected);
                game.frame(ctx, &self.models, &controls, &mut actions);
                let status = Status {
                    inventory_open: game.inventory.open,
                    ping: self.network.session().map(|s| s.rtt()),
                };
                let now = ctx.elapsed();
                hud::show(&egui, &game.world, &status, now, &mut actions);
                if self.help_open {
                    help::show(&egui);
                }
                game.inventory.show(&egui, &game.world, &mut actions);
            }
        }
        if !matches!(self.screen, Screen::InGame(_)) {
            ctx.set_cursor_captured(false);
        }
        for action in actions {
            self.perform(action, ctx.elapsed());
        }
        self.send_requests();
    }

    pub fn perform(&mut self, action: Action, now: f64) {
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
                self.network.disconnect();
                self.screen = Screen::Login;
            }
            Action::CreateCharacter(name) => {
                self.request(&ClientMsg::CreateCharacter { name }, Waiting::Create);
            }
            Action::EnterWorld(character_id) => {
                self.request(&ClientMsg::EnterWorld { character_id }, Waiting::Enter);
            }
            Action::LeaveWorld => self.send(&ClientMsg::LeaveWorld),
            Action::ToggleHelp => self.help_open = !self.help_open,
            other => {
                if let Some(game) = self.in_game_mut() {
                    game.perform(other, now);
                }
            }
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

    fn send_requests(&mut self) {
        let requests = self
            .in_game_mut()
            .map(|game| game.world.take_requests())
            .unwrap_or_default();
        for request in requests {
            self.send(&ClientMsg::Game(request));
        }
    }

    // --- From the server ----------------------------------------------------

    fn receive(&mut self, ctx: &mut Context) {
        while let Some(event) = self.network.poll() {
            match event {
                NetEvent::Failed(why) => self.login.message = Some(why),
                NetEvent::Connected => {
                    self.login.logged_in();
                    self.show_characters(None);
                }
                NetEvent::Session(Event::Msg(msg)) => self.on_message(ctx, msg),
                NetEvent::Session(Event::Move(update)) => {
                    let now = ctx.elapsed();
                    if let Some(game) = self.in_game_mut() {
                        game.world.on_moves(&update, now);
                    }
                }
                NetEvent::Session(Event::Closed(reason)) => {
                    self.login.message = Some(text::close_reason(&reason));
                    self.screen = Screen::Login;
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
        match msg {
            ServerMsg::Characters { list } => self.characters.set_list(list),
            ServerMsg::CharacterCreated { character } => self.characters.created(character),
            ServerMsg::WorldRequestFailed { error } => {
                let now = ctx.elapsed();
                self.characters.failed(&error);
                if let Some(game) = self.in_game_mut() {
                    game.world.log.add(
                        crate::game::log::Tone::Problem,
                        text::world_error(&error),
                        now,
                    );
                }
            }
            ServerMsg::EnteredWorld(entered) => self.enter(ctx, *entered),
            ServerMsg::LeftWorld { reason } => {
                let message = match &reason {
                    LeaveReason::Requested => None,
                    other => text::leave_reason(other).map(str::to_owned),
                };
                self.show_characters(message);
            }
            ServerMsg::Game(event) => {
                let now = ctx.elapsed();
                if let Some(game) = self.in_game_mut() {
                    game.world.on_event(event, now);
                }
            }
            // The reason follows with the end of the session.
            ServerMsg::Kicked { .. } => {}
            ServerMsg::HelloOk | ServerMsg::HelloRejected { .. } | ServerMsg::Pong { .. } => {}
        }
    }

    fn enter(&mut self, ctx: &Context, entered: EnteredWorld) {
        self.characters.waiting = None;
        let name = self
            .characters
            .list
            .iter()
            .find(|c| c.id == entered.character_id)
            .map_or_else(|| "You".to_owned(), |c| c.name.clone());
        let yaw = entered.yaw;
        let game = World::new(self.data.clone(), name, entered).and_then(|world| {
            Ok(InGame {
                scenery: Scenery::new(ctx, &self.assets, &world.map)?,
                camera: OrbitCamera::new(yaw),
                inventory: InventoryWindow::default(),
                actors: Actors::default(),
                nameplates: Nameplates::default(),
                movement: Vec2::ZERO,
                world,
            })
        });
        match game {
            Ok(game) => self.screen = Screen::InGame(Box::new(game)),
            Err(error) => {
                tracing::error!("{error:#}");
                self.network.disconnect();
                self.screen = Screen::Login;
                self.login.message = Some(format!("{error:#}"));
            }
        }
    }
}

impl InGame {
    fn perform(&mut self, action: Action, now: f64) {
        match action {
            Action::ToggleAttack => self.world.toggle_attack(now),
            Action::UseSkill(index) => self.world.use_skill(index, now),
            Action::PickUp => self.world.pick_up_nearest(now),
            Action::Respawn => self.world.respawn(),
            Action::Item(op) => self.world.item(op),
            Action::ToggleInventory => self.inventory.toggle(),
            _ => {}
        }
    }

    /// Input, camera and the 3D scene of one frame.
    fn frame(
        &mut self,
        ctx: &mut Context,
        models: &Models,
        controls: &Controls,
        actions: &mut Vec<Action>,
    ) {
        let now = ctx.elapsed();
        self.keys(controls, now, actions);
        self.world.effects.expire(now);
        self.world.me.smooth(ctx.frame_dt());

        self.camera.control(controls.orbit, controls.scroll);
        let position = self.world.me.drawn_position(ctx.alpha());
        self.world.own_drawn = position;
        let camera = self
            .camera
            .place(position, &self.world.map.obstacle, ctx.frame_dt());
        ctx.set_camera(camera);
        if let Some(click) = controls.click {
            self.click(ctx, models, click, now);
        }

        self.scenery.draw(ctx, position);
        self.actors.draw(ctx, models, &self.world, position, now);
        self.nameplates.draw(ctx, models, &self.world, position);
    }

    fn keys(&mut self, controls: &Controls, now: f64, actions: &mut Vec<Action>) {
        self.movement = controls.movement();
        if controls.pressed(KeyCode::Escape) && !self.inventory.close_one() {
            self.world.select(None);
        }
        if controls.pressed(KeyCode::Tab) {
            self.world.select_next_monster(now);
        }
        for (key, action) in [
            (KeyCode::KeyF, Action::ToggleAttack),
            (KeyCode::KeyE, Action::PickUp),
            (KeyCode::KeyI, Action::ToggleInventory),
            (KeyCode::KeyH, Action::ToggleHelp),
            (KeyCode::KeyR, Action::Respawn),
            (KeyCode::Digit1, Action::UseSkill(0)),
            (KeyCode::Digit2, Action::UseSkill(1)),
            (KeyCode::Digit3, Action::UseSkill(2)),
            (KeyCode::Digit4, Action::UseSkill(3)),
            (KeyCode::Digit5, Action::UseSkill(4)),
            (KeyCode::Digit6, Action::UseSkill(5)),
        ] {
            if controls.pressed(key) {
                actions.push(action);
            }
        }
    }

    /// Selects a player or monster or picks up loot. Empty ground changes
    /// nothing.
    fn click(&mut self, ctx: &Context, models: &Models, at: Vec2, now: f64) {
        let hit = picking::entity_at(ctx, models, &self.world, at, now);
        tracing::debug!(%at, ?hit, "click into the world");
        let Some(id) = hit else {
            return;
        };
        let targetable = self
            .world
            .entities
            .get(&id)
            .is_some_and(|e| e.is_targetable());
        if targetable {
            self.world.select(Some(id));
        } else {
            self.world.pick_up(id, now);
        }
    }
}
