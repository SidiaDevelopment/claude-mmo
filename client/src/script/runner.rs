//! Carries out the steps of a script, one after the other, a little in every
//! frame.

use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

use engine::{Context, KeyCode, Quat, Vec2, Vec3};
use protocol::{
    ChatChannel, EntityId, ItemId, ItemLocation, ItemRequest, ItemView, MapId, SocialRequest,
};
use scenery::weather::schedule::Strike;
use uuid::Uuid;
use vfx::{Point, Points};

use super::condition::{is_monster, is_npc, is_somebody, Condition, Place};
use super::film::Film;
use super::measure::{self, Sample};
use super::parse::{MenuStep, Script, ScriptStep, Step, VfxStep, Who};
use super::path::{reachable, Navigator};
use crate::client::{Client, InGame, Screen};
use crate::game::entities::Entity;
use crate::game::inventory::Wanted;
use crate::game::skills::Readiness;
use crate::game::trade::ConfirmState;
use crate::game::{ground_distance, yaw_towards, Destination, World};
use crate::net::Mode;
use crate::ui::menu::Page;
use crate::ui::Action;
use crate::view::picking;

/// Pause before something without an effect is tried again.
const RETRY: f64 = 0.6;
/// egui needs a frame to lay out a new window before it is visible.
const FRAMES_BEFORE_SCREENSHOT: u32 = 4;

enum Progress {
    Running,
    Done,
    /// Done, and the script goes on somewhere else.
    Jump(usize),
}

type Outcome = Result<Progress, String>;

/// What the current step remembers between frames. Reset for each step.
#[derive(Default)]
struct Memory {
    frames: u32,
    /// The step has done its one-time action.
    acted: bool,
    last_try: Option<f64>,
    /// With the number of units before.
    item: Option<(Uuid, u16)>,
    /// Drop being picked up, and the units in the bag before.
    drop: Option<(EntityId, u32)>,
    /// Map or number of chat lines at the start.
    map: Option<MapId>,
    lines: Option<u64>,
    clicked: Option<EntityId>,
    /// `kill` has chosen its victim.
    engaged: bool,
    navigator: Navigator,
    measured: Vec<Sample>,
}

impl Memory {
    /// True at first and then again after each pause.
    fn try_again(&mut self, now: f64) -> bool {
        let again = self.last_try.is_none_or(|t| now - t > RETRY);
        if again {
            self.last_try = Some(now);
        }
        again
    }
}

pub struct Runner {
    script: Script,
    at: usize,
    started: Option<f64>,
    step_started: Option<f64>,
    memory: Memory,
    screenshot: Option<Result<(), String>>,
    film: Film,
    result: Option<Result<(), String>>,
}

impl Runner {
    pub fn new(script: Script) -> Self {
        Self {
            script,
            at: 0,
            started: None,
            step_started: None,
            memory: Memory::default(),
            screenshot: None,
            film: Film::default(),
            result: None,
        }
    }

    /// `None` until the script is over.
    pub fn result(&self) -> Option<&Result<(), String>> {
        self.result.as_ref()
    }

    pub fn screenshot_saved(&mut self, path: &Path, result: Result<(), String>) {
        let result = result.map_err(|e| format!("{}: {e}", path.display()));
        self.screenshot = Some(result);
    }

    /// Call once per frame, before the client's own frame.
    pub fn frame(&mut self, client: &mut Client, ctx: &mut Context) {
        self.advance(client, ctx);
        self.film.frame(client, ctx);
    }

    /// Call once per frame, after the client's own frame.
    pub fn after_client(&self, client: &Client, ctx: &mut Context) {
        self.film.move_clouds(client, ctx);
    }

    fn advance(&mut self, client: &mut Client, ctx: &mut Context) {
        if self.result.is_some() {
            return;
        }
        let now = ctx.elapsed();
        let started = *self.started.get_or_insert(now);
        let Some(step) = self.script.steps.get(self.at).cloned() else {
            if let Some(game) = client.in_game() {
                let c = game.world.me.corrections();
                println!(
                    "movement: {} of {} acknowledgements corrected the prediction, at most {:.2} m",
                    c.count, c.acks, c.largest
                );
            }
            println!("script: finished in {:.1} s", now - started);
            self.finish(Ok(()), ctx);
            return;
        };
        let step_started = match self.step_started {
            Some(time) => time,
            None => {
                self.step_started = Some(now);
                self.memory = Memory::default();
                self.screenshot = None;
                println!("[{:6.1}] {}: {}", now - started, step.line, shown(&step));
                now
            }
        };
        self.memory.frames += 1;
        let outcome = self.run(&step.step, client, ctx, now - step_started);
        let over = |limit: Duration, since: f64| now - since > limit.as_secs_f64();
        let error = match outcome {
            Ok(Progress::Done) => return self.go_to(self.at + 1, client),
            Ok(Progress::Jump(to)) => return self.go_to(to, client),
            Err(error) => error,
            Ok(Progress::Running) if over(self.script.overall_timeout, started) => {
                format!("the whole script took longer than {:?}", {
                    self.script.overall_timeout
                })
            }
            Ok(Progress::Running)
                if !matches!(
                    step.step,
                    Step::Wait(_) | Step::At(_) | Step::Measure { .. } | Step::Hold { .. }
                ) && over(step.timeout, step_started) =>
            {
                format!("not done after {:?}", step.timeout)
            }
            Ok(Progress::Running) => return,
        };
        let text = format!(
            "line {}: `{}` failed: {error}{}",
            step.line,
            shown(&step),
            situation(client, now)
        );
        self.finish(Err(text), ctx);
    }

    /// The client closes because the script has quit the game. That is a good
    /// end, but only of the last step.
    pub fn client_quit(&mut self) {
        if self.result.is_some() {
            return;
        }
        self.result = Some(match self.script.steps.get(self.at.saturating_add(1)) {
            None => {
                println!("script: finished by quitting the game");
                Ok(())
            }
            Some(next) => Err(format!(
                "the game was quit before line {}: `{}`",
                next.line,
                shown(next)
            )),
        });
    }

    fn finish(&mut self, result: Result<(), String>, ctx: &mut Context) {
        self.result = Some(result);
        ctx.exit();
    }

    fn go_to(&mut self, step: usize, client: &mut Client) {
        client.autopilot = None;
        client.injected.held.clear();
        self.at = step;
        self.step_started = None;
    }

