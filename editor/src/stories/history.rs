//! A story that is being changed: the steps back, and whether it is saved.

use story::file::StoryFile;
use story::{NodeId, VarId};

use super::vars;

/// How many steps back are kept.
const STEPS: usize = 200;

pub struct History {
    pub story: StoryFile,
    /// The story as [`Self::settle`] last saw it.
    last: StoryFile,
    /// As in the file. None: there is no file yet.
    saved: Option<StoryFile>,
    undo: Vec<StoryFile>,
    redo: Vec<StoryFile>,
    /// A change is going on that counts as one step, like a drag.
    in_gesture: bool,
    /// Grows with every change: for what is worked out from the story.
    pub revision: u64,
}

impl History {
    /// `saved`: it is in its file like this.
    pub fn new(story: StoryFile, saved: bool) -> Self {
        Self {
            last: story.clone(),
            saved: saved.then(|| story.clone()),
            story,
            undo: Vec::new(),
            redo: Vec::new(),
            in_gesture: false,
            revision: 0,
        }
    }

    pub fn changed(&self) -> bool {
        self.saved.as_ref() != Some(&self.story)
    }

    pub fn saved(&self) -> Option<&StoryFile> {
        self.saved.as_ref()
    }

    pub fn mark_saved(&mut self) {
        self.saved = Some(self.story.clone());
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Call at the end of every frame. `busy`: the mouse is down or a field is
    /// being written in, so that what changes now belongs to one step.
    pub fn settle(&mut self, busy: bool) {
        if self.story != self.last {
            let before = std::mem::replace(&mut self.last, self.story.clone());
            if !self.in_gesture {
                self.undo.push(before);
                if self.undo.len() > STEPS {
                    self.undo.remove(0);
                }
                self.redo.clear();
                self.in_gesture = true;
            }
            self.revision += 1;
        }
        if !busy {
            self.in_gesture = false;
        }
    }

    pub fn undo(&mut self) {
        // What has changed in this frame is a step as well.
        self.settle(false);
        if let Some(story) = self.undo.pop() {
            let now = self.put(story);
            self.redo.push(now);
        }
    }

    pub fn redo(&mut self) {
        self.settle(false);
        if let Some(story) = self.redo.pop() {
            let now = self.put(story);
            self.undo.push(now);
        }
    }

    fn put(&mut self, mut story: StoryFile) -> StoryFile {
        // The game may have stored numbers that are in the file, so they stay
        // given when the step that gave them is undone.
        let (node, var) = self.given();
        story.last_node = story.last_node.max(node);
        vars::keep(&mut story, var);
        self.last = story.clone();
        self.revision += 1;
        std::mem::replace(&mut self.story, story)
    }

    /// The highest numbers in the file.
    fn given(&self) -> (NodeId, VarId) {
        let saved = self.saved.as_ref();
        saved.map_or_else(Default::default, |s| (s.last_node, vars::highest(s)))
    }
}

#[cfg(test)]
mod tests {
    use story::file::Kind;

    use super::*;
    use crate::stories::graph;
    use crate::stories::testing::example;

    fn add(history: &mut History) -> NodeId {
        graph::add(&mut history.story, Kind::Shop {}, [0, 0], None).unwrap()
    }

    #[test]
    fn a_drag_is_one_step() {
        let mut history = History::new(example("merchant_shop"), true);
        let before = history.story.clone();
        for x in 1..5 {
            history.story.nodes[0].at = [x * 20, 0];
            history.settle(true);
        }
        history.settle(false);
        history.story.name = "Another".into();
        history.settle(false);
        assert!(history.changed());
        history.undo();
        assert_eq!(history.story.nodes[0].at, [80, 0]);
        // As at the end of a frame: that is no new change.
        history.settle(false);
        history.undo();
        history.settle(false);
        assert_eq!(history.story, before);
        assert!(!history.changed() && !history.can_undo());
        history.redo();
        history.settle(false);
        history.redo();
        history.settle(false);
        assert_eq!(history.story.name, "Another");
        assert!(!history.can_redo());
        history.undo();
        history.story.name = "A third".into();
        history.settle(false);
        assert!(!history.can_redo(), "a new change ends what was undone");
    }

    #[test]
    fn saved_numbers_stay_given_after_undo() {
        let mut history = History::new(example("merchant_shop"), true);
        assert_eq!(add(&mut history), NodeId(16));
        history.settle(false);
        history.undo();
        assert_eq!(history.story.last_node, NodeId(15), "it was never saved");
        assert_eq!(add(&mut history), NodeId(16));
        history.settle(false);
        history.mark_saved();
        assert!(!history.changed());
        history.undo();
        assert_eq!(history.story.last_node, NodeId(16));
        assert_eq!(add(&mut history), NodeId(17));
    }
}
