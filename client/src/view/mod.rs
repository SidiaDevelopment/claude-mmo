//! Drawing who and what is in the world on top of its scenery, which is in the crate
//! `scenery`: characters, name plates, effects, and what the mouse points at. Reads
//! [`crate::game::World`], never changes it.

pub mod actors;
mod animation;
pub mod backdrop;
pub mod camera;
mod fading;
pub mod nameplates;
pub mod picking;
pub mod raycast;
mod sparks;
mod spell_light;
pub mod townsfolk;
pub mod vfx;
