//! Small 3D client engine: window and loop, input, lit and
//! animated meshes, shadows, sound, egui UI, projection helpers and screenshots. It knows nothing about any particular
//! game and depends on no other crate of this workspace.
//!
//! # Usage
//!
//! Implement [`App`] and pass a constructor to [`run`]:
//!
//! ```no_run
//! use engine::{egui, run, App, AppConfig, Camera, Color, Context, Mesh};
//! use engine::{KeyCode, Mat4, MouseButton, Vec3};
//!
//! struct Game {
//!     player: Mesh,
//!     previous: Vec3,
//!     position: Vec3,
//! }
//!
//! impl App for Game {
//!     // 20 times per second: game logic.
//!     fn fixed_update(&mut self, ctx: &mut Context) {
//!         self.previous = self.position;
//!         if !ctx.ui_wants_keyboard() && ctx.input().key_held(KeyCode::KeyW) {
//!             self.position.z += 6.0 * ctx.fixed_dt();
//!         }
//!     }
//!
//!     // Once per displayed frame: camera, drawing, UI.
//!     fn frame(&mut self, ctx: &mut Context) {
//!         let position = self.previous.lerp(self.position, ctx.alpha());
//!         ctx.set_camera(Camera::look_at(position + Vec3::new(0.0, 4.0, -8.0), position));
//!         ctx.draw(&self.player, Mat4::from_translation(position), Color::WHITE);
//!
//!         let ui = ctx.egui();
//!         egui::Window::new("Menu").show(&ui, |ui| {
//!             if ui.button("Quit").clicked() {
//!                 ctx.exit();
//!             }
//!         });
//!
//!         // A nameplate above the player.
//!         let head = position + Vec3::Y * (self.player.bounds().1.y + 0.3);
//!         if let Some(at) = ctx.world_to_screen(head).visible() {
//!             ui.layer_painter(egui::LayerId::background()).text(
//!                 egui::pos2(at.x, at.y),
//!                 egui::Align2::CENTER_BOTTOM,
//!                 "Player",
//!                 egui::FontId::proportional(16.0),
//!                 egui::Color32::WHITE,
//!             );
//!         }
//!
//!         // A click into the world.
//!         if ctx.input().mouse_pressed(MouseButton::Left) && !ctx.ui_wants_pointer() {
//!             if let Some(ground) = ctx.mouse_ray().and_then(|ray| ray.intersect_ground(0.0)) {
//!                 println!("clicked the ground at {ground}");
//!             }
//!         }
//!     }
//! }
//!
//! fn main() -> Result<(), engine::EngineError> {
//!     run(AppConfig { title: "My game".into(), ..Default::default() }, |ctx| {
//!         Ok(Game {
//!             player: ctx.load_model("assets/models/player.glb")?,
//!             previous: Vec3::ZERO,
//!             position: Vec3::ZERO,
//!         })
//!     })?;
//!     Ok(())
//! }
//! ```
//!
//! `examples/demo` shows everything together.
//!
//! # Animated models, shadows, many instances, sound
//!
//! ```no_run
//! use engine::{AnimatedModel, Animator, Color, Context, Mat4, Mesh, PlayMode, Sound, Vec3};
//!
//! struct Assets {
//!     wolf: AnimatedModel, // loaded once per model
//!     sword: Mesh,
//!     tree: Mesh,
//!     forest: Vec<(Mat4, Color)>,
//!     howl: Sound,
//!     music: Sound,
//! }
//!
//! struct Wolf {
//!     animator: Animator, // one per character: `assets.wolf.animator()`
//!     position: Vec3,
//!     moving: bool,
//! }
//!
//! fn frame(ctx: &mut Context, assets: &Assets, wolf: &mut Wolf) {
//!     // Say every frame what should play; it only changes when it differs.
//!     let clip = if wolf.moving { "walk" } else { "idle" };
//!     wolf.animator.play(clip, PlayMode::Loop, 0.2);
//!     wolf.animator.update(ctx.frame_dt());
//!
//!     let transform = Mat4::from_translation(wolf.position);
//!     ctx.draw_animated(&assets.wolf, &wolf.animator, transform, Color::WHITE);
//!     // Something held by a joint moves with it.
//!     if let Some(jaw) = wolf.animator.joint("jaw") {
//!         ctx.draw(&assets.sword, transform * jaw, Color::WHITE);
//!     }
//!
//!     // One draw call, however many trees.
//!     ctx.draw_instanced(&assets.tree, assets.forest.iter().copied());
//!
//!     let camera = *ctx.camera();
//!     ctx.audio().set_listener(wolf.position, camera.target - camera.position);
//!     ctx.audio().play_music(&assets.music, 0.5, 2.0);
//! }
//!
//! fn attack(ctx: &mut Context, assets: &Assets, wolf: &mut Wolf) {
//!     wolf.animator.play("attack", PlayMode::Once, 0.1);
//!     ctx.audio().play_at(&assets.howl, wolf.position, 1.0);
//! }
//! ```
//!
//! Shadows are on from the start; see [`Context::set_shadows`]. So are the
//! other lighting effects; [`Context::set_effects`] switches them, and
//! [`Context::set_atmosphere`] gives a place its light and fog.
//! With [`Context::set_surroundings`], ambient light knows how much of the sky each
//! place sees and what the sun lights around it; [`Context::set_light_levels`] is
//! for the weather. See `crates/engine/LIGHTS.md`. Normal maps, highlights
//! and ground with real bumps come from the [`Detail`] of a [`Material`]; see
//! `crates/engine/TEXTURES.md`. Fields of real grass have a path of their own:
//! see [`Context::draw_grass`] and `crates/engine/GRASS.md`. A calculated sky
//! with clouds, and light, reflections and fog that come from it, is switched on
//! with [`Context::set_sky`], its stars and moon with [`Context::set_night`]; see `crates/engine/SKY.md`. Smoke, fire and sparks
//! come from [`Context::create_emitter`] and [`Context::burst`]
//! (`crates/engine/PARTICLES.md`), circles of runes, beams, shockwaves and the
//! trail of a blade from [`Context::draw_effect`] and [`Context::draw_ribbon`]
//! (`crates/engine/EFFECTS.md`), glow around bright things from
//! [`Context::set_bloom`] (`crates/engine/POST.md`).
//! Sharper shadows that reach further ([`Context::set_shadow_quality`]) and trees
//! that move in the wind ([`Mesh::swaying`]) are described in
//! `crates/engine/SHADOWS.md`. Lanterns, fires and spells light what is around them
//! with [`Context::create_light`]; see `crates/engine/LIGHTS.md`. A sea with waves,
//! a beach and boats comes from [`Context::set_water`]; see
//! `crates/engine/WATER.md`. Rain, wet ground and lightning come from
//! [`Context::set_weather`]; see `crates/engine/WEATHER.md`.
//!
//! # Conventions
//!
//! * World space is right-handed, **Y up, in metres**. The ground is the XZ
//!   plane.
//! * Models **face +Z** and stand on their origin (feet at y = 0). To face the
//!   horizontal direction `d`, rotate by `Mat4::from_rotation_y(yaw)` with
//!   `yaw = d.x.atan2(d.z)`; yaw 0 is +Z, positive yaw turns towards +X.
//! * On-screen positions are in **UI points** from the top left, for the mouse,
//!   egui and the projection helpers alike. One point is
//!   [`Context::pixels_per_point`] physical pixels. Only window sizes
//!   ([`AppConfig::size`], [`Context::set_window_size`]) are in pixels.
//! * [`Color`] is linear; use [`Color::srgb`] or [`Color::hex`] for picked
//!   colours. UI colours are egui's own `Color32`.
//!
//! Use the re-exported [`egui`] and [`glam`] instead of depending on them
//! directly, so the versions always match.

