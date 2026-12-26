use std::collections::{HashMap, HashSet};

use ids::{ItemId, MonsterId, NpcId, PersonId, SpotId, StoryId};

use crate::file::{Kind, StoryFile};
use crate::{NodeId, Who};

/// Everything a story can refer to, by its key. `gamedata` fills it in; the
/// editor keeps `stories` up to date while somebody edits.
#[derive(Debug, Clone, Default)]
pub struct Names {
    pub persons: HashMap<String, PersonId>,
    pub npcs: HashMap<String, KnownNpc>,
    pub monsters: HashMap<String, MonsterId>,
    pub items: HashMap<String, ItemId>,
    pub spots: HashMap<String, SpotId>,
    /// By the key inside of the file. The story that is checked may be among
    /// them or not.
    pub stories: HashMap<String, KnownStory>,
    /// Numbers of deleted stories.
    pub retired: HashSet<StoryId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KnownNpc {
    pub id: NpcId,
    /// Sells something.
    pub shop: bool,
}

/// What other stories can ask about one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownStory {
    pub id: StoryId,
    pub quest: bool,
    pub stages: Vec<NodeId>,
    /// The most objectives that any of its stages has.
    pub objectives: usize,
    /// Keys of the quests that must be done before its quest can begin.
    pub requires: Vec<String>,
}

impl KnownStory {
    pub fn of(file: &StoryFile) -> Self {
        let stages = file.nodes.iter().filter_map(|node| match &node.kind {
            Kind::Stage { objectives, .. } => Some((node.id, objectives.len())),
            _ => None,
        });
        let (stages, objectives): (Vec<_>, Vec<_>) = stages.unzip();
        let quest = file.quest.as_ref();
        Self {
            id: file.id,
            quest: quest.is_some(),
            stages,
            objectives: objectives.into_iter().max().unwrap_or(0),
            requires: quest.map_or_else(Vec::new, |quest| quest.requires.clone()),
        }
    }
}

impl Names {
    /// Somebody who can be talked to; Err is what is wrong with the key.
    pub fn who(&self, key: &str) -> Result<Who, String> {
        match (self.persons.get(key), self.npcs.get(key)) {
            (Some(id), None) => Ok(Who::Person(*id)),
            (None, Some(npc)) => Ok(Who::Npc(npc.id)),
            (None, None) => Err(format!("there is no person or npc {key:?}")),
            (Some(_), Some(_)) => Err(format!("{key:?} is both a person and an npc")),
        }
    }

    pub(crate) fn has_shop(&self, who: Who) -> bool {
        self.npcs.values().any(|n| Who::Npc(n.id) == who && n.shop)
    }
}
