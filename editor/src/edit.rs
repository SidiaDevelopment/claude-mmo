//! A screen that is being changed: what is chosen, the steps back, and the
//! changes that need more than setting a field.

use engine::egui::{vec2, Rect};
use interface::screen::{join, split, within, Anchor, Element, Kind, Screen};

/// How many steps back are kept.
const STEPS: usize = 200;

pub struct Document {
    pub screen: Screen,
    /// The reference of the chosen element.
    pub selected: Option<String>,
    saved: Screen,
    undo: Vec<Screen>,
    redo: Vec<Screen>,
    /// A change is going on that counts as one step, like a drag.
    in_gesture: bool,
}

impl Document {
    pub fn new(screen: Screen) -> Self {
        Self {
            saved: screen.clone(),
            screen,
            selected: None,
            undo: Vec::new(),
            redo: Vec::new(),
            in_gesture: false,
        }
    }

    pub fn changed(&self) -> bool {
        self.screen != self.saved
    }

    pub fn mark_saved(&mut self) {
        self.saved = self.screen.clone();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Call at the end of every frame with the screen as it was at its
    /// start. `busy`: the mouse is down or a field is being written in, so
    /// that what changes now belongs to one step.
    pub fn settle(&mut self, before: Screen, busy: bool) {
        if self.screen != before && !self.in_gesture {
            self.undo.push(before);
            if self.undo.len() > STEPS {
                self.undo.remove(0);
            }
            self.redo.clear();
            self.in_gesture = true;
        }
        if !busy {
            self.in_gesture = false;
        }
    }

    pub fn undo(&mut self) {
        if let Some(screen) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.screen, screen));
            self.keep_selection();
        }
    }

    pub fn redo(&mut self) {
        if let Some(screen) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.screen, screen));
            self.keep_selection();
        }
    }

    fn keep_selection(&mut self) {
        let screen = &self.screen;
        self.selected = self.selected.take().filter(|r| screen.find(r).is_some());
    }

    /// Adds an element: into the chosen one if that holds others, else
    /// beside it, else onto the screen. It is chosen afterwards.
    pub fn add(&mut self, name: &str, size: [f32; 2], kind: Kind) -> String {
        let holds = |e: &Element| matches!(e.kind, Kind::Group | Kind::Frame { .. });
        let (parent, after) = match &self.selected {
            Some(chosen) if self.screen.find(chosen).is_some_and(holds) => (chosen.clone(), None),
            Some(chosen) => {
                let (parent, name) = split(chosen);
                (parent.to_owned(), Some(name.to_owned()))
            }
            None => (String::new(), None),
        };
        let name = self.screen.free_name(&parent, name);
        let mut element = Element::new(&name, size, kind);
        element.anchor = Anchor::Center;
        let reference = join(&parent, &name);
        if let Some(children) = self.screen.children_mut(&parent) {
            let index = after
                .and_then(|after| children.iter().position(|e| e.name == after))
                .map_or(children.len(), |index| index + 1);
            children.insert(index, element);
        }
        self.selected = Some(reference.clone());
        reference
    }

    /// A copy of the chosen element right after it, a little to the side.
    pub fn duplicate(&mut self) {
        let Some(chosen) = self.selected.clone() else {
            return;
        };
        let Some(mut copy) = self.screen.find(&chosen).cloned() else {
            return;
        };
        let (parent, name) = split(&chosen);
        copy.name = self.screen.free_name(parent, name);
        copy.offset = [copy.offset[0] + 16.0, copy.offset[1] + 16.0];
        let reference = join(parent, &copy.name);
        if let Some(children) = self.screen.children_mut(parent) {
            let index = children.iter().position(|e| e.name == name);
            children.insert(index.map_or(children.len(), |i| i + 1), copy);
        }
        self.selected = Some(reference);
    }

    /// Removes the chosen element. What hung on it hangs on what it is in.
    pub fn delete(&mut self) {
        let Some(chosen) = self.selected.take() else {
            return;
        };
        self.screen.remove(&chosen);
        fn release(elements: &mut [Element], gone: &str) {
            for element in elements {
                if element
                    .attach
                    .as_ref()
                    .is_some_and(|a| within(&a.element, gone))
                {
                    element.attach = None;
                }
                release(&mut element.children, gone);
            }
        }
        release(&mut self.screen.elements, &chosen);
    }

    /// Moves the chosen element among its siblings: earlier is drawn behind.
    pub fn shift(&mut self, earlier: bool) {
        let Some(chosen) = self.selected.clone() else {
            return;
        };
        let (parent, name) = split(&chosen);
        let Some(children) = self.screen.children_mut(parent) else {
            return;
        };
        let Some(index) = children.iter().position(|e| e.name == name) else {
            return;
        };
        let to = if earlier {
            index.checked_sub(1)
        } else {
            Some(index + 1).filter(|&to| to < children.len())
        };
        if let Some(to) = to {
            children.swap(index, to);
        }
    }

    /// Puts the chosen element into the sibling before it. It stays where it
    /// is on the screen.
    pub fn indent(&mut self, area: Rect) {
        let Some(chosen) = self.selected.clone() else {
            return;
        };
        let (parent, name) = split(&chosen);
        let Some(children) = self.screen.children(parent) else {
            return;
        };
        let Some(index) = children.iter().position(|e| e.name == name) else {
            return;
        };
        let Some(before) = index.checked_sub(1).map(|i| children[i].name.clone()) else {
            return;
        };
        let into = join(parent, &before);
        self.move_to(&chosen, &into, None, area);
    }

    /// Takes the chosen element out of what it is in, to right after that.
    pub fn outdent(&mut self, area: Rect) {
        let Some(chosen) = self.selected.clone() else {
            return;
        };
        let (parent, _) = split(&chosen);
        if parent.is_empty() {
            return;
        }
        let (grandparent, parent_name) = split(parent);
        let (grandparent, parent_name) = (grandparent.to_owned(), parent_name.to_owned());
        self.move_to(&chosen, &grandparent, Some(&parent_name), area);
    }

    /// Moves `reference` into `into` (to the end, or right after the child
    /// `after`), keeping its place on the screen and what points at it.
    fn move_to(&mut self, reference: &str, into: &str, after: Option<&str>, area: Rect) {
        let Some(rect) = self.screen.layout(area).rect(reference) else {
            return;
        };
        let Some(mut element) = self.screen.remove(reference) else {
            return;
        };
        element.name = self.screen.free_name(into, &element.name);
        let moved = join(into, &element.name);
        let Some(children) = self.screen.children_mut(into) else {
            return;
        };
        let index = after
            .and_then(|after| children.iter().position(|e| e.name == after))
            .map_or(children.len(), |index| index + 1);
        children.insert(index, element);
        self.screen.repoint(reference, &moved);
        self.set_rect(&moved, rect, area);
        self.selected = Some(moved);
    }

    /// Gives the element this place on a screen that fills `area`, by its
    /// offset and size; where it hangs stays.
    pub fn set_rect(&mut self, reference: &str, rect: Rect, area: Rect) {
        let layout = self.screen.layout(area);
        let Some(element) = self.screen.find(reference) else {
            return;
        };
        let from = layout.hang_point(reference, element);
        let offset = element.anchor.align().pos_in_rect(&rect) - from;
        let size = rect.size().max(vec2(1.0, 1.0));
        if let Some(element) = self.screen.find_mut(reference) {
            element.offset = [offset.x, offset.y];
            element.size = [size.x, size.y];
        }
    }

    /// Changes one thing about how the element hangs (its anchor, what it
    /// hangs on) and keeps it where it is on the screen.
    pub fn rehang(&mut self, reference: &str, area: Rect, change: impl FnOnce(&mut Element)) {
        let Some(rect) = self.screen.layout(area).rect(reference) else {
            return;
        };
        if let Some(element) = self.screen.find_mut(reference) {
            change(element);
        }
        self.set_rect(reference, rect, area);
    }

    /// Gives the chosen element another name.
    pub fn rename(&mut self, name: &str) {
        let Some(chosen) = self.selected.clone() else {
            return;
        };
        if let Some(renamed) = self.screen.rename(&chosen, name) {
            self.selected = Some(renamed);
        }
    }
}

