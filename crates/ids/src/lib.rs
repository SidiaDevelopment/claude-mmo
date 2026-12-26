//! The numbers that identify the things the game knows, one type per kind.
//!
//! A number is written next to the text key of a thing in the files under
//! `data/`, never changes and is never used again, because the database
//! stores it. Protocol, server state, rules and database use only these
//! numbers; keys, names and values are in the data holders of `gamedata`.
//!
//! 0 is never the id of anything. An id can still hold it, or any other
//! number that nothing has, when it was decoded from a message: whoever
//! receives one looks it up in the game data before relying on it.
//!
//! This crate depends on no other of the workspace, so that `protocol`,
//! `gamedata` and `rules` can all use it.

use std::fmt;

use serde::{Deserialize, Serialize};

/// A number that cannot be an id of the kind: 0, negative or too large.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidId {
    pub kind: &'static str,
    pub number: i64,
}

impl fmt::Display for InvalidId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} is not a valid {} id", self.number, self.kind)
    }
}

impl std::error::Error for InvalidId {}

/// What all kinds of ids have in common.
pub trait Id: Copy + Eq + Ord + std::hash::Hash + fmt::Debug + fmt::Display {
    /// What it identifies, in one word for messages: "item".
    const KIND: &'static str;

    /// Refuses 0 and what is too large.
    fn from_number(number: i64) -> Result<Self, InvalidId>;

    fn number(self) -> u16;
}

macro_rules! ids {
    ($($(#[$doc:meta])* $name:ident, $kind:literal;)+) => {$(
        $(#[$doc])*
        #[derive(
            Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
        )]
        pub struct $name(pub u16);

        impl Id for $name {
            const KIND: &'static str = $kind;

            fn from_number(number: i64) -> Result<Self, InvalidId> {
                match u16::try_from(number) {
                    Ok(valid) if valid != 0 => Ok(Self(valid)),
                    _ => Err(InvalidId { kind: $kind, number }),
                }
            }

            fn number(self) -> u16 {
                self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }

        /// From a database column (INTEGER).
        impl TryFrom<i32> for $name {
            type Error = InvalidId;

            fn try_from(number: i32) -> Result<Self, InvalidId> {
                Self::from_number(number.into())
            }
        }

        /// From a gRPC field.
        impl TryFrom<u32> for $name {
            type Error = InvalidId;

            fn try_from(number: u32) -> Result<Self, InvalidId> {
                Self::from_number(number.into())
            }
        }

        impl From<$name> for i32 {
            fn from(id: $name) -> i32 {
                id.0.into()
            }
        }

        impl From<$name> for u32 {
            fn from(id: $name) -> u32 {
                id.0.into()
            }
        }
    )+};
}

ids! {
    /// `[[item]]` in data/items.toml. Stored in the database.
    ItemId, "item";
    /// `[[monster]]` in data/monsters.toml.
    MonsterId, "monster";
    /// `[[npc]]` in data/npcs.toml.
    NpcId, "npc";
    /// `[[skill]]` in data/skills.toml.
    SkillId, "skill";
    /// data/maps/<key>.toml. Stored in the database.
    MapId, "map";
    /// `[[person]]` in data/maps/<map>.people.toml. Unique over all maps.
    PersonId, "person";
    /// `[[spot]]` in data/maps/<map>.people.toml: a place where townsfolk do
    /// something. Unique over all maps.
    SpotId, "spot";
    /// `[[activity]]` in data/activities.toml: what somebody is doing.
    ActivityId, "activity";
    /// data/stories/<key>.json: a node graph for talk, a quest or both. Its
    /// quest goes by the same number. Stored in the database.
    StoryId, "story";
    /// data/stories/pieces/<key>.json: a part that several stories use. Built
    /// into them when they are loaded, so nothing at run time knows it.
    PieceId, "piece";
    /// `[[area]]` in data/maps/<map>.toml. Unique over all maps.
    AreaId, "area";
    /// `[[object]]` in data/maps/<map>.toml: something that can be used.
    /// Unique over all maps.
    ObjectId, "object";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_numbers_from_1_to_65535_are_ids() {
        assert_eq!(ItemId::try_from(1i32), Ok(ItemId(1)));
        assert_eq!(MapId::try_from(65535u32), Ok(MapId(65535)));
        for wrong in [0, -1, 65536, i32::MIN, i32::MAX] {
            assert!(ItemId::try_from(wrong).is_err(), "{wrong}");
        }
        assert!(MapId::try_from(u32::MAX).is_err());
        let error = MapId::try_from(0u32).unwrap_err();
        assert_eq!(error.to_string(), "0 is not a valid map id");
    }
}
