//! How parts of a story are packed for the core of another area. The `story` crate has no
//! encoding for them, since they are never stored.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use story::{By, Change, Entry, Exchange, NodeId, Outcome, QuestStep, StoryId, VarId, Who};

type EntryParts = (StoryId, NodeId, By);

fn parts(entry: &Entry) -> EntryParts {
    (entry.story, entry.node, entry.by)
}

fn whole((story, node, by): EntryParts) -> Entry {
    Entry { story, node, by }
}

pub(super) mod entry {
    use super::*;

    pub fn serialize<S: Serializer>(entry: &Entry, to: S) -> Result<S::Ok, S::Error> {
        parts(entry).serialize(to)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Entry, D::Error> {
        EntryParts::deserialize(from).map(whole)
    }
}

pub(super) mod entry_list {
    use super::*;

    pub fn serialize<S: Serializer>(all: &[Entry], to: S) -> Result<S::Ok, S::Error> {
        to.collect_seq(all.iter().map(parts))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<Entry>, D::Error> {
        let all = Vec::<EntryParts>::deserialize(from)?;
        Ok(all.into_iter().map(whole).collect())
    }
}

pub(super) mod entries {
    use std::collections::VecDeque;

    use super::*;

    pub fn serialize<S: Serializer>(all: &VecDeque<Entry>, to: S) -> Result<S::Ok, S::Error> {
        to.collect_seq(all.iter().map(parts))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<VecDeque<Entry>, D::Error> {
        let all = Vec::<EntryParts>::deserialize(from)?;
        Ok(all.into_iter().map(whole).collect())
    }
}

#[derive(Serialize, Deserialize)]
enum ChangeParts {
    SetVar(VarId, i32),
    SetRegard(Who, i32),
    Start,
    Stage(NodeId),
    Finish(Outcome),
    Share(EntryParts),
}

type Items = Vec<(protocol::ItemId, u16)>;

#[derive(Serialize, Deserialize)]
struct OrderParts {
    story: StoryId,
    take: (Items, u32),
    give: (Items, u32, u32),
    with: Vec<ChangeParts>,
}

pub(super) mod order {
    use std::sync::Arc;

    use super::*;
    use crate::sim::story_state::Order;

    pub fn serialize<S: Serializer>(order: &Arc<Order>, to: S) -> Result<S::Ok, S::Error> {
        let with = order.with.iter().map(|change| match *change {
            Change::SetVar { var, value } => ChangeParts::SetVar(var, value),
            Change::SetRegard { who, value } => ChangeParts::SetRegard(who, value),
            Change::Quest(QuestStep::Start) => ChangeParts::Start,
            Change::Quest(QuestStep::Stage(node)) => ChangeParts::Stage(node),
            Change::Quest(QuestStep::Finish(outcome)) => ChangeParts::Finish(outcome),
            Change::Share(entry) => ChangeParts::Share(parts(&entry)),
        });
        let Exchange {
            take,
            take_gold,
            give,
            give_gold,
            give_xp,
        } = order.exchange.clone();
        let parts = OrderParts {
            story: order.story,
            take: (take, take_gold),
            give: (give, give_gold, give_xp),
            with: with.collect(),
        };
        parts.serialize(to)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Arc<Order>, D::Error> {
        let parts = OrderParts::deserialize(from)?;
        let with = parts.with.into_iter().map(|change| match change {
            ChangeParts::SetVar(var, value) => Change::SetVar { var, value },
            ChangeParts::SetRegard(who, value) => Change::SetRegard { who, value },
            ChangeParts::Start => Change::Quest(QuestStep::Start),
            ChangeParts::Stage(node) => Change::Quest(QuestStep::Stage(node)),
            ChangeParts::Finish(outcome) => Change::Quest(QuestStep::Finish(outcome)),
            ChangeParts::Share(entry) => Change::Share(whole(entry)),
        });
        Ok(Arc::new(Order {
            story: parts.story,
            exchange: Exchange {
                take: parts.take.0,
                take_gold: parts.take.1,
                give: parts.give.0,
                give_gold: parts.give.1,
                give_xp: parts.give.2,
            },
            with: with.collect(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gamedata::ids::{NpcId, PersonId};
    use story::{Run, Waits};

    use super::*;
    use crate::sim::story_state::{Memory, Order, Origin, StoryState};

    #[test]
    fn everything_about_the_stories_of_a_character_arrives() {
        let entry = Entry {
            story: StoryId(3),
            node: NodeId(4),
            by: By::Joined,
        };
        let who = [Who::Person(PersonId(5)), Who::Npc(NpcId(6))];
        let order = Arc::new(Order {
            story: StoryId(3),
            exchange: Exchange {
                take: vec![(protocol::ItemId(1), 2)],
                take_gold: 3,
                give: vec![(protocol::ItemId(4), 5)],
                give_gold: 6,
                give_xp: 7,
            },
            with: vec![
                Change::SetVar {
                    var: VarId(1),
                    value: -5,
                },
                Change::SetRegard {
                    who: who[0],
                    value: 9,
                },
                Change::Quest(QuestStep::Start),
                Change::Quest(QuestStep::Stage(NodeId(8))),
                Change::Share(entry),
            ],
        });
        let mut memory = Memory::default();
        memory.vars.insert((StoryId(3), VarId(1)), 12);
        memory.regards.insert(who[1], -3);
        let mut state = StoryState::default();
        state.now = memory.clone();
        let mut run = Run::silent(entry);
        run.waits = Waits::Exchange;
        run.rolls.insert(NodeId(4), 6);
        let origin = Some(Origin::at(entry));
        state.begin_later(entry);
        state.go_on_at(77, run.clone(), origin);
        state.suspend(run, order, [origin, None], memory);
        let packed = protocol::encode(&state).unwrap();
        let arrived: StoryState = protocol::decode(&packed).unwrap();
        assert_eq!(format!("{arrived:?}"), format!("{state:?}"));
    }
}
