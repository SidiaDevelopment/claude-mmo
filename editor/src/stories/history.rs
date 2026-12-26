//! A story that is being changed: the steps back, and whether it is saved.

use story::file::StoryFile;
use story::{Names, NodeId, PieceFile, VarId};

use super::vars;

/// How many steps back are kept.
const STEPS: usize = 200;

/// The story before a step.
struct Step {
    story: StoryFile,
    own: Option<PieceFile>,
    /// The same number in several stories: they were changed together. 0: only
    /// this one was changed.
    group: u64,
}

pub struct History {
    /// The story, or the boxes of a piece as if they were one.
    pub story: StoryFile,
    /// What a piece has besides its boxes: its id and its inputs. Those
    /// boxes and that name that are in it do not count, only [`Self::story`].
    pub own: Option<PieceFile>,
    /// Both as [`Self::settle`] last saw them.
    last: (StoryFile, Option<PieceFile>),
    /// Both as in the file. None: there is no file yet.
    saved: Option<(StoryFile, Option<PieceFile>)>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// A change is going on that counts as one step, like a drag.
    in_gesture: bool,
    /// Grows with every change: for what is worked out from the story.
    pub revision: u64,
}

impl History {
    /// `saved`: it is in its file like this.
    pub fn new(story: StoryFile, saved: bool) -> Self {
        Self::with(story, None, saved)
    }

    pub fn of_piece(piece: PieceFile, saved: bool) -> Self {
        Self::with(piece.as_story(), Some(piece), saved)
    }

    fn with(story: StoryFile, own: Option<PieceFile>, saved: bool) -> Self {
        let both = (story.clone(), own.clone());
        Self {
            last: both.clone(),
            saved: saved.then_some(both),
            story,
            own,
            undo: Vec::new(),
            redo: Vec::new(),
            in_gesture: false,
            revision: 0,
        }
    }

    pub fn changed(&self) -> bool {
        let saved = self.saved.as_ref();
        saved.is_none_or(|(story, own)| *story != self.story || *own != self.own)
    }

    pub fn saved(&self) -> Option<&StoryFile> {
        self.saved.as_ref().map(|(story, _)| story)
    }

    pub fn mark_saved(&mut self) {
        self.saved = Some((self.story.clone(), self.own.clone()));
    }

    /// The piece with its boxes. None: it is a story.
    pub fn piece(&self) -> Option<PieceFile> {
        let mut piece = self.own.clone()?;
        piece.take_back(self.story.clone());
        Some(piece)
    }

    /// As the file has to be.
    #[cfg(test)]
    pub fn to_json(&self) -> String {
        match self.piece() {
            Some(piece) => piece.to_json(),
            None => self.story.to_json(),
        }
    }

    /// As the file has to be, with the pieces that it uses called as they are now.
    pub fn to_file(&self, names: &Names) -> String {
        match self.piece() {
            Some(mut piece) => {
                piece.refresh_labels(names);
                piece.to_json()
            }
            None => {
                let mut story = self.story.clone();
                story.refresh_labels(names);
                story.to_json()
            }
        }
    }

    fn is_new(&self) -> bool {
        self.story != self.last.0 || self.own != self.last.1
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
        if self.is_new() {
            let now = (self.story.clone(), self.own.clone());
            let (story, own) = std::mem::replace(&mut self.last, now);
            if !self.in_gesture {
                self.undo.push(Step {
                    story,
                    own,
                    group: 0,
                });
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
        if let Some(step) = self.undo.pop() {
            let step = self.put(step);
            self.redo.push(step);
        }
    }

    pub fn redo(&mut self) {
        self.settle(false);
        if let Some(step) = self.redo.pop() {
            let step = self.put(step);
            self.undo.push(step);
        }
    }

    /// Makes a change that is a part of a step over several stories. What was
    /// changed before it is a step of its own.
    pub fn change(&mut self, group: u64, change: impl FnOnce(&mut StoryFile)) {
        self.settle(false);
        change(&mut self.story);
        if self.is_new() {
            self.settle(false);
            if let Some(step) = self.undo.last_mut() {
                step.group = group;
            }
        }
    }

    /// The group of the step that comes next. None: there is no step.
    pub fn next_group(&self, redo: bool) -> Option<u64> {
        let steps = if redo { &self.redo } else { &self.undo };
        steps.last().map(|step| step.group)
    }

    /// Whether a step of this group is among those that can be taken back, or
    /// made again.
    pub fn has_group(&self, group: u64, redo: bool) -> bool {
        let steps = if redo { &self.redo } else { &self.undo };
        steps.iter().any(|step| step.group == group)
    }

    fn put(&mut self, mut step: Step) -> Step {
        // The game may have stored numbers that are in the file, so they stay
        // given when the step that gave them is undone.
        let (node, var, input) = self.given();
        step.story.last_node = step.story.last_node.max(node);
        vars::keep(&mut step.story, var);
        if let Some(own) = &mut step.own {
            own.last_input = own.last_input.max(input);
        }
        self.last = (step.story.clone(), step.own.clone());
        self.revision += 1;
        Step {
            story: std::mem::replace(&mut self.story, step.story),
            own: std::mem::replace(&mut self.own, step.own),
            group: step.group,
        }
    }

    /// The highest numbers in the file.
    fn given(&self) -> (NodeId, VarId, u16) {
        self.saved
            .as_ref()
            .map_or_else(Default::default, |(story, own)| {
                let input = own.as_ref().map_or(0, |own| own.last_input);
                (story.last_node, vars::highest(story), input)
            })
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
        assert_eq!(add(&mut history), NodeId(18));
        history.settle(false);
        history.undo();
        assert_eq!(history.story.last_node, NodeId(17), "it was never saved");
        assert_eq!(add(&mut history), NodeId(18));
        history.settle(false);
        history.mark_saved();
        assert!(!history.changed());
        history.undo();
        assert_eq!(history.story.last_node, NodeId(18));
        assert_eq!(add(&mut history), NodeId(19));
    }
}
