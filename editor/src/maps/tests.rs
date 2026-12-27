//! The whole workspace, driven with a mouse and keys that are made up, without a window
//! and without models.

mod beside;
mod walking;

use std::path::PathBuf;

use engine::egui::{self, pos2, vec2, Event, Key, Modifiers, PointerButton, Pos2, Rect};
use gamedata::map::problem::At;
use gamedata::{GameData, Shape};
use ids::SpotId;

use super::gizmo::Handle;
use super::*;
use crate::stories::testing::Folder;

struct Window {
    maps: Maps,
    ctx: egui::Context,
    folder: Folder,
    frames: u32,
    modifiers: Modifiers,
    /// After every picture all is there that threads work out.
    waits: bool,
}

fn screen() -> Rect {
    Rect::from_min_size(Pos2::ZERO, vec2(1920.0, 1080.0))
}

impl Window {
    fn new(name: &str, map: &str) -> Self {
        let folder = Folder::new(&format!("maps-{name}"));
        let mut maps = Maps::new(&folder.path, None).unwrap();
        assert!(maps.open_path(&folder.path.join(format!("maps/{map}.map"))));
        let mut window = Self {
            maps,
            ctx: egui::Context::default(),
            folder,
            frames: 0,
            modifiers: Modifiers::NONE,
            waits: true,
        };
        window.wait(3);
        window
    }

    fn file(&self, name: &str) -> PathBuf {
        self.folder.path.join("maps").join(name)
    }

    fn frame(&mut self, mut events: Vec<Event>) {
        events.insert(0, Event::ModifiersChanged(self.modifiers));
        self.frames += 1;
        let input = egui::RawInput {
            screen_rect: Some(screen()),
            time: Some(f64::from(self.frames) * 0.04),
            events,
            ..Default::default()
        };
        let maps = &mut self.maps;
        let mut output = self.ctx.run_ui(input, |root| {
            let ctx = root.ctx().clone();
            maps.begin(&ctx);
            maps.toolbar(root);
            egui::Panel::left("left")
                .default_size(320.0)
                .show(root, |ui| maps.lower(ui));
            maps.sides(root, true);
            maps.center(root);
        });
        output.textures_delta.clear();
        if self.waits {
            self.maps.catch_up();
        }
    }

    fn wait(&mut self, frames: usize) {
        for _ in 0..frames {
            self.frame(Vec::new());
        }
    }

    fn button(&self, pos: Pos2, button: PointerButton, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: self.modifiers,
        }
    }

    fn click(&mut self, pos: Pos2) {
        // Far enough apart that two are no double click.
        self.wait(10);
        self.quick_click(pos);
        self.wait(1);
    }

    fn quick_click(&mut self, pos: Pos2) {
        self.frame(vec![Event::PointerMoved(pos)]);
        self.frame(vec![self.button(pos, PointerButton::Primary, true)]);
        self.frame(vec![self.button(pos, PointerButton::Primary, false)]);
    }

    fn drag_with(&mut self, button: PointerButton, from: Pos2, to: Pos2) {
        self.wait(10);
        self.frame(vec![Event::PointerMoved(from)]);
        self.frame(vec![self.button(from, button, true)]);
        for i in 1..=5 {
            let at = from + (to - from) * (i as f32 / 5.0);
            self.frame(vec![Event::PointerMoved(at)]);
        }
        self.frame(vec![self.button(to, button, false)]);
        self.wait(1);
    }

    fn drag(&mut self, from: Pos2, to: Pos2) {
        self.drag_with(PointerButton::Primary, from, to);
    }

    fn key(&mut self, key: Key) {
        let modifiers = self.modifiers;
        let event = |pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
        self.frame(vec![event(true)]);
        self.frame(vec![event(false)]);
    }

    fn keys(&mut self, modifiers: Modifiers, key: Key) {
        self.modifiers = modifiers;
        self.key(key);
        self.modifiers = Modifiers::NONE;
        self.wait(1);
    }

    fn write(&mut self, text: &str) {
        self.frame(vec![Event::Text(text.to_owned())]);
        self.wait(1);
    }

    fn rect(&self, kind: &str, name: &str) -> Rect {
        let id = egui::Id::unique((kind, name));
        let rect = self.ctx.data(|data| data.get_temp(id));
        rect.unwrap_or_else(|| panic!("no {kind} {name}"))
    }

    fn doc(&self) -> &Doc {
        self.maps.doc().unwrap()
    }

    fn at(&self, place: [f32; 2]) -> Pos2 {
        self.maps.window_of(place)
    }

    fn look(&mut self, place: [f32; 2], distance: f32) {
        let height = self.maps.stage().unwrap().height(place[0], place[1]);
        self.maps.doc_mut().unwrap().view = Some(View {
            look_at: Vec3::new(place[0], height, place[1]),
            distance,
            angle: 0.0,
            pitch: 60.0,
            top: None,
        });
        self.wait(2);
    }

    /// Until the maps were checked.
    fn checked(&mut self) {
        for _ in 0..600 {
            std::thread::sleep(std::time::Duration::from_millis(20));
            self.wait(1);
            let now = self.doc().revision;
            let checked = self.maps.store.checked.is_some();
            if checked && !self.maps.store.keep_checked() && now == self.doc().revision {
                return;
            }
        }
        panic!("never checked");
    }

    fn saved(&mut self) {
        for _ in 0..1500 {
            self.wait(1);
            if self.maps.store.doing().is_none() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        panic!("never saved");
    }

    fn thing(&self, n: u32) -> gamedata::map::file::Thing {
        self.doc().map.thing(n).unwrap().clone()
    }

    fn component(&self, name: &str) -> AssetId {
        let mut all = self.maps.store.base.components.iter();
        all.find(|c| c.name == name).unwrap().id
    }
}

fn thing(n: u32) -> Item {
    Item::Of(At::Thing(n))
}

/// The check of all maps as they are in their files now.
fn whole_check(window: &Window) -> Vec<Found> {
    let mut store = Store::load(&window.folder.path).unwrap();
    let checked = store.check_now();
    assert!(
        checked.stale.is_empty(),
        "the ways are not those of the map"
    );
    checked.problems.clone()
}

#[test]
fn looking_at_a_map_changes_nothing() {
    for map in ["town", "meadow"] {
        let mut window = Window::new(&format!("look-{map}"), map);
        let head = |map: &gamedata::map::file::MapFile| edit::Head::of(map);
        assert_eq!(head(&window.doc().map), head(window.doc().saved()));
        assert!(!window.doc().changed());
        // The inspector of one of each sort.
        let items: Vec<Item> = names::Sort::ALL
            .iter()
            .flat_map(|sort| sort.items(&window.doc().map))
            .map(Item::Of)
            .chain([Item::Spawn])
            .chain(
                window
                    .doc()
                    .map
                    .things
                    .iter()
                    .step_by(40)
                    .map(|t| thing(t.n)),
            )
            .collect();
        for item in items {
            window.maps.doc_mut().unwrap().choose(vec![item]);
            window.wait(1);
            assert!(!window.doc().changed(), "{item:?}");
        }
        window.maps.doc_mut().unwrap().choose(Vec::new());
        // Saved without a change: the file stays as it is, byte by byte.
        let file = window.file(&format!("{map}.map"));
        let before = std::fs::read(&file).unwrap();
        assert!(window.maps.store.save_now(vec![map.to_owned()]).is_ok());
        assert_eq!(std::fs::read(&file).unwrap(), before);
    }
}

