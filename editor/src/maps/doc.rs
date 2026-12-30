//! A map that is worked on: the steps back, what is chosen, and whether it is saved.

use std::cell::Cell;
use std::collections::HashSet;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use gamedata::map::edit::MapEdit;
use gamedata::map::file::{MapFile, Thing};
use gamedata::map::pictures::Pictures;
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
    map: Kept,
    ground: Pictures,
    card: Option<Arc<Card>>,
}

/// A map to come back to. A large one has tens of thousands of things, and a step mostly
/// changes one of them.
enum Kept {
    Whole(Arc<MapFile>),
    /// All but its things, and how those differ from the things of the state from which one
    /// comes back to this one.
    Beside(Arc<MapFile>, Things),
}

enum Things {
    /// As many, and these are others.
    Some(Vec<(usize, Thing)>),
    /// These stand instead of a part of them.
    Part(Range<usize>, Vec<Thing>),
}

impl Things {
    fn between(there: &[Thing], here: &[Thing]) -> Self {
        if there.len() == here.len() {
            let both = there.iter().zip(here).enumerate();
            let others = both.filter(|(_, (there, here))| there != here);
            return Self::Some(others.map(|(i, (there, _))| (i, there.clone())).collect());
        }
        let both = || there.iter().zip(here);
        let first = both().take_while(|(a, b)| a == b).count();
        let shorter = there.len().min(here.len());
        let ends = there.iter().rev().zip(here.iter().rev());
        let last = ends.take_while(|(a, b)| a == b).count();
        let last = last.min(shorter - first);
        Self::Part(
            first..here.len() - last,
            there[first..there.len() - last].to_vec(),
        )
    }

    fn apply(self, here: &[Thing]) -> Vec<Thing> {
        let mut things = here.to_vec();
        match self {
            Self::Some(others) => {
                for (i, thing) in others {
                    things[i] = thing;
                }
            }
            Self::Part(part, others) => {
                things.splice(part, others);
            }
        }
        things
    }
}

impl Kept {
    /// Keeps only what differs from the state from which one comes back to it.
    fn shrink(&mut self, here: &MapFile) {
        if let Self::Whole(there) = self {
            if there.things.is_empty() {
                return;
            }
            let things = Things::between(&there.things, &here.things);
            let mut beside = MapFile {
                things: Vec::new(),
                ..MapFile::clone(there)
            };
            beside.things.shrink_to_fit();
            *self = Self::Beside(Arc::new(beside), things);
        }
    }

    fn map(self, here: &MapFile) -> Arc<MapFile> {
        match self {
            Self::Whole(map) => map,
            Self::Beside(mut map, things) => {
                Arc::make_mut(&mut map).things = things.apply(&here.things);
                map
            }
        }
    }

    /// The map, perhaps without its things.
    fn beside_things(&self) -> &Arc<MapFile> {
        let (Self::Whole(map) | Self::Beside(map, _)) = self;
        map
    }
}

/// A map at a moment, to be worked with on any thread.
#[derive(Clone)]
pub struct State {
    pub map: Arc<MapFile>,
    pub ways: Option<Arc<Ways>>,
    pub ground: Pictures,
}

impl State {
    pub fn of(draft: Draft) -> Self {
        Self {
            ground: Pictures::of(&draft),
            map: Arc::new(draft.file),
            ways: draft.ways.map(Arc::new),
        }
    }

    /// Copies all of it, which takes a while for a large map: not for the window.
    pub fn draft(&self) -> Draft {
        let mut draft = Draft::new((*self.map).clone());
        draft.ways = self.ways.as_deref().cloned();
        draft.set_pictures(&self.ground);
        draft
    }
}

