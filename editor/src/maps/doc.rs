//! A map that is worked on: the steps back, what is chosen, and whether it is saved.

use std::cell::Cell;
use std::path::PathBuf;
use std::sync::Arc;

use gamedata::map::edit::MapEdit;
use gamedata::map::file::MapFile;
use gamedata::map::pictures::{Patch, Pictures};
use gamedata::map::problem::At;
use gamedata::map::ways::Ways;
use gamedata::map::Draft;
use ids::SpotId;

use super::bench::{Card, CORE};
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

/// The state before or after a change.
struct Step {
    map: Arc<MapFile>,
    /// From the pictures of the ground after this step in the direction of time that one
    /// goes to those of this state. None: they are the same.
    ground: Option<Patch>,
    card: Option<Arc<Card>>,
}

pub struct Doc {
    pub path: PathBuf,
    /// As it is saved, with the pictures of the ground: see [`Self::map`] and
    /// [`Self::ground`] for what is worked on.
    pub draft: Draft,
    pub map: Arc<MapFile>,
    pub ground: Pictures,
    /// The map with whose things the grass on the ground agrees.
    pub grown: Arc<MapFile>,
    saved: Arc<MapFile>,
    /// Of a component at the bench, see [`super::bench`].
    pub card: Option<Arc<Card>>,
    saved_card: Option<Arc<Card>>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// The change that is going on, like a drag, which is one step however long it takes.
    gesture: Option<u64>,
    /// The ground as it was when that began.
    begun: Pictures,
    /// Whether the ground differed from the saved one at a revision.
    repainted: Cell<(u64, bool)>,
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
        let ground = Pictures::of(&draft);
        Self {
            path,
            draft,
            saved: map.clone(),
            grown: map.clone(),
            map,
            begun: ground.clone(),
            ground,
            card: None,
            saved_card: None,
            undo: Vec::new(),
            redo: Vec::new(),
            gesture: None,
            repainted: Cell::new((0, false)),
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
            || self.card != self.saved_card
            || self.is_repainted()
    }

    /// Whether the ground is another than in the files.
    pub fn is_repainted(&self) -> bool {
        let saved = Pictures::of(&self.draft);
        if saved.is(&self.ground) {
            return false;
        }
        let (revision, known) = self.repainted.get();
        if revision == self.revision {
            return known;
        }
        let differs = !saved.changes(&self.ground).is_empty();
        self.repainted.set((self.revision, differs));
        differs
    }

    pub fn set_card(&mut self, card: Card) {
        self.card = Some(Arc::new(card));
        self.saved_card.clone_from(&self.card);
    }

    pub fn saved_card(&self) -> Option<&Card> {
        self.saved_card.as_deref()
    }

    /// The same as [`Self::adjust`] for what a component is called and where it belongs.
    pub fn adjust_card(&mut self, tag: u64, card: Card) {
        if self.gesture != Some(tag) {
            self.step();
            self.gesture = Some(tag);
        }
        self.card = Some(Arc::new(card));
        self.revision += 1;
    }

    pub fn saved(&self) -> &Arc<MapFile> {
        &self.saved
    }

    /// This state is in the file now. Meanwhile there may be a newer one.
    pub fn mark_saved(&mut self, map: Arc<MapFile>, ways: Option<Ways>, ground: Pictures) {
        self.draft.set_pictures(ground);
        // It is compared with others now.
        self.repainted.set((u64::MAX, false));
        self.draft.file = (*map).clone();
        self.draft.ways = ways;
        // The names of components beside their ids may have been brought up to date.
        if self.map.things.len() == map.things.len() && same_but_labels(&self.map, &map) {
            if Arc::ptr_eq(&self.grown, &self.map) {
                self.grown = map.clone();
            }
            self.map = map.clone();
        }
        self.saved = map;
        self.saved_card.clone_from(&self.card);
    }

    /// As it is now, with its pictures.
    pub fn as_draft(&self) -> Draft {
        self.draft_with(&self.map)
    }

    /// The ground as it is now with another map on it.
    pub fn draft_with(&self, map: &MapFile) -> Draft {
        let mut draft = Draft::new(map.clone());
        draft.ways.clone_from(&self.draft.ways);
        draft.set_pictures(self.ground.clone());
        draft
    }

