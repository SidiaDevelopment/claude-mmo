//! What stories need of the maps, so that nothing they name is renamed or removed unseen.

use super::problem::At;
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