#[test]
fn a_house_is_clicked_moved_turned_and_saved() {
    let mut window = Window::new("house", "town");
    let house = window.thing(45);
    window.look(house.at, 40.0);
    window.click(window.at(house.at));
    let chosen = window.doc().things();
    assert!(chosen.contains(&45) && chosen.len() > 5, "{chosen:?}");
    // The square between the arrows moves it over the ground.
    let middle = window.maps.middle_of_chosen().unwrap();
    let to = [middle[0] - 4.0, middle[1] + 3.0];
    let grip = window.maps.grip(Handle::Ground);
    let by = window.at(to) - window.at(middle);
    window.drag(grip, grip + by);
    let after = window.thing(45);
    let moved = [after.at[0] - house.at[0], after.at[1] - house.at[1]];
    assert!(
        (moved[0] + 4.0).abs() < 0.8 && (moved[1] - 3.0).abs() < 0.8,
        "{moved:?}"
    );
    assert!(window.doc().changed());
    // All of the group went the same way, and it is one step.
    window.keys(Modifiers::COMMAND, Key::Z);
    assert_eq!(window.thing(45), house);
    assert!(!window.doc().changed());
    window.keys(Modifiers::COMMAND, Key::Y);
    assert_eq!(window.thing(45), after);

    // Saved with the keys: the ways are found again meanwhile.
    window.keys(Modifiers::COMMAND, Key::S);
    assert!(window.maps.store.doing().is_some());
    window.saved();
    assert!(window.maps.dialog.is_none(), "{}", window.maps.note);
    assert!(!window.doc().changed());
    // The server loads it.
    let data = GameData::load(&window.folder.path).unwrap();
    assert!(data.maps.iter().any(|map| map.key == "town"));
    assert!(!whole_check(&window).iter().any(|found| found.error));
}

#[test]
fn one_tree_is_turned_sized_lifted_and_moved_without_the_grid() {
    let mut window = Window::new("handles", "meadow");
    let map = window.doc().map.clone();
    let tree = &map.things[0];
    let n = tree.n;
    window.look(tree.at, 20.0);
    window.maps.doc_mut().unwrap().choose(vec![thing(n)]);
    window.wait(1);

    window.keys(Modifiers::NONE, Key::E);
    let grip = window.maps.grip(Handle::Turn);
    window.drag(grip, grip + vec2(120.0, 90.0));
    let turned = window.thing(n);
    assert_ne!(turned.yaw, tree.yaw);
    assert!((turned.yaw / 15.0 - (turned.yaw / 15.0).round()).abs() < 1e-3);

    window.keys(Modifiers::NONE, Key::R);
    let grip = window.maps.grip(Handle::Scale);
    window.drag(grip, grip + vec2(0.0, -60.0));
    assert!(window.thing(n).scale > turned.scale * 1.2);

    window.keys(Modifiers::NONE, Key::W);
    let grip = window.maps.grip(Handle::Lift);
    window.drag(grip, grip + vec2(0.0, -40.0));
    assert!(window.thing(n).lift > 0.1);
    assert_eq!(window.thing(n).at, tree.at);

    // With the grid it lands on it, and with Ctrl held it does not.
    let on_grid = |at: [f32; 2]| {
        at.iter()
            .all(|v| (v * 2.0 - (v * 2.0).round()).abs() < 1e-3)
    };
    let grip = window.maps.grip(Handle::Ground);
    window.drag(grip, grip + vec2(37.0, 23.0));
    assert!(on_grid(window.thing(n).at), "{:?}", window.thing(n).at);
    let grip = window.maps.grip(Handle::Ground);
    let before = window.thing(n).at;
    window.modifiers = Modifiers::COMMAND;
    window.drag(grip, grip + vec2(37.0, 23.0));
    window.modifiers = Modifiers::NONE;
    assert_ne!(window.thing(n).at, before);
    assert!(!on_grid(window.thing(n).at), "{:?}", window.thing(n).at);

    // Each was one step.
    for _ in 0..5 {
        window.keys(Modifiers::COMMAND, Key::Z);
    }
    assert_eq!(window.doc().map, map);
}

#[test]
fn a_group_is_made_and_taken_apart_with_keys() {
    let mut window = Window::new("grouping", "meadow");
    let two = [0, 1].map(|i| window.doc().map.things[i].n);
    let chosen = two.map(thing).to_vec();
    window.maps.doc_mut().unwrap().choose(chosen);
    window.wait(1);
    // They are in a group already, and leave it first.
    window.keys(Modifiers::COMMAND | Modifiers::SHIFT, Key::G);
    assert!(two.iter().all(|n| window.thing(*n).group.is_none()));
    window.keys(Modifiers::COMMAND, Key::G);
    let group = window.thing(two[0]).group;
    assert!(group.is_some());
    assert_eq!(window.thing(two[1]).group, group);
    window.keys(Modifiers::COMMAND | Modifiers::SHIFT, Key::G);
    assert!(two.iter().all(|n| window.thing(*n).group.is_none()));
}

#[test]
fn a_new_map_is_asked_for_by_name() {
    let mut window = Window::new("asked", "meadow");
    window.maps.ask_new();
    window.wait(3);
    window.write("The old mine");
    window.key(Key::Enter);
    window.wait(2);
    assert_eq!(window.doc().key(), "the_old_mine");
    assert_eq!(window.doc().map.name, "The old mine");
    assert!(window.file("the_old_mine.map").is_file());
    assert!(!whole_check(&window).iter().any(|found| found.error));
}

#[test]
fn double_click_goes_into_a_group_and_escape_out_of_it() {
    let mut window = Window::new("group", "town");
    let house = window.thing(45);
    window.look(house.at, 40.0);
    let at = window.at(house.at);
    window.wait(6);
    window.quick_click(at);
    window.quick_click(at);
    window.wait(1);
    assert_eq!(window.doc().inside, house.group);
    assert_eq!(window.doc().chosen, [thing(45)]);
    window.key(Key::Escape);
    assert!(window.doc().chosen.len() > 5);
    window.key(Key::Escape);
    assert!(window.doc().chosen.is_empty());
}

#[test]
fn a_frame_chooses_and_ctrl_toggles() {
    let mut window = Window::new("frame", "meadow");
    let first = window.doc().map.things[0].clone();
    window.look(first.at, 30.0);
    let free = Rect::from_min_max(pos2(330.0, 90.0), pos2(1560.0, 800.0));
    window.drag(free.min, free.max);
    let many = window.doc().chosen.len();
    assert!(many > 0);
    window.modifiers = Modifiers::COMMAND;
    window.click(window.at(first.at));
    window.modifiers = Modifiers::NONE;
    let now = window.doc().chosen.len();
    assert_ne!(now, many);
    window.keys(Modifiers::COMMAND, Key::A);
    assert_eq!(window.doc().chosen.len(), window.doc().map.things.len());
}