    /// Keeps the way back to the ground from before the last step.
    fn seal(&mut self) {
        if self.begun.is(&self.ground) {
            return;
        }
        let begun = std::mem::replace(&mut self.begun, self.ground.clone());
        if let Some(step) = self.undo.last_mut() {
            let before = match &step.ground {
                Some(patch) => patch.apply(&begun),
                None => begun,
            };
            step.ground = Patch::between(&self.ground, &before);
        }
    }

    fn step(&mut self) {
        self.seal();
        self.undo.push(Step {
            map: self.map.clone(),
            ground: None,
            card: self.card.clone(),
        });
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

    /// The ground is another one now, in a change that goes on: a stroke of a brush.
    pub fn paint(&mut self, tag: u64, ground: Pictures) {
        if self.gesture != Some(tag) {
            self.step();
            self.gesture = Some(tag);
        }
        self.ground = ground;
        self.revision += 1;
    }

    /// As it is in its files.
    pub fn in_file(&self) -> Draft {
        Draft {
            file: (**self.saved()).clone(),
            ..self.draft.clone()
        }
    }

    /// The ground is another one because of the last step, and belongs to that.
    pub fn follow_ground(&mut self, ground: Pictures) {
        self.ground = ground;
        self.revision += 1;
        if self.gesture.is_none() {
            self.seal();
        }
    }

    /// The ground is another one, as a step of its own.
    pub fn repaint(&mut self, ground: Pictures) {
        self.gesture = None;
        self.step();
        self.follow_ground(ground);
    }

    /// The same for what is worked out from the map as it was when this began.
    pub fn since_start(&mut self, tag: u64, edit: impl FnOnce(&MapFile) -> MapEdit) {
        if self.gesture != Some(tag) {
            self.step();
            self.gesture = Some(tag);
        }
        if let Some(start) = self.undo.last() {
            self.map = start.map.clone();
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
        self.seal();
        // Dragged back to where it was.
        let nothing = |before: &Step| {
            before.ground.is_none() && before.map == self.map && before.card == self.card
        };
        if self.undo.last().is_some_and(nothing) {
            self.undo.pop();
        }
    }

    /// Gives up what is being dragged.
    pub fn give_up(&mut self) {
        if self.gesture.take().is_some() {
            if let Some(before) = self.undo.pop() {
                self.map = before.map;
                self.card = before.card;
                self.ground = self.begun.clone();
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
            let after = self.go_to(before);
            self.redo.push(after);
        }
    }

    pub fn redo(&mut self) {
        self.rest();
        if let Some(after) = self.redo.pop() {
            let before = self.go_to(after);
            self.undo.push(before);
        }
    }

    /// Goes to another state, and gives the way back.
    fn go_to(&mut self, there: Step) -> Step {
        self.seal();
        let mut back = None;
        if let Some(patch) = there.ground {
            let ground = patch.apply(&self.ground);
            back = Patch::between(&ground, &self.ground);
            self.ground = ground;
            self.begun = self.ground.clone();
        }
        let map = std::mem::replace(&mut self.map, there.map);
        let card = std::mem::replace(&mut self.card, there.card);
        self.grown = self.map.clone();
        self.revision += 1;
        self.prune();
        Step {
            map,
            ground: back,
            card,
        }
    }

    /// What is chosen is still there.
    pub fn prune(&mut self) {
        let map = &self.map;
        self.chosen.retain(|item| match item {
            Item::Of(At::Map) | Item::Spawn => true,
            Item::Of(at) => map.entry(*at).is_some(),
        });
        self.point = None;
        let is_there = |group: &u32| !map.things_in(*group).is_empty();
        self.inside = self.inside.filter(is_there);
    }

    /// The chosen spots.
    pub fn spots(&self) -> Vec<SpotId> {
        let spots = self.chosen.iter().filter_map(|item| match item {
            Item::Of(At::Spot(id)) => Some(*id),
            _ => None,
        });
        spots.collect()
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
        let steps = self.undo.iter().chain(&self.redo).map(|step| &step.map);
        steps.chain([&self.map, &self.saved])
    }

    pub fn choose(&mut self, mut items: Vec<Item>) {
        if self.card.is_some() {
            // The component itself is what nothing chosen stands for.
            items.retain(|item| *item != Item::Of(At::Thing(CORE)));
        }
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
