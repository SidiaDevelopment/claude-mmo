//! The variables of a story. Their numbers are in the database, so none is
//! ever given twice: `last_var` in the file is the highest one that was.

use story::file::{StoryFile, Var};
use story::VarId;

use super::graph::{used_vars, vars_in};

/// The highest number given so far.
pub fn highest(story: &StoryFile) -> VarId {
    let here = story.vars.iter().map(|var| var.id).max();
    here.unwrap_or_default().max(story.last_var)
}

/// None: there are no more numbers.
pub fn add(story: &mut StoryFile, name: &str) -> Option<VarId> {
    let id = VarId(highest(story).0.checked_add(1)?);
    story.vars.push(Var {
        id,
        name: name.to_owned(),
    });
    story.last_var = id;
    Some(id)
}

/// Numbers up to this one stay given, even if the step that gave them is
/// undone.
pub fn keep(story: &mut StoryFile, given: VarId) {
    story.last_var = story.last_var.max(given);
}

/// How many places use it: boxes, and the words about the quest.
pub fn users(story: &StoryFile, id: VarId) -> usize {
    let nodes = story.nodes.iter();
    let nodes = nodes.filter(|node| used_vars(&node.kind).contains(&id));
    let quest = story.quest.as_ref();
    let summary = quest.is_some_and(|quest| vars_in(&quest.summary).contains(&id));
    nodes.count() + usize::from(summary)
}

/// Only one that nothing uses.
pub fn can_remove(story: &StoryFile, id: VarId) -> bool {
    users(story, id) == 0
}

pub fn remove(story: &mut StoryFile, id: VarId) {
    if can_remove(story, id) {
        let given = highest(story);
        story.vars.retain(|var| var.id != id);
        keep(story, given);
    }
}

pub fn name(story: &StoryFile, id: VarId) -> Option<&str> {
    let var = story.vars.iter().find(|var| var.id == id)?;
    Some(&var.name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stories::testing::{empty, example};

    #[test]
    fn numbers_are_not_given_twice() {
        let mut story = empty();
        let first = add(&mut story, "one").unwrap();
        let second = add(&mut story, "two").unwrap();
        assert_eq!((first, second), (VarId(1), VarId(2)));
        remove(&mut story, second);
        assert_eq!((story.vars.len(), story.last_var), (1, second));
        assert_eq!(add(&mut story, "three"), Some(VarId(3)));
        assert_eq!(name(&story, first), Some("one"));
    }

    #[test]
    fn one_in_use_stays() {
        let mut story = example("wolves_at_the_gate");
        assert!(users(&story, VarId(1)) >= 4);
        remove(&mut story, VarId(1));
        assert_eq!(story.vars.len(), 1);
    }
}