    fn run(
        &mut self,
        step: &Step,
        client: &mut Client,
        ctx: &mut Context,
        elapsed: f64,
    ) -> Outcome {
        let now = ctx.elapsed();
        let memory = &mut self.memory;
        let leaving = client.in_game().is_some_and(|g| g.world.leaving.is_some());
        // A `leave` that has asked is waiting for the end of the countdown.
        let waiting = matches!(step, Step::Leave) && memory.acted;
        if leaving && !waiting && !allowed_while_leaving(step) {
            return Err(
                "the character is leaving the world; only `leave cancel` stops that".into(),
            );
        }
        match step {
            Step::Login { username, password } => log_in(
                client,
                memory,
                username,
                password,
                Mode::LogInOrRegister,
                now,
            ),
            Step::TryLogin { username, password } => {
                match log_in(client, memory, username, password, Mode::LogIn, now) {
                    Err(_) => Ok(Progress::Done),
                    other => other,
                }
            }
            Step::Stay(on) => {
                if !client.login.can_stay {
                    return Err("nobody can stay logged in without --login-file".into());
                }
                client.login.stay = *on;
                Ok(Progress::Done)
            }
            Step::Logout => {
                client.perform(Action::Disconnect, now);
                Ok(Progress::Done)
            }
            Step::Character(name) => choose_character(client, memory, name, now),
            Step::Enter => enter(client, memory, now),
            Step::Leave => {
                if matches!(client.screen, Screen::Characters) {
                    return done_if(client.characters.waiting.is_none());
                }
                if std::mem::replace(&mut memory.acted, true) {
                    // In combat, or attacked during the countdown.
                    not_refused(&game(client)?.world)?;
                } else {
                    game_mut(client)?.world.refused = None;
                    client.perform(Action::Leave(Destination::Characters), now);
                }
                Ok(Progress::Running)
            }
            Step::StartLeaving | Step::StopLeaving => {
                game_mut(client)?.world.refused = None;
                let start = matches!(step, Step::StartLeaving);
                let action = if start {
                    Action::Leave(Destination::Characters)
                } else {
                    Action::StayInWorld
                };
                client.perform(action, now);
                Ok(Progress::Done)
            }
            Step::Menu(choice) => {
                let world = &mut game_mut(client)?.world;
                let quitting = world.leaving.is_some_and(|l| l.to == Destination::Desktop);
                world.refused = None;
                let action = match choice {
                    MenuStep::Open => Action::Menu(Some(Page::Main)),
                    MenuStep::Continue => Action::Menu(None),
                    MenuStep::Options(section) => Action::Menu(Some(Page::Options(*section))),
                    MenuStep::Leave(to) => Action::Leave(*to),
                    MenuStep::QuitNow if quitting => Action::QuitNow,
                    MenuStep::QuitNow => return Err("`menu quit` comes first".into()),
                };
                client.perform(action, now);
                Ok(Progress::Done)
            }
            Step::CameraOptions(options) => {
                client.camera_options = *options;
                Ok(Progress::Done)
            }
            Step::GraphicsInterface(interface) => {
                client.graphics.interface = *interface;
                Ok(Progress::Done)
            }
            Step::StandStillAt(time) => {
                client.wind_time = *time;
                Ok(Progress::Done)
            }
            Step::Weather(choice) => {
                self.film.forget_weather();
                client.weather.frozen.blend = None;
                client.graphics.scene.weather = *choice;
                Ok(Progress::Done)
            }
            Step::WeatherTime(time) => {
                client.weather.frozen.time = *time;
                Ok(Progress::Done)
            }
            Step::WeatherInstant(instant) => {
                client.weather.instant = *instant;
                Ok(Progress::Done)
            }
            Step::WeatherWindow(open) => {
                client.weather.window = *open;
                Ok(Progress::Done)
            }
            Step::WeatherFront(passage) => {
                self.film.forget_front();
                client.weather.frozen.passage = *passage;
                Ok(Progress::Done)
            }
            Step::NextFront => {
                client.next_front(now);
                Ok(Progress::Done)
            }
            Step::WeatherSpeed(speed) => {
                client.weather.speed = *speed;
                Ok(Progress::Done)
            }
            Step::Lightning { strike, age } => {
                match age {
                    Some(age) => client.weather.frozen.strike = Some((*strike, *age)),
                    None => client.weather.strike_at(Strike {
                        time: now,
                        ..*strike
                    }),
                }
                Ok(Progress::Done)
            }
            Step::NoLightning => {
                client.weather.frozen.strike = None;
                Ok(Progress::Done)
            }
            Step::Effect(effect) => {
                effect.apply(&mut client.graphics);
                Ok(Progress::Done)
            }
            Step::Time(time) => {
                self.film.forget_hour();
                client.graphics.scene.time = *time;
                Ok(Progress::Done)
            }
            Step::Interface(shown) => {
                client.interface_hidden = !shown;
                Ok(Progress::Done)
            }
            Step::FilmRate(rate) => {
                self.film.set_rate(ctx, *rate);
                Ok(Progress::Done)
            }
            Step::Pose(pose) => {
                self.film.add_pose(client, *pose)?;
                Ok(Progress::Done)
            }
            Step::Fly(file) => {
                game(client)?;
                self.film.fly(file.as_deref(), now)?;
                Ok(Progress::Done)
            }
            Step::At(time) => done_if(self.film.flown(now)? >= time.as_secs_f64()),
            Step::FlyEnd => done_if(self.film.ended(now)?),
            Step::TimeTo(hour, time) => {
                self.film.change_hour(client, *hour, *time, now)?;
                Ok(Progress::Done)
            }
            Step::HourAt(at, hour) => {
                self.film.add_hour(client, *at, *hour)?;
                Ok(Progress::Done)
            }
            Step::WeatherTo { state, time, wet } => {
                self.film.change_weather(client, *state, *time, *wet, now);
                Ok(Progress::Done)
            }
            Step::FrontTo { since, time } => {
                self.film.move_front(client, *since, *time, now)?;
                Ok(Progress::Done)
            }
            Step::CloudSpeed(speed) => {
                self.film.set_cloud_speed(*speed);
                Ok(Progress::Done)
            }
            Step::Wait(time) => done_if(elapsed >= time.as_secs_f64()),
            Step::Measure { name, time } => {
                let over = elapsed >= time.as_secs_f64();
                client.measuring = !over;
                ctx.set_hidden_frame_interval(if over {
                    measure::USUAL_INTERVAL
                } else {
                    measure::INTERVAL
                });
                memory.measured.extend(Sample::of(ctx));
                if !over {
                    return Ok(Progress::Running);
                }
                println!("{}", measure::table(name, &memory.measured));
                // What the last frame held and drew.
                let stats = ctx.render_stats();
                let megabytes = |bytes: u64| bytes as f64 / 1_048_576.0;
                println!(
                    "measure {name:<22} held   textures {:.0} MB buffers {:.0} MB triangles {} + {} in shadows",
                    megabytes(stats.texture_bytes),
                    megabytes(stats.buffer_bytes),
                    stats.scene.triangles,
                    stats.shadows.triangles,
                );
                println!(
                    "measure {name:<22} calls  scene {} grass {} depth {} sun {} lamps {}",
                    stats.scene.draw_calls,
                    stats.grass.draw_calls,
                    stats.depth.draw_calls,
                    stats.shadows.draw_calls,
                    ctx.local_light_stats().shadow_draw_calls,
                );
                Ok(Progress::Done)
            }
            Step::WaitUntil(condition) => done_if(check(client, condition)?),
            Step::Expect(condition) => {
                if check(client, condition)? {
                    Ok(Progress::Done)
                } else {
                    Err("it is not so".into())
                }
            }
            Step::RepeatUntil { condition, end } => {
                if check(client, condition)? {
                    Ok(Progress::Jump(end + 1))
                } else {
                    Ok(Progress::Done)
                }
            }
            Step::End { start } => Ok(Progress::Jump(*start)),
            Step::Exit => Ok(Progress::Jump(usize::MAX)),
            Step::CopyAsset(from, to) => {
                if !std::mem::replace(&mut memory.acted, true) {
                    let assets = client.expect_reload().map_err(|e| format!("{e:#}"))?;
                    assets.copy(from, to).map_err(|e| format!("{e:#}"))?;
                    return Ok(Progress::Running);
                }
                let (reloads, done) = client.reloaded();
                if reloads == 0 || !done {
                    return Ok(Progress::Running);
                }
                println!("copy_asset: {to} is shown after {elapsed:.2} s");
                Ok(Progress::Done)
            }
            Step::Screenshot(path) => {
                if memory.frames == FRAMES_BEFORE_SCREENSHOT {
                    ctx.save_screenshot(path);
                }
                match self.screenshot.take() {
                    None => Ok(Progress::Running),
                    Some(result) => result.map(|()| Progress::Done),
                }
            }
            Step::Panel(dock) => {
                game_mut(client)?.panels.show(*dock);
                Ok(Progress::Done)
            }
            Step::PerformanceWindow => {
                client.display.performance = true;
                Ok(Progress::Done)
            }
            Step::SocialTab(tab) => {
                game_mut(client)?.panels.social.tab = *tab;
                Ok(Progress::Done)
            }
            Step::ShopTab { selling } => {
                game_mut(client)?.panels.shop.sell_tab(*selling);
                Ok(Progress::Done)
            }
            Step::Cue(name) => {
                if client.network.cue(name) {
                    Ok(Progress::Done)
                } else {
                    Err("there is no such cue; cues need --showcase".into())
                }
            }
            Step::Vfx(VfxStep::Stop) => {
                client.vfx.stop_all();
                Ok(Progress::Done)
            }
            Step::Vfx(VfxStep::Play {
                name,
                at,
                target,
                carried,
            }) => {
                let world = &game(client)?.world;
                let ground = |[x, z]: [f32; 2]| world.on_ground(Vec3::new(x, 0.0, z));
                let caster = (world.own_drawn, world.me.yaw());
                let points = effect_points(caster, at.map(ground), target.map(ground));
                let who = world.you;
                let effect = client.vfx.find(name)?;
                let played = if *carried {
                    client.vfx.play_on(effect, who, points, now)
                } else {
                    client.vfx.play(effect, points, now)
                };
                played.map(|_| Progress::Done).map_err(|e| e.to_string())
            }
            Step::Shop(open) => shop(client, memory, *open, now),
            Step::Talk(_) | Step::TalkOn | Step::Choose(_) | Step::LeaveTalk => {
                talk(step, &mut game_mut(client)?.world, memory, now)
            }
            Step::EnterPortal => enter_portal(client, memory, now),
            Step::Say(channel, text) => {
                let line = match channel {
                    ChatChannel::Global => format!("/a {text}"),
                    ChatChannel::Map => format!("/m {text}"),
                    ChatChannel::Party => format!("/p {text}"),
                    ChatChannel::Guild => format!("/g {text}"),
                    ChatChannel::Whisper { to } => format!("/w {to} {text}"),
                };
                say(client, memory, line, now)
            }
            Step::ChatLine(line) => say(client, memory, line.clone(), now),
            Step::Social(request) => social(client, memory, request, now),
            Step::AnswerParty(accept) => answer(client, memory, false, *accept, now),
            Step::AnswerGuild(accept) => answer(client, memory, true, *accept, now),
            Step::Press(key) => {
                game(client)?;
                client.injected.pressed.insert(*key);
                Ok(Progress::Done)
            }
            Step::Hold { keys, time } => {
                game(client)?;
                client.injected.held = keys.iter().copied().collect::<HashSet<_>>();
                if !std::mem::replace(&mut memory.acted, true) {
                    // As on a keyboard: going down is a press.
                    client.injected.pressed.extend(keys);
                }
                done_if(elapsed >= time.as_secs_f64())
            }
            Step::Drag { right, down } => {
                game(client)?;
                client.injected.drag = Vec2::new(*right, *down);
                Ok(Progress::Done)
            }
            Step::Scroll(steps) => {
                game(client)?;
                client.injected.scroll = *steps;
                Ok(Progress::Done)
            }
            Step::Click(who) => click(client, ctx, memory, who, now),
            Step::ClickLoot => {
                let world = &game(client)?.world;
                if world.dead {
                    return Ok(Progress::Done);
                }
                let loot = world.nearest(Entity::is_my_loot).map(|(id, _)| id);
                pick_up(client, memory, loot, true, ctx, now)
            }
            Step::ClickGround => {
                let at = empty_spot(client, ctx, now).ok_or("no empty ground on the screen")?;
                client.injected.click = Some(at);
                Ok(Progress::Done)
            }
            Step::PickUp => {
                let world = &game(client)?.world;
                if world.dead {
                    return Ok(Progress::Done);
                }
                let loot = world.nearest(Entity::is_my_loot).map(|(id, _)| id);
                pick_up(client, memory, loot, false, ctx, now)
            }
            Step::PickUpAll => {
                let world = &game(client)?.world;
                if world.dead {
                    return Ok(Progress::Done);
                }
                let loot = world.nearest(Entity::is_my_loot).map(|(id, _)| id);
                if loot.is_none() && memory.drop.is_none() {
                    return Ok(Progress::Done);
                }
                if let Progress::Done = pick_up(client, memory, loot, false, ctx, now)? {
                    *memory = Memory::default();
                }
                Ok(Progress::Running)
            }
            Step::WalkTo { x, z } => {
                let world = &game(client)?.world;
                let radius = world.data.game.player.radius;
                let goal = reachable(&world.collision, radius, Vec3::new(*x, 0.0, *z));
                walk(client, memory, goal, 0.15, now)
            }
            Step::WalkToEntity { who, stop } => {
                match find(&game(client)?.world, who).map(|(_, e)| e.newest_position()) {
                    Some(goal) => walk(client, memory, goal, *stop, now),
                    None => Ok(Progress::Running),
                }
            }
            Step::Kill(key) => kill(client, memory, key.as_deref(), now),
            _ => in_world(step, game_mut(client)?, memory, now),
        }
    }
}