mod animation;
mod app;
mod audio;
mod camera;
mod cloudscape;
mod color;
mod context;
mod effects;
mod error;
mod gltf_load;
mod grass;
pub mod import;
mod input;
mod inspect;
mod lighting;
mod lights;
mod material;
mod mesh_data;
mod model_files;
mod model_import;
mod night;
mod particles;
mod plume;
mod post;
mod render;
mod rgb9e5;
mod scattering;
mod shadow_quality;
mod sky;
mod surroundings;
mod sway;
mod time;
mod ui_focus;
mod water;
mod weather;

pub use egui;
pub use glam;

pub use glam::{Mat4, Quat, Vec2, Vec3};
pub use winit::event::MouseButton;
pub use winit::keyboard::KeyCode;

pub use animation::{AnimatedModelData, Animator, PlayMode, Rig};
pub use app::{run, App, AppConfig};
pub use audio::{Audio, Loop, Playing, Sound};
pub use camera::{Camera, Projected, Ray};
pub use cloudscape::{CloudQuality, Cloudscape};
pub use color::Color;
pub use context::Context;
pub use effects::{EffectBlend, EffectLook, EffectShape, RibbonPoint};
pub use error::{EngineError, ModelError, ScreenshotError, SoundError};
pub use gltf_load::{
    load_animated_gltf, load_animated_gltf_from, load_gltf, load_gltf_from, load_gltf_marks,
    load_gltf_marks_from, load_gltf_sharing, Beside, Mark, Pictures,
};
pub use grass::{GrassPlant, GrassStyle, GrassView, Wind, GRASS_PUSHERS};
pub use input::Input;
pub use inspect::{
    inspect_mesh, inspect_model, inspect_model_sharing, inspect_texture_size, Finding, FindingKind,
    ModelReport, LEAST_SIZE, MOST_SIZE, MOST_TEXTURE_SIDE, MOST_TRIANGLES, TEXTURE_BLOCK,
};
pub use lighting::{AmbientOcclusion, Atmosphere, Effects, Light, SurfaceDetail};
pub use lights::{Cone, Flicker, LocalLight, LocalLightStats, LocalLighting, PointLight, Still};
pub use material::{
    Detail, Displacement, HeightMap, Layer, Material, NormalMap, TextureData, TexturedPart,
};
pub use mesh_data::{MeshData, Vertex};
pub use model_files::model_pictures;
pub use model_import::ImportStats;
pub use night::Night;
pub use particles::{
    longest_life, ChildAt, Emitter, ParticleBlend, ParticleChild, ParticleSprite, ParticleStyle,
    SpawnArea, MAX_PARTICLES,
};
pub use plume::{Plume, PlumeForm};
pub use post::{Bloom, NightLook};
pub use render::{
    AnimatedModel, CpuTimes, DisplayInfo, EffectPicture, FilmFrame, GpuTimes, GpuTiming,
    GraphicsInterface, Grass, GrassPatch, Mesh, PartTimes, PassStats, PostTimes, RenderStats,
    Uploads,
};
pub use shadow_quality::ShadowQuality;
pub use sky::{CloudFront, CloudSide, Clouds, Sky, SkyFog};
pub use surroundings::{LightLevels, Lighting, Surroundings, SurroundingsStats};
pub use sway::{Sway, SwayParts};
pub use time::FixedTimestep;
pub use water::{
    boat_rim, Floating, Hull, InlandVertex, InlandWater, Mooring, Sea, Shore, Surf, Water,
    WaterLook, WaterObstacle, WaterQuality, Waves,
};
pub use weather::{DistantRain, Lightning, RainCover, RainQuality, Weather};
