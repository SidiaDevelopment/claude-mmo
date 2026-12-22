//! Players, monsters, loot and the marks on the ground around them.

use std::collections::HashMap;
use std::f32::consts::{FRAC_PI_2, PI};
use std::path::Path;

use engine::{Color, Context, Mat4, Mesh, MeshData, ModelError, Vec3};
use gamedata::GameData;
use protocol::EntityId;

use crate::game::effects::CORPSE_SECONDS;
use crate::game::entities::Kind;
use crate::game::interpolation::lerp_angle;
use crate::game::{ground_distance, World};

/// How fast a character's body follows its facing.
const TURN_RATE: f32 = 14.0;
/// Radius of the ring around players.
const PLAYER_RING: f32 = 0.75;

/// Meshes shared by all maps.
pub struct Models {
    player: Mesh,
    monsters: HashMap<String, Mesh>,
    loot: Mesh,
    sword: Mesh,
    /// Outer radius 1.
    ring: Mesh,
}

impl Models {
    pub fn load(ctx: &Context, assets: &Path, data: &GameData) -> Result<Self, ModelError> {
        let mut monsters = HashMap::new();
        for monster in data.monsters.values() {
            let mesh = ctx.load_model(assets.join(&monster.model))?;
            monsters.insert(monster.key.clone(), mesh);
        }
        Ok(Self {
            player: ctx.load_model(assets.join("models/player.gltf"))?,
            monsters,
            loot: ctx.load_model(assets.join("models/loot.gltf"))?,
            sword: ctx.create_mesh(&sword())?,
            ring: ctx.create_mesh(&MeshData::ring(0.86, 1.0, 48))?,
        })
    }

    fn of(&self, kind: &Kind) -> Option<&Mesh> {
        match kind {
            Kind::Player { .. } => Some(&self.player),
            Kind::Monster { key } => self.monsters.get(key),
            Kind::Loot { .. } => Some(&self.loot),
        }
    }

    /// Height of the visible model, for name plates and clicking.
    pub fn height(&self, kind: &Kind) -> f32 {
        self.of(kind).map_or(1.0, |m| m.bounds().1.y)
    }

    pub fn player_height(&self) -> f32 {
        self.player.bounds().1.y
    }
}

/// Upright, the grip at the origin; tinted by weapon.
fn sword() -> MeshData {
    let part = |size: Vec3, y: f32, color: u32| {
        MeshData::cuboid(size)
            .colored(Color::hex(color))
            .transformed(Mat4::from_translation(Vec3::Y * y))
    };
    let mut mesh = part(Vec3::new(0.05, 0.22, 0.05), -0.11, 0x4a3020);
    mesh.append(&part(Vec3::new(0.26, 0.05, 0.07), 0.11, 0xb08d3c));
    mesh.append(
        &MeshData::tapered_box((0.09, 0.03), (0.05, 0.02), 0.85)
            .colored(Color::WHITE)
            .transformed(Mat4::from_translation(Vec3::Y * 0.16)),
    );
    mesh
}

/// Colour of a weapon by its strength.
fn weapon_tint(data: &GameData, template: &str) -> Color {
    match data.items.get(template).map_or(0, |d| d.attack) {
        0..=5 => Color::hex(0xb5835a),
        6..=10 => Color::hex(0xd5dbe3),
        _ => Color::hex(0xfff0c0),
    }
}

/// The step of a walking character: phase of the bobbing and how much of it.
struct Gait {
    last: Vec3,
    phase: f32,
    amount: f32,
}

/// Remembers what drawing needs from one frame to the next.
#[derive(Default)]
pub struct Actors {
    gaits: HashMap<EntityId, Gait>,
    /// Facing of the player's own body.
    own_yaw: Option<f32>,
}

struct Pose {
    position: Vec3,
    yaw: f32,
    dead: bool,
    /// 0..1 while striking.
    lunge: f32,
    /// 1..0 after being hit.
    flash: f32,
    /// (phase, amount) of walking.
    walk: (f32, f32),
}

impl Pose {
    fn matrix(&self, lying: Mat4) -> Mat4 {
        let stand = Mat4::from_translation(self.position) * Mat4::from_rotation_y(self.yaw);
        if self.dead {
            return stand * lying;
        }
        let (phase, amount) = self.walk;
        stand
            * Mat4::from_translation(Vec3::new(
                0.0,
                phase.sin().abs() * 0.07 * amount,
                self.lunge * 0.35,
            ))
            * Mat4::from_rotation_z(phase.sin() * 0.05 * amount)
            * Mat4::from_rotation_x(self.lunge * 0.22 + 0.05 * amount)
    }

    fn tint(&self) -> Color {
        let shade = if self.dead { 0.55 } else { 1.0 };
        Color::linear(
            shade + 1.6 * self.flash,
            shade * (1.0 - 0.6 * self.flash),
            shade * (1.0 - 0.6 * self.flash),
        )
    }
}

