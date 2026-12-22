//! A clearing with everything in it.

use std::error::Error;

use engine::{
    egui, AmbientOcclusion, AnimatedModel, Animator, Camera, Color, Context, KeyCode, Mat4, Mesh,
    MeshData, MouseButton, PlayMode, Sound, Vec3,
};

use crate::options::Options;
use crate::Scene;

const CLIPS: [&str; 4] = ["idle", "walk", "attack", "death"];
const FADE: f32 = 0.2;
const RUN_SPEED: f32 = 6.0;
/// Metres per second at which the feet of the hero's `walk` clip do not slide.
const CLIP_SPEED: f32 = 4.8;

/// An animated character that stands somewhere and plays what the UI says.
struct Actor {
    label: &'static str,
    model: AnimatedModel,
    animator: Animator,
    weapon: Option<Mesh>,
    transform: Mat4,
    tint: Color,
}

impl Actor {
    fn draw(&self, ctx: &mut Context) {
        ctx.draw_animated(&self.model, &self.animator, self.transform, self.tint);
        if let (Some(weapon), Some(hand)) = (&self.weapon, self.animator.joint("hand_r")) {
            ctx.draw(weapon, self.transform * hand, Color::WHITE);
        }
    }

    fn set_clip(&mut self, clip: &str) {
        let mode = match clip {
            "idle" | "walk" => PlayMode::Loop,
            _ => PlayMode::Once,
        };
        // Models without the clip (the merchant only stands) keep theirs.
        self.animator.play(clip, mode, FADE);
    }
}

/// The character under the player's control.
struct Hero {
    actor: Actor,
    previous: Vec3,
    position: Vec3,
    yaw: f32,
}