#[test]
fn the_camera_follows_the_mouse() {
    let mut window = Window::new("camera", "meadow");
    let view = |window: &Window| window.doc().view.unwrap();
    let (from, to) = (pos2(900.0, 400.0), pos2(1000.0, 450.0));
    let before = view(&window);
    window.modifiers = Modifiers::ALT;
    window.drag(from, to);
    window.modifiers = Modifiers::NONE;
    let turned = view(&window);
    assert_ne!(turned.angle, before.angle);
    assert_eq!(turned.look_at, before.look_at);
    window.drag_with(PointerButton::Middle, from, to);
    assert_ne!(view(&window).look_at, turned.look_at);
    assert_eq!(view(&window).angle, turned.angle);
    // Right looks around, and W flies meanwhile.
    window.frame(vec![Event::PointerMoved(from)]);
    window.frame(vec![window.button(from, PointerButton::Secondary, true)]);
    let eye = view(&window).eye();
    let forward = Event::Key {
        key: Key::W,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    window.frame(vec![forward]);
    window.wait(5);
    assert!(view(&window).eye().distance(eye) > 0.5);
    window.frame(vec![window.button(from, PointerButton::Secondary, false)]);
    let distance = view(&window).distance;
    window.frame(vec![Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: vec2(0.0, 3.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: Modifiers::NONE,
    }]);
    window.wait(5);
    assert!(view(&window).distance < distance);
    // And F brings back what is chosen.
    let first = window.doc().map.things[0].clone();
    window.maps.doc_mut().unwrap().choose(vec![thing(first.n)]);
    window.key(Key::F);
    let at = view(&window).look_at;
    assert!((at.x - first.at[0]).hypot(at.z - first.at[1]) < 3.0);
    assert!(!window.doc().changed());
}

#[test]
fn a_component_is_dragged_into_the_scene() {
    let mut window = Window::new("drag", "meadow");
    window.look([10.0, 10.0], 40.0);
    window.maps.shelf.choose(window.component("barrel"));
    window.wait(10);
    window.wait(2);
    let tile = window.rect("component", "barrel").center();
    let count = window.doc().map.things.len();
    let to = window.at([12.0, 8.0]);
    window.frame(vec![Event::PointerMoved(tile)]);
    window.frame(vec![window.button(tile, PointerButton::Primary, true)]);
    for i in 1..=6 {
        window.frame(vec![Event::PointerMoved(
            tile + (to - tile) * (i as f32 / 6.0),
        )]);
    }
    window.wait(1);
    assert!(egui::DragAndDrop::has_any_payload(&window.ctx));
    assert!(window.maps.pointer.is_some());
    assert!(window.maps.ghost.is_some());
    assert_eq!(window.doc().map.things.len(), count);
    window.frame(vec![window.button(to, PointerButton::Primary, false)]);
    window.wait(1);
    assert!(window.maps.ghost.is_none());
    let map = &window.doc().map;
    assert_eq!(map.things.len(), count + 1);
    let n = window.doc().things()[0];
    assert_eq!(window.doc().chosen, [thing(n)]);
    let new = window.thing(n);
    assert_eq!((new.name.as_str(), new.at), ("barrel", [12.0, 8.0]));
    // Deleted: its number is used by nobody after it.
    window.key(Key::Delete);
    assert_eq!(window.doc().map.things.len(), count);
    let barrel = window.component("barrel");
    let next = acts::instance(&window.maps.store, barrel, [0.0; 2], 0.0).unwrap();
    window.maps.place(next);
    assert!(window.doc().things()[0] > n);
}

#[test]
fn copies_go_to_another_map() {
    let mut window = Window::new("copy", "meadow");
    let first = window.doc().map.things[0].clone();
    window.maps.doc_mut().unwrap().choose(vec![thing(first.n)]);
    window.frame(vec![Event::Copy]);
    window.keys(Modifiers::COMMAND, Key::D);
    assert_eq!(window.thing(window.doc().things()[0]).is, first.is);
    let town = window.file("town.map");
    assert!(window.maps.open_path(&town));
    window.wait(2);
    let count = window.doc().map.things.len();
    window.frame(vec![Event::Paste(String::new())]);
    window.wait(1);
    assert_eq!(window.doc().map.things.len(), count + 1);
    assert_eq!(window.thing(window.doc().things()[0]).is, first.is);
    assert_eq!(window.maps.changed_paths().len(), 2);
}

#[test]
fn the_corners_of_an_area_are_dragged_added_and_removed() {
    let mut window = Window::new("area", "town");
    let area = window.doc().map.areas[0].clone();
    let Shape::Polygon(corners) = area.shape else {
        panic!("the quay is an outline");
    };
    let item = Item::Of(At::Area(area.id));
    let middle = shapes::middle(corners.iter().copied()).unwrap();
    window.look(middle, 90.0);
    window.maps.doc_mut().unwrap().choose(vec![item]);
    window.wait(2);
    let now = |window: &Window| match &window.doc().map.areas[0].shape {
        Shape::Polygon(corners) => corners.clone(),
        Shape::Circle { .. } => panic!("still an outline"),
    };
    let to = [corners[0][0] + 3.0, corners[0][1] + 2.0];
    window.drag(window.at(corners[0]), window.at(to));
    let moved = now(&window);
    assert!((moved[0][0] - to[0]).abs() < 0.6 && (moved[0][1] - to[1]).abs() < 0.6);
    assert_eq!(moved[1..], corners[1..]);
    // Between two corners there is a new one.
    let between = [0, 1].map(|i| (moved[0][i] + moved[1][i]) / 2.0);
    window.drag(
        window.at(between),
        window.at([between[0], between[1] - 4.0]),
    );
    assert_eq!(now(&window).len(), corners.len() + 1);
    // Clicked and deleted: only the corner.
    let one = now(&window)[1];
    window.click(window.at(one));
    window.key(Key::Delete);
    assert_eq!(now(&window), moved);
    assert_eq!(window.doc().map.areas.len(), 1);
}

#[test]
fn what_stories_use_cannot_be_deleted_or_renamed() {
    let mut window = Window::new("stories", "town");
    let object = window.doc().map.objects[0].clone();
    let item = Item::Of(At::Object(object.id));
    window.maps.doc_mut().unwrap().choose(vec![item]);
    window.wait(2);
    let users = window
        .maps
        .store
        .stories_with(At::Object(object.id), &window.doc().map);
    assert!(!users.is_empty());
    window.key(Key::Delete);
    assert!(matches!(&window.maps.dialog, Some(Dialog::Refused(r)) if !r.users.is_empty()));
    assert!(!window.doc().changed());
    window.key(Key::Escape);
    window.wait(2);
    assert!(window.maps.dialog.is_none());
    window.maps.doc_mut().unwrap().choose(vec![item]);
    window.wait(2);
    // Its key is written anew.
    window.click(window.rect("map field", "Key").center());
    window.keys(Modifiers::COMMAND, Key::A);
    window.write("other_board");
    window.key(Key::Enter);
    window.wait(2);
    assert!(matches!(&window.maps.dialog, Some(Dialog::Refused(_))));
    assert_eq!(window.doc().map.objects[0].key, object.key);
}

#[test]
fn the_name_of_the_map_is_written() {
    let mut window = Window::new("name", "meadow");
    let before = window.doc().map.name.clone();
    window.click(window.rect("map field", "Name").center());
    window.key(Key::End);
    for letter in ["l", "a", "n", "d"] {
        window.write(letter);
    }
    window.key(Key::Enter);
    window.click(pos2(900.0, 95.0));
    assert_eq!(window.doc().map.name, format!("{before}land"));
    window.keys(Modifiers::COMMAND, Key::Z);
    assert_eq!(window.doc().map.name, before);
}

#[test]
fn a_spot_is_set_free_with_the_house_deleted() {
    let mut window = Window::new("free", "town");
    let map = window.doc().map.clone();
    let spot = map.spots.iter().find(|spot| spot.of.is_some()).unwrap();
    let n = spot.of.unwrap();
    let id: SpotId = spot.id;
    let entry = map.entry(At::Spot(id)).unwrap();
    let before = overlay::place_of(window.maps.stage().unwrap(), &entry).unwrap();
    window.maps.doc_mut().unwrap().choose(vec![thing(n)]);
    window.key(Key::Delete);
    let entries = match &window.maps.dialog {
        Some(Dialog::Refused(refusal)) => refusal.by_freeing.clone().unwrap(),
        _ => panic!("it has a spot"),
    };
    window.maps.dialog = None;
    window.maps.free_and_delete(&entries);
    window.wait(1);
    assert!(window.doc().map.thing(n).is_none());
    let spots = &window.doc().map.spots;
    let free = spots.iter().find(|spot| spot.id == id).unwrap();
    assert_eq!(free.of, None);
    let at = free.at.unwrap();
    assert!((at[0] - before[0]).hypot(at[1] - before[1]) < 0.02);
}

#[test]
fn a_broken_map_is_not_saved_and_says_why() {
    let mut window = Window::new("broken", "town");
    let mut head = edit::Head::of(&window.doc().map);
    head.spawn.at = [500.0, 500.0];
    window.maps.change(edit::change_head(head));
    window.checked();
    let checked = window.maps.store.check_now();
    assert!(checked
        .problems
        .iter()
        .any(|found| found.error && found.map == "town"));
    window.maps.lower = Lower::Problems;
    let before = std::fs::read(window.file("town.map")).unwrap();
    window.keys(Modifiers::COMMAND, Key::S);
    window.saved();
    assert!(matches!(window.maps.dialog, Some(Dialog::NotSaved(_))));
    assert_eq!(std::fs::read(window.file("town.map")).unwrap(), before);
    window.key(Key::Escape);
    window.wait(3);
    // A click on the problem chooses what it is about.
    window.click(window.rect("map problem", "first").left_center() + vec2(8.0, 0.0));
    assert!(!window.doc().chosen.is_empty());
}

#[test]
fn a_map_that_is_broken_in_its_file_opens() {
    let window = Window::new("repair", "town");
    let file = window.file("town.map");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replace("\"meadow\"", "\"swamp\"")).unwrap();
    let mut store = Store::load(&window.folder.path).unwrap();
    assert!(store.by_key("town").is_some());
    let checked = store.check_now();
    assert!(checked.problems.iter().any(|found| found.error));
}