impl Actors {
    /// `own_position` is where the player is drawn in this frame.
    pub fn draw(
        &mut self,
        ctx: &mut Context,
        models: &Models,
        world: &World,
        own_position: Vec3,
        now: f64,
    ) {
        let dt = ctx.frame_dt();
        self.gaits
            .retain(|id, _| *id == world.you || world.entities.contains_key(id));

        let turned = lerp_angle(
            self.own_yaw.unwrap_or(world.me.yaw()),
            world.me.yaw(),
            1.0 - (-TURN_RATE * dt).exp(),
        );
        self.own_yaw = Some(turned);
        let own = Pose {
            position: own_position,
            yaw: turned,
            dead: world.dead,
            lunge: world.effects.lunge(world.you, now),
            flash: world.effects.flash(world.you, now),
            walk: self.walk(world.you, own_position, dt),
        };
        let weapon = world.inventory.weapon().map(|i| i.template.as_str());
        draw_player(ctx, models, world, &own, weapon);

        for (id, entity) in &world.entities {
            let (position, yaw) = world.drawn(entity, now);
            let pose = Pose {
                position,
                yaw,
                dead: entity.dead,
                lunge: world.effects.lunge(*id, now),
                flash: world.effects.flash(*id, now),
                walk: self.walk(*id, position, dt),
            };
            match &entity.kind {
                Kind::Player { weapon } => {
                    draw_player(ctx, models, world, &pose, weapon.as_deref());
                }
                Kind::Monster { .. } => {
                    if let Some(mesh) = models.of(&entity.kind) {
                        ctx.draw(mesh, pose.matrix(on_its_side(mesh)), pose.tint());
                    }
                }
                Kind::Loot { yours, .. } => draw_loot(ctx, models, position, yaw, *yours, now),
            }
        }

        for corpse in &world.effects.corpses {
            let Some(mesh) = models.monsters.get(&corpse.monster) else {
                continue;
            };
            let age = ((now - corpse.start) / CORPSE_SECONDS) as f32;
            // Falls over at once and sinks into the ground at the end.
            let sink = ((age - 0.7) / 0.3).max(0.0) * 0.6;
            let pose = Pose {
                position: corpse.position - Vec3::Y * sink,
                yaw: corpse.yaw,
                dead: true,
                lunge: 0.0,
                flash: 0.0,
                walk: (0.0, 0.0),
            };
            ctx.draw(mesh, pose.matrix(on_its_side(mesh)), pose.tint());
        }

        self.draw_target_ring(ctx, models, world, now);
    }

    fn draw_target_ring(&self, ctx: &mut Context, models: &Models, world: &World, now: f64) {
        let Some(target) = world.target_entity() else {
            return;
        };
        let (radius, color) = match &target.kind {
            Kind::Monster { key } => {
                // Around the whole body, which is longer than it is wide.
                let bounds = models.monsters.get(key).map(|m| m.bounds());
                let body = bounds.map_or(0.5, |(lo, hi)| hi.max(-lo).with_y(0.0).max_element());
                let color = if world.attacking() {
                    0xff3020
                } else {
                    0xffa020
                };
                (body + 0.2, color)
            }
            _ => (PLAYER_RING, 0x40a0ff),
        };
        let (position, _) = world.drawn(target, now);
        ring(ctx, models, position, radius, Color::hex(color).scaled(1.3));
    }

    fn walk(&mut self, id: EntityId, position: Vec3, dt: f32) -> (f32, f32) {
        let gait = self.gaits.entry(id).or_insert(Gait {
            last: position,
            phase: 0.0,
            amount: 0.0,
        });
        let moved = ground_distance(gait.last, position).min(1.0);
        gait.last = position;
        gait.phase = (gait.phase + moved * 2.4).rem_euclid(2.0 * PI);
        let walking = if dt > 0.0 && moved / dt > 0.5 {
            1.0
        } else {
            0.0
        };
        gait.amount += (walking - gait.amount) * (1.0 - (-12.0 * dt).exp());
        (gait.phase, gait.amount)
    }
}

fn draw_player(
    ctx: &mut Context,
    models: &Models,
    world: &World,
    pose: &Pose,
    weapon: Option<&str>,
) {
    let on_the_back =
        Mat4::from_translation(Vec3::new(0.0, 0.18, 0.9)) * Mat4::from_rotation_x(-FRAC_PI_2);
    let body = pose.matrix(on_the_back);
    ctx.draw(&models.player, body, pose.tint());
    if let Some(weapon) = weapon {
        // In the right hand, pointing forward and up, and outward so that the
        // body does not hide it from behind; swung down in a strike.
        let hand = Mat4::from_translation(Vec3::new(-0.38, 0.78, 0.12))
            * Mat4::from_rotation_z(0.45)
            * Mat4::from_rotation_x(0.95 + pose.lunge * 0.9);
        ctx.draw(&models.sword, body * hand, weapon_tint(&world.data, weapon));
    }
}

fn draw_loot(ctx: &mut Context, models: &Models, at: Vec3, yaw: f32, yours: bool, now: f64) {
    let transform = Mat4::from_translation(at) * Mat4::from_rotation_y(yaw);
    if yours {
        ctx.draw(&models.loot, transform, Color::WHITE.scaled(1.2));
        let pulse = 0.62 + 0.08 * (now * 4.0).sin() as f32;
        ring(ctx, models, at, pulse, Color::hex(0xffd84a).scaled(1.4));
    } else {
        let size = Mat4::from_scale(Vec3::splat(0.8));
        let grey = Color::linear(0.45, 0.5, 0.6);
        ctx.draw(&models.loot, transform * size, grey);
    }
}

fn ring(ctx: &mut Context, models: &Models, at: Vec3, radius: f32, color: Color) {
    let transform = Mat4::from_translation(at + Vec3::Y * 0.04)
        * Mat4::from_scale(Vec3::new(radius, 1.0, radius));
    ctx.draw(&models.ring, transform, color);
}

/// Pose of a dead animal: rolled over, resting on its flank.
fn on_its_side(mesh: &Mesh) -> Mat4 {
    let (lo, hi) = mesh.bounds();
    Mat4::from_translation(Vec3::new(hi.y * 0.5, hi.x.max(-lo.x), 0.0))
        * Mat4::from_rotation_z(FRAC_PI_2)
}
