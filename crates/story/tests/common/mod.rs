//! Small stories written in the test, and the things they can name.
#![allow(dead_code)]

use ids::{ItemId, MonsterId, NpcId, PersonId, SpotId, StoryId};
use serde_json::{json, Value};
use story::file::{parse, StoryFile};
use story::{compile, KnownNpc, KnownStory, Names, NodeId, Stories, Who};

pub const BAKER: Who = Who::Person(PersonId(1));
pub const GUARD: Who = Who::Person(PersonId(2));
pub const MERCHANT: Who = Who::Npc(NpcId(1));
pub const WOLF: MonsterId = MonsterId(1);
pub const PELT: ItemId = ItemId(1);
pub const FLOUR: ItemId = ItemId(2);
pub const GATE: SpotId = SpotId(1);

pub fn names() -> Names {
    let key = |text: &str| text.to_owned();
    let npc = |id, shop| KnownNpc {
        id: NpcId(id),
        shop,
    };
    Names {
        persons: [
            (key("baker"), PersonId(1)),
            (key("guard"), PersonId(2)),
            (key("twin"), PersonId(3)),
        ]
        .into(),
        npcs: [
            (key("merchant"), npc(1, true)),
            (key("beggar"), npc(2, false)),
            (key("twin"), npc(3, false)),
        ]
        .into(),
        monsters: [(key("wolf"), WOLF)].into(),
        items: [(key("pelt"), PELT), (key("flour"), FLOUR)].into(),
        spots: [(key("gate"), GATE)].into(),
        stories: [
            (
                key("other"),
                KnownStory {
                    id: StoryId(7),
                    quest: true,
                    stages: vec![NodeId(4)],
                },
            ),
            (
                key("chatter"),
                KnownStory {
                    id: StoryId(8),
                    quest: false,
                    stages: Vec::new(),
                },
            ),
        ]
        .into(),
        retired: [StoryId(66)].into(),
    }
}

/// A story called `test` with the quest and the variables 1 and 2.
pub fn quest(nodes: Value) -> Value {
    json!({
        "id": 1, "key": "test", "name": "Test",
        "quest": { "summary": "A test.", "repeatable": false },
        "vars": [ { "id": 1, "name": "one" }, { "id": 2, "name": "two" } ],
        "last_var": 100, "last_node": 1000, "nodes": nodes,
    })
}

pub fn read(story: &Value) -> StoryFile {
    let parsed = parse("test", &story.to_string());
    assert_eq!(parsed.problems, []);
    parsed.story.unwrap()
}

pub fn stories(files: &[Value]) -> Stories {
    let compiled = files.iter().map(|file| {
        let (story, _) = compile(&read(file), &names()).unwrap();
        story
    });
    compiled.collect()
}