#[test]
fn a_new_map_can_be_played_at_once() {
    let mut window = Window::new("new", "town");
    let mut wish = None;
    window.maps.ask_new();
    window.wait(2);
    if let Some(Dialog::New(_)) = &window.maps.dialog {
        wish = Some(fresh::Wish {
            name: "The old mine".to_owned(),
            key: "old_mine".to_owned(),
            side: 80.0,
        });
    }
    window.maps.dialog = None;
    window.maps.make_map(&wish.unwrap());
    window.wait(3);
    assert_eq!(window.maps.open, "old_mine");
    assert!(window.maps.take_opened().is_some());
    assert_eq!(whole_check(&window), []);
    // With monsters and something on it, it is still sound.
    window.maps.add(New::ALL[0].0);
    window.maps.place(
        acts::instance(
            &window.maps.store,
            window.component("barrel"),
            [5.0, 5.0],
            0.0,
        )
        .unwrap(),
    );
    assert!(window.maps.save_all_now(), "{:?}", window.maps.note);
    GameData::load(&window.folder.path).unwrap();
}

#[test]
fn every_sort_of_entry_can_be_made() {
    let mut window = Window::new("make", "town");
    for (what, name, _) in New::ALL {
        let before = window.doc().map.clone();
        window.maps.add(what);
        window.wait(2);
        assert_ne!(window.doc().map, before, "{name}");
        assert_eq!(window.doc().chosen.len(), 1, "{name}");
    }
    window.checked();
}

#[test]
fn a_file_that_somebody_else_changed_is_read_again() {
    let mut window = Window::new("outside", "meadow");
    let file = window.file("meadow.map");
    let text = std::fs::read_to_string(&file).unwrap();
    let name = window.doc().map.name.clone();
    std::thread::sleep(std::time::Duration::from_millis(30));
    std::fs::write(&file, text.replacen(&name, "Another name", 1)).unwrap();
    for _ in 0..150 {
        std::thread::sleep(std::time::Duration::from_millis(20));
        window.wait(1);
        if window.doc().map.name == "Another name" {
            assert!(!window.doc().changed());
            return;
        }
    }
    panic!("it was not read again");
}

#[test]
fn a_row_of_the_hierarchy_chooses() {
    let mut window = Window::new("tree", "town");
    window.maps.tree.search_for("notice board");
    window.wait(2);
    let object = Item::Of(At::Object(window.doc().map.objects[0].id));
    let row = window.rect("map row", &format!("{object:?}"));
    window.click(row.center());
    assert_eq!(window.doc().chosen, [object]);
    // Two clicks look at it.
    let before = window.doc().view.unwrap();
    window.wait(6);
    window.quick_click(row.center());
    window.quick_click(row.center());
    assert_ne!(window.doc().view.unwrap().look_at, before.look_at);
}

#[test]
fn a_portal_leads_to_the_other_side() {
    let mut window = Window::new("portal", "town");
    let portal = window.doc().map.portals[0].clone();
    window.maps.go_to = Some((portal.map.clone(), portal.to));
    window.wait(2);
    assert_eq!(window.maps.open, portal.map);
    let at = window.doc().view.unwrap().look_at;
    assert!((at.x - portal.to[0]).hypot(at.z - portal.to[1]) < 0.1);
}

