//! Which sounds belong to what happened. Playing them is up to
//! [`crate::sound`].

use engine::Vec3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Sound {
    Hit,
    Skill,
    Hurt,
    Death,
    Loot,
    LevelUp,
    Coin,
    Click,
    Portal,
}

/// A sound to play, at a place in the world or close to the ear.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cue {
    pub sound: Sound,
    pub at: Option<Vec3>,
}

impl Cue {
    pub fn here(sound: Sound) -> Self {
        Self { sound, at: None }
    }

    pub fn at(sound: Sound, place: Vec3) -> Self {
        Self {
            sound,
            at: Some(place),
        }
    }
}