/// Steps that only need the game itself.
fn in_world(step: &Step, game: &mut InGame, memory: &mut Memory, now: f64) -> Outcome {
    let world = &mut game.world;
    match step {
        Step::Camera {
            yaw,
            pitch,
            distance,
        } => {
            let pitch = pitch.map(f32::to_radians);
            game.camera.set(yaw.to_radians(), pitch, *distance);
            Ok(Progress::Done)
        }
        Step::Eye(place) => {
            game.camera.fixed = place.map(|(from, to, fov)| engine::Camera {
                fov_y: fov.to_radians(),
                ..engine::Camera::look_at(from.into(), to.into())
            });
            Ok(Progress::Done)
        }
        Step::CameraStage(stage) => {
            game.camera.go_to(*stage);
            Ok(Progress::Done)
        }
        Step::CameraBehind => {
            game.camera.set(world.me.yaw(), None, None);
            Ok(Progress::Done)
        }
        Step::Target(who) => {
            let found = find(world, who).map(|(id, _)| id);
            if found.is_some() {
                world.select(found);
            }
            done_if(found.is_some())
        }
        Step::TargetTab => {
            world.select_next_monster(now);
            done_if(world.target().is_some())
        }
        Step::ClearTarget => {
            world.select(None);
            Ok(Progress::Done)
        }
        Step::Attack => {
            world.start_attack(now);
            if world.attacking() {
                Ok(Progress::Done)
            } else {
                Err("there is nothing to attack".into())
            }
        }
        Step::StopAttack => {
            world.stop_attack();
            Ok(Progress::Done)
        }
        Step::Skill(key) => {
            // Done when the server has shown the use.
            let index = match key {
                0 => world.skills.secret(),
                key => world.skills.with_hotkey(*key),
            };
            let index = index.ok_or("no such skill")?;
            let skill = &world.skills.0[index];
            let cooling = skill.remaining(now) > 0.0;
            if memory.acted {
                if cooling {
                    return Ok(Progress::Done);
                }
                not_refused(world)?;
            } else if !cooling {
                memory.acted = true;
                world.refused = None;
                world.use_skill(index, now);
            }
            Ok(Progress::Running)
        }
        Step::QuestOffer(accept) => {
            let offer = world.offers.first().map(|offer| offer.story);
            let story = offer.ok_or("nobody offers a quest")?;
            world.answer_quest(story, *accept);
            Ok(Progress::Done)
        }
        Step::Respawn => {
            if world.dead && memory.try_again(now) {
                world.respawn();
            }
            done_if(!world.dead)
        }
        Step::Equip(_)
        | Step::Unequip(_)
        | Step::MoveItem { .. }
        | Step::Use(_)
        | Step::Destroy(_) => item_step(step, world, memory),
        Step::Buy { template, quantity } => {
            let item = item_named(world, template)?;
            let before = |world: &World| world.inventory.count(&world.data, Wanted::Item(item));
            if !std::mem::replace(&mut memory.acted, true) {
                world.refused = None;
                memory.item = Some((Uuid::nil(), before(world) as u16));
                world.buy(item, *quantity, now);
            }
            not_refused(world)?;
            let had = memory.item.map_or(0, |(_, n)| u32::from(n));
            done_if(before(world) > had && !world.item_request_open())
        }
        Step::Sell { template, quantity } => {
            if !std::mem::replace(&mut memory.acted, true) {
                world.refused = None;
                let item = in_bag(world, template)?;
                let item = (item.id, item.quantity);
                memory.item = Some(item);
                world.sell(item.0, *quantity, now);
            }
            not_refused(world)?;
            done_if(fewer(world, memory) && !world.item_request_open())
        }
        Step::TradeInvite(_)
        | Step::TradeAnswer(_)
        | Step::TradeItem { .. }
        | Step::TradeGold(_)
        | Step::TradeConfirm
        | Step::TradeCancel
        | Step::TradeClose => trade_step(step, world, memory, now),
        other => Err(format!("{other:?} is not possible here")),
    }
}

