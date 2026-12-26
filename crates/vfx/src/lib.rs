//! Effects from `.vfx` files: the format and what plays it.
//!
//! An effect is a few layers on a line of time: particles, surfaces of light,
//! a ribbon behind a blade, a light, a shake of the camera, a darkening of the
//! world, a flash that fills the picture. `VFX.md` describes
//! the file for whoever writes one. A [`Library`] reads a folder of them, a
//! [`Player`] plays them on a [`Stage`], which the engine is.
//!
//! ```no_run
//! # fn frame(ctx: &mut engine::Context, camera: engine::Camera) {
//! use vfx::{Library, Player, Point, Points};
//! // Once.
//! let mut library = Library::open("assets/vfx");
//! library.load_pictures(ctx);
//! let mut player = Player::new();
//! // When the spell is cast.
//! let points = Points::at(engine::Vec3::ZERO).with("target", Point::at(engine::Vec3::X * 9.0));
//! let explosion = library.find("explosion").unwrap();
//! let id = player.play(&library, explosion, points, ctx.elapsed());
//! // In every frame.
//! let shake = player.update(ctx, &library, ctx.elapsed(), camera.position);
//! ctx.set_camera(shake.apply(camera));
//! # }
//! ```

mod curve;
mod effect;
mod head;
mod library;
mod parse;
mod player;
mod point;
mod read;
mod shake;
mod stage;
mod variables;

pub use curve::{Curve, Ease, Key, Piece};
pub use effect::{
    DimLayer, Effect, FlashLayer, Layer, LayerKind, LightLayer, Look, ParticlesLayer, Placement,
    PlumeLayer, PlumeShape, RibbonLayer, ShakeLayer, Shape, SoundLayer, SurfaceLayer,
};
pub use head::with_head;
pub use library::{is_name, EffectRef, Library, Report};
pub use parse::MOST_IN_A_BURST;
pub use player::{EffectId, PlayError, Player, REPLAY_STEPS, SLICES};
pub use point::{Point, Points};
pub use read::Problems;
pub use shake::Shake;
pub use stage::{Call, EffectSound, Listening, PictureNames, Recording, Stage};
pub use variables::{
    read_variants, variant_name, write_variants, Setting, Settings, Variable, Variants,
    VariantsFile,
};
