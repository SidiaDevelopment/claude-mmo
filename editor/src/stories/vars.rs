//! The variables of a story. Their numbers are in the database, so none is
//! ever given twice: `last_var` in the file is the highest one that was.
//!
//! Until the story crate has that field, it is reached through the written
//! form of the story, so that this works with the crate from before and from
//! after the change. Once it is there, [`last`] and [`set_last`] can become
//! `story.last_var` and nothing else has to change.

use story::file::{self, StoryFile, Var};
use story::VarId;

use super::graph::{used_vars, vars_in};

const FIELD: &str = "last_var";

/// None: the story crate does not know the field yet.
pub fn last(story: &StoryFile) -> Option<VarId> {
    let written = serde_json::to_value(story).ok()?;
    let number = written.get(FIELD)?.as_u64()?;
    u16::try_from(number).ok().map(VarId)
}

fn set_last(story: &mut StoryFile, id: VarId) {
    let Ok(mut written) = serde_json::to_value(&*story) else {
        return;
    };
    let Some(field) = written.get_mut(FIELD) else {
        return;
    };
    *field = id.0.into();
    let parsed = file::parse(&story.key, &written.to_string());
    if let (Some(changed), true) = (parsed.story, parsed.problems.is_empty()) {
        *story = changed;
    }
}

/// The highest number given so far.
pub fn highest(story: &StoryFile) -> VarId {
    let here = story.vars.iter().map(|var| var.id).max();
    here.unwrap_or_default()
        .max(last(story).unwrap_or_default())
}

/// None: there are no more numbers.
pub fn add(story: &mut StoryFile, name: &str) -> Option<VarId> {
    let id = VarId(highest(story).0.checked_add(1)?);
    story.vars.push(Var {
        id,
        name: name.to_owned(),
    });
    set_last(story, id);
    Some(id)
}

/// Numbers up to this one stay given, even if the step that gave them is
/// undone.
pub fn keep(story: &mut StoryFile, given: VarId) {
    if last(story).is_some_and(|last| last < given) {
        set_last(story, given);
    }
}

/// How many places use it: boxes, and the words about the quest.
pub fn users(story: &StoryFile, id: VarId) -> usize {
    let nodes = story.nodes.iter();
    let nodes = nodes.filter(|node| used_vars(&node.kind).contains(&id));
    let quest = story.quest.as_ref();
    let summary = quest.is_some_and(|quest| vars_in(&quest.summary).contains(&id));
    nodes.count() + usize::from(summary)
}

/// Only one that nothing uses, and only if the file can remember that its
/// number was given.
pub fn can_remove(story: &StoryFile, id: VarId) -> bool {
    last(story).is_some() && users(story, id) == 0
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
        // Without `last_var` in the file it may not be removed at all.
        assert_eq!(story.vars.len() == 1, last(&story).is_some());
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
