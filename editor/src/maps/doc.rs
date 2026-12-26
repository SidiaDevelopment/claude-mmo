//! A map that is worked on: the steps back, what is chosen, and whether it is saved.

use std::path::PathBuf;
use std::sync::Arc;

use gamedata::map::edit::MapEdit;
use gamedata::map::file::MapFile;
use gamedata::map::problem::At;
use gamedata::map::ways::Ways;
use gamedata::map::Draft;

use super::camera::View;

/// How many steps back are kept.
const STEPS: usize = 200;

/// What can be chosen on a map.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Item {
    Of(At),
    /// Where players appear.
    Spawn,
}

pub struct Doc {
    pub path: PathBuf,
    /// With the pictures of the ground. Its file is the one that is saved: see
    /// [`Self::map`] for the one that is worked on.
    pub draft: Draft,
    pub map: Arc<MapFile>,
    saved: Arc<MapFile>,
    undo: Vec<Arc<MapFile>>,
    redo: Vec<Arc<MapFile>>,
    /// The change that is going on, like a drag, which is one step however long it takes.
    gesture: Option<u64>,
    /// Grows with every change.
    pub revision: u64,
    pub chosen: Vec<Item>,
    /// The corner of the chosen area or the point of the chosen stream.
    pub point: Option<usize>,
    /// The group whose things are chosen one by one.
    pub inside: Option<u32>,
    /// None: not looked at yet.
    pub view: Option<View>,
}

impl Doc {
    pub fn new(path: PathBuf, draft: Draft) -> Self {
        let map = Arc::new(draft.file.clone());
        Self {
            path,
            draft,
            saved: map.clone(),
            map,
            undo: Vec::new(),
            redo: Vec::new(),
            gesture: None,
            revision: 0,
            chosen: Vec::new(),
            point: None,
            inside: None,
            view: None,
        }
    }

    pub fn key(&self) -> &str {
        &self.map.key
    }

    pub fn changed(&self) -> bool {
        !Arc::ptr_eq(&self.map, &self.saved) && self.map != self.saved
    }

    pub fn saved(&self) -> &Arc<MapFile> {
        &self.saved
    }

    /// This state is in the file now. Meanwhile there may be a newer one.
    pub fn mark_saved(&mut self, map: Arc<MapFile>, ways: Option<Ways>) {
        self.draft.file = (*map).clone();
        self.draft.ways = ways;
        // The names of components beside their ids may have been brought up to date.
        if self.map.things.len() == map.things.len() && same_but_labels(&self.map, &map) {
            self.map = map.clone();
        }
        self.saved = map;
    }

    /// As it is now, with its pictures.
    pub fn as_draft(&self) -> Draft {
        Draft {
            file: (*self.map).clone(),
            ..self.draft.clone()
        }
    }

    fn step(&mut self) {
        self.undo.push(self.map.clone());
        if self.undo.len() > STEPS {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// Makes a change that is a step of its own. Says where the new entries are.
    pub fn apply(&mut self, edit: MapEdit) -> Vec<At> {
        self.gesture = None;
        self.step();
        self.write(edit)
    }

    /// Makes a change that is one step together with those before it that have the same
    /// tag, until [`Self::rest`].
    pub fn adjust(&mut self, tag: u64, edit: MapEdit) {
        if self.gesture != Some(tag) {
            self.step();
            self.gesture = Some(tag);
        }
        self.write(edit);
    }

    /// The same for what is worked out from the map as it was when this began.
    pub fn since_start(&mut self, tag: u64, edit: impl FnOnce(&MapFile) -> MapEdit) {
        if self.gesture != Some(tag) {
            self.step();
            self.gesture = Some(tag);
        }
        if let Some(start) = self.undo.last() {
            self.map = start.clone();
        }
        let edit = edit(&self.map);
        self.write(edit);
    }

    fn write(&mut self, edit: MapEdit) -> Vec<At> {
        self.revision += 1;
        edit.apply(Arc::make_mut(&mut self.map))
    }

    pub fn in_gesture(&self) -> bool {
        self.gesture.is_some()
    }

    /// Nothing is being dragged or typed any more: the next change is another step.
    pub fn rest(&mut self) {
        if self.gesture.take().is_none() {
            return;
        }
        // Dragged back to where it was.
        if self.undo.last().is_some_and(|before| *before == self.map) {
            self.undo.pop();
        }
    }

    /// Gives up what is being dragged.
    pub fn give_up(&mut self) {
        if self.gesture.take().is_some() {
            if let Some(before) = self.undo.pop() {
                self.map = before;
                self.revision += 1;
            }
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) {
        self.rest();
        if let Some(before) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.map, before));
            self.moved_in_time();
        }
    }