#[cfg(test)]
mod tests {
    use engine::egui::pos2;
    use interface::hud;

    use super::*;

    fn area() -> Rect {
        Rect::from_min_size(pos2(0.0, 0.0), vec2(2560.0, 1440.0))
    }

    fn document() -> Document {
        Document::new(hud::built_in())
    }

    #[test]
    fn a_new_place_is_kept_whatever_the_anchor() {
        let mut doc = document();
        let to = Rect::from_min_size(pos2(300.0, 200.0), vec2(120.0, 40.0));
        for reference in ["own", "own/gold", "place", "menu", "action_bar"] {
            doc.set_rect(reference, to, area());
            assert_eq!(
                doc.screen.layout(area()).rect(reference),
                Some(to),
                "{reference}"
            );
        }
    }

    #[test]
    fn another_anchor_does_not_move_the_element() {
        let mut doc = document();
        let before = doc.screen.layout(area()).rect("own/health").unwrap();
        doc.rehang("own/health", area(), |e| e.anchor = Anchor::BottomRight);
        let after = doc.screen.layout(area()).rect("own/health").unwrap();
        assert_eq!(before, after);
        assert_eq!(
            doc.screen.find("own/health").unwrap().offset,
            [-16.0, -53.0]
        );
    }

    #[test]
    fn moving_in_and_out_keeps_the_place_and_the_pointers() {
        let mut doc = document();
        let before = doc.screen.layout(area()).rect("menu").unwrap();
        // "help" hangs on "menu".
        doc.selected = Some("menu".to_owned());
        doc.indent(area());
        assert_eq!(doc.selected.as_deref(), Some("place/menu"));
        assert_eq!(doc.screen.layout(area()).rect("place/menu"), Some(before));
        let help = doc.screen.find("help").unwrap().attach.clone().unwrap();
        assert_eq!(help.element, "place/menu");
        doc.outdent(area());
        assert_eq!(doc.selected.as_deref(), Some("menu"));
        assert_eq!(doc.screen.layout(area()).rect("menu"), Some(before));
        assert!(doc.screen.problems().is_empty());
    }

