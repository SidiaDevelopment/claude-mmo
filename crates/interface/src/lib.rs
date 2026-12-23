//! Screens of the game as data.
//!
//! A [`Screen`] is a tree of named elements (frames, texts, bars, buttons)
//! that is stored in a file under `assets/ui`. The client draws it with the
//! values of the running game; the editor draws the same file with sample
//! values and changes it. What an element shows comes from the game by name
//! (see [`hud`] for the names of the screen in the world).
//!
//! Pieces that are used in many places are components, and a screen has instances of
//! them (see [`component`]).
//!
//! Code of the game works with elements through scripts (see [`script`]).
//!
//! Every element has a reference, the names on the way to it: `own/health`.
//! Code and other elements point at an element with it.

pub mod catalogue;
pub mod component;
pub mod draw;
pub mod file;
pub mod hud;
pub mod panels;
pub mod picture;
pub mod screen;
pub mod script;
pub mod skin;
pub mod style;

pub use catalogue::{Catalogue, Values};
pub use component::{Component, Components};
pub use draw::{design, live, live_in, live_with, Drawn, Placed, Show, Source};
pub use file::ScreenFile;
pub use panels::Library;
pub use screen::{Anchor, Arrange, Element, Fill, Font, Kind, Screen, Tint};
pub use style::Styles;