/// The item with this key in the data files.
fn item_named(world: &World, key: &str) -> Result<ItemId, String> {
    let id = world.data.items.id_of(key);
    id.ok_or_else(|| format!("there is no item called {key}"))
}

/// The first one in the bag that a script calls so.
fn in_bag<'a>(world: &'a World, name: &str) -> Result<&'a ItemView, String> {
    let wanted = Wanted::named(&world.data, name);
    wanted
        .and_then(|wanted| world.inventory.first_in_bag(&world.data, wanted))
        .ok_or_else(|| format!("there is no {name} in the bag"))
}

fn item_step(step: &Step, world: &mut World, memory: &mut Memory) -> Outcome {
    let chosen = match memory.item {
        Some((id, _)) => id,
        None => {
            let item = match step {
                Step::Equip(t)
                | Step::Destroy(t)
                | Step::Use(t)
                | Step::MoveItem { template: t, .. } => in_bag(world, t)?,
                Step::Unequip(slot) => {
                    let worn = world.inventory.worn(*slot);
                    worn.ok_or("nothing is worn there")?
                }
                other => return Err(format!("{other:?} is not about an item")),
            };
            let quantity = item.quantity;
            let item = item.id;
            memory.item = Some((item, quantity));
            world.refused = None;
            world.item(match step {
                Step::Equip(_) => ItemRequest::Equip { item },
                Step::Destroy(_) => ItemRequest::Destroy { item },
                Step::Use(_) => ItemRequest::Use { item },
                Step::MoveItem { slot, .. } => ItemRequest::MoveInBag {
                    item,
                    to_slot: *slot,
                },
                _ => ItemRequest::Unequip { item },
            });
            item
        }
    };
    not_refused(world)?;
    let found = world.inventory.get(chosen);
    let equipped = found.is_some_and(|i| i.location == ItemLocation::Equipped);
    let done = match step {
        Step::Equip(_) => equipped,
        Step::Destroy(_) => found.is_none(),
        Step::Use(_) => fewer(world, memory),
        Step::MoveItem { slot, .. } => world.inventory.in_bag(*slot).map(|i| i.id) == Some(chosen),
        _ => !equipped,
    };
    done_if(done && !world.item_request_open())
}

