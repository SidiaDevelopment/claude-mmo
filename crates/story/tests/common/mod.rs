//! Small stories written in the test, and the things they can name.
#![allow(dead_code)]

use ids::{AreaId, AssetId, ItemId, MonsterId, NpcId, ObjectId, PersonId, SpotId, StoryId};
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
pub const CAMP: AreaId = AreaId(1);
pub const TRAP: ObjectId = ObjectId(1);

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
        spots: [(key("gate"), GATE), (key("both"), SpotId(2))].into(),
        areas: [(key("camp"), CAMP), (key("both"), AreaId(2))].into(),
        objects: [(key("trap"), TRAP)].into(),
        pieces: Default::default(),
        stories: [
            (
                key("other"),
                KnownStory {
                    id: StoryId(7),
                    quest: true,
                    stages: vec![NodeId(4)],
                    requires: Vec::new(),
                },
            ),
            (
                key("chatter"),
                KnownStory {
                    id: StoryId(8),
                    quest: false,
                    stages: Vec::new(),
                    requires: Vec::new(),
                },
            ),
        ]
        .into(),
        retired: [StoryId(66)].into(),
    }
}

/// The id of the piece that a test calls this.
pub fn piece_id(key: &str) -> AssetId {
    let number = key.bytes().fold(7_u64, |n, byte| {
        n.wrapping_mul(131).wrapping_add(u64::from(byte)) & 0xffff_ffff_ffff
    });
    let text = format!("00000000-0000-4000-8000-{number:012x}");
    text.parse().unwrap()
}

/// A story called `test` with the quest and the variables 1 and 2. A list
/// among the nodes stands for all that are in it.
pub fn quest(nodes: Value) -> Value {
    fn flat(nodes: Value) -> Vec<Value> {
        match nodes {
            Value::Array(nodes) => nodes.into_iter().flat_map(flat).collect(),
            node => vec![node],
        }
    }
    let nodes = flat(nodes);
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

/// Any box, without a place.
pub fn node(id: u16, kind: &str, fields: Value) -> Value {
    let mut node = json!({ "id": id, "kind": kind, "at": [0, 0] });
    let fields = fields.as_object().unwrap().clone();
    node.as_object_mut().unwrap().extend(fields);
    node
}

/// A line from this box.
pub fn from(id: u16) -> Value {
    json!({ "from": id })
}

/// The box that is asked by the `compare` with this id, see [`compare`].
pub const ASKED: u16 = 500;

/// A `compare` of a new value box, such as `("var", { "var": 1 })`, with a
/// number.
pub fn compare(id: u16, (kind, fields): (&str, Value), op: &str, value: impl Into<Value>) -> Value {
    let (a, value) = (from(id + ASKED), value.into());
    let compare = node(id, "compare", json!({ "a": a, "op": op, "b": value }));
    json!([node(id + ASKED, kind, fields), compare])
}

/// The same for a box without fields.
pub fn ask(id: u16, what: &str, op: &str, value: i64) -> Value {
    compare(id, (what, json!({})), op, value)
}

/// An `and`, `or` or `not`.
pub fn gate(id: u16, kind: &str, inputs: &[u16]) -> Value {
    match kind {
        "not" => node(id, kind, json!({ "input": inputs.first() })),
        _ => node(id, kind, json!({ "inputs": inputs })),
    }
}
