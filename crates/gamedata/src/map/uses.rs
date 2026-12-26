//! What stories need of the maps, so that nothing they name is renamed or removed unseen,
//! and what uses a component, so that none is deleted that is still needed.

use std::fmt;

use ids::AssetId;

use super::component::FOLDER;
use super::problem::At;
use super::MapFiles;
use crate::stories::{StoryFiles, StoryProblem};

/// Where stories and pieces name an area, an object, a spot or a person. `key`: its text
/// key.
///
/// It takes the key away and looks at what breaks, so it can never know less than the check
/// of the stories.
pub fn in_stories(stories: &StoryFiles, at: At, key: &str) -> Vec<StoryProblem> {
    let mut without = stories.clone();
    let names = &mut without.names;
    let known = match at {
        At::Area(_) => names.areas.remove(key).is_some(),
        At::Object(_) => names.objects.remove(key).is_some(),
        At::Spot(_) => names.spots.remove(key).is_some(),
        At::Person(_) => names.persons.remove(key).is_some(),
        _ => false,
    };
    if !known {
        return Vec::new();
    }
    let before = stories.problems();
    let mut after = without.problems();
    after.retain(|problem| problem.problem.is_error() && !before.contains(problem));
    after
}

/// Something that uses a component.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComponentUse {
    /// Within the folder `maps`: "town.map", "components/oak.component".
    pub file: String,
    /// The number of the thing. None: a component has it as a part.
    pub thing: Option<u32>,
}

impl fmt::Display for ComponentUse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.thing {
            Some(n) => write!(f, "{}: thing {n}", self.file),
            None => write!(f, "{}: a part", self.file),
        }
    }
}

/// Everything on any map and in any component that uses the component with this id, one
/// entry for each use.
pub fn of_component(files: &MapFiles, id: AssetId) -> Vec<ComponentUse> {
    let maps = files.drafts.iter().map(|draft| &draft.file);
    let things = maps.flat_map(|map| {
        let things = map.things.iter().filter(|thing| thing.is == id);
        things.map(|thing| ComponentUse {
            file: format!("{}.map", map.key),
            thing: Some(thing.n),
        })
    });
    let components = &files.components;
    let parts = components.iter().flat_map(|component| {
        let file = components.file(component.id).unwrap_or_default();
        let parts = component.parts.iter().filter(|part| part.is == id);
        parts.map(move |_| ComponentUse {
            file: format!("{FOLDER}/{file}"),
            thing: None,
        })
    });
    things.chain(parts).collect()
}
