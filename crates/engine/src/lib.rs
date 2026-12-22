//! Small 3D client engine: window and loop, input, lit meshes, egui UI,
//! projection helpers and screenshots. It knows nothing about any particular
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
//!             player: ctx.load_model("assets/models/player.gltf")?,
//!             previous: Vec3::ZERO,
//!             position: Vec3::ZERO,
//!         })
//!     })?;
//!     Ok(())
//! }
//! ```
//!
//! `examples/demo.rs` shows everything together.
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

mod app;
mod camera;
mod color;
mod context;
mod error;
mod gltf_load;
mod input;
mod mesh_data;
mod render;
mod time;
mod ui_focus;

pub use egui;
pub use glam;

pub use glam::{Mat4, Quat, Vec2, Vec3};
pub use winit::event::MouseButton;
pub use winit::keyboard::KeyCode;

pub use app::{run, App, AppConfig};
pub use camera::{Camera, Projected, Ray};
pub use color::Color;
pub use context::{Context, Light};
pub use error::{EngineError, ModelError, ScreenshotError};
pub use gltf_load::load_gltf;
pub use input::Input;
pub use mesh_data::{MeshData, Vertex};
pub use render::Mesh;
pub use time::FixedTimestep;
