use ids::{ItemId, StoryId};

use crate::{QuestStatus, VarId, Weather, Who};

/// The character and the world, as conditions and texts see them. Everything
/// that earlier effects changed has to be in it.
pub trait View {
    /// The name of the character.
    fn player(&self) -> &str;

    /// The hour that the clock of the world shows, 0 to 23.
    fn hour(&self) -> u8;

    fn weather(&self) -> Weather;

    fn level(&self) -> u32;

    fn gold(&self) -> u64;

    /// How many the character has, counted where an exchange would take them.
    fn carried(&self, item: ItemId) -> u32;

    /// 0 if it was never set.
    fn var(&self, story: StoryId, var: VarId) -> i32;

    /// What somebody thinks of the character, -100 to 100. 0 at first.
    fn regard(&self, who: Who) -> i32;

    /// See [`crate::QuestBook::status`].
    fn quest(&self, story: StoryId) -> QuestStatus;

    /// See [`crate::QuestBook::objective`]. The first objective is 0.
    fn objective(&self, story: StoryId, objective: usize) -> u32;
}

/// Returns a random number from 0 to below the one given, which is never 0.
pub type Dice<'a> = dyn FnMut(u32) -> u32 + 'a;
