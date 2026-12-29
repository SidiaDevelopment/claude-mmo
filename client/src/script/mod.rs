//! Scripted mode: plays the game from a file of steps, without a person.
//! The format is documented in `client/README.md`.

mod condition;
mod film;
mod measure;
mod parse;
mod path;
mod runner;

pub use parse::{parse, Script};
pub(crate) use runner::effect_points;
pub use runner::Runner;
