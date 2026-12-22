//! Screens of the game as data.
//!
//! A [`Screen`] is a tree of named elements (frames, texts, bars, buttons)
//! that is stored in a file under `assets/ui`. The client draws it with the
//! values of the running game; the editor draws the same file with sample
//! values and changes it. What an element shows comes from the game by name
//! (see [`hud`] for the names of the screen in the world).
//!
//! Every element has a reference, the names on the way to it: `own/health`.
//! Code and other elements point at an element with it.

pub mod catalogue;
pub mod draw;
pub mod file;
pub mod hud;
pub mod panels;
pub mod screen;
pub mod skin;
pub mod style;

pub use catalogue::{Catalogue, Values};
pub use draw::{design, live, live_in, live_with, Drawn, Placed, Show, Source};
pub use file::ScreenFile;
pub use panels::Library;
pub use screen::{Anchor, Element, Font, Icon, Kind, Screen, Tint};
pub use style::Styles;