#[test]
fn a_drag_shows_the_same_as_what_is_worked_out_after_it() {
    let mut window = Window::new("rough", "town");
    let chosen = [thing(45), thing(804)];
    let doc = window.maps.doc_mut().unwrap();
    doc.since_start(7, |map| {
        shapes::change(map, &chosen, |entry| shapes::move_entry(entry, [3.0, -2.0]))
    });
    window.maps.drag = Some(view::Drag::Orbit);
    window.maps.follow();
    let rough = window.maps.stage().unwrap().def.scene.things.clone();
    window.maps.finish_change();
    window.maps.now();
    let whole = &window.maps.stage().unwrap().def.scene.things;
    assert_eq!(format!("{rough:?}"), format!("{whole:?}"));
}

/// Metres inside cobbles, inside bare earth, and to what keeps grass away.
fn ground_at(window: &Window, at: [f32; 2]) -> [f32; 3] {
    let painted = window.doc().ground.painted.as_ref().unwrap();
    let (cobbles, earth) = painted.depths(at);
    [cobbles, earth, painted.free(at)]
}

#[test]
fn the_ground_is_painted_stroke_by_stroke_and_saved() {
    let mut window = Window::new("paint", "town");
    let (from, to, middle) = ([-22.0, -57.0], [-16.0, -57.0], [-19.0, -57.0]);
    window.look(middle, 25.0);
    let before = window.doc().map.clone();
    assert!(ground_at(&window, middle)[1] < 0.0);
    window.keys(Modifiers::NONE, Key::B);
    window.click(window.rect("map brush", "Earth").center());
    for _ in 0..2 {
        window.key(Key::OpenBracket);
    }
    let radius = window.maps.brushes.painting.radius;
    assert!((0.9..1.1).contains(&radius), "{radius}");
    window.drag(window.at(from), window.at(to));
    let depth = ground_at(&window, middle)[1];
    assert!((depth - radius).abs() < 0.1, "{depth}");
    assert!(ground_at(&window, [-19.0, -54.5])[1] < 0.0);
    // Nothing was chosen or moved by it, and the picture shows it.
    assert!(window.doc().chosen.is_empty() && window.doc().map == before);
    assert!(window.doc().changed());
    let shown = window.maps.stage().unwrap().def.scene.painted.clone();
    assert_eq!(shown.unwrap().depths(middle).1, depth);

    window.click(window.rect("map brush", "Cobbles").center());
    window.click(window.at(middle));
    assert!(ground_at(&window, middle)[0] > 0.8);
    // One step for each stroke.
    window.keys(Modifiers::COMMAND, Key::Z);
    assert!(ground_at(&window, middle)[0] < 0.0 && ground_at(&window, middle)[1] == depth);
    window.keys(Modifiers::COMMAND, Key::Z);
    assert!(ground_at(&window, middle)[1] < 0.0);
    assert!(!window.doc().changed());
    window.keys(Modifiers::COMMAND, Key::Y);
    window.keys(Modifiers::COMMAND, Key::Y);
    let done = ground_at(&window, middle);
    assert!(done[0] > 0.8);
    // Escape within a stroke takes it back.
    let at = window.at([-19.0, -53.0]);
    window.wait(10);
    window.frame(vec![Event::PointerMoved(at)]);
    window.frame(vec![window.button(at, PointerButton::Primary, true)]);
    window.wait(2);
    assert!(ground_at(&window, [-19.0, -53.0])[0] > 0.8);
    window.key(Key::Escape);
    assert!(ground_at(&window, [-19.0, -53.0])[0] < 0.0);
    window.frame(vec![window.button(at, PointerButton::Primary, false)]);

    // Only the picture that was painted is another one.
    let read = |name: &str| std::fs::read(window.file(name)).unwrap();
    let old = ["town.height.png", "town.ground.png", "town.surface.png"].map(read);
    window.keys(Modifiers::COMMAND, Key::S);
    window.saved();
    assert!(window.maps.dialog.is_none(), "{}", window.maps.note);
    assert!(!window.doc().changed());
    let read = |name: &str| std::fs::read(window.file(name)).unwrap();
    assert_ne!(read("town.surface.png"), old[2]);
    assert!(read("town.height.png") == old[0] && read("town.ground.png") == old[1]);
    let store = Store::load(&window.folder.path).unwrap();
    let again = store.docs.iter().find(|doc| doc.map.key == "town").unwrap();
    let same = again.ground.changes(&window.doc().ground);
    assert!(same.is_empty(), "{same:?}");
    GameData::load(&window.folder.path).unwrap();
    assert!(!whole_check(&window).iter().any(|found| found.error));
    // It can still be taken back after saving.
    window.keys(Modifiers::COMMAND, Key::Z);
    assert!(window.doc().changed() && ground_at(&window, middle)[0] < 0.0);
}

#[test]
fn grass_grows_where_a_thing_was_and_not_where_it_is() {
    let mut window = Window::new("bare", "town");
    let crates = window.component("crate");
    let place = [-20.0, -95.0];
    window.look(place, 25.0);
    let free = |window: &Window, at| ground_at(window, at)[2];
    let was = free(&window, place);
    assert!(was > 0.8, "{was}");
    let new = acts::instance(&window.maps.store, crates, place, 0.0).unwrap();
    window.maps.place(new);
    window.wait(2);
    let n = window.doc().things()[0];
    assert_eq!(free(&window, place), 0.0);
    // The thing and its ground are one step.
    window.keys(Modifiers::COMMAND, Key::Z);
    assert_eq!(free(&window, place), was);
    assert!(!window.doc().changed());
    window.keys(Modifiers::COMMAND, Key::Y);
    assert_eq!(free(&window, place), 0.0);

    window.maps.doc_mut().unwrap().choose(vec![thing(n)]);
    window.wait(1);
    let grip = window.maps.grip(Handle::Ground);
    let by = window.at([-18.0, -95.0]) - window.at(place);
    window.drag(grip, grip + by);
    let there = window.thing(n).at;
    assert!((there[0] + 18.0).abs() < 0.6);
    assert_eq!(free(&window, there), 0.0);
    assert!(free(&window, place) > 0.5, "{}", free(&window, place));
    window.keys(Modifiers::COMMAND, Key::Z);
    assert_eq!(free(&window, place), 0.0);
    assert!(free(&window, there) > 0.5);
    window.key(Key::Delete);
    window.wait(1);
    assert!((free(&window, place) - was).abs() < 0.05);
}