/// The chosen item has lost units, or is gone.
fn fewer(world: &World, memory: &Memory) -> bool {
    memory.item.is_some_and(|(id, before)| {
        let now = world.inventory.get(id);
        now.is_none_or(|i| i.quantity < before)
    })
}

/// What was asked for in this step has been refused.
fn not_refused(world: &World) -> Result<(), String> {
    world.refused.clone().map_or(Ok(()), Err)
}

fn trade_step(step: &Step, world: &mut World, memory: &mut Memory, now: f64) -> Outcome {
    let first = !memory.acted;
    match step {
        Step::TradeInvite(name) => {
            if first {
                let (id, _) = world.player_named(name).ok_or("they are not in view")?;
                world.refused = None;
                world.trade_invite(id, now);
            }
        }
        Step::TradeAnswer(accept) => {
            let Some(from) = world.trade.invites.first().map(|i| i.from) else {
                return if first {
                    Err("nobody has asked to trade".into())
                } else {
                    done_if(!accept || world.trade.open.is_some())
                };
            };
            if first {
                world.refused = None;
                world.trade_answer(from, *accept, now);
            }
        }
        Step::TradeCancel if first => {
            world.trade_cancel();
        }
        Step::TradeClose => world.trade.ended = None,
        Step::TradeCancel => {}
        _ => return offer_step(step, world, memory, now),
    }
    memory.acted = true;
    match step {
        Step::TradeCancel | Step::TradeClose => {
            done_if(world.trade.open.is_none() && world.trade.asked.is_none())
        }
        Step::TradeAnswer(accept) => {
            not_refused(world)?;
            done_if(if *accept {
                world.trade.open.is_some()
            } else {
                world.trade.invites.is_empty()
            })
        }
        // The other player answers in another step.
        _ => not_refused(world).map(|()| Progress::Done),
    }
}

/// Steps inside an open trade.
fn offer_step(step: &Step, world: &mut World, memory: &mut Memory, now: f64) -> Outcome {
    if memory.acted {
        not_refused(world)?;
    }
    let Some(open) = &world.trade.open else {
        // The second confirmation ends the trade.
        let confirmed = memory.acted && matches!(step, Step::TradeConfirm);
        return if confirmed && world.trade.ended.is_some() {
            Ok(Progress::Done)
        } else {
            Err("there is no open trade".into())
        };
    };
    let view = &open.view;
    match step {
        Step::TradeItem { template, offered } => {
            let named = item_named(world, template)?;
            let mut items = view.mine.items.iter();
            let inside = items.find(|i| i.template == named).map(|i| i.id);
            if inside.is_some() == *offered {
                return Ok(Progress::Done);
            }
            if !std::mem::replace(&mut memory.acted, true) {
                let item = match inside {
                    Some(item) => item,
                    None => in_bag(world, template)?.id,
                };
                world.refused = None;
                world.trade_toggle(item, now);
            }
            Ok(Progress::Running)
        }
        Step::TradeGold(gold) => {
            if view.mine.gold == *gold {
                return Ok(Progress::Done);
            }
            if !std::mem::replace(&mut memory.acted, true) {
                world.refused = None;
                world.trade_gold(*gold, now);
            }
            Ok(Progress::Running)
        }
        Step::TradeConfirm => match open.confirm_state(now) {
            ConfirmState::Confirmed => Ok(Progress::Done),
            ConfirmState::Ready if !memory.acted => {
                let version = view.version;
                memory.acted = true;
                world.refused = None;
                world.trade_confirm(version, now);
                Ok(Progress::Running)
            }
            // A change got in between.
            ConfirmState::Ready | ConfirmState::LookFirst if memory.acted => {
                Err("the confirmation was cleared".into())
            }
            ConfirmState::NothingOffered => Err("nobody offers anything".into()),
            _ => Ok(Progress::Running),
        },
        other => Err(format!("{other:?} is not a step of a trade")),
    }
}

fn shop(client: &mut Client, memory: &mut Memory, open: bool, now: f64) -> Outcome {
    let game = game_mut(client)?;
    if game.world.shop.is_some() == open {
        return Ok(Progress::Done);
    }
    if !open {
        client.perform(Action::CloseShop, now);
        return Ok(Progress::Running);
    }
    // It opens at the end of what the merchant says.
    match &game.world.talk {
        Some(talk) if talk.waiting => {}
        Some(talk) if talk.options.is_empty() => game.world.talk_on(now),
        Some(_) => return Err("the merchant asks something first".into()),
        None if memory.try_again(now) => {
            let npc = game.world.shop_in_reach();
            let (npc, _) = npc.ok_or("there is no merchant in reach")?;
            client.perform(Action::OpenShop(npc), now);
        }
        None => {}
    }
    Ok(Progress::Running)
}

/// A step of a conversation is done when the server has answered it.
fn talk(step: &Step, world: &mut World, memory: &mut Memory, now: f64) -> Outcome {
    if let Some(before) = memory.lines {
        // A shop opens with the end, which is an answer too.
        return done_if(u64::from(world.answers) > before);
    }
    memory.lines = Some(world.answers.into());
    world.refused = None;
    match step {
        Step::Talk(key) => {
            if world.leave_talk() {
                return Err("another conversation is open".into());
            }
            let somebody = world.nearest(|e| is_somebody(world, e, key));
            let (target, _) = somebody.ok_or("nobody like that is in view")?;
            world.talk_to(target, now);
        }
        Step::TalkOn => {
            let talk = world.talk.as_ref().ok_or("there is no conversation")?;
            if talk.can_choose() {
                return Err("there is something to choose".into());
            }
            world.talk_on(now);
        }
        Step::Choose(text) => {
            let talk = world.talk.as_ref().ok_or("there is no conversation")?;
            let option = talk.options.iter().position(|o| o.contains(text.as_str()));
            let option = option.ok_or_else(|| format!("only {:?} can be chosen", talk.options))?;
            world.choose(option as u8);
        }
        _ => {
            if !world.leave_talk() {
                return Err("there is no conversation".into());
            }
        }
    }
    not_refused(world)?;
    Ok(Progress::Running)
}

