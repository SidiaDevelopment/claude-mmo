//! What the nodes of a file lead to and refer to, for whoever edits it.

use std::collections::BTreeSet;

use crate::file::{Amount, Check, Kind, Node, StoryFile};
use crate::{NodeId, VarId};

impl Kind {
    /// Where a run begins: nothing leads there.
    pub fn is_entry(&self) -> bool {
        matches!(
            self,
            Self::Talk { .. } | Self::OnKill { .. } | Self::OnPickup { .. }
        )
    }

    /// Says yes or no to a condition pin, and is no step of a run.
    pub fn is_logic(&self) -> bool {
        matches!(
            self,
            Self::Check { .. } | Self::And { .. } | Self::Or { .. } | Self::Not { .. }
        )
    }

    /// Where runs go on from here, in the order of the outputs. Those that
    /// lead nowhere are left out.
    pub fn leads_to(&self) -> Vec<NodeId> {
        let outputs = match self {
            Self::Talk { next, .. }
            | Self::OnKill { next, .. }
            | Self::OnPickup { next, .. }
            | Self::Say { next, .. }
            | Self::Set { next, .. }
            | Self::Start { next }
            | Self::Notify { next, .. }
            | Self::Stage { done: next, .. } => vec![*next],
            Self::Choice { options } => options.iter().map(|o| o.to).collect(),
            Self::Branch { yes, no, .. } => vec![*yes, *no],
            Self::Random { outs } => outs.iter().map(|o| o.to).collect(),
            Self::Exchange { ok, failed, .. } => vec![*ok, *failed],
            Self::Shop {}
            | Self::Finish { .. }
            | Self::Check { .. }
            | Self::And { .. }
            | Self::Or { .. }
            | Self::Not { .. } => Vec::new(),
        };
        outputs.into_iter().flatten().collect()
    }

    /// The logic boxes attached to its condition pins or inputs.
    pub fn asks(&self) -> Vec<NodeId> {
        match self {
            Self::Talk { when, .. }
            | Self::OnKill { when, .. }
            | Self::OnPickup { when, .. }
            | Self::Branch { when, .. }
            | Self::Not { input: when } => when.iter().copied().collect(),
            Self::Choice { options } => options.iter().filter_map(|o| o.when).collect(),
            Self::And { inputs } | Self::Or { inputs } => inputs.clone(),
            _ => Vec::new(),
        }
    }

    /// Attaches another logic box, or none, wherever one is attached: for
    /// boxes that are deleted or copied.
    pub fn change_asked(&mut self, mut to: impl FnMut(NodeId) -> Option<NodeId>) {
        match self {
            Self::Talk { when, .. }
            | Self::OnKill { when, .. }
            | Self::OnPickup { when, .. }
            | Self::Branch { when, .. }
            | Self::Not { input: when } => *when = when.and_then(to),
            Self::Choice { options } => {
                for option in options {
                    option.when = option.when.and_then(&mut to);
                }
            }
            Self::And { inputs } | Self::Or { inputs } => {
                *inputs = inputs.iter().copied().filter_map(to).collect();
            }
            _ => {}
        }
    }
}

impl Check {
    /// The variables it looks at.
    pub fn vars(&self) -> Vec<VarId> {
        // Not worth a second list of all kinds of checks.
        let mut copy = self.clone();
        copy.vars_mut().into_iter().map(|var| *var).collect()
    }

    pub fn vars_mut(&mut self) -> Vec<&mut VarId> {
        let mut vars = Vec::new();
        let value = match self {
            Self::Var { var, value, .. } => {
                vars.push(var);
                value
            }
            Self::Hour { value, .. }
            | Self::Level { value, .. }
            | Self::Gold { value, .. }
            | Self::Item { value, .. }
            | Self::Objective { value, .. }
            | Self::Chance { value } => value,
            Self::Weather { .. }
            | Self::Quest { .. }
            | Self::Stage { .. }
            | Self::StageReady { .. } => return vars,
        };
        if let Amount::Var { var } = value {
            vars.push(var);
        }
        vars
    }

    /// The key of the other story that it asks about.
    pub fn story(&self) -> Option<&str> {
        match self {
            Self::Quest { story, .. }
            | Self::Stage { story, .. }
            | Self::StageReady { story, .. }
            | Self::Objective { story, .. } => story.as_deref(),
            _ => None,
        }
    }

    fn story_mut(&mut self) -> Option<&mut String> {
        match self {
            Self::Quest { story, .. }
            | Self::Stage { story, .. }
            | Self::StageReady { story, .. }
            | Self::Objective { story, .. } => story.as_mut(),
            _ => None,
        }
    }
}

impl StoryFile {
    /// Looks through all of them.
    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.iter().find(|node| node.id == id)
    }

    /// The keys of the stories that this one asks about or requires.
    pub fn other_stories(&self) -> BTreeSet<String> {
        let checks = self.nodes.iter().filter_map(|node| match &node.kind {
            Kind::Check { test } => test.story().map(str::to_owned),
            _ => None,
        });
        let quest = self.quest.iter().flat_map(|quest| &quest.requires);
        checks.chain(quest.cloned()).collect()
    }

    /// Refers to the story `new` wherever it referred to `old`: its checks and
    /// what it requires. Its own key stays.
    pub fn rename_story(&mut self, old: &str, new: &str) {
        let checks = self
            .nodes
            .iter_mut()
            .filter_map(|node| match &mut node.kind {
                Kind::Check { test } => test.story_mut(),
                _ => None,
            });
        let quest = self.quest.iter_mut().flat_map(|quest| &mut quest.requires);
        for key in checks.chain(quest).filter(|key| *key == old) {
            new.clone_into(key);
        }
    }
}