#[test]
fn the_ground_is_shaped_and_things_stand_on_it() {
    let mut window = Window::new("shape", "town");
    let place = [-19.0, -57.0];
    window.look(place, 25.0);
    let crates = window.component("crate");
    let new = acts::instance(&window.maps.store, crates, place, 0.0).unwrap();
    window.maps.place(new);
    window.wait(2);
    let n = window.doc().things()[0];
    let height = |window: &Window| {
        let (stage, ground) = (window.maps.stage().unwrap(), &window.doc().ground);
        let grid = ground.grid().unwrap().height_at(place[0], place[1]);
        assert!((stage.height(place[0], place[1]) - grid).abs() < 1e-4);
        let drawn = &ground.painted.as_ref().unwrap().ground;
        assert!((drawn.height_at(place[0], place[1]) - grid).abs() < 0.02);
        assert!((stage.placed(n)[0].at[1] - grid).abs() < 0.02);
        grid
    };
    let before = height(&window);
    window.keys(Modifiers::NONE, Key::H);
    let hold = |window: &mut Window, frames: usize| {
        let at = window.at(place);
        window.wait(10);
        window.frame(vec![Event::PointerMoved(at)]);
        window.frame(vec![window.button(at, PointerButton::Primary, true)]);
        window.wait(frames);
        window.frame(vec![window.button(at, PointerButton::Primary, false)]);
        window.wait(1);
    };
    hold(&mut window, 20);
    let raised = height(&window);
    assert!(raised > before + 0.5, "{before} {raised}");
    window.modifiers = Modifiers::SHIFT;
    hold(&mut window, 10);
    window.modifiers = Modifiers::NONE;
    let lowered = height(&window);
    assert!(lowered < raised - 0.2, "{raised} {lowered}");
    // Flat at a height taken from elsewhere with Shift.
    window.click(window.rect("map brush", "Flatten").center());
    window.modifiers = Modifiers::SHIFT;
    window.click(window.at([-13.0, -57.0]));
    window.modifiers = Modifiers::NONE;
    let level = window.maps.brushes.level.unwrap();
    window.maps.brushes.shaping.strength = 1.0;
    hold(&mut window, 40);
    assert!((height(&window) - level).abs() < 0.05);
    for expected in [lowered, raised, before] {
        window.keys(Modifiers::COMMAND, Key::Z);
        assert!((height(&window) - expected).abs() < 1e-4);
    }
    // Ways are found again over the new ground.
    window.keys(Modifiers::COMMAND, Key::Y);
    window.keys(Modifiers::COMMAND, Key::S);
    window.saved();
    assert!(window.maps.dialog.is_none(), "{}", window.maps.note);
    GameData::load(&window.folder.path).unwrap();
    assert!(!whole_check(&window).iter().any(|found| found.error));
}

#[test]
fn a_map_without_painted_ground_gets_it_by_hand() {
    let mut window = Window::new("by-hand", "meadow");
    let place = window.doc().map.spawn.at;
    window.look(place, 25.0);
    window.keys(Modifiers::NONE, Key::B);
    window.drag(window.at(place), window.at([place[0] + 2.0, place[1]]));
    assert!(!window.doc().changed());
    window.maps.paint_by_hand();
    window.wait(1);
    window.drag(window.at(place), window.at([place[0] + 2.0, place[1]]));
    assert!(ground_at(&window, place)[0] > 1.0);
    window.keys(Modifiers::COMMAND, Key::S);
    window.saved();
    assert!(window.maps.dialog.is_none(), "{}", window.maps.note);
    assert!(window.file("meadow.surface.png").exists());
    GameData::load(&window.folder.path).unwrap();
    // Two steps back it is as it was, and so are the files.
    window.keys(Modifiers::COMMAND, Key::Z);
    window.keys(Modifiers::COMMAND, Key::Z);
    assert!(window.doc().ground.painted.is_none());
    window.keys(Modifiers::COMMAND, Key::S);
    window.saved();
    assert!(!window.file("meadow.surface.png").exists());
    GameData::load(&window.folder.path).unwrap();
}

#[test]
fn a_house_takes_its_garden_along() {
    let mut window = Window::new("garden", "town");
    // The herb woman's cottage, a fence of her garden, and the spot at her herbs.
    let (house, fence) = (12, 322);
    let garden = window.thing(fence).group;
    assert_ne!(window.thing(house).group, garden);
    let herbs = |window: &Window| {
        let map = &window.doc().map;
        map.spots.iter().find(|s| s.key == "herb_bed").unwrap().at
    };
    window.look(window.thing(house).at, 40.0);
    window.click(window.at(window.thing(house).at));
    let whole = window.doc().things();
    assert!(whole.contains(&house) && whole.contains(&fence) && whole.len() > 45);
    let middle = window.maps.middle_of_chosen().unwrap();
    let to = [middle[0] - 2.0, middle[1] + 2.0];
    let (grip, was) = (window.maps.grip(Handle::Ground), herbs(&window).unwrap());
    let (before, beside) = (window.thing(house).at, window.thing(fence).at);
    window.drag(grip, grip + (window.at(to) - window.at(middle)));
    let by = |from: [f32; 2], to: [f32; 2]| [0, 1].map(|i| to[i] - from[i]);
    let moved = by(before, window.thing(house).at);
    assert!(moved[0] < -1.0 && moved[1] > 1.0, "{moved:?}");
    for (from, to) in [
        (beside, window.thing(fence).at),
        (was, herbs(&window).unwrap()),
    ] {
        let along = by(from, to);
        assert!((0..2).all(|i| (along[i] - moved[i]).abs() < 1e-2));
    }
    window.keys(Modifiers::COMMAND, Key::Z);
    assert!(!window.doc().changed());

    // A double click goes to the garden, another one to a single thing in it.
    window.click(window.at([10.0, -10.0]));
    let post = window.at(beside);
    let deeper = |window: &mut Window| {
        window.wait(10);
        window.quick_click(post);
        window.quick_click(post);
        window.wait(1);
    };
    window.maps.doc_mut().unwrap().choose(Vec::new());
    deeper(&mut window);
    let inside = window.doc().things();
    assert!(inside.contains(&fence) && inside.len() > 20, "{inside:?}");
    assert!(!inside.contains(&house));
    deeper(&mut window);
    assert_eq!(window.doc().things().len(), 1);
    // Out again step by step.
    for expected in [inside, whole] {
        window.key(Key::Escape);
        assert_eq!(window.doc().things(), expected);
    }
}

fn person(window: &Window, key: &str) -> gamedata::map::file::Person {
    let mut people = window.doc().map.people.iter();
    people.find(|p| p.key == key).unwrap().clone()
}

fn person_item(window: &Window, key: &str) -> Item {
    Item::Of(At::Person(person(window, key).id))
}

/// Where an hour is in the row of somebody.
fn on_day(window: &Window, key: &str, hour: f32) -> Pos2 {
    let bar = window.rect("day of", key);
    pos2(bar.left() + bar.width() * hour / 24.0, bar.center().y)
}

