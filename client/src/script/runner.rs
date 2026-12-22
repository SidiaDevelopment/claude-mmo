//! Carries out the steps of a script, one after the other, a little in every
//! frame.

use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

use engine::{Context, Vec2, Vec3};
use protocol::{EntityId, ItemRequest};
use uuid::Uuid;

use super::condition::{is_monster, Condition, Place};
use super::parse::{Script, ScriptStep, Step, Who};
use super::path::{reachable, Navigator};
use crate::client::{Client, InGame, Screen};
use crate::game::entities::Entity;
use crate::game::{ground_distance, World};
use crate::net::Mode;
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
    item: Option<Uuid>,
    /// Drop being picked up, and the bag's size before.
    drop: Option<(EntityId, usize)>,
    clicked: Option<EntityId>,
    /// `kill` has chosen its victim.
    engaged: bool,
    navigator: Navigator,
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
                if !matches!(step.step, Step::Wait(_) | Step::Hold { .. })
                    && over(step.timeout, step_started) =>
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
                game(client)?;
                if !std::mem::replace(&mut memory.acted, true) {
                    client.perform(Action::LeaveWorld, now);
                }
                Ok(Progress::Running)
            }
            Step::Wait(time) => done_if(elapsed >= time.as_secs_f64()),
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
            Step::Screenshot(path) => {
                if memory.frames == FRAMES_BEFORE_SCREENSHOT {
                    ctx.save_screenshot(path);
                }
                match self.screenshot.take() {
                    None => Ok(Progress::Running),
                    Some(result) => result.map(|()| Progress::Done),
                }
            }
            Step::Help(open) => {
                client.help_open = *open;
                Ok(Progress::Done)
            }
            Step::Press(key) => {
                game(client)?;
                client.injected.pressed.insert(*key);
                Ok(Progress::Done)
            }
            Step::Hold { keys, time } => {
                game(client)?;
                client.injected.held = keys.iter().copied().collect::<HashSet<_>>();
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
                let loot = world.nearest(Entity::is_my_loot).map(|(id, _)| id);
                pick_up(client, memory, loot, false, ctx, now)
            }
            Step::PickUpAll => {
                let world = &game(client)?.world;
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
        Step::Skill => {
            // Done when the server has shown the use.
            let skill = world.skills.0.first().ok_or("there is no skill")?;
            if memory.acted && skill.remaining(now) > 0.0 {
                return Ok(Progress::Done);
            }
            if skill.usable(now) && memory.try_again(now) {
                memory.acted = true;
                world.use_skill(0, now);
            }
            Ok(Progress::Running)
        }
        Step::Inventory(open) => {
            if game.inventory.open != *open {
                game.inventory.toggle();
            }
            Ok(Progress::Done)
        }
        Step::Respawn => {
            if world.dead && memory.try_again(now) {
                world.respawn();
            }
            done_if(!world.dead)
        }
        Step::Equip(_) | Step::Unequip | Step::MoveItem { .. } | Step::Destroy(_) => {
            item_step(step, world, memory)
        }
        other => Err(format!("{other:?} is not possible here")),
    }
}

fn item_step(step: &Step, world: &mut World, memory: &mut Memory) -> Outcome {
    let chosen = match memory.item {
        Some(id) => id,
        None => {
            let item = match step {
                Step::Equip(t) | Step::Destroy(t) | Step::MoveItem { template: t, .. } => world
                    .inventory
                    .first_in_bag(&world.data, t)
                    .ok_or_else(|| format!("there is no {t} in the bag"))?,
                _ => world.inventory.weapon().ok_or("no weapon is equipped")?,
            };
            let item = item.id;
            memory.item = Some(item);
            world.item(match step {
                Step::Equip(_) => ItemRequest::Equip { item },
                Step::Destroy(_) => ItemRequest::Destroy { item },
                Step::MoveItem { slot, .. } => ItemRequest::MoveInBag {
                    item,
                    to_slot: *slot,
                },
                _ => ItemRequest::Unequip { item },
            });
            item
        }
    };
    let equipped = world.inventory.weapon().map(|i| i.id) == Some(chosen);
    let done = match step {
        Step::Equip(_) => equipped,
        Step::Destroy(_) => world.inventory.get(chosen).is_none(),
        Step::MoveItem { slot, .. } => world.inventory.in_bag(*slot).map(|i| i.id) == Some(chosen),
        _ => !equipped,
    };
    done_if(done && !world.item_request_open())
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
        Screen::InGame(game) => Place::World(&game.world),
    }
}

/// Whether a condition holds. An error if it cannot come true any more
/// because the client has left the world or lost the connection.
fn check(client: &Client, condition: &Condition) -> Result<bool, String> {
    let place = place(client);
    if condition.needs_world() && !matches!(place, Place::World(_)) {
        return Err("the client is no longer in the world".into());
    }
    let holds = condition.holds(&place);
    let entering = client.network.progress().is_some() || client.characters.waiting.is_some();
    if !holds && *condition == Condition::InWorld && !entering {
        return Err("the client is not in the world and not entering it".into());
    }
    Ok(holds)
}

fn find<'a>(world: &'a World, who: &Who) -> Option<(EntityId, &'a Entity)> {
    match who {
        Who::NearestMonster(key) => world.nearest(|e| is_monster(e, key.as_deref())),
        Who::Player(name) => world.player_named(name),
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
        .direction(&world.collision, radius, from, goal, stop, now);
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
    let count = world.inventory.bag_count();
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
        let next = world.nearest(|e| is_monster(e, key)).map(|(id, _)| id);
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
            .filter(|s| key.is_none_or(|k| k == s.monster))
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
        let ready = world
            .skills
            .0
            .first()
            .is_some_and(|s| s.usable(now) && distance < s.def.range);
        if ready {
            world.use_skill(0, now);
        }
    }
    walk(client, memory, position, range * 0.7, now)?;
    Ok(Progress::Running)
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