    #[test]
    fn a_drag_is_one_step_back() {
        let mut doc = document();
        let start = doc.screen.clone();
        for x in [20.0, 30.0, 40.0] {
            let before = doc.screen.clone();
            doc.screen.find_mut("own").unwrap().offset[0] = x;
            doc.settle(before, true);
        }
        doc.settle(doc.screen.clone(), false);
        assert!(doc.changed());
        doc.undo();
        assert_eq!(doc.screen, start);
        assert!(!doc.can_undo());
        doc.redo();
        assert_eq!(doc.screen.find("own").unwrap().offset[0], 40.0);
    }

    #[test]
    fn adding_copying_and_deleting() {
        let mut doc = document();
        doc.selected = Some("own".to_owned());
        let added = doc.add("text", [100.0, 20.0], Kind::Group);
        assert_eq!(added, "own/text");
        doc.selected = Some("own/name".to_owned());
        doc.duplicate();
        assert_eq!(doc.selected.as_deref(), Some("own/name_2"));
        doc.selected = Some("menu".to_owned());
        doc.delete();
        assert!(doc.screen.find("menu").is_none());
        // "help" hung on it.
        assert!(doc.screen.find("help").unwrap().attach.is_none());
        assert!(doc.screen.problems().is_empty());
    }
}