pub struct Showcase {
    options: Options,
    ground: Mesh,
    /// (label, mesh, transform)
    props: Vec<(&'static str, Mesh, Mat4)>,
    /// Instances of one mesh, drawn together.
    forest: Vec<(Mesh, Vec<(Mat4, Color)>)>,
    actors: Vec<Actor>,
    crowd: Vec<Actor>,
    hero: Hero,
    sounds: Vec<(String, Sound)>,
    music: [(&'static str, Sound); 2],
    clip: usize,
    angle: f32,
    pitch: f32,
    distance: f32,
    volume: f32,
    seconds: f32,
}

impl Showcase {
    pub fn new(ctx: &mut Context, options: &Options) -> Result<Self, Box<dyn Error + Send + Sync>> {
        let models = options.assets.join("models");
        let animated = |name: &str| ctx.load_animated_model(models.join(format!("{name}.gltf")));
        let fixed = |name: &str| ctx.load_model(models.join(format!("{name}.gltf")));
        let player = animated("player")?;
        let wolf = animated("wolf")?;
        let boar = animated("boar")?;
        let bandit = animated("bandit")?;
        let merchant = animated("merchant")?;
        let sword = fixed("sword")?;
        let saber = fixed("saber")?;
        let fang = fixed("fang_blade")?;
        let tree = fixed("tree")?;
        let rock = fixed("rock")?;

        let place = |x: f32, z: f32, yaw: f32| {
            Mat4::from_translation(Vec3::new(x, 0.0, z)) * Mat4::from_rotation_y(yaw)
        };
        let actor = |label, model: &AnimatedModel, weapon: Option<&Mesh>, transform, tint| {
            let mut animator = model.animator();
            animator.play("idle", PlayMode::Loop, 0.0);
            Actor {
                label,
                model: model.clone(),
                animator,
                weapon: weapon.cloned(),
                transform,
                tint,
            }
        };
        let white = Color::WHITE;
        let mut actors = vec![
            actor(
                "Player, sword",
                &player,
                Some(&sword),
                place(-3.0, 0.0, 0.2),
                white,
            ),
            actor(
                "Bandit, sabre",
                &bandit,
                Some(&saber),
                place(-1.0, 0.0, 0.1),
                white,
            ),
            actor(
                "Player, fang blade",
                &player,
                Some(&fang),
                place(1.0, 0.0, 0.0),
                white,
            ),
            actor("Wolf", &wolf, None, place(3.0, 0.0, 0.5), white),
            actor("Boar", &boar, None, place(5.0, 0.0, 0.3), white),
            actor("Merchant", &merchant, None, place(-5.2, 0.0, 0.4), white),
        ];

        for actor in &mut actors {
            actor.set_clip(&options.clip);
        }

        // A group in which everyone does something else.
        let kinds = [&player, &wolf, &bandit, &boar];
        let crowd = (0..28)
            .map(|i| {
                let kind = kinds[i % kinds.len()];
                let armed = i % 2 == 0;
                let at = place(
                    8.0 + (i % 7) as f32 * 2.0,
                    -9.0 + (i / 7) as f32 * 2.2,
                    i as f32,
                );
                let mut one = actor("", kind, armed.then_some(&sword), at, white);
                one.animator.play(CLIPS[i / 7], PlayMode::Loop, 0.0);
                one.animator.seek(0.13 * i as f32 % 1.0);
                one
            })
            .collect();

        let props = vec![
            ("Portal", fixed("portal")?, place(0.0, -9.0, 0.0)),
            ("House", fixed("house")?, place(-13.0, -9.0, 0.5)),
            ("Well", fixed("well")?, place(-7.0, 5.0, 0.3)),
            ("Loot", fixed("loot")?, place(1.8, 3.0, -0.3)),
            ("Tree", tree.clone(), place(8.5, 4.0, 0.0)),
            ("Rock", rock.clone(), place(6.0, 5.0, 0.4)),
        ];

        // Around the clearing.
        let mut trees = Vec::new();
        let mut rocks = Vec::new();
        for i in 0..500u32 {
            let angle = i as f32 * 2.399_963; // golden angle: evenly spread
            let radius = 26.0 + i as f32 * 0.09;
            let size = 0.7 + (i * 37 % 60) as f32 / 100.0;
            let transform = place(radius * angle.sin(), radius * angle.cos(), angle * 3.0)
                * Mat4::from_scale(Vec3::splat(size));
            let tint = white.scaled(0.8 + (i * 53 % 40) as f32 / 100.0);
            let list = if i % 5 == 0 { &mut rocks } else { &mut trees };
            list.push((transform, tint));
        }

        let hero = Hero {
            actor: actor("Hero", &player, Some(&sword), Mat4::IDENTITY, white),
            previous: Vec3::new(-1.5, 0.0, 4.5),
            position: Vec3::new(-1.5, 0.0, 4.5),
            yaw: 0.0,
        };

        let load =
            |name: &str| ctx.load_sound(options.assets.join("sounds").join(format!("{name}.wav")));
        let mut sounds = Vec::new();
        for name in [
            "sword_hit",
            "skill_cast",
            "hurt",
            "death",
            "loot",
            "level_up",
            "coin",
            "click",
            "portal",
        ] {
            sounds.push((name.to_owned(), load(name)?));
        }
        let music = [
            ("Field", load("ambient_field")?),
            ("Town", load("ambient_town")?),
        ];

        Ok(Self {
            ground: ctx.create_mesh(&MeshData::checker_plane(
                200.0,
                100,
                Color::hex(0x6f9a55),
                Color::hex(0x668f4e),
            ))?,
            props,
            forest: vec![(tree, trees), (rock, rocks)],
            actors,
            crowd,
            hero,
            sounds,
            music,
            clip: CLIPS.iter().position(|c| *c == options.clip).unwrap_or(0),
            angle: options.angle.to_radians(),
            pitch: options.pitch.to_radians(),
            distance: options.distance,
            volume: 0.8,
            seconds: 0.0,
            options: options.clone(),
        })
    }

    fn sound(&self, name: &str) -> Option<Sound> {
        let found = self.sounds.iter().find(|(n, _)| n == name);
        found.map(|(_, sound)| sound.clone())
    }

    fn control_camera(&mut self, ctx: &mut Context) {
        let turning = ctx.input().mouse_held(MouseButton::Right) && !ctx.ui_wants_pointer();
        ctx.set_cursor_captured(turning);
        if turning {
            let moved = ctx.input().mouse_delta() * 0.005;
            self.angle -= moved.x;
            self.pitch = (self.pitch + moved.y).clamp(0.05, 1.45);
        }
        if !ctx.ui_wants_pointer() {
            self.distance = (self.distance - ctx.input().scroll()).clamp(2.0, 60.0);
        }
        let walked = self.hero.previous.lerp(self.hero.position, ctx.alpha());
        let target = Vec3::new(self.options.target.0, 1.0, self.options.target.1)
            + (walked - Vec3::new(-1.5, 0.0, 4.5));
        let (sin, cos) = self.angle.sin_cos();
        let level = self.pitch.cos();
        let offset = Vec3::new(sin * level, self.pitch.sin(), cos * level) * self.distance;
        ctx.set_camera(Camera::look_at(target + offset, target));
        // Heard from where the hero stands, turned like the camera.
        ctx.audio().set_listener(walked, -offset);
    }

    fn animate(&mut self, ctx: &Context) {
        let dt = ctx.frame_dt();
        self.seconds += dt;
        let all = self.actors.iter_mut().chain(&mut self.crowd);
        for actor in all.chain([&mut self.hero.actor]) {
            match self.options.time {
                Some(time) => actor.animator.seek(time),
                None => {
                    // Attacks and deaths repeat a moment after they ended.
                    actor.animator.update(dt);
                    if actor.animator.finished() && self.seconds % 3.0 < dt {
                        actor.set_clip(CLIPS[self.clip]);
                    }
                }
            }
        }
    }

    fn control_hero(&mut self, ctx: &mut Context) {
        let at = self.hero.previous.lerp(self.hero.position, ctx.alpha());
        self.hero.actor.transform =
            Mat4::from_translation(at) * Mat4::from_rotation_y(self.hero.yaw);
        if self.options.time.is_some() {
            return;
        }
        let animator = &mut self.hero.actor.animator;
        let attacking = animator.current() == Some("attack") && !animator.finished();
        let moving = self.hero.position != self.hero.previous;
        if ctx.input().key_pressed(KeyCode::Space) && !ctx.ui_wants_keyboard() {
            animator.play("attack", PlayMode::Once, 0.08);
            if let Some(sound) = self.sound("sword_hit") {
                ctx.audio().play_at(&sound, at, 1.0);
            }
        } else if moving {
            animator.play("walk", PlayMode::Loop, 0.15);
            animator.set_speed(RUN_SPEED / CLIP_SPEED);
        } else if !attacking {
            animator.play("idle", PlayMode::Loop, FADE);
        }
    }

    fn draw(&self, ctx: &mut Context) {
        ctx.draw(&self.ground, Mat4::IDENTITY, Color::WHITE);
        for (mesh, instances) in &self.forest {
            ctx.draw_instanced(mesh, instances.iter().copied());
        }
        for (_, mesh, transform) in &self.props {
            ctx.draw(mesh, *transform, Color::WHITE);
        }
        for actor in self.actors.iter().chain(&self.crowd) {
            actor.draw(ctx);
        }
        self.hero.actor.draw(ctx);
    }

    fn labels(&self, ctx: &Context) {
        let painter = ctx.egui().layer_painter(egui::LayerId::background());
        let props = self
            .props
            .iter()
            .map(|(label, mesh, transform)| (*label, mesh.bounds().1.y, transform));
        let actors = self.actors.iter().chain([&self.hero.actor]);
        let actors = actors.map(|a| (a.label, a.model.bounds().1.y, &a.transform));
        for (label, height, transform) in props.chain(actors) {
            let top = transform.transform_point3(Vec3::Y * (height + 0.25));
            if let Some(at) = ctx.world_to_screen(top).visible() {
                let at = egui::pos2(at.x, at.y);
                let font = egui::FontId::proportional(14.0);
                let align = egui::Align2::CENTER_BOTTOM;
                let shadow = egui::Color32::from_black_alpha(200);
                painter.text(
                    at + egui::vec2(1.0, 1.0),
                    align,
                    label,
                    font.clone(),
                    shadow,
                );
                painter.text(at, align, label, font, egui::Color32::WHITE);
            }
        }
    }

    fn ui(&mut self, ctx: &mut Context) {
        let mut chosen = None;
        egui::Window::new("Engine demo")
            .default_pos([12.0, 12.0])
            .default_width(220.0)
            .show(&ctx.egui(), |ui| {
                ui.label(format!("{:.1} ms per frame", ctx.frame_dt() * 1000.0));
                let stats = ctx.render_stats();
                ui.label(format!(
                    "{} draw calls, {} visible, {} casting shadows",
                    stats.scene.draw_calls + stats.shadows.draw_calls,
                    stats.scene.instances,
                    stats.shadows.instances
                ));
                ui.separator();
                ui.horizontal(|ui| {
                    for (i, clip) in CLIPS.iter().enumerate() {
                        if ui.selectable_label(self.clip == i, *clip).clicked() {
                            chosen = Some(i);
                        }
                    }
                });
                let mut shadows = ctx.shadows();
                if ui.checkbox(&mut shadows, "Shadows").changed() {
                    ctx.set_shadows(shadows);
                }
                let mut effects = ctx.effects();
                ui.checkbox(&mut effects.sky_light, "Sky light");
                ui.checkbox(&mut effects.tone_mapping, "Tone mapping");
                ui.checkbox(&mut effects.fog, "Fog");
                ui.horizontal(|ui| {
                    ui.label("Ambient occlusion:");
                    use AmbientOcclusion::{High, Low, Off};
                    for (quality, name) in [(Off, "Off"), (Low, "Low"), (High, "High")] {
                        ui.selectable_value(&mut effects.ambient_occlusion, quality, name);
                    }
                });
                ctx.set_effects(effects);
                ui.separator();
                if !ctx.audio().is_available() {
                    ui.label("No audio device");
                }
                ui.horizontal_wrapped(|ui| {
                    for (name, sound) in &self.sounds {
                        if ui.button(name).clicked() {
                            ctx.audio().play(sound, 1.0);
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Music:");
                    for (name, track) in &self.music {
                        if ui.button(*name).clicked() {
                            ctx.audio().play_music(track, 0.6, 1.5);
                        }
                    }
                    if ui.button("Off").clicked() {
                        ctx.audio().stop_music(1.0);
                    }
                });
                let slider = egui::Slider::new(&mut self.volume, 0.0..=1.0).text("Volume");
                if ui.add(slider).changed() {
                    ctx.audio().set_master_volume(self.volume);
                }
                let mut muted = ctx.audio().is_muted();
                if ui.checkbox(&mut muted, "Mute").changed() {
                    ctx.audio().set_muted(muted);
                }
            });
        if let Some(clip) = chosen {
            self.clip = clip;
            for actor in &mut self.actors {
                actor.set_clip(CLIPS[clip]);
            }
        }
    }
}

impl Scene for Showcase {
    fn fixed_update(&mut self, ctx: &mut Context) {
        self.hero.previous = self.hero.position;
        if ctx.ui_wants_keyboard() {
            return;
        }
        let axis = |plus, minus| {
            let held = |key| f32::from(u8::from(ctx.input().key_held(key)));
            held(plus) - held(minus)
        };
        // The camera is at `angle` seen from the hero and looks back at them.
        let (sin, cos) = self.angle.sin_cos();
        let forward = Vec3::new(-sin, 0.0, -cos);
        let right = Vec3::new(cos, 0.0, -sin);
        let wanted = forward * axis(KeyCode::KeyW, KeyCode::KeyS)
            + right * axis(KeyCode::KeyD, KeyCode::KeyA);
        if let Some(direction) = wanted.try_normalize() {
            self.hero.position += direction * RUN_SPEED * ctx.fixed_dt();
            self.hero.yaw = direction.x.atan2(direction.z);
        }
    }

    fn frame(&mut self, ctx: &mut Context) {
        self.control_camera(ctx);
        self.control_hero(ctx);
        self.animate(ctx);
        if ctx.input().mouse_pressed(MouseButton::Left) && !ctx.ui_wants_pointer() {
            let ground = ctx.mouse_ray().and_then(|ray| ray.intersect_ground(0.0));
            if let (Some(at), Some(sound)) = (ground, self.sound("coin")) {
                ctx.audio().play_at(&sound, at, 1.0);
            }
        }
        self.draw(ctx);
        self.labels(ctx);
        self.ui(ctx);
    }
}
