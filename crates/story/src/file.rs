//! The format of `data/stories/<key>.json`, as the editor reads and writes it.
//! Everything a story refers to is a text key here.

use std::collections::BTreeSet;

use ids::StoryId;
use serde::de::DeserializeOwned;
use serde::ser::{SerializeMap, Serializer};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{NodeId, Outcome, Phase, Problem, Severity, VarId, Weather};

/// A whole file. The fields are written in this order.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StoryFile {
    pub id: StoryId,
    /// The name of the file without `.json`.
    pub key: String,
    /// For people: also the title of the quest.
    pub name: String,
    /// None: the story is only talk.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quest: Option<QuestInfo>,
    pub vars: Vec<Var>,
    /// The highest variable id ever given; 0 before the first.
    pub last_var: VarId,
    /// The highest node id ever given.
    pub last_node: NodeId,
    /// In the order of the file, which has no meaning.
    pub nodes: Vec<Node>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuestInfo {
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub repeatable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Var {
    pub id: VarId,
    pub name: String,
}

/// Written as one object: `id`, `kind`, `at`, then the fields of the kind.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub id: NodeId,
    /// The place on the canvas of the editor.
    pub at: [i32; 2],
    pub kind: Kind,
}

/// Defines [`Kind`] and what serde cannot derive for it: the list of fields of
/// each kind, and writing them in this order.
macro_rules! kinds {
    ($(
        $(#[$doc:meta])*
        $kind:ident = $name:literal { $($(#[$attribute:meta])* $field:ident: $type:ty,)* }
    )+) => {
        /// What a node does. Outputs that are None end the run.
        #[derive(Debug, Clone, PartialEq, Deserialize)]
        #[serde(tag = "kind")]
        pub enum Kind {$(
            $(#[$doc])*
            #[serde(rename = $name)]
            $kind { $($(#[$attribute])* $field: $type,)* },
        )+}

        impl Kind {
            /// The names of all kinds.
            pub const NAMES: &'static [&'static str] = &[$($name),+];

            /// As in the file: "on_kill".
            pub fn name(&self) -> &'static str {
                match self {
                    $(Self::$kind { .. } => $name,)+
                }
            }

            fn fields(name: &str) -> Option<&'static [&'static str]> {
                match name {
                    $($name => Some(&[$(stringify!($field)),*]),)+
                    _ => None,
                }
            }

            fn write<M: SerializeMap>(&self, map: &mut M) -> Result<(), M::Error> {
                match self {
                    $(Self::$kind { $($field),* } => {
                        $(map.serialize_entry(stringify!($field), $field)?;)*
                    })+
                }
                Ok(())
            }
        }
    };
}

kinds! {
    /// Entry: a player speaks to `who`.
    Talk = "talk" {
        who: String,
        #[serde(default)]
        topic: String,
        #[serde(default)]
        when: Vec<Term>,
        #[serde(default)]
        next: Option<NodeId>,
    }
    /// Entry: a kill while the quest is active.
    OnKill = "on_kill" {
        monster: String,
        #[serde(default)]
        when: Vec<Term>,
        #[serde(default)]
        next: Option<NodeId>,
    }
    /// Entry: an item received while the quest is active.
    OnPickup = "on_pickup" {
        item: String,
        #[serde(default)]
        when: Vec<Term>,
        #[serde(default)]
        next: Option<NodeId>,
    }
    /// One line; waits until the player continues.
    Say = "say" {
        /// "" (the one spoken to), `player`, `narrator`, or a key.
        #[serde(default)]
        speaker: String,
        text: String,
        #[serde(default)]
        next: Option<NodeId>,
    }
    /// Answers to click.
    Choice = "choice" {
        options: Vec<ChoiceOption>,
    }
    /// The first case that holds.
    Branch = "branch" {
        cases: Vec<Case>,
        #[serde(default)]
        otherwise: Option<NodeId>,
    }
    /// One of several, rolled by the server.
    Random = "random" {
        outs: Vec<Out>,
    }
    /// Changes a variable.
    Set = "set" {
        var: VarId,
        op: SetOp,
        value: i32,
        #[serde(default)]
        next: Option<NodeId>,
    }
    /// Takes and gives, all or nothing.
    Exchange = "exchange" {
        #[serde(default)]
        take: Vec<Stack>,
        #[serde(default)]
        take_gold: u32,
        #[serde(default)]
        give: Vec<Stack>,
        #[serde(default)]
        give_gold: u32,
        #[serde(default)]
        give_xp: u32,
        #[serde(default)]
        ok: Option<NodeId>,
        #[serde(default)]
        failed: Option<NodeId>,
    }
    /// Opens the shop of the NPC spoken to and ends the conversation.
    Shop = "shop" {}
    /// The quest becomes active.
    Start = "start" {
        #[serde(default)]
        next: Option<NodeId>,
    }
    /// The quest enters this stage, and the run ends.
    Stage = "stage" {
        text: String,
        #[serde(default)]
        objectives: Vec<Objective>,
        /// Runs by itself as soon as all objectives are met.
        #[serde(default)]
        done: Option<NodeId>,
    }
    /// The quest ends.
    Finish = "finish" {
        outcome: Outcome,
    }
    /// A message on the screen, without a conversation.
    Notify = "notify" {
        text: String,
        #[serde(default)]
        next: Option<NodeId>,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChoiceOption {
    pub text: String,
    #[serde(default)]
    pub when: Vec<Term>,
    #[serde(default)]
    pub to: Option<NodeId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Case {
    #[serde(default)]
    pub when: Vec<Term>,
    #[serde(default)]
    pub to: Option<NodeId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Out {
    pub weight: u16,
    #[serde(default)]
    pub to: Option<NodeId>,
}

/// Some of an item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stack {
    pub item: String,
    #[serde(default = "one")]
    pub count: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Objective {
    pub kind: ObjectiveKind,
    /// The key of a monster, an item, a person or NPC, or a spot.
    pub target: String,
    #[serde(default = "one")]
    pub count: u16,
}

fn one() -> u16 {
    1
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObjectiveKind {
    Kill,
    Collect,
    Talk,
    Reach,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SetOp {
    #[serde(rename = "=")]
    To,
    #[serde(rename = "+")]
    Add,
    #[serde(rename = "-")]
    Subtract,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Op {
    #[serde(rename = "=")]
    Equal,
    #[serde(rename = "!=")]
    NotEqual,
    #[serde(rename = "<")]
    Below,
    #[serde(rename = "<=")]
    AtMost,
    #[serde(rename = ">")]
    Above,
    #[serde(rename = ">=")]
    AtLeast,
}

/// One term of a condition. `story` is the key of another story; None is the
/// one the term is in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "what", rename_all = "snake_case", deny_unknown_fields)]
pub enum Term {
    /// The hour that the clock shows, without the minutes: 0 to 23.
    Hour {
        op: Op,
        value: i64,
    },
    Weather {
        op: Op,
        value: Weather,
    },
    Level {
        op: Op,
        value: i64,
    },
    Gold {
        op: Op,
        value: i64,
    },
    Item {
        item: String,
        op: Op,
        value: i64,
    },
    Var {
        var: VarId,
        op: Op,
        value: i64,
    },
    Quest {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        story: Option<String>,
        op: Op,
        value: Phase,
    },
    Stage {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        story: Option<String>,
        op: Op,
        value: NodeId,
    },
    StageReady {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        story: Option<String>,
        op: Op,
        value: bool,
    },
    /// Holds this often out of a hundred. There is nothing to compare, so it
    /// has no `op`.
    Chance {
        value: i64,
    },
}

impl Serialize for Node {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("id", &self.id)?;
        map.serialize_entry("kind", self.kind.name())?;
        map.serialize_entry("at", &self.at)?;
        self.kind.write(&mut map)?;
        map.end()
    }
}

impl StoryFile {
    /// The text of the file: 2 spaces, a line feed at the end, always the same
    /// for the same story.
    pub fn to_json(&self) -> String {
        // Fails only for maps with keys that are not text; there are none.
        let mut text = serde_json::to_string_pretty(self).expect("a story can always be written");
        text.push('\n');
        text
    }
}

/// What [`parse`] made of a text.
#[derive(Debug, Clone)]
pub struct Parsed {
    /// None if the text is no JSON or something outside of `nodes` cannot be
    /// read. Nodes that cannot be read are missing.
    pub story: Option<StoryFile>,
    /// What could not be read. Only if this is empty is `story` all that was
    /// in the text, so that it may be written back.
    pub problems: Vec<Problem>,
    /// Ids of nodes that are there but could not be read.
    pub(crate) unreadable: BTreeSet<NodeId>,
}

/// Reads a story file. `key` is the name of the file without `.json`, for the
/// problems. Of the fields inside one node that have a wrong value only the
/// first is reported; everything else that is wrong is reported at once.
pub fn parse(key: &str, text: &str) -> Parsed {
    let mut reader = Reader {
        key,
        problems: Vec::new(),
        unreadable: BTreeSet::new(),
    };
    let story = match serde_json::from_str(text) {
        Ok(Value::Object(fields)) => reader.story(fields),
        Ok(_) => {
            reader.problem(
                None,
                "a story file has to be one JSON object { ... }".into(),
            );
            None
        }
        Err(error) => {
            reader.problem(None, format!("this is not valid JSON: {error}"));
            None
        }
    };
    Parsed {
        story,
        problems: reader.problems,
        unreadable: reader.unreadable,
    }
}

struct Reader<'a> {
    key: &'a str,
    problems: Vec<Problem>,
    unreadable: BTreeSet<NodeId>,
}

impl Reader<'_> {
    fn problem(&mut self, node: Option<NodeId>, reason: String) {
        self.problems.push(Problem {
            severity: Severity::Error,
            story: self.key.to_owned(),
            node,
            reason,
        });
    }

    fn story(&mut self, mut fields: Map<String, Value>) -> Option<StoryFile> {
        let id = self.required(None, &mut fields, "id");
        let key = self.required(None, &mut fields, "key");
        let name = self.required(None, &mut fields, "name");
        let quest = self.optional(&mut fields, "quest");
        let vars = self.optional(&mut fields, "vars");
        let last_var = self.required(None, &mut fields, "last_var");
        let last_node = self.required(None, &mut fields, "last_node");
        let nodes: Option<Vec<Value>> = self.required(None, &mut fields, "nodes");
        for field in fields.keys() {
            self.problem(None, format!("unknown field `{field}`"));
        }
        let nodes = nodes.unwrap_or_default().into_iter().enumerate();
        let nodes = nodes.filter_map(|(i, node)| self.node(i, node)).collect();
        Some(StoryFile {
            id: id?,
            key: key?,
            name: name?,
            quest: quest?,
            vars: vars?.unwrap_or_default(),
            last_var: last_var?,
            last_node: last_node?,
            nodes,
        })
    }

    fn node(&mut self, position: usize, node: Value) -> Option<Node> {
        let place = format!("the {}. entry of `nodes`", position + 1);
        let Value::Object(mut fields) = node else {
            self.problem(None, format!("{place} is not an object {{ ... }}"));
            return None;
        };
        let id: Option<NodeId> = match fields.remove("id").map(serde_json::from_value) {
            Some(Ok(id)) => Some(id),
            Some(Err(error)) => {
                self.problem(None, format!("{place}: `id`: {error}"));
                None
            }
            None => {
                self.problem(None, format!("{place} has no `id`"));
                None
            }
        };
        let at = self.required(id, &mut fields, "at");
        let kind = self.kind(id, fields);
        match (id, at, kind) {
            (Some(id), Some(at), Some(kind)) => Some(Node { id, at, kind }),
            _ => {
                self.unreadable.extend(id);
                None
            }
        }
    }

    fn kind(&mut self, node: Option<NodeId>, mut fields: Map<String, Value>) -> Option<Kind> {
        let name = match fields.get("kind") {
            Some(Value::String(name)) => name.clone(),
            _ => {
                self.problem(node, "has no `kind`".into());
                return None;
            }
        };
        let Some(known) = Kind::fields(&name) else {
            let kinds = Kind::NAMES.join(", ");
            self.problem(
                node,
                format!("unknown kind `{name}`; the kinds are {kinds}"),
            );
            return None;
        };
        let is_known = |field: &str| field == "kind" || known.contains(&field);
        let unknown: Vec<String> = fields.keys().filter(|f| !is_known(f)).cloned().collect();
        for field in &unknown {
            fields.remove(field);
            self.problem(node, format!("a `{name}` has no field `{field}`"));
        }
        match serde_json::from_value(Value::Object(fields)) {
            Ok(kind) => unknown.is_empty().then_some(kind),
            Err(error) => {
                self.problem(node, error.to_string());
                None
            }
        }
    }

    fn required<T: DeserializeOwned>(
        &mut self,
        node: Option<NodeId>,
        fields: &mut Map<String, Value>,
        field: &str,
    ) -> Option<T> {
        let Some(value) = fields.remove(field) else {
            self.problem(node, format!("has no `{field}`"));
            return None;
        };
        self.value(node, field, value)
    }

    /// The outer None: it is there, but cannot be read.
    fn optional<T: DeserializeOwned>(
        &mut self,
        fields: &mut Map<String, Value>,
        field: &str,
    ) -> Option<Option<T>> {
        match fields.remove(field) {
            None => Some(None),
            Some(value) => self.value(None, field, value),
        }
    }

    fn value<T: DeserializeOwned>(
        &mut self,
        node: Option<NodeId>,
        field: &str,
        value: Value,
    ) -> Option<T> {
        match serde_json::from_value(value) {
            Ok(value) => Some(value),
            Err(error) => {
                self.problem(node, format!("`{field}`: {error}"));
                None
            }
        }
    }
}