fn enter_portal(client: &mut Client, memory: &mut Memory, now: f64) -> Outcome {
    let world = &game(client)?.world;
    let from = memory.map.get_or_insert(world.map.id);
    if world.map.id != *from {
        return Ok(Progress::Done);
    }
    let here = world.me.position();
    let portals = world.map.portal.iter();
    let goal = portals
        .map(|p| Vec3::new(p.center[0], 0.0, p.center[1]))
        .min_by(|a, b| ground_distance(*a, here).total_cmp(&ground_distance(*b, here)))
        .ok_or("this map has no portal")?;
    // Being there is not enough: the server has to let us through.
    walk(client, memory, goal, 0.3, now)?;
    Ok(Progress::Running)
}

/// Done when the line has come back from the server.
fn say(client: &mut Client, memory: &mut Memory, line: String, now: f64) -> Outcome {
    let before = *memory.lines.get_or_insert(client.social.chat.total);
    if !std::mem::replace(&mut memory.acted, true) {
        game_mut(client)?.world.refused = None;
        client.perform(Action::Say(line), now);
        return Ok(Progress::Running);
    }
    not_refused(&game(client)?.world)?;
    let new = client.social.chat.total.saturating_sub(before) as usize;
    let lines = client.social.chat.lines();
    let mut lines = lines.collect::<Vec<_>>().into_iter().rev().take(new);
    let me = client.social.me();
    done_if(lines.any(|l| l.from.as_deref() == Some(me)))
}

/// Invitations show no effect here; everything else changes the lists.
fn social(client: &mut Client, memory: &mut Memory, request: &SocialRequest, now: f64) -> Outcome {
    const NO_NEWS_IS_GOOD_NEWS: f64 = 1.0;
    if !std::mem::replace(&mut memory.acted, true) {
        game_mut(client)?.world.refused = None;
        memory.last_try = Some(now);
        client.perform(Action::Social(request.clone()), now);
        return Ok(Progress::Running);
    }
    not_refused(&game(client)?.world)?;
    let social = &client.social;
    done_if(match request {
        SocialRequest::FriendAdd { name } => social.is_friend(name),
        SocialRequest::FriendRemove { name } => !social.is_friend(name),
        SocialRequest::IgnoreAdd { name } => social.is_ignored(name),
        SocialRequest::IgnoreRemove { name } => !social.is_ignored(name),
        SocialRequest::PartyLeave => social.state.party.is_none(),
        SocialRequest::PartyKick { name } => !social.is_in_party(name),
        SocialRequest::GuildCreate { .. } => social.state.guild.is_some(),
        SocialRequest::GuildLeave => social.state.guild.is_none(),
        SocialRequest::GuildKick { name } => !social.is_in_guild(name),
        _ => memory
            .last_try
            .is_some_and(|sent| now - sent > NO_NEWS_IS_GOOD_NEWS),
    })
}

/// Accepts or declines the first invitation to a party or guild.
fn answer(
    client: &mut Client,
    memory: &mut Memory,
    to_guild: bool,
    accept: bool,
    now: f64,
) -> Outcome {
    if !std::mem::replace(&mut memory.acted, true) {
        let mut invites = client.social.invites.iter();
        let invite = invites.find(|i| i.guild.is_some() == to_guild);
        let invite = invite.ok_or("there is no such invitation")?;
        let from = invite.from.clone();
        let request = match (invite.guild.clone(), accept) {
            (None, true) => SocialRequest::PartyAccept { from },
            (None, false) => SocialRequest::PartyDecline { from },
            (Some(guild), true) => SocialRequest::GuildAccept { guild },
            (Some(guild), false) => SocialRequest::GuildDecline { guild },
        };
        game_mut(client)?.world.refused = None;
        client.perform(Action::Social(request), now);
        return Ok(Progress::Running);
    }
    not_refused(&game(client)?.world)?;
    let state = &client.social.state;
    done_if(match (accept, to_guild) {
        (false, _) => true,
        (true, false) => state.party.is_some(),
        (true, true) => state.guild.is_some(),
    })
}

// --- Parts of steps ---------------------------------------------------------

fn done_if(done: bool) -> Outcome {
    Ok(if done {
        Progress::Done
    } else {
        Progress::Running
    })
}

fn game(client: &Client) -> Result<&InGame, String> {
    client.in_game().ok_or_else(|| "not in the world".into())
}

fn game_mut(client: &mut Client) -> Result<&mut InGame, String> {
    client
        .in_game_mut()
        .ok_or_else(|| "not in the world".into())
}

fn place(client: &Client) -> Place<'_> {
    match &client.screen {
        Screen::Login => Place::Login,
        Screen::Characters => Place::Characters,
        Screen::InGame(game) => Place::World(&game.world, &client.social),
    }
}

/// Whether a condition holds. An error if it cannot come true any more
/// because the client has left the world or lost the connection.
fn check(client: &Client, condition: &Condition) -> Result<bool, String> {
    let place = place(client);
    if condition.needs_world() && !matches!(place, Place::World(..)) {
        return Err("the client is no longer in the world".into());
    }
    let holds = condition.holds(&place);
    if !holds {
        condition.hopeless(&place).map_or(Ok(()), Err)?;
    }
    let entering = client.network.progress().is_some() || client.characters.waiting.is_some();
    if !holds && *condition == Condition::InWorld && !entering {
        return Err("the client is not in the world and not entering it".into());
    }
    Ok(holds)
}

fn find<'a>(world: &'a World, who: &Who) -> Option<(EntityId, &'a Entity)> {
    match who {
        Who::NearestMonster(key) => world.nearest(|e| is_monster(&world.data, e, key.as_deref())),
        Who::Player(name) => world.player_named(name),
        Who::Npc(key) => world.nearest(|e| is_npc(&world.data, e, key.as_deref())),
        Who::Somebody(key) => world.nearest(|e| is_somebody(world, e, key)),
    }
}