pub struct Doc {
    pub path: PathBuf,
    pub map: Arc<MapFile>,
    pub ground: Pictures,
    /// The ways of its people as they are in their file.
    pub ways: Option<Arc<Ways>>,
    /// The map with whose things the grass on the ground agrees.
    pub grown: Arc<MapFile>,
    saved: Arc<MapFile>,
    saved_ground: Pictures,
    /// Of a component at the bench, see [`super::bench`].
    pub card: Option<Arc<Card>>,
    saved_card: Option<Arc<Card>>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// The change that is going on, like a drag, which is one step however long it takes.
    gesture: Option<u64>,
    /// Whether the map and the ground differed from the saved ones at a revision.
    differed: Cell<Option<(u64, [bool; 2])>>,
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
        Self::of(path, State::of(draft))
    }

    pub fn of(path: PathBuf, state: State) -> Self {
        let State { map, ways, ground } = state;
        Self {
            path,
            ways,
            saved_ground: ground.clone(),
            saved: map.clone(),
            grown: map.clone(),
            map,
            ground,
            card: None,
            saved_card: None,
            undo: Vec::new(),
            redo: Vec::new(),
            gesture: None,
            differed: Cell::new(None),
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
        self.differs()[0] || self.card != self.saved_card || self.is_repainted()
    }

    /// Whether the ground is another than in the files.
    pub fn is_repainted(&self) -> bool {
        self.differs()[1]
    }

    /// Whether the map and the ground are others than in the files. It is asked many times
    /// for each state.
    fn differs(&self) -> [bool; 2] {
        let same = [
            Arc::ptr_eq(&self.map, &self.saved),
            self.saved_ground.is(&self.ground),
        ];
        if same == [true; 2] {
            return [false; 2];
        }
        if let Some((revision, known)) = self.differed.get() {
            if revision == self.revision {
                return known;
            }
        }
        let differs = [
            !same[0] && self.map != self.saved,
            !same[1] && !self.saved_ground.changes(&self.ground).is_empty(),
        ];
        self.differed.set(Some((self.revision, differs)));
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
    pub fn mark_saved(&mut self, saved: State) {
        let State { map, ways, ground } = saved;
        self.saved_ground = ground;
        // It is compared with others now.
        self.differed.set(None);
        self.ways = ways;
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

    /// As it is now.
    pub fn state(&self) -> State {
        self.state_with(self.map.clone())
    }

    /// The ground as it is now with another map on it.
    pub fn state_with(&self, map: Arc<MapFile>) -> State {
        State {
            map,
            ways: self.ways.clone(),
            ground: self.ground.clone(),
        }
    }

    /// As it is in its files.
    pub fn in_file(&self) -> State {
        State {
            map: self.saved.clone(),
            ways: self.ways.clone(),
            ground: self.saved_ground.clone(),
        }
    }

    fn step(&mut self) {
        if let Some(before) = self.undo.last_mut() {
            before.map.shrink(&self.map);
        }
        self.undo.push(Step {
            map: Kept::Whole(self.map.clone()),
            ground: self.ground.clone(),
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

    /// The ground is another one because of the last step, and belongs to that.
    pub fn follow_ground(&mut self, ground: Pictures) {
        self.ground = ground;
        self.revision += 1;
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
        if let Some(Kept::Whole(start)) = self.undo.last().map(|step| &step.map) {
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
        let nothing = |before: &Step| {
            before.card == self.card
                && matches!(&before.map, Kept::Whole(map) if *map == self.map)
                && before.ground.changes(&self.ground).is_empty()
        };
        if self.undo.last().is_some_and(nothing) {
            self.undo.pop();
        }
    }

    /// Gives up what is being dragged.
    pub fn give_up(&mut self) {
        if self.gesture.take().is_some() {
            if let Some(before) = self.undo.pop() {
                self.map = before.map.map(&self.map);
                self.card = before.card;
                self.ground = before.ground;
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
        let map = there.map.map(&self.map);
        let mut back = Step {
            map: Kept::Whole(std::mem::replace(&mut self.map, map)),
            ground: std::mem::replace(&mut self.ground, there.ground),
            card: std::mem::replace(&mut self.card, there.card),
        };
        back.map.shrink(&self.map);
        self.grown = self.map.clone();
        self.revision += 1;
        self.prune();
        back
    }

    /// What is chosen is still there.
    pub fn prune(&mut self) {
        let map = &self.map;
        let chosen: HashSet<u32> = self.things().into_iter().collect();
        let things = map.things.iter().map(|thing| thing.n);
        let things: HashSet<u32> = things.filter(|n| chosen.contains(n)).collect();
        self.chosen.retain(|item| match item {
            Item::Of(At::Map) | Item::Spawn => true,
            Item::Of(At::Thing(n)) => things.contains(n),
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

    /// Every state that one can still go back to, perhaps without its things, and the one in
    /// the file.
    pub fn states(&self) -> impl Iterator<Item = &Arc<MapFile>> {
        let steps = self
            .undo
            .iter()
            .chain(&self.redo)
            .map(|step| step.map.beside_things());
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
    fn things_come_back_step_by_step() {
        let mut doc = doc();
        let is = ids::AssetId::new_random();
        let put = |doc: &Doc, x: f32| {
            let thing = Thing::new(0, is, "crate", [x, 0.0]);
            edit::add(&doc.map, edit::Entry::Thing(thing))
        };
        let mut states = vec![doc.map.clone()];
        for x in 0..6 {
            let edit = put(&doc, x as f32);
            doc.apply(edit);
            states.push(doc.map.clone());
        }
        for (tag, n) in [(1, 2), (2, 5), (3, 2)] {
            for step in 1..4 {
                doc.since_start(tag, |map| {
                    let how = |thing: &mut Thing| thing.at[1] += step as f32;
                    edit::change_things(map, &[n], how).unwrap()
                });
            }
            doc.rest();
            states.push(doc.map.clone());
        }
        for gone in [vec![At::Thing(3)], vec![At::Thing(1), At::Thing(6)]] {
            doc.apply(MapEdit {
                removed: gone,
                ..MapEdit::default()
            });
            states.push(doc.map.clone());
        }
        for _ in 0..2 {
            for expected in states.iter().rev().skip(1) {
                doc.undo();
                assert_eq!(doc.map, *expected);
            }
            assert!(!doc.can_undo() && !doc.changed());
            for expected in &states[1..] {
                doc.redo();
                assert_eq!(doc.map, *expected);
            }
            assert!(!doc.can_redo());
        }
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