#[test]
fn a_day_is_changed_on_the_scale_and_with_its_fields() {
    let mut window = Window::new("day", "town");
    window.maps.lower = Lower::Days;
    window.wait(2);
    let before = person(&window, "smith");
    // The side stays as wide as it is, or the scale would move under the mouse.
    let bar = window.rect("day of", "smith");
    let item = person_item(&window, "smith");
    window.maps.doc_mut().unwrap().choose(vec![item]);
    window.wait(6);
    assert_eq!(window.rect("day of", "smith"), bar);
    window.maps.doc_mut().unwrap().choose(Vec::new());
    // The noon of the smith begins earlier.
    window.drag(
        on_day(&window, "smith", 12.0),
        on_day(&window, "smith", 11.0),
    );
    let after = person(&window, "smith");
    assert_eq!((before.day[2].from, after.day[2].from), (12.0, 11.0));
    assert_eq!(window.doc().chosen, [person_item(&window, "smith")]);
    assert_eq!(window.maps.days.entry, Some((after.id, 2)));
    // One step, however far it was pulled.
    window.keys(Modifiers::COMMAND, Key::Z);
    assert_eq!(person(&window, "smith"), before);
    // Not beyond the next one.
    window.drag(
        on_day(&window, "smith", 12.0),
        on_day(&window, "smith", 16.0),
    );
    assert_eq!(person(&window, "smith").day[2].from, 12.75);
    window.keys(Modifiers::COMMAND, Key::Z);

    // Another spot, clicked in the scene.
    window.click(on_day(&window, "smith", 15.0));
    assert_eq!(window.maps.days.entry, Some((before.id, 3)));
    window.wait(2);
    let spots = window.doc().map.spots.clone();
    let spot = spots
        .iter()
        .find(|s| s.at.is_some() && s.key != "anvil" && s.key.starts_with("maypole"));
    let spot = spot.or(spots.iter().find(|s| s.at.is_some())).unwrap();
    window.look(spot.at.unwrap(), 14.0);
    window.click(window.rect("pick for", "3").center());
    assert!(window.maps.days.picking);
    window.wait(2);
    let sign = window.rect("sign", &format!("{:?}", Item::Of(At::Spot(spot.id))));
    window.click(sign.center());
    assert!(!window.maps.days.picking, "{}", window.maps.note);
    assert_eq!(person(&window, "smith").day[3].spot, spot.key);

    // Saved, and the server walks it.
    window.keys(Modifiers::COMMAND, Key::S);
    window.saved();
    assert!(window.maps.dialog.is_none(), "{}", window.maps.note);
    let data = GameData::load(&window.folder.path).unwrap();
    let smith = &data.people["town"].persons["smith"];
    assert_eq!(smith.day[3].spot, gamedata::Stay::Spot(spot.id));
}

#[test]
fn people_are_added_copied_and_deleted() {
    let mut window = Window::new("people", "town");
    let known = window.doc().map.people.len();
    window.look([0.0, 12.0], 20.0);
    window.maps.add(acts::New::Person);
    window.wait(2);
    assert_eq!(window.maps.lower, Lower::Days);
    let new = window.doc().map.people.last().unwrap().clone();
    assert_eq!(window.doc().map.people.len(), known + 1);
    assert_eq!((new.key.as_str(), new.day.len()), ("person", 2));
    window.maps.duplicate();
    let copy = window.doc().map.people.last().unwrap().clone();
    assert_eq!(copy.key, "person_2");
    assert_eq!(copy.day, new.day);
    assert_ne!(copy.id, new.id);
    window.checked();
    let wrong = &window.maps.store.checked.as_ref().unwrap().problems;
    assert!(!wrong.iter().any(|found| found.error), "{wrong:?}");
    window.maps.save_open();
    window.saved();
    assert!(window.maps.dialog.is_none(), "{}", window.maps.note);
    let data = GameData::load(&window.folder.path).unwrap();
    assert_eq!(data.people["town"].persons.iter().count(), known + 2);

    // Gone again, and the number is never given to another one.
    let item = Item::Of(At::Person(copy.id));
    window.maps.doc_mut().unwrap().choose(vec![item]);
    window.maps.delete();
    assert_eq!(window.doc().map.people.len(), known + 1);
    assert!(window.doc().map.retired.people.contains(&copy.id));
    window.maps.add(acts::New::Person);
    assert!(window.doc().map.people.last().unwrap().id > copy.id);
}

#[test]
fn what_a_day_cannot_be_is_said_before_saving() {
    let mut window = Window::new("late", "town");
    let said = |window: &mut Window, item: Item| -> Vec<Found> {
        window.checked();
        let all = &window.maps.store.checked.as_ref().unwrap().problems;
        let mine = all.iter().filter(|found| found.item == Some(item));
        mine.cloned().collect()
    };
    let smith = person_item(&window, "smith");
    assert!(said(&mut window, smith).is_empty());
    // No time for the way: the hours alone change no way, so this is known at once.
    let change = |window: &mut Window, by: &dyn Fn(&mut gamedata::map::file::Person)| {
        let mut one = person(window, "smith");
        by(&mut one);
        let changed = vec![(At::Person(one.id), edit::Entry::Person(one))];
        window.maps.change(edit::MapEdit {
            changed,
            ..Default::default()
        });
    };
    change(&mut window, &|one| one.day[2].from = one.day[3].from - 0.02);
    let late = said(&mut window, smith);
    assert!(late
        .iter()
        .any(|f| f.reason.contains("never arrives") && !f.error));
    // Two entries at the same hour.
    change(&mut window, &|one| one.day[2].from = one.day[3].from);
    assert!(said(&mut window, smith).iter().any(|found| found.error));
    window.maps.run(&crate::shell::Command::Undo);
    window.maps.run(&crate::shell::Command::Undo);
    assert!(said(&mut window, smith).is_empty());

    // A spot where nobody can get to: a wall all around it.
    let spots = window.doc().map.spots.clone();
    let spot = spots
        .iter()
        .find(|s| s.key == "gate_well" || s.at.is_some());
    let at = spot.unwrap().at.unwrap_or([0.0, 12.0]);
    let id = window.maps.store.free_spot().unwrap();
    let mut new = spots[0].clone();
    (new.id, new.key, new.at) = (id, "locked".to_owned(), Some(at));
    (new.of, new.mark, new.group) = (None, None, None);
    new.beside.clear();
    let mut edit = edit::add(&window.doc().map, edit::Entry::Spot(new));
    for (x, z, half) in [
        (-3.0, 0.0, [0.5, 4.0]),
        (3.0, 0.0, [0.5, 4.0]),
        (0.0, -3.0, [4.0, 0.5]),
        (0.0, 3.0, [4.0, 0.5]),
    ] {
        edit.added
            .push(edit::Entry::Wall(gamedata::map::component::Solid::Box {
                center: [at[0] + x, at[1] + z],
                half,
                height: 3.0,
                yaw: 0.0,
                soft: false,
                rigid: false,
            }));
    }
    window.maps.change(edit);
    change(&mut window, &|one| one.day[3].spot = "locked".to_owned());
    let locked = said(&mut window, Item::Of(At::Spot(id)));
    assert!(
        locked
            .iter()
            .any(|found| found.reason.contains("people can walk to")),
        "{:?}",
        window.maps.store.checked.as_ref().unwrap().problems
    );
}