fn log_in(
    client: &mut Client,
    memory: &mut Memory,
    username: &str,
    password: &str,
    mode: Mode,
    now: f64,
) -> Outcome {
    if !std::mem::replace(&mut memory.acted, true) {
        client.perform(Action::Disconnect, now);
        client.login.username = username.to_owned();
        let action = Action::LogIn {
            username: username.to_owned(),
            password: password.to_owned(),
            mode,
            stay: client.login.can_stay && client.login.stay,
        };
        client.perform(action, now);
        return Ok(Progress::Running);
    }
    match &client.screen {
        Screen::Login => match &client.login.message {
            Some(why) if client.network.progress().is_none() => Err(why.clone()),
            _ => Ok(Progress::Running),
        },
        _ => done_if(client.characters.waiting.is_none()),
    }
}

fn choose_character(client: &mut Client, memory: &mut Memory, name: &str, now: f64) -> Outcome {
    if !matches!(client.screen, Screen::Characters) {
        return Err("not at character selection".into());
    }
    let screen = &mut client.characters;
    if screen.waiting.is_some() {
        return Ok(Progress::Running);
    }
    let found = screen.list.iter().find(|c| c.name == name).map(|c| c.id);
    if found.is_some() {
        screen.selected = found;
        return Ok(Progress::Done);
    }
    if memory.acted {
        let why = screen.message.clone();
        return Err(why.unwrap_or_else(|| "the character was not created".into()));
    }
    memory.acted = true;
    client.perform(Action::CreateCharacter(name.to_owned()), now);
    Ok(Progress::Running)
}

fn enter(client: &mut Client, memory: &mut Memory, now: f64) -> Outcome {
    match &client.screen {
        Screen::InGame(_) => return Ok(Progress::Done),
        Screen::Login => return Err("not logged in".into()),
        Screen::Characters => {}
    }
    if client.characters.waiting.is_some() {
        return Ok(Progress::Running);
    }
    if memory.acted {
        let why = client.characters.message.clone();
        return Err(why.unwrap_or_else(|| "the server did not let us in".into()));
    }
    let id = client.characters.selected.ok_or("no character selected")?;
    memory.acted = true;
    client.perform(Action::EnterWorld(id), now);
    Ok(Progress::Running)
}

fn walk(client: &mut Client, memory: &mut Memory, goal: Vec3, stop: f32, now: f64) -> Outcome {
    let world = &game(client)?.world;
    if world.dead {
        return Err("the character is dead".into());
    }
    let radius = world.data.game.player.radius;
    let from = world.me.position();
    let dir = memory
        .navigator
        .direction(&world.map, radius, from, goal, stop, now);
    client.autopilot = Some(dir.unwrap_or_default());
    done_if(dir.is_none())
}

/// Clicks the middle of someone's body until that selects them. Turns the
/// camera while they are out of the picture or hidden, as a person would.
fn click(client: &mut Client, ctx: &Context, memory: &mut Memory, who: &Who, now: f64) -> Outcome {
    let world = &game(client)?.world;
    if memory.clicked.is_some() && world.target() == memory.clicked {
        return Ok(Progress::Done);
    }
    let Some((id, _)) = find(world, who) else {
        return Ok(Progress::Running);
    };
    if memory.try_again(now) {
        let at = picking::screen_position(ctx, &client.models, world, id, now);
        let can_hit =
            |at: &Vec2| picking::entity_at(ctx, &client.models, world, *at, now) == Some(id);
        if let Some(at) = at.filter(can_hit) {
            memory.clicked = Some(id);
            client.injected.click = Some(at);
        } else if let Screen::InGame(game) = &mut client.screen {
            game.camera.yaw += 0.7;
        }
    }
    Ok(Progress::Running)
}

/// A place in the window where a click hits no one, away from the UI.
fn empty_spot(client: &Client, ctx: &Context, now: f64) -> Option<Vec2> {
    let world = &client.in_game()?.world;
    let size = ctx.viewport();
    (2..=8)
        .flat_map(|x| (4..=7).map(move |y| Vec2::new(x as f32, y as f32) / 10.0))
        .map(|part| part * size)
        .find(|at| picking::entity_at(ctx, &client.models, world, *at, now).is_none())
}

/// Walks to a drop and takes it, with the key's action or with a click.
fn pick_up(
    client: &mut Client,
    memory: &mut Memory,
    nearest: Option<EntityId>,
    by_click: bool,
    ctx: &Context,
    now: f64,
) -> Outcome {
    let world = &game(client)?.world;
    let bag = world.inventory.bag();
    let count = bag.iter().map(|i| u32::from(i.quantity)).sum::<u32>();
    let (id, before) = match memory.drop {
        Some(drop) => drop,
        None => {
            let id = nearest.ok_or("there is no loot of ours")?;
            *memory.drop.insert((id, count))
        }
    };
    let Some(loot) = world.entities.get(&id) else {
        // The item and the end of the drop may arrive in either order.
        if count > before {
            return Ok(Progress::Done);
        }
        if memory.last_try.is_none() {
            return Err("the loot disappeared".into());
        }
        return Ok(Progress::Running);
    };
    let goal = loot.newest_position();
    let reach = world.data.game.world.loot_pickup_range * 0.6;
    if ground_distance(world.me.position(), goal) > reach {
        walk(client, memory, goal, reach, now)?;
        return Ok(Progress::Running);
    }
    client.autopilot = Some([0.0, 0.0]);
    if memory.try_again(now) {
        if by_click {
            let world = &game(client)?.world;
            client.injected.click = picking::screen_position(ctx, &client.models, world, id, now);
        } else {
            game_mut(client)?.world.pick_up(id, now);
        }
    }
    Ok(Progress::Running)
}

