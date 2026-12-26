//! Stories: NPC interactions and quests as node graphs (docs/story-graphs.md).
//! Pure functions and data: no I/O, no async, no clock, no randomness of its
//! own. README.md in this crate shows how to drive it from the outside.
//!
//! 1. **Format**, [`mod@file`]: what is in `data/stories/<key>.json`.
//!    [`file::parse`] reads it, [`file::StoryFile::to_json`] writes it.
//! 2. **Checks**: [`check`] finds everything that is wrong with a story,
//!    [`compile`] does the same and returns the [`Story`] that is run. Both
//!    need the [`Names`] of the things a story can refer to.
//! 3. **All stories together**, [`Stories`]: which of them begin when a
//!    character talks to somebody, kills or picks up something.
//! 4. **Interpreter**: [`advance`] takes a [`Run`] from one place where it
//!    waits to the next and returns [`Effect`]s, which the caller performs.
//! 5. **Quests of one character**: [`QuestBook`].
//!
//! Parts that several stories use are in [`PieceFile`]s. [`compile`] builds
//! them in, so that everything from 3 on never sees one.
//!
//! For the editor: stories in plain English, [`Words`]; one story told in
//! order, [`outline`]; the storylines, [`overview`], and what changes them;
//! [`search`] and [`where_used`]; the [`rewards_table`].
//!
//! [`walk`] plays a quest in every way there is and finds dead ends.
//!
//! [`Sandbox`] puts 3 to 5 together for a single pretended character: for
//! tests, for the editor, and as the example of how a caller has to do it.

mod build_in;
mod canvas;
mod compile;
mod cut;
pub mod file;
mod links;
mod marks;
mod names;
mod outline;
mod piece;
mod problem;
mod quest;
mod questlines;
mod rewards;
mod rewire;
mod run;
mod sandbox;
mod search;
mod slots;
mod stories;
mod text;
mod values;
mod view;
mod walk;
mod words;

use std::fmt;

use ids::{AreaId, NpcId, PersonId, SpotId};
use serde::{Deserialize, Serialize};

pub use build_in::{BuiltIn, Inside, MAX_NESTING};
pub use canvas::{Canvas, Group, Note};
pub use compile::{check, check_piece, compile};
pub use cut::{Cut, Uncut};
pub use ids::StoryId;
pub use marks::Mark;
pub use names::{KnownNpc, KnownStory, Names};
pub use outline::{outline, Deed, Does, Ending, Outline, OutlineLine, Part, StagePart, WhenLine};
pub use piece::{parse_piece, ParsedPiece, PieceFile, PieceInput};
pub use problem::{Problem, Severity};
pub use quest::{Escort, Event, Happening, Progress, Quest, QuestBook, QuestStatus, QuestStep};
pub use questlines::{
    overview, put_in_line, remove_requirement, rename_line, require, Arrow, Edit, Overview,
    QuestCard, Questline, Refused, Reward, StageShort, Talker,
};
pub use rewards::{
    line_sums, rewards_from_csv, rewards_table, rewards_to_csv, set_level, set_reward, Cell,
    ItemCell, LineSum, RewardAt, RewardRow,
};
pub use rewire::{Ready, StoryEdit, Unfit};
pub use run::{
    advance, Change, Effect, Fault, Happened, Reason, Run, ShownOption, Turn, Unexpected, Waits,
    MAX_STEPS,
};
pub use sandbox::{Asked, Sandbox, Talked};
pub use search::{search, where_used, Hit, HitAt, In, Sought, Usage};
pub use slots::{Held, SlotAt, SlotInfo, SlotType};
pub use stories::{
    By, Entry, Exchange, Objective, QuestInfo, Stage, Stories, Story, Talk, Target, Topic,
    OTHER_TOPIC,
};
pub use text::{Shown, Text};
pub use values::{Value, WhyNot, MAX_DEPTH};
pub use view::{Dice, View};
pub use walk::{
    walk, way_to_start, Act, Bounds, Finding, Found, NoWay, Setting, Walked, Way, WayStep, World,
};
pub use words::{PieceTitle, StoryTitle, Titles, Words};

/// Most options, outs, inputs, objectives, or things in an exchange, that one
/// node can have, and most quests that one can require.
pub const MAX_PARTS: usize = 32;

/// The variables from here on belong to the choices with answers that can be
/// chosen only once: this number and that of the box. Bit n of the value is
/// set when the answer n (0 is the first) was chosen. They are stored like any
/// other variable, and a story can have none of its own here.
pub const FIRST_ONCE_VAR: VarId = VarId(0x8000);

/// Most and least that somebody can think of a player.
pub const MAX_REGARD: i32 = 100;

macro_rules! numbers_within_a_story {
    ($($(#[$doc:meta])* $name:ident;)+) => {$(
        $(#[$doc])*
        #[derive(
            Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default, Serialize,
            Deserialize,
        )]
        pub struct $name(pub u16);

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }
    )+};
}

numbers_within_a_story! {
    /// A node of a story. 0 is none. The database stores that of a stage.
    NodeId;
    /// A variable of a story. 0 is none. Stored in the database.
    VarId;
}

/// Somebody who can be talked to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Who {
    /// One of the townsfolk.
    Person(PersonId),
    Npc(NpcId),
}

/// Where one can be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    /// Close to a place of the townsfolk.
    Spot(SpotId),
    /// Within an area of a map.
    Area(AreaId),
}

/// Whose line it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Speaker {
    Player,
    Narrator,
    Who(Who),
}

/// The states of `worldclock::weather::State`, under the names they have in
/// stories. The caller translates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Weather {
    Clear,
    Fair,
    Overcast,
    Mist,
    Rain,
    HeavyRain,
    /// Thunderstorm.
    Storm,
}

/// How far a character is with a quest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// Never started.
    #[default]
    None,
    Active,
    Done,
    Failed,
}

/// How a quest ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Done,
    Failed,
}

/// Compiles and runs the examples in README.md.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
