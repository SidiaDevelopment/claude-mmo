//! What the nodes of a file lead to and refer to, for whoever edits it.

use std::collections::BTreeSet;

use crate::file::{Kind, Node, StoryFile};
use crate::NodeId;

impl Kind {
    /// Where a run begins: nothing leads there.
    pub fn is_entry(&self) -> bool {
        matches!(
            self,
            Self::Talk { .. }
                | Self::OnKill { .. }
                | Self::OnPickup { .. }
                | Self::OnEnter { .. }
                | Self::OnUse { .. }
                | Self::PieceIn { .. }
        )
    }

    /// Where runs go on from here, in the order of the outputs. Those that
    /// lead nowhere are left out.
    pub fn leads_to(&self) -> Vec<NodeId> {
        self.outputs()
            .into_iter()
            .filter_map(|(_, to)| to)
            .collect()
    }

    /// All outputs with their names, as the box on the canvas has them, and
    /// where they lead. Empty for the end of a run and for value boxes.
    pub fn outputs(&self) -> Vec<(String, Option<NodeId>)> {
        let one = |name: &str, to: &Option<NodeId>| (name.to_owned(), *to);
        match self {
            Self::Talk { next, .. }
            | Self::OnKill { next, .. }
            | Self::OnPickup { next, .. }
            | Self::OnEnter { next, .. }
            | Self::OnUse { next, .. }
            | Self::PieceIn { next }
            | Self::Say { next, .. }
            | Self::Set { next, .. }
            | Self::ChangeRegard { next, .. }
            | Self::Wait { next, .. }
            | Self::Start { next }
            | Self::Notify { next, .. } => vec![one("next", next)],
            Self::Stage {
                done,
                timeout,
                lost,
                ..
            } => vec![
                one("done", done),
                one("timeout", timeout),
                one("lost", lost),
            ],
            Self::Choice { options } => {
                let outputs = options.iter().enumerate();
                outputs
                    .map(|(i, o)| (format!("answer {}", i + 1), o.to))
                    .collect()
            }
            Self::Branch { yes, no, .. } => vec![one("yes", yes), one("no", no)],
            Self::Random { outs } => {
                let outputs = outs.iter().enumerate();
                outputs
                    .map(|(i, o)| (format!("way {}", i + 1), o.to))
                    .collect()
            }
            Self::Exchange { ok, failed, .. } => vec![one("ok", ok), one("failed", failed)],
            Self::Piece { exits, .. } => exits
                .iter()
                .map(|exit| (exit.exit.clone(), exit.to))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The same places as in [`Kind::outputs`], to be changed.
    pub fn outputs_mut(&mut self) -> Vec<&mut Option<NodeId>> {
        match self {
            Self::Talk { next, .. }
            | Self::OnKill { next, .. }
            | Self::OnPickup { next, .. }
            | Self::OnEnter { next, .. }
            | Self::OnUse { next, .. }
            | Self::PieceIn { next }
            | Self::Say { next, .. }
            | Self::Set { next, .. }
            | Self::ChangeRegard { next, .. }
            | Self::Wait { next, .. }
            | Self::Start { next }
            | Self::Notify { next, .. } => vec![next],
            Self::Stage {
                done,
                timeout,
                lost,
                ..
            } => vec![done, timeout, lost],
            Self::Choice { options } => options.iter_mut().map(|o| &mut o.to).collect(),
            Self::Branch { yes, no, .. } => vec![yes, no],
            Self::Random { outs } => outs.iter_mut().map(|o| &mut o.to).collect(),
            Self::Exchange { ok, failed, .. } => vec![ok, failed],
            Self::Piece { exits, .. } => exits.iter_mut().map(|exit| &mut exit.to).collect(),
            _ => Vec::new(),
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
