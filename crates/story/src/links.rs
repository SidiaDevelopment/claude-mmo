//! What the nodes of a file lead to and refer to, for whoever edits it.

use std::collections::BTreeSet;

use crate::file::{Kind, Node, StoryFile};
use crate::NodeId;

impl Kind {
    /// Where a run begins: nothing leads there.
    pub fn is_entry(&self) -> bool {
        matches!(
            self,
            Self::Talk { .. } | Self::OnKill { .. } | Self::OnPickup { .. }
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
            // The rest are the end of a run, or no part of any.
            _ => Vec::new(),
        };
        outputs.into_iter().flatten().collect()
    }
}

impl StoryFile {
    /// Looks through all of them.
    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.iter().find(|node| node.id == id)
    }

    /// The keys of the stories that this one asks about or requires.
    pub fn other_stories(&self) -> BTreeSet<String> {
        let asked = self.nodes.iter().filter_map(|node| match &node.kind {
            Kind::Is { question } => question.story().map(str::to_owned),
            _ => None,
        });
        let quest = self.quest.iter().flat_map(|quest| &quest.requires);
        asked.chain(quest.cloned()).collect()
    }

    /// Refers to the story `new` wherever it referred to `old`: what it asks
    /// and what it requires. Its own key stays.
    pub fn rename_story(&mut self, old: &str, new: &str) {
        let asked = self.nodes.iter_mut().filter_map(|node| {
            let Kind::Is { question } = &mut node.kind else {
                return None;
            };
            question.story_slot_mut()?.as_mut()
        });
        let quest = self.quest.iter_mut().flat_map(|quest| &mut quest.requires);
        for key in asked.chain(quest).filter(|key| *key == old) {
            new.clone_into(key);
        }
    }
}