    pub fn redo(&mut self) {
        self.rest();
        if let Some(after) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.map, after));
            self.moved_in_time();
        }
    }

    fn moved_in_time(&mut self) {
        self.revision += 1;
        self.prune();
    }

    /// What is chosen is still there.
    pub fn prune(&mut self) {
        let map = &self.map;
        self.chosen.retain(|item| match item {
            Item::Of(At::Map) | Item::Spawn => true,
            Item::Of(at) => map.entry(*at).is_some(),
        });
        self.point = None;
        let inside = self.inside;
        if !map
            .things
            .iter()
            .any(|t| t.group.is_some() && t.group == inside)
        {
            self.inside = None;
        }
    }

    /// The numbers of the chosen things.
    pub fn things(&self) -> Vec<u32> {
        let things = self.chosen.iter().filter_map(|item| match item {
            Item::Of(At::Thing(n)) => Some(*n),
            _ => None,
        });
        things.collect()
    }

    /// The chosen entries, without the spawn.
    pub fn entries(&self) -> Vec<At> {
        let entries = self.chosen.iter().filter_map(|item| match item {
            Item::Of(At::Map) | Item::Spawn => None,
            Item::Of(at) => Some(*at),
        });
        entries.collect()
    }

    /// Every state that one can still go back to, and the one in the file.
    pub fn states(&self) -> impl Iterator<Item = &Arc<MapFile>> {
        let steps = self.undo.iter().chain(&self.redo);
        steps.chain([&self.map, &self.saved])
    }

    pub fn choose(&mut self, items: Vec<Item>) {
        if self.chosen != items {
            self.chosen = items;
            self.point = None;
        }
    }
}

fn same_but_labels(a: &MapFile, b: &MapFile) -> bool {
    let mut a = a.clone();
    for (thing, other) in a.things.iter_mut().zip(&b.things) {
        thing.name.clone_from(&other.name);
    }
    a == *b
}

#[cfg(test)]
mod tests {
    use gamedata::map::edit;
    use ids::MapId;

    use super::*;

    fn doc() -> Doc {
        let map = MapFile::new(MapId(9), "yard", "Yard", 40.0);
        Doc::new(PathBuf::from("yard.map"), Draft::new(map))
    }

    fn named(doc: &Doc, name: &str) -> MapEdit {
        let mut head = edit::Head::of(&doc.map);
        head.name = name.to_owned();
        edit::change_head(head)
    }

    #[test]
    fn a_drag_is_one_step() {
        let mut doc = doc();
        for name in ["A", "AB", "ABC"] {
            let edit = named(&doc, name);
            doc.adjust(7, edit);
        }
        doc.rest();
        assert!(doc.changed());
        let edit = named(&doc, "D");
        doc.adjust(7, edit);
        doc.rest();
        assert_eq!(doc.map.name, "D");
        doc.undo();
        assert_eq!(doc.map.name, "ABC");
        doc.undo();
        assert_eq!(doc.map.name, "Yard");
        assert!(!doc.changed() && !doc.can_undo());
        doc.redo();
        assert_eq!(doc.map.name, "ABC");
        assert!(doc.can_redo());
        // Another change ends what could be done again.
        let edit = named(&doc, "E");
        doc.apply(edit);
        assert!(!doc.can_redo());
    }

    #[test]
    fn what_is_dragged_back_is_no_step() {
        let mut doc = doc();
        doc.since_start(1, |map| {
            let mut head = edit::Head::of(map);
            head.name += "s";
            edit::change_head(head)
        });
        doc.since_start(1, |map| {
            // Worked out from the beginning, not from the step before.
            assert_eq!(map.name, "Yard");
            edit::change_head(edit::Head::of(map))
        });
        doc.rest();
        assert!(!doc.can_undo() && !doc.changed());
        let edit = named(&doc, "Other");
        doc.adjust(2, edit);
        doc.give_up();
        assert_eq!(doc.map.name, "Yard");
        assert!(!doc.can_undo());
    }
}