/// Finds a monster and fights until it is dead. Dying is part of the game:
/// respawns and goes on.
fn kill(client: &mut Client, memory: &mut Memory, key: Option<&str>, now: f64) -> Outcome {
    let world = &mut game_mut(client)?.world;
    if world.dead {
        memory.engaged = false;
        if memory.try_again(now) {
            world.respawn();
        }
        client.autopilot = Some([0.0, 0.0]);
        return Ok(Progress::Running);
    }
    if memory.engaged && world.target_died {
        return Ok(Progress::Done);
    }
    let range = world.data.game.player.attack_range;
    let victim = world
        .target_entity()
        .filter(|e| memory.engaged && !e.dead)
        .map(|e| (e.newest_position(), world.distance_to(e)));
    let Some((position, distance)) = victim else {
        memory.engaged = false;
        let next = world
            .nearest(|e| is_monster(&world.data, e, key))
            .map(|(id, _)| id);
        if next.is_some() {
            world.select(None);
            world.select(next);
            memory.engaged = true;
            return Ok(Progress::Running);
        }
        // None in sight: look where they live.
        let here = world.me.position();
        let home = world
            .map
            .spawner
            .iter()
            .filter(|s| {
                let named = |k| world.data.monsters.id_of(k) == Some(s.monster);
                key.is_none_or(named)
            })
            .map(|s| Vec3::new(s.center[0], 0.0, s.center[1]))
            .min_by(|a, b| ground_distance(*a, here).total_cmp(&ground_distance(*b, here)))
            .ok_or("no such monster lives on this map")?;
        walk(client, memory, home, 2.0, now)?;
        return Ok(Progress::Running);
    };
    if distance < range && memory.try_again(now) {
        if !world.attacking() {
            world.start_attack(now);
        }
        let ready = world.skills.0.first().is_some_and(|s| {
            s.readiness(world.stats.mana, now) == Readiness::Ready && distance < s.def.range
        });
        if ready {
            world.use_skill(0, now);
        }
    }
    walk(client, memory, position, range * 0.7, now)?;
    Ok(Progress::Running)
}

/// The player can do nothing but stop the countdown. Waiting, looking and what
/// the showcase's server does are not the player's doing.
fn allowed_while_leaving(step: &Step) -> bool {
    matches!(
        step,
        Step::StopLeaving
            | Step::Menu(MenuStep::QuitNow)
            | Step::Press(KeyCode::Escape)
            | Step::Wait(_)
            | Step::Measure { .. }
            | Step::WaitUntil(_)
            | Step::Expect(_)
            | Step::RepeatUntil { .. }
            | Step::End { .. }
            | Step::Screenshot(_)
            | Step::CopyAsset(..)
            | Step::Cue(_)
            | Step::Vfx(_)
            | Step::Exit
    )
}

/// Where an effect of the script is. `caster`: the player's feet and where
/// they face; `at`: another place for its origin. With a target the origin
/// faces it, as somebody does who casts at something; else it faces as the
/// player does, or along +Z at another place.
pub(crate) fn effect_points(
    (feet, yaw): (Vec3, f32),
    at: Option<Vec3>,
    target: Option<Vec3>,
) -> Points {
    let origin = at.unwrap_or(feet);
    let facing = target.and_then(|target| yaw_towards(origin, target));
    let facing = facing.unwrap_or(if at.is_some() { 0.0 } else { yaw });
    let points = Points::new(Point::new(origin, Quat::from_rotation_y(facing)));
    match target {
        Some(target) => points.with("target", Point::at(target)),
        None => points,
    }
}

// --- Messages ---------------------------------------------------------------

/// The step as printed: without the password.
fn shown(step: &ScriptStep) -> String {
    match &step.step {
        Step::Login { username, .. } => format!("login {username} ***"),
        Step::TryLogin { username, .. } => format!("try_login {username} ***"),
        _ => step.text.clone(),
    }
}

/// What a person would see, to understand a failure.
fn situation(client: &Client, now: f64) -> String {
    match &client.screen {
        Screen::Login => match &client.login.message {
            Some(message) => format!(" (login screen: {message})"),
            None => " (login screen)".into(),
        },
        Screen::Characters => match &client.characters.message {
            Some(message) => format!(" (character selection: {message})"),
            None => " (character selection)".into(),
        },
        Screen::InGame(game) => {
            let world = &game.world;
            let p = world.me.position();
            let mut text = format!(
                " (in the world at {:.1} {:.1}, health {}, {} entities in view",
                p.x,
                p.z,
                world.stats.hp,
                world.entities.len()
            );
            if let Some(line) = world.log.recent(now, 10.0, 1).last() {
                text += &format!(", last message: {}", line.text);
            }
            text + ")"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn script(text: &str) -> Script {
        super::super::parse::parse(text, &HashMap::new()).unwrap()
    }

    #[test]
    fn an_effect_of_a_script_is_where_the_line_says() {
        let feet = Vec3::new(4.0, 1.0, 5.0);
        let forwards = |points: &Points| points.origin().rotation * Vec3::Z;
        // At the player's feet, facing as the player does (yaw 90: along +X).
        let points = effect_points((feet, std::f32::consts::FRAC_PI_2), None, None);
        assert_eq!(points.origin().position, feet);
        assert!(forwards(&points).abs_diff_eq(Vec3::X, 1e-5));
        assert_eq!(points.get("target"), None);
        // With a target the caster faces it.
        let target = Vec3::new(4.0, 3.0, -7.0);
        let points = effect_points((feet, 0.0), None, Some(target));
        assert!(forwards(&points).abs_diff_eq(-Vec3::Z, 1e-5));
        assert_eq!(points.get("target"), Some(Point::at(target)));
        // Somewhere else.
        let at = Vec3::new(-10.0, 0.5, 0.0);
        let points = effect_points((feet, 1.0), Some(at), None);
        assert_eq!(points.origin(), Point::at(at));
        let points = effect_points((feet, 1.0), Some(at), Some(at + Vec3::X));
        assert!(forwards(&points).abs_diff_eq(Vec3::X, 1e-5));
        // On itself: no direction to face, and no crash.
        let points = effect_points((feet, 0.0), Some(at), Some(at));
        assert_eq!(points.origin(), Point::at(at));
    }

    #[test]
    fn quitting_is_a_good_end_only_of_the_last_step() {
        let quit_at = |at| {
            let mut runner = Runner::new(script("menu quit\nwait 9"));
            runner.at = at;
            runner.client_quit();
            runner.result.unwrap()
        };
        assert!(quit_at(0).unwrap_err().contains("line 2: `wait 9`"));
        // `quit_now` as the last step is done before the client closes.
        assert!(quit_at(1).is_ok() && quit_at(2).is_ok());
    }

    #[test]
    fn whoever_leaves_can_only_wait_or_stay() {
        let allowed = |line: &str| allowed_while_leaving(&script(line).steps[0].step);
        for line in [
            "leave cancel",
            "menu quit_now",
            "press esc",
            "wait 1",
            "wait_until not leaving",
            "expect leaving",
            "screenshot a.png",
        ] {
            assert!(allowed(line), "{line}");
        }
        for line in [
            "leave",
            "leave start",
            "logout",
            "menu logout",
            "menu options",
            "press f",
            "attack",
            "scroll 1",
            "drag 1 1",
        ] {
            assert!(!allowed(line), "{line}");
        }
    }
}
