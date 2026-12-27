//! The player's own character as one sees and steers it: the client plays the game with
//! it, and the editor walks a map with it. Knows nothing of the network, of other
//! characters or of what a character can do besides walking.

pub mod body;
pub mod camera;
pub mod controls;
pub mod fading;
pub mod motion;
pub mod steps;
