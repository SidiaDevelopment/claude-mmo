//! Groups and notes: how the editor shows a story. The game ignores them, so
//! a mistake in them is only a warning.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::NodeId;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Canvas {
    #[serde(default)]
    pub groups: Vec<Group>,
    #[serde(default)]
    pub notes: Vec<Note>,
}

/// Boxes with a frame around them, or folded into a single block.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    /// Unique among the groups of the story. 0 is none.
    pub id: u32,
    #[serde(default)]
    pub name: String,
    /// "#d08040"
    #[serde(default)]
    pub colour: String,
    /// A box is in one group at most.
    #[serde(default)]
    pub nodes: Vec<NodeId>,
    #[serde(default)]
    pub folded: bool,
}

/// Free text.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Note {
    /// Unique among the notes of the story. 0 is none.
    pub id: u32,
    pub at: [i32; 2],
    pub size: [i32; 2],
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub colour: String,
}

impl Canvas {
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty() && self.notes.is_empty()
    }

    /// The group that a box is in.
    pub fn group_of(&self, node: NodeId) -> Option<&Group> {
        self.groups.iter().find(|group| group.nodes.contains(&node))
    }

    pub fn new_group_id(&self) -> u32 {
        let highest = self.groups.iter().map(|group| group.id).max();
        highest.unwrap_or(0).saturating_add(1)
    }

    pub fn new_note_id(&self) -> u32 {
        let highest = self.notes.iter().map(|note| note.id).max();
        highest.unwrap_or(0).saturating_add(1)
    }

    /// Takes boxes that are gone out of the groups, and groups that are empty
    /// by that with them.
    pub fn forget(&mut self, gone: &[NodeId]) {
        self.groups.retain_mut(|group| {
            let before = group.nodes.len();
            group.nodes.retain(|node| !gone.contains(node));
            before == group.nodes.len() || !group.nodes.is_empty()
        });
    }

    /// What is wrong, with the box that it is about.
    pub(crate) fn problems(
        &self,
        is_there: impl Fn(NodeId) -> bool,
    ) -> Vec<(Option<NodeId>, String)> {
        let mut problems = Vec::new();
        let mut of_box: BTreeMap<NodeId, u32> = BTreeMap::new();
        let mut ids = BTreeSet::new();
        for Group {
            id, nodes, colour, ..
        } in &self.groups
        {
            if *id == 0 || !ids.insert(*id) {
                problems.push((None, format!("two groups have the id {id}, or it is 0")));
            }
            if !is_colour(colour) {
                problems.push((None, format!("group {id}: {colour:?} is no colour #rrggbb")));
            }
            for node in nodes {
                if !is_there(*node) {
                    let reason = format!("group {id} has the box {node}, which does not exist");
                    problems.push((None, reason));
                } else if let Some(other) = of_box.insert(*node, *id) {
                    let reason = if other == *id {
                        format!("is in the group {id} twice")
                    } else {
                        format!("is in the groups {other} and {id}, but can be in only one")
                    };
                    problems.push((Some(*node), reason));
                }
            }
        }
        let mut ids = BTreeSet::new();
        for Note {
            id, size, colour, ..
        } in &self.notes
        {
            if *id == 0 || !ids.insert(*id) {
                problems.push((None, format!("two notes have the id {id}, or it is 0")));
            }
            if size.iter().any(|length| *length <= 0) {
                problems.push((None, format!("note {id} has no size")));
            }
            if !is_colour(colour) {
                problems.push((None, format!("note {id}: {colour:?} is no colour #rrggbb")));
            }
        }
        problems
    }
}

/// Or nothing, which is the usual one.
fn is_colour(colour: &str) -> bool {
    let digits = colour.strip_prefix('#');
    colour.is_empty()
        || digits.is_some_and(|d| d.len() == 6 && d.chars().all(|c| c.is_ascii_hexdigit()))
}
