//! What threads work out while the window goes on: it is never waited for in between, it is
//! dropped when something newer is there, and whoever needs it gets what is true now.

use std::time::Duration;

use super::*;

const PLACE: [f32; 2] = [-19.0, -57.0];

impl Window {
    /// One stroke with the brush that raises the ground, which has just ended: nothing has
    /// caught up with it yet.
    fn raise(&mut self) {
        self.waits = false;
        let at = self.at(PLACE);
        self.wait(10);
        self.frame(vec![Event::PointerMoved(at)]);
        self.frame(vec![self.button(at, PointerButton::Primary, true)]);
        self.wait(20);
        self.frame(vec![self.button(at, PointerButton::Primary, false)]);
    }

    fn shaping(name: &str) -> Self {
        let mut window = Self::new(name, "town");
        window.look(PLACE, 25.0);
        window.keys(Modifiers::NONE, Key::H);
        window
    }

    fn height(&self) -> f32 {
        self.maps.stage().unwrap().height(PLACE[0], PLACE[1])
    }

    fn is_exact(&self) -> bool {
        self.maps.stage().unwrap().is_exact(self.doc())
    }

    /// Goes on as a window does until all is worked out.
    fn until_exact(&mut self) {
        for _ in 0..500 {
            self.wait(1);
            if self.is_exact() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("never worked out");
    }

    /// What is known of the map is the same as if it had been opened just now.
    fn is_as_if_opened(&self) {
        let stage = self.maps.stage().unwrap();
        let coming = Coming::new(&self.maps.store, self.doc());
        let fresh = coming.done(true).unwrap().unwrap();
        let known = |stage: &Stage| {
            let (def, scene) = (&stage.def, &stage.def.scene);
            [
                ("things", format!("{:?}", scene.things)),
                (
                    "obstacles",
                    format!("{:?} {:?}", def.obstacle, scene.hard_of),
                ),
                ("soft obstacles", format!("{:?}", scene.soft)),
                ("blockers", format!("{:?}", stage.blockers)),
                ("objects", format!("{:?}", def.object)),
                ("parts", format!("{:?}", stage.parts_in_order())),
            ]
        };
        for ((what, is), (_, fresh)) in known(stage).into_iter().zip(known(&fresh)) {
            let differs = is.bytes().zip(fresh.bytes()).position(|(a, b)| a != b);
            let from = differs.unwrap_or(0).saturating_sub(200);
            let part = |text: &str| text.chars().skip(from).take(500).collect::<String>();
            assert!(is == fresh, "{what}:\n{}\n{}", part(&is), part(&fresh));
        }
        assert_eq!(stage.def.terrain, fresh.def.terrain);
        assert!(stage.def.scene.painted == fresh.def.scene.painted);
    }
}

#[test]
fn a_map_is_there_before_its_stage_and_another_can_be_gone_to() {
    let mut window = Window::new("beside-open", "town");
    window.waits = false;
    let meadow = window.file("meadow.map");
    assert!(window.maps.open_path(&meadow));
    window.maps.follow();
    // It can be looked at already, from the height of its ground.
    assert!(window.maps.coming.is_some() && window.maps.stage().is_none());
    assert_eq!(window.maps.current_path(), Some(meadow.clone()));
    let view = window.doc().view.unwrap();
    window.wait(1);
    assert_eq!(window.doc().view, Some(view));
    // Closed and gone from while it is worked out: nothing of it comes later.
    window.maps.stages.remove("meadow");
    window.maps.coming = None;
    window.maps.follow();
    window.maps.discard(&meadow);
    assert!(window.maps.coming.is_none());
    let town = window.file("town.map");
    assert!(window.maps.open_path(&town));
    window.wait(3);
    assert!(window.maps.coming.is_none() && window.maps.stage().is_some());
    assert!(window.maps.open_path(&meadow));
    window.until_stage();
    window.is_as_if_opened();
}

impl Window {
    fn until_stage(&mut self) {
        for _ in 0..500 {
            self.wait(1);
            if self.maps.stage().is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("never there");
    }
}

#[test]
fn a_stroke_is_seen_at_its_end_and_the_rest_follows() {
    let mut window = Window::shaping("beside-stroke");
    let before = window.height();
    window.raise();
    // The picture has the new ground, and what follows from it is still worked out.
    let raised = window.height();
    assert!(raised > before + 0.5);
    assert!(!window.is_exact());
    window.until_exact();
    assert_eq!(window.height(), raised);
    window.is_as_if_opened();
}

#[test]
fn undo_right_after_a_stroke_drops_what_was_worked_out_for_it() {
    let mut window = Window::shaping("beside-undo");
    let before = window.height();
    window.raise();
    assert!(!window.is_exact());
    window.maps.run(&Command::Undo);
    window.wait(1);
    assert!((window.height() - before).abs() < 1e-4);
    window.until_exact();
    assert!((window.height() - before).abs() < 1e-4);
    assert!(!window.doc().changed());
    window.is_as_if_opened();
    window.maps.run(&Command::Redo);
    window.until_exact();
    assert!(window.height() > before + 0.5);
    window.is_as_if_opened();
}

#[test]
fn saving_right_after_a_stroke_saves_all_of_it() {
    let mut window = Window::shaping("beside-save");
    window.raise();
    assert!(!window.is_exact());
    window.maps.run(&Command::Save);
    window.saved();
    assert!(window.maps.dialog.is_none(), "{}", window.maps.note);
    assert!(!window.doc().changed());
    let store = Store::load(&window.folder.path).unwrap();
    let saved = store.docs.iter().find(|doc| doc.map.key == "town").unwrap();
    assert!(saved.ground.changes(&window.doc().ground).is_empty());
    GameData::load(&window.folder.path).unwrap();
    // The ways of the people are those of the new ground.
    assert!(!whole_check(&window).iter().any(|found| found.error));
}

#[test]
fn walking_right_after_a_stroke_goes_over_the_new_ground() {
    let mut window = Window::shaping("beside-walk");
    let before = window.height();
    window.raise();
    assert!(!window.is_exact());
    window.maps.start_walk(Some(PLACE));
    assert!(window.is_exact());
    let walk = window.maps.walk.as_ref().unwrap();
    assert!(walk.position().y > before + 0.4, "{}", walk.position().y);
    window.is_as_if_opened();
}

#[test]
fn what_blocks_follows_things_without_the_whole_map() {
    let mut window = Window::new("beside-things", "town");
    window.waits = false;
    // A house with parts and a crate of its own, moved, turned and put away.
    let is = window.component("crate");
    let new = acts::instance(&window.maps.store, is, PLACE, 0.0).unwrap();
    window.maps.place(new);
    let n = window.doc().things()[0];
    window.wait(2);
    assert!(window.is_exact());
    window.is_as_if_opened();
    for chosen in [vec![n], vec![45], vec![12, n, 804]] {
        let items: Vec<Item> = chosen.iter().map(|n| thing(*n)).collect();
        window.maps.gestures += 1;
        let tag = window.maps.gestures;
        for i in 1..4 {
            window.maps.drag = Some(view::Drag::Orbit);
            let doc = window.maps.doc_mut().unwrap();
            doc.since_start(tag, |map| {
                let by = [i as f32 * 0.7, -0.3];
                shapes::change(map, &items, |entry| shapes::move_entry(entry, by))
            });
            window.maps.follow();
        }
        window.maps.finish_change();
        window.until_exact();
        window.is_as_if_opened();
    }
    window.maps.doc_mut().unwrap().choose(vec![thing(n)]);
    window.maps.delete();
    window.until_exact();
    window.is_as_if_opened();
    for command in [Command::Undo, Command::Undo, Command::Undo, Command::Redo] {
        window.maps.run(&command);
        window.until_exact();
        window.is_as_if_opened();
    }
}