/// The component of a file is opened, and what is worked on there.
fn at_bench(window: &mut Window, name: &str) -> Box<Maps> {
    let path = window.file(&format!("components/{name}.component"));
    assert!(window.maps.open_path(&path), "{}", window.maps.note);
    assert_eq!(window.maps.current_path().as_ref(), Some(&path));
    window.wait(3);
    window.maps.bench.take().unwrap()
}

#[test]
fn a_component_is_changed_and_all_maps_are_checked_with_it() {
    let mut window = Window::new("bench", "town");
    let file = window.file("components/forge.component");
    let read = |path: &std::path::Path| {
        let text = std::fs::read_to_string(path).unwrap();
        gamedata::map::component::Component::parse("a file", &text).unwrap()
    };
    let before = read(&file);
    // The panels work with it like with a map.
    let bench = at_bench(&mut window, "forge");
    let mut window = {
        let folder = window.folder;
        Window {
            maps: *bench,
            ctx: egui::Context::default(),
            folder,
            frames: 0,
            modifiers: Modifiers::NONE,
            waits: true,
        }
    };
    window.wait(3);
    assert_eq!(window.doc().map.walls, before.solid);
    assert_eq!(window.doc().map.spots.len(), before.marks.len());
    assert!(!window.doc().changed());

    // A solid shape is pulled with the mouse, and back with one step.
    window.look(before.solid[0].center(), 30.0);
    let wall = Item::Of(At::Wall(0));
    window.maps.doc_mut().unwrap().choose(vec![wall]);
    window.wait(2);
    let grip = window.maps.grip(Handle::Ground);
    window.drag(grip, grip + vec2(60.0, 0.0));
    let moved = window.doc().map.walls[0].center();
    assert!(moved[0] - before.solid[0].center()[0] > 0.3, "{moved:?}");
    window.keys(Modifiers::COMMAND, Key::Z);
    assert_eq!(window.doc().map.walls, before.solid);
    assert!(!window.doc().changed());

    // One more shape; the ways of the town are found again with it.
    window.maps.make(super::bench::Make::Cylinder);
    window.maps.make(super::bench::Make::Mark);
    let ways = std::fs::read_to_string(window.file("town.ways")).unwrap();
    window.checked();
    let wrong = &window.maps.store.checked.as_ref().unwrap().problems;
    assert!(!wrong.iter().any(|found| found.error), "{wrong:?}");
    window.maps.save_open();
    assert!(window.maps.dialog.is_none(), "{}", window.maps.note);
    assert!(!window.doc().changed());
    let after = read(&file);
    assert_eq!(after.solid.len(), before.solid.len() + 1);
    assert_eq!(after.marks.len(), before.marks.len() + 1);
    assert_eq!(after.id, before.id);
    assert_ne!(
        std::fs::read_to_string(window.file("town.ways")).unwrap(),
        ways
    );
    assert!(GameData::load(&window.folder.path).is_ok());
    assert!(!whole_check(&window).iter().any(|found| found.error));
}

#[test]
fn a_mark_that_people_need_cannot_go() {
    let mut window = Window::new("bench-mark", "town");
    let file = window.file("components/forge.component");
    let before = std::fs::read(&file).unwrap();
    let mut bench = at_bench(&mut window, "forge");
    let door = {
        let spots = &bench.doc().unwrap().map.spots;
        spots.iter().find(|spot| spot.key == "door").unwrap().id
    };
    let doc = bench.doc_mut().unwrap();
    doc.choose(vec![Item::Of(At::Spot(door))]);
    bench.delete();
    bench.save_open();
    let Some(Dialog::NotSaved(reasons)) = &bench.dialog else {
        panic!("it was saved: {}", bench.note);
    };
    assert!(
        reasons.iter().any(|found| found.map == "town"),
        "{reasons:?}"
    );
    assert_eq!(std::fs::read(&file).unwrap(), before);

    // Nor can it be a part of itself, and the component itself is never deleted.
    let doc = bench.doc_mut().unwrap();
    doc.undo();
    assert!(!doc.changed());
    doc.choose(vec![thing(super::bench::CORE)]);
    assert!(doc.chosen.is_empty());
    let id = bench.doc().unwrap().key().parse().unwrap();
    let part = acts::instance(&bench.store, id, [5.0, 0.0], 0.0).unwrap();
    bench.place(part);
    bench.save_open();
    let Some(Dialog::NotSaved(reasons)) = &bench.dialog else {
        panic!("it was saved: {}", bench.note);
    };
    assert!(reasons[0].reason.contains("contains itself"), "{reasons:?}");
}

#[test]
fn a_copied_and_a_renamed_component_of_maps_is_read_by_the_game() {
    let window = Window::new("bench-files", "town");
    let forge = window.file("components/forge.component");
    let smithy = window.file("components/smithy.component");
    let copy = window.file("components/smithy_2.component");
    crate::files::rename_component(&forge, &smithy).unwrap();
    let id = AssetId::new_random();
    let text = crate::files::named_component(&smithy, "smithy_2", Some(id)).unwrap();
    std::fs::write(&copy, text).unwrap();
    let store = Store::load(&window.folder.path).unwrap();
    let components = &store.base.components;
    assert_eq!(components.get(id).unwrap().name, "smithy_2");
    let house = window.thing(2).is;
    assert_eq!(components.get(house).unwrap().name, "smithy");
    assert!(!whole_check(&window).iter().any(|found| found.error));
}

#[test]
fn a_component_opens_beside_the_map_and_its_use_leads_back() {
    let mut window = Window::new("bench-tabs", "town");
    let town = window.maps.current_path().unwrap();
    let forge = window.file("components/forge.component");
    // "Edit" at the component of a house.
    window.maps.edit = Some(window.thing(2).is);
    window.wait(3);
    assert_eq!(window.maps.current_path().as_ref(), Some(&forge));
    assert_eq!(window.maps.take_opened().as_ref(), Some(&forge));

    window
        .maps
        .bench
        .as_mut()
        .unwrap()
        .make(super::bench::Make::Mark);
    window.wait(2);
    assert_eq!(window.maps.changed_paths(), vec![forge.clone()]);
    assert!(window.maps.save_path(&forge), "{}", window.maps.told());
    assert!(window.maps.changed_paths().is_empty());

    // A click on where it is used shows the map with the house chosen, and the map knows
    // the component as it was saved.
    let used = Some(thing(2));
    window.maps.bench.as_mut().unwrap().go("town", used);
    window.wait(3);
    assert_eq!(window.maps.current_path(), Some(town.clone()));
    assert_eq!(window.maps.take_opened(), Some(town));
    assert_eq!(window.doc().chosen, vec![thing(2)]);
    let marks = |maps: &Maps| {
        let id = maps.doc().unwrap().map.thing(2).unwrap().is;
        maps.store.base.components.get(id).unwrap().marks.len()
    };
    let saved = std::fs::read_to_string(&forge).unwrap();
    let saved = gamedata::map::component::Component::parse("forge", &saved).unwrap();
    assert_eq!(marks(&window.maps), saved.marks.len());
}
