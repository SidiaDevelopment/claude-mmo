//! The whole workspace, used with a pretended mouse and keyboard.

use engine::egui::{Event, PointerButton, Pos2, RawInput, Rect, Vec2};
use story::file::{During, Kind, StoryFile};
use story::Held;

use super::fields::Field;
use super::graph::{Pin, Wire};
use super::plan::Part;
use super::testing::{data, example, Folder, EXAMPLES};
use super::*;

const WINDOW: Vec2 = vec2(1920.0, 1080.0);

struct Run {
    ctx: egui::Context,
    stories: Stories,
    time: f64,
    modifiers: Modifiers,
    _folder: Folder,
}

impl Run {
    fn new(name: &str, key: &str) -> Self {
        let folder = Folder::new(name);
        let mut stories = Stories::at(folder.path.clone());
        assert!(stories.open(key));
        let mut run = Self {
            ctx: egui::Context::default(),
            stories,
            time: 0.0,
            modifiers: Modifiers::NONE,
            _folder: folder,
        };
        run.frames(4);
        run
    }

    fn frames(&mut self, many: usize) {
        for _ in 0..many {
            self.frame(Vec::new());
        }
    }

    fn frame(&mut self, mut events: Vec<Event>) {
        events.insert(0, Event::ModifiersChanged(self.modifiers));
        self.time += 0.016;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, WINDOW)),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let stories = &mut self.stories;
        let mut output = self.ctx.run_ui(input, |ui| stories.show(ui.ctx()));
        output.textures_delta.clear();
    }

    fn button(&mut self, button: PointerButton, at: Pos2, pressed: bool) {
        let event = Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers: self.modifiers,
        };
        self.frame(vec![event]);
    }

    fn click_with(&mut self, button: PointerButton, at: Pos2) {
        // Not a double click with the one before.
        self.time += 1.0;
        self.frame(vec![Event::PointerMoved(at)]);
        self.button(button, at, true);
        self.button(button, at, false);
        self.frames(2);
    }

    fn click(&mut self, at: Pos2) {
        self.click_with(PointerButton::Primary, at);
    }

    fn drag_with(&mut self, button: PointerButton, from: Pos2, to: Pos2) {
        self.time += 1.0;
        self.frame(vec![Event::PointerMoved(from)]);
        self.button(button, from, true);
        for step in 1..=8_u8 {
            let at = from + (to - from) * (f32::from(step) / 8.0);
            self.frame(vec![Event::PointerMoved(at)]);
        }
        self.button(button, to, false);
        self.frames(2);
    }

    fn drag(&mut self, from: Pos2, to: Pos2) {
        self.drag_with(PointerButton::Primary, from, to);
    }

    fn key(&mut self, modifiers: Modifiers, key: Key) {
        self.modifiers = modifiers;
        for pressed in [true, false] {
            self.frame(vec![Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            }]);
        }
        self.modifiers = Modifiers::NONE;
        self.frames(1);
    }

    fn entry(&self) -> &library::Entry {
        let index = self.stories.index().unwrap();
        &self.stories.library.as_ref().unwrap().entries[index]
    }

    fn story(&self) -> &StoryFile {
        self.entry().story().unwrap()
    }

    fn kind(&self, id: u16) -> &Kind {
        &graph::node(self.story(), NodeId(id)).unwrap().kind
    }

    fn at(&self, id: u16) -> [i32; 2] {
        graph::node(self.story(), NodeId(id)).unwrap().at
    }

    fn view(&self) -> canvas::View {
        self.entry().look.view.unwrap()
    }

    fn drawn(&self, id: u16) -> &boxes::Drawn {
        self.stories.canvas.boxes.get(NodeId(id)).unwrap()
    }

    /// On the title of a box, or at the upper edge of one that has none: there
    /// is no field.
    fn title(&self, id: u16) -> Pos2 {
        let drawn = self.drawn(id);
        let rect = drawn.rect(self.at(id));
        let by = if drawn.type_.is_some() && !drawn.fields.is_empty() {
            vec2(30.0, 2.5)
        } else {
            vec2(60.0, 12.0)
        };
        self.view().to_window(rect.left_top() + by)
    }

    fn output(&self, id: u16, pin: Pin) -> Pos2 {
        let at = self.drawn(id).output(self.at(id), pin).unwrap();
        self.view().to_window(at)
    }

    /// Where nothing is: below all boxes, at the left.
    fn nothing(&self) -> Pos2 {
        self.stories.canvas.space.left_bottom() + vec2(20.0, -60.0)
    }

    fn slot(&self, id: u16, slot: SlotAt) -> Pos2 {
        let at = self.drawn(id).slot(self.at(id), slot).unwrap();
        self.view().to_window(at)
    }

    /// The output of a logic box.
    fn gives(&self, id: u16) -> Pos2 {
        let at = self.drawn(id).gives(self.at(id)).unwrap();
        self.view().to_window(at)
    }

    fn asked(&self, id: u16) -> Option<u16> {
        graph::fed(self.kind(id), SlotAt::When).map(|id| id.0)
    }

    fn during(&self, id: u16) -> During {
        graph::during(self.kind(id)).unwrap()
    }

    fn look_at(&mut self, part: Rect) {
        let index = self.stories.index().unwrap();
        let entry = &mut self.stories.library.as_mut().unwrap().entries[index];
        entry.look.frame = Some(Frame::Part(part));
        self.frames(3);
    }

    /// Where a row of the menu, of the outline or a button is.
    fn row(&self, id: Id) -> Option<Pos2> {
        let rect = self.ctx.data(|d| d.get_temp::<Rect>(id));
        rect.map(|rect| rect.center())
    }

    /// Somewhere in a lane where nothing else is.
    fn free_in(&self, part: Part) -> Pos2 {
        let space = self.stories.canvas.space.shrink(60.0);
        let view = self.view();
        let free = |at: &Pos2| {
            let here = Rect::from_center_size(view.to_canvas(*at), vec2(60.0, 60.0));
            let corners = [here.left_top(), here.right_bottom()];
            corners
                .iter()
                .all(|at| self.stories.canvas.lane_at(*at) == Some(part))
                && self.story().nodes.iter().all(|node| {
                    let drawn = self.stories.canvas.boxes.get(node.id).unwrap();
                    !drawn.rect(node.at).intersects(here)
                })
        };
        let spots = (0..60_u8).flat_map(|y| {
            (0..100_u8).map(move |x| {
                let share = vec2(f32::from(x) / 100.0, f32::from(y) / 60.0);
                space.min + space.size() * share
            })
        });
        spots.rev().find(free).expect("a free place")
    }

    /// The storylines instead of the boxes.
    fn storylines(&mut self) {
        self.stories.show_lines();
        self.frames(4);
    }

    fn card(&self, key: &str) -> Rect {
        let lines = &self.stories.lines;
        let rect = lines.table.card(key).unwrap().rect;
        lines.view.unwrap().rect(rect)
    }

    fn quest(&self, key: &str) -> story::file::QuestInfo {
        let entries = &self.stories.library.as_ref().unwrap().entries;
        let entry = entries.iter().find(|entry| entry.key == key).unwrap();
        entry.story().unwrap().quest.clone().unwrap()
    }

    /// The quests of a line, in their order.
    fn line(&self, name: &str) -> Vec<String> {
        let mut quests: Vec<_> = EXAMPLES
            .iter()
            .filter(|key| {
                let entries = &self.stories.library.as_ref().unwrap().entries;
                let entry = entries.iter().find(|entry| entry.key == **key).unwrap();
                entry.story().unwrap().quest.is_some()
            })
            .map(|key| (self.quest(key), (*key).to_owned()))
            .filter(|(quest, _)| quest.line == name)
            .collect();
        quests.sort_by_key(|(quest, _)| quest.order);
        quests.into_iter().map(|(_, key)| key).collect()
    }

    fn undo(&mut self) {
        self.key(Modifiers::COMMAND, Key::Z);
    }

    fn chosen(&self) -> Vec<u16> {
        self.entry().look.chosen.iter().map(|id| id.0).collect()
    }
}

#[test]
fn looking_at_every_box_changes_nothing() {
    for key in EXAMPLES.into_iter().chain(["pieces/pay_for_it"]) {
        let mut run = Run::new(&format!("look-{}", key.replace('/', "-")), key);
        for tab in [Tab::Story, Tab::Find, Tab::Try, Tab::Box] {
            run.stories.tab = tab;
            run.frames(2);
        }
        let ids: Vec<NodeId> = run.story().nodes.iter().map(|node| node.id).collect();
        for id in ids {
            run.stories.go(id);
            run.frames(2);
            assert_eq!(run.chosen(), [id.0]);
        }
        assert!(!run.entry().changed(), "{key}");
        let file = std::fs::read_to_string(data().join(format!("stories/{key}.json"))).unwrap();
        let own = run.entry().history.as_ref().unwrap();
        assert_eq!(own.to_json(), file.replace("\r\n", "\n"));
    }
}

#[test]
fn a_changed_piece_says_who_has_to_follow_and_loses_nothing() {
    let mut run = Run::new("piece-save", "pieces/pay_for_it");
    run.stories.with_story(|history, _| {
        let piece = history.own.as_mut().unwrap();
        piece.last_input += 1;
        piece.inputs.push(story::PieceInput {
            id: piece.last_input,
            name: "thanks".into(),
            takes: SlotType::Number,
            default: Held::Number(7),
        });
    });
    run.frames(2);
    run.key(Modifiers::COMMAND, Key::S);
    let note = &run.stories.note;
    assert!(note.contains("2 boxes in the stories still have"), "{note}");
    // Nothing of what the stories put into it is touched.
    let library = run.stories.library.as_ref().unwrap();
    let flour = library.position("flour_for_the_baker").unwrap();
    assert!(!library.entries[flour].changed());
    let Ok(library) = &mut run.stories.library else {
        unreachable!()
    };
    let piece = library.facts.piece(testing::piece().id).unwrap().clone();
    assert_eq!(library.renew_boxes(&piece), 2);
    assert_eq!(pieces::users(library, &piece).old, 0);
}

#[test]
fn a_box_is_dragged_on_the_grid_and_put_back() {
    let mut run = Run::new("drag", "flour_for_the_baker");
    let (before, other) = (run.at(2), run.at(3));
    let from = run.title(2);
    run.drag(from, from + vec2(63.0, 120.0));
    let after = run.at(2);
    assert_ne!(after, before);
    assert_eq!([after[0] % graph::GRID, after[1] % graph::GRID], [0, 0]);
    assert_eq!(run.at(3), other);
    assert!(run.entry().changed());
    run.key(Modifiers::COMMAND, Key::Z);
    assert_eq!(run.at(2), before);
    assert!(!run.entry().changed());
    run.key(Modifiers::COMMAND, Key::Y);
    assert_eq!(run.at(2), after);
}

#[test]
fn lines_are_drawn_and_taken_away() {
    let mut run = Run::new("lines", "flour_for_the_baker");
    // "Not now." leads nowhere.
    let pin = Pin::Option(2);
    assert_eq!(graph::target(run.kind(3), pin), None);
    let (from, to) = (run.output(3, pin), run.title(12));
    run.drag(from, to);
    assert_eq!(graph::target(run.kind(3), pin), Some(NodeId(12)));
    // The new line is chosen: Del takes it away, and no box.
    let boxes = run.story().nodes.len();
    run.key(Modifiers::NONE, Key::Delete);
    assert_eq!(graph::target(run.kind(3), pin), None);
    assert_eq!(run.story().nodes.len(), boxes);
    // Nothing leads to where something begins.
    let (from, to) = (run.output(3, pin), run.title(9));
    run.drag(from, to);
    assert_eq!(graph::target(run.kind(3), pin), None);
    assert!(run.stories.note.contains("Nothing can lead"));
    // Alt and a click on the dot.
    run.modifiers = Modifiers::ALT;
    run.click(run.output(1, Pin::Next));
    run.modifiers = Modifiers::NONE;
    assert_eq!(graph::target(run.kind(1), Pin::Next), None);
}

#[test]
fn a_line_into_nowhere_adds_the_next_box() {
    let mut run = Run::new("next", "flour_for_the_baker");
    run.key(Modifiers::NONE, Key::F);
    let from = run.output(24, Pin::Next);
    run.drag(from, from + vec2(-40.0, 200.0));
    assert!(run.stories.canvas.menu.is_some());
    run.frames(2);
    let row = run.ctx.data(|d| d.get_temp::<Rect>(menu::row_id("say")));
    run.click(row.expect("lines are offered").center());
    assert!(run.stories.canvas.menu.is_none());
    let new = graph::target(run.kind(24), Pin::Next).expect("a line to the new box");
    assert_eq!(run.story().last_node, new);
    assert!(matches!(run.kind(new.0), Kind::Say { .. }));
    assert_eq!(run.chosen(), [new.0]);
    // What is typed next is what is said.
    run.frame(vec![Event::Text("Good bye.".to_owned())]);
    run.frames(2);
    let Kind::Say { text, .. } = run.kind(new.0) else {
        panic!("a line");
    };
    assert!(text.contains("Good bye."), "{text}");
}

#[test]
fn a_right_click_opens_the_menu_and_typing_finds_a_box() {
    let mut run = Run::new("menu", "baker_greetings");
    let many = run.story().nodes.len();
    run.click_with(PointerButton::Secondary, run.nothing());
    assert!(run.stories.canvas.menu.is_some());
    run.frame(vec![Event::Text("chance".to_owned())]);
    run.key(Modifiers::NONE, Key::Enter);
    assert_eq!(run.story().nodes.len(), many + 1);
    assert!(matches!(run.story().nodes[many].kind, Kind::Random { .. }));
    // A click beside it closes the menu without a new box.
    run.click_with(PointerButton::Secondary, run.nothing());
    run.click(run.nothing() + vec2(900.0, 0.0));
    assert!(run.stories.canvas.menu.is_none());
    assert_eq!(run.story().nodes.len(), many + 1);
}

#[test]
fn boxes_are_chosen_with_a_frame_copied_and_deleted() {
    let mut run = Run::new("choose", "flour_for_the_baker");
    let many = run.story().nodes.len();
    run.key(Modifiers::NONE, Key::F);
    run.click(run.title(14));
    assert_eq!((run.chosen(), run.stories.tab), (vec![14], Tab::Box));
    run.modifiers = Modifiers::COMMAND;
    run.click(run.title(23));
    run.modifiers = Modifiers::NONE;
    assert_eq!(run.chosen(), [14, 23]);
    // A frame around the last row.
    let from = run.title(23) - vec2(60.0, 20.0);
    let to = run.title(24) + vec2(30.0, 20.0);
    run.modifiers = Modifiers::SHIFT;
    run.drag(from, to);
    run.modifiers = Modifiers::NONE;
    assert_eq!(run.chosen(), [23, 24]);

    run.frame(vec![Event::Copy]);
    run.frame(vec![Event::Paste("x".to_owned())]);
    run.frames(2);
    assert_eq!(run.story().nodes.len(), many + 2);
    let new = run.chosen();
    assert_eq!(new, [32, 33]);
    // The line between them was copied too.
    assert_eq!(graph::target(run.kind(32), Pin::Next), Some(NodeId(33)));
    run.key(Modifiers::NONE, Key::Delete);
    assert_eq!(run.story().nodes.len(), many);
    // Their numbers are not used again.
    assert_eq!(run.story().last_node, NodeId(33));
}

#[test]
fn a_saved_stage_is_not_deleted_unasked() {
    let mut run = Run::new("stage", "flour_for_the_baker");
    run.click(run.title(6));
    run.key(Modifiers::NONE, Key::Delete);
    assert!(matches!(run.stories.dialog, Some(Dialog::DeleteStages(_))));
    run.key(Modifiers::NONE, Key::Escape);
    assert!(run.stories.dialog.is_none());
    assert!(graph::node(run.story(), NodeId(6)).is_some());
    run.stories.delete_chosen(true);
    run.frames(2);
    assert!(graph::node(run.story(), NodeId(6)).is_none());
    // Others ask for this stage: that is an error now.
    assert!(run.entry().errors() > 0);
}

#[test]
fn the_view_is_moved_and_zoomed_at_the_mouse() {
    let mut run = Run::new("view", "wolves_at_the_gate");
    let before = run.view();
    let from = run.nothing();
    run.drag(from, from + vec2(50.0, -30.0));
    let moved = run.view();
    assert!((moved.origin - before.origin - vec2(50.0, -30.0)).length() < 0.5);
    run.drag_with(PointerButton::Middle, from, from + vec2(-50.0, 30.0));
    assert!((run.view().origin - before.origin).length() < 0.5);
    assert!(!run.entry().changed());

    let at = pos(900.0, 500.0);
    run.frame(vec![Event::PointerMoved(at)]);
    let under = run.view().to_canvas(at);
    run.frame(vec![Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, 80.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: Modifiers::NONE,
    }]);
    run.frames(30);
    assert!(run.view().scale > before.scale);
    assert!(run.view().to_canvas(at).distance(under) < 0.5);
    run.key(Modifiers::NONE, Key::F);
    assert!(run.view().scale < before.scale + 0.01);
}

fn pos(x: f32, y: f32) -> Pos2 {
    Pos2::new(x, y)
}

#[test]
fn saving_writes_the_file_and_what_is_not_saved_is_known() {
    let mut run = Run::new("save", "merchant_shop");
    assert!(run.stories.changed_paths().is_empty());
    let id = run.story().nodes[0].id.0;
    let from = run.title(id);
    run.drag(from, from + vec2(0.0, 200.0));
    // The window asks about this file before it closes.
    let path = run.stories.current_path().unwrap();
    assert_eq!(run.stories.changed_paths(), vec![path]);
    run.key(Modifiers::COMMAND, Key::S);
    assert!(!run.entry().changed());
    let path = run.stories.folder.join("stories/merchant_shop.json");
    let text = std::fs::read_to_string(path).unwrap();
    assert_eq!(text, run.story().to_json());
    assert_ne!(run.story(), &example("merchant_shop"));
    assert!(run.stories.changed_paths().is_empty());
}

#[test]
fn reloading_asks_before_it_drops_changes() {
    let mut run = Run::new("reload", "merchant_shop");
    let id = run.story().nodes[0].id.0;
    let from = run.title(id);
    run.drag(from, from + vec2(0.0, 200.0));
    run.stories.reload(false);
    assert!(matches!(run.stories.dialog, Some(Dialog::Reload)));
    assert!(run.entry().changed());
    run.stories.dialog = None;
    run.stories.reload(true);
    run.frames(2);
    assert_eq!(run.story(), &example("merchant_shop"));
}

#[test]
fn a_new_story_is_named_and_opened() {
    let mut run = Run::new("new", "merchant_shop");
    run.stories.dialog = Some(Dialog::New {
        name: String::new(),
        quest: true,
    });
    run.frames(2);
    // Not without a name.
    run.key(Modifiers::NONE, Key::Enter);
    assert!(run.stories.dialog.is_some());
    run.frame(vec![Event::Text("The Lost Ring".to_owned())]);
    run.key(Modifiers::NONE, Key::Enter);
    assert!(run.stories.dialog.is_none());
    assert_eq!(run.stories.open, "the_lost_ring");
    assert!(run.story().quest.is_some());
    assert!(run.story().id.0 > 4);
    // The first box: N, a search, Enter.
    run.frame(vec![Event::PointerMoved(run.stories.canvas.space.center())]);
    run.key(Modifiers::NONE, Key::N);
    run.frame(vec![Event::Text("spoken".to_owned())]);
    run.key(Modifiers::NONE, Key::Enter);
    assert!(matches!(run.story().nodes[0].kind, Kind::Talk { .. }));
}

#[test]
fn hundreds_of_boxes_are_drawn_quickly() {
    let mut run = Run::new("many", "wolves_at_the_gate");
    run.stories.with_story(|history, look| {
        let all = history.story.nodes.iter().map(|node| node.id).collect();
        let clip = graph::copy(&history.story, &all);
        for row in 1..16 {
            graph::paste(&mut history.story, &clip, [0, row * 1400]);
            let new = graph::paste(&mut history.story, &clip, [6000, row * 1400]);
            groups::make(&mut history.story, &new.into_iter().take(8).collect());
        }
        look.frame = Some(Frame::All);
    });
    run.frames(3);
    assert!(run.story().nodes.len() > 1000);
    let start = std::time::Instant::now();
    run.frames(60);
    let quiet = start.elapsed() / 60;
    let from = run.title(1);
    run.frame(vec![Event::PointerMoved(from)]);
    run.button(PointerButton::Primary, from, true);
    let start = std::time::Instant::now();
    for step in 0..60_u8 {
        run.frame(vec![Event::PointerMoved(
            from + vec2(f32::from(step), 30.0),
        )]);
    }
    let dragging = start.elapsed() / 60;
    println!("a frame: {quiet:?}, while dragging: {dragging:?}");
    // Far above what it takes, for a busy machine.
    assert!(quiet.as_millis() < 100 && dragging.as_millis() < 200);
}

/// The report to Berta in the third stage: 22 asks 41, "and" of 42 and 43, and
/// 44 asks 42 as well.
fn at_the_report(name: &str) -> Run {
    let mut run = Run::new(name, "wolves_at_the_gate");
    let rects = [21, 22, 41, 42, 43, 44].map(|id| run.drawn(id).rect(run.at(id)));
    let all = rects.into_iter().reduce(Rect::union).unwrap();
    // Room for a new box above the first.
    run.look_at(all.expand2(vec2(60.0, 140.0)));
    assert_eq!((run.asked(22), run.asked(44)), (Some(41), Some(42)));
    run
}

#[test]
fn conditions_are_attached_by_dragging_either_way() {
    let mut run = at_the_report("logic");
    assert_eq!(run.asked(21), None);
    run.drag(run.gives(43), run.slot(21, SlotAt::When));
    assert_eq!(run.asked(21), Some(43));
    // The new line is chosen, and Del takes it and no box.
    let boxes = run.story().nodes.len();
    run.key(Modifiers::NONE, Key::Delete);
    assert_eq!((run.asked(21), run.story().nodes.len()), (None, boxes));
    // From the pin to the box.
    run.drag(run.slot(21, SlotAt::When), run.title(43));
    assert_eq!(run.asked(21), Some(43));
    run.undo();
    assert_eq!(run.asked(21), None);
    // One output feeds many pins: those of others have stayed.
    assert_eq!((run.asked(22), run.asked(44)), (Some(41), Some(42)));
    // Alt and a click on a pin.
    run.modifiers = Modifiers::ALT;
    run.click(run.slot(44, SlotAt::When));
    run.modifiers = Modifiers::NONE;
    assert_eq!(run.asked(44), None);
    // A third into the free pin of the "and".
    run.drag(run.gives(41), run.slot(44, SlotAt::When));
    assert_eq!(run.asked(44), Some(41));
}

#[test]
fn a_condition_is_not_attached_to_itself() {
    let mut run = at_the_report("circle");
    let before = run.story().clone();
    run.drag(run.gives(41), run.slot(41, SlotAt::Input(2)));
    assert_eq!(*run.story(), before);
}

#[test]
fn a_second_condition_asks_how_they_belong_together() {
    for (name, how) in [("and", 0), ("or", 1), ("replace", 2)] {
        let mut run = at_the_report(&format!("join-{name}"));
        let many = run.story().nodes.len();
        run.drag(run.gives(43), run.slot(44, SlotAt::When));
        // Nothing is changed before the answer.
        assert_eq!(run.asked(44), Some(42));
        run.frames(2);
        run.click(run.row(menu::row_id(name)).expect("a button"));
        let asked = run.asked(44).unwrap();
        let both = vec![NodeId(42), NodeId(43)];
        match (how, run.kind(asked)) {
            (0, Kind::And { inputs }) | (1, Kind::Or { inputs }) => assert_eq!(*inputs, both),
            (2, Kind::Compare { .. }) => assert_eq!(asked, 43),
            (_, other) => panic!("{name} made {other:?}"),
        }
        assert_eq!(run.story().nodes.len(), many + usize::from(how < 2));
        run.undo();
        assert_eq!((run.asked(44), run.story().nodes.len()), (Some(42), many));
    }
}

#[test]
fn a_condition_line_into_nowhere_offers_only_conditions() {
    let mut run = at_the_report("logic-menu");
    let from = run.slot(21, SlotAt::When);
    run.drag(from, from - vec2(170.0, 30.0));
    run.frames(2);
    assert!(run.stories.canvas.menu.is_some());
    assert!(run.row(menu::row_id("say")).is_none());
    run.click(run.row(menu::row_id("is")).expect("checks are offered"));
    let new = run.asked(21).expect("the new check is attached");
    assert!(matches!(run.kind(new), Kind::Is { .. }));
    assert_eq!((run.chosen(), run.stories.tab), (vec![new], Tab::Box));
}

#[test]
fn conditions_are_copied_with_their_lines() {
    let mut run = at_the_report("logic-copy");
    let many = run.story().nodes.len();
    run.click(run.title(22));
    run.modifiers = Modifiers::COMMAND;
    for id in [41, 42, 43] {
        run.click(run.title(id));
    }
    run.modifiers = Modifiers::NONE;
    run.frame(vec![Event::Copy]);
    run.frame(vec![Event::Paste("x".to_owned())]);
    run.frames(2);
    let new = run.chosen();
    assert_eq!((new.len(), run.story().nodes.len()), (4, many + 4));
    let asks = new
        .iter()
        .find(|id| matches!(run.kind(**id), Kind::Branch { .. }));
    let and = run.asked(*asks.unwrap()).unwrap();
    let Kind::And { inputs } = run.kind(and) else {
        panic!("an and");
    };
    assert!(new.contains(&and) && inputs.iter().all(|id| new.contains(&id.0)));
    assert_eq!(inputs.len(), 2);
    // Deleting them takes nothing from the others.
    run.key(Modifiers::NONE, Key::Delete);
    assert_eq!((run.asked(22), run.asked(44)), (Some(41), Some(42)));
}

impl Run {
    /// In the middle of a field on a box.
    fn field(&self, id: u16, field: Field) -> Pos2 {
        let drawn = self.drawn(id);
        let place = drawn.fields.iter().find(|place| place.field == field);
        let inside = place.expect("the field").rect.center().to_vec2();
        self.view().to_window(boxes::corner(self.at(id)) + inside)
    }

    fn holds(&self, id: u16, at: SlotAt) -> Held {
        self.kind(id).slot(at).expect("the slot").holds
    }

    fn many(&self) -> usize {
        self.story().nodes.len()
    }

    fn press(&mut self, name: &str) {
        self.frames(2);
        let at = self.row(menu::row_id(name));
        self.click(at.unwrap_or_else(|| panic!("no {name}")));
    }

    /// Near some boxes, large enough to change them.
    fn near(&mut self, ids: &[u16]) {
        let rects = ids.iter().map(|id| self.drawn(*id).rect(self.at(*id)));
        let all = rects.reduce(Rect::union).unwrap();
        self.look_at(all.expand(160.0));
        assert!(self.view().scale >= paint::USABLE, "{:?}", self.view());
    }

    fn free_near(&self, at: Pos2) -> Pos2 {
        let free = |at: &Pos2| {
            let here = Rect::from_center_size(self.view().to_canvas(*at), vec2(30.0, 30.0));
            self.stories.canvas.space.contains(*at)
                && self.story().nodes.iter().all(|node| {
                    let drawn = self.stories.canvas.boxes.get(node.id).unwrap();
                    !drawn.rect(node.at).expand(14.0).intersects(here)
                })
        };
        let mut spots = (4..80_u8).flat_map(|far| {
            let far = f32::from(far) * 10.0;
            (0..24_u8).map(move |turn| at + Vec2::angled(f32::from(turn) * 0.262) * far)
        });
        spots.find(free).expect("a free place")
    }
}

const IRON_HELM: SlotAt = SlotAt::GiveItem(0);

#[test]
fn an_item_is_chosen_on_the_box_itself() {
    let mut run = Run::new("choose-item", "wolves_at_the_gate");
    run.near(&[24]);
    assert_eq!(run.holds(24, IRON_HELM), Held::Key("iron_helm".to_owned()));
    run.click(run.field(24, Field::Slot(IRON_HELM)));
    assert!(run.stories.canvas.menu.is_some());
    // Found by its name.
    run.frame(vec![Event::Text("wolf pelt".to_owned())]);
    run.press("wolf_pelt");
    assert_eq!(run.holds(24, IRON_HELM), Held::Key("wolf_pelt".to_owned()));
    assert!(run.stories.canvas.menu.is_none());
    run.undo();
    assert_eq!(run.holds(24, IRON_HELM), Held::Key("iron_helm".to_owned()));
}

#[test]
fn a_number_is_written_on_the_box_itself() {
    let mut run = Run::new("write-number", "wolves_at_the_gate");
    run.near(&[24]);
    let xp = SlotAt::GiveXp;
    run.click(run.field(24, Field::Slot(xp)));
    run.frame(vec![Event::Text("250".to_owned())]);
    // Not before it is finished.
    assert_eq!(run.holds(24, xp), Held::Number(200));
    run.key(Modifiers::NONE, Key::Enter);
    assert_eq!(run.holds(24, xp), Held::Number(250));
    run.undo();
    assert_eq!(run.holds(24, xp), Held::Number(200));
    // Escape leaves it, and what is no number of this slot is not taken.
    for (text, key) in [("300", Key::Escape), ("-5", Key::Enter)] {
        run.click(run.field(24, Field::Slot(xp)));
        run.frame(vec![Event::Text(text.to_owned())]);
        run.key(Modifiers::NONE, key);
        assert_eq!(run.holds(24, xp), Held::Number(200));
        run.key(Modifiers::NONE, Key::Escape);
    }
    // A click elsewhere takes it.
    run.click(run.field(24, Field::Slot(xp)));
    run.frame(vec![Event::Text("333".to_owned())]);
    run.click(run.free_near(run.title(24)));
    run.frames(2);
    assert_eq!(run.holds(24, xp), Held::Number(333));
}

#[test]
fn one_more_item_is_given_with_the_button() {
    let mut run = Run::new("more-items", "wolves_at_the_gate");
    run.near(&[24]);
    run.click(run.field(24, Field::AddGive));
    assert!(run.kind(24).slot(SlotAt::GiveItem(1)).is_some());
    run.undo();
    assert!(run.kind(24).slot(SlotAt::GiveItem(1)).is_none());
}

#[test]
fn fields_are_only_read_from_far_away() {
    let mut run = Run::new("far", "wolves_at_the_gate");
    let all = run.drawn(24).rect(run.at(24)).expand(1500.0);
    run.look_at(all);
    assert!(run.view().scale < paint::USABLE);
    run.click(run.field(24, Field::Slot(IRON_HELM)));
    assert!(run.stories.canvas.menu.is_none());
    assert_eq!(run.chosen(), [24]);
}

#[test]
fn a_line_from_a_slot_into_nowhere_offers_what_fits() {
    let mut run = Run::new("slot-menu", "wolves_at_the_gate");
    run.near(&[24]);
    let many = run.many();
    let xp = SlotAt::GiveXp;
    let from = run.slot(24, xp);
    run.drag(from, run.free_near(from));
    run.frames(2);
    // Numbers, and nothing else.
    for name in ["math", "var", "level", "number"] {
        assert!(run.row(menu::row_id(name)).is_some(), "{name}");
    }
    for name in ["say", "item", "monster", "compare", "carries_at_least"] {
        assert!(run.row(menu::row_id(name)).is_none(), "{name}");
    }
    run.press("math");
    let Held::Box(new) = run.holds(24, xp) else {
        panic!("a line");
    };
    assert!(matches!(run.kind(new.0), Kind::Math { .. }));
    assert_eq!((run.many(), run.chosen()), (many + 1, vec![new.0]));
    // The box and its line are one step.
    run.undo();
    assert_eq!((run.holds(24, xp), run.many()), (Held::Number(200), many));
}

#[test]
fn a_drop_on_what_does_not_fit_is_refused_with_the_reason() {
    let mut run = Run::new("refused", "wolves_at_the_gate");
    run.near(&[24, 57]);
    let before = run.story().clone();
    // The pelt where gold is given.
    let item = run
        .story()
        .nodes
        .iter()
        .find(|node| matches!(node.kind, Kind::Item { .. }))
        .unwrap()
        .id
        .0;
    run.drag(run.gives(item), run.field(24, Field::Slot(SlotAt::GiveXp)));
    assert_eq!(*run.story(), before);
    let why = run.stories.canvas.why_not().expect("a reason").to_owned();
    assert!(why.contains("number") && why.contains("item"), "{why}");
    // And where it fits.
    run.drag(run.gives(item), run.field(24, Field::Slot(IRON_HELM)));
    assert_eq!(run.holds(24, IRON_HELM), Held::Box(NodeId(item)));
    // One box feeds many slots.
    assert!(run.story().fed_from(NodeId(item)).len() >= 3);
    run.undo();
    assert_eq!(*run.story(), before);
}

#[test]
fn a_count_of_a_stage_says_that_it_must_be_known_when_loaded() {
    let mut run = Run::new("constant", "the_men_behind_the_wolves");
    let level = run.stories.with_story(|history, _| {
        let at = graph::node(&history.story, NodeId(8)).unwrap().at;
        let at = [at[0] - 300, at[1] + 100];
        graph::add(&mut history.story, Kind::Level {}, at, None).unwrap()
    });
    let level = level.unwrap().0;
    run.frames(2);
    run.near(&[8, level]);
    let before = run.story().clone();
    let to = run.field(8, Field::Slot(SlotAt::Count(0)));
    run.drag(run.gives(level), to);
    assert_eq!(*run.story(), before);
    let why = run.stories.canvas.why_not().expect("a reason").to_owned();
    assert!(why.contains("loaded"), "{why}");
}

#[test]
fn a_written_value_is_dragged_off_its_slot() {
    let mut run = Run::new("off", "wolves_at_the_gate");
    run.near(&[24]);
    let many = run.many();
    let from = run.field(24, Field::Slot(IRON_HELM));
    run.drag(from, run.free_near(run.slot(24, IRON_HELM)));
    let Held::Box(new) = run.holds(24, IRON_HELM) else {
        panic!(
            "a line: {:?}",
            run.stories.canvas.menu.as_ref().map(|m| m.what)
        );
    };
    assert!(matches!(run.kind(new.0), Kind::Item { .. }));
    assert_eq!(run.many(), many + 1);
    // And back, with the menu of the slot.
    run.frames(2);
    run.click_with(PointerButton::Secondary, run.slot(24, IRON_HELM));
    run.press("Write into the slot");
    assert_eq!(run.holds(24, IRON_HELM), Held::Key("iron_helm".to_owned()));
    run.undo();
    assert_eq!(run.holds(24, IRON_HELM), Held::Box(new));
    run.undo();
    assert_eq!(run.many(), many);
}

/// Somebody that is written in several slots.
fn written_often(story: &StoryFile) -> ((NodeId, SlotAt), usize) {
    let slots = story.nodes.iter().flat_map(|node| {
        let slots = node.kind.slots().into_iter();
        slots.map(|slot| (node.id, slot.at))
    });
    let slots = slots.filter(|(_, at)| *at == SlotAt::Who);
    let slots = slots.map(|(id, at)| ((id, at), story.same_written(id, at).len()));
    slots.max_by_key(|(_, many)| *many).unwrap()
}

#[test]
fn a_value_written_often_asks_for_how_many_slots() {
    for (answer, all) in [("one", false), ("all", true)] {
        let mut run = Run::new(&format!("same-{answer}"), "wolves_at_the_gate");
        let ((id, at), same) = written_often(run.story());
        assert!(same > 1);
        run.near(&[id.0]);
        let many = run.many();
        run.click_with(PointerButton::Secondary, run.slot(id.0, at));
        run.press("Turn into a box");
        // Nothing has changed before the answer.
        assert_eq!(run.many(), many);
        run.press(answer);
        let Held::Box(new) = run.holds(id.0, at) else {
            panic!("a line");
        };
        let fed = run.story().fed_from(new).len();
        assert_eq!((run.many(), fed), (many + 1, if all { same } else { 1 }));
        run.undo();
        assert_eq!(run.many(), many);
    }
}

#[test]
fn ready_pairs_are_placed_and_joined_at_once() {
    let mut run = at_the_report("ready");
    let many = run.many();
    let from = run.slot(21, SlotAt::When);
    run.drag(from, run.free_near(from - vec2(60.0, 40.0)));
    run.press("carries_at_least");
    let compare = run.asked(21).expect("it is attached");
    assert!(matches!(run.kind(compare), Kind::Compare { .. }));
    let Held::Box(carried) = run.holds(compare, SlotAt::A) else {
        panic!("a line within the pair");
    };
    assert!(matches!(run.kind(carried.0), Kind::Carried { .. }));
    assert_eq!(run.many(), many + 2);
    run.undo();
    assert_eq!((run.asked(21), run.many()), (None, many));
    // The hours are more than two boxes.
    run.click_with(PointerButton::Secondary, run.free_near(from));
    run.frame(vec![Event::Text("between these hours".to_owned())]);
    run.key(Modifiers::NONE, Key::Enter);
    assert!(run.many() >= many + 4);
}

#[test]
fn a_step_back_is_shown_where_it_happened() {
    let mut run = Run::new("scroll", "wolves_at_the_gate");
    run.near(&[24]);
    run.click(run.field(24, Field::AddGive));
    run.near(&[1]);
    let shown = |run: &Run| {
        let rect = run.view().rect(run.drawn(24).rect(run.at(24)));
        run.stories.canvas.space.contains(rect.center())
    };
    assert!(!shown(&run));
    run.undo();
    run.frames(4);
    assert!(shown(&run));
    run.near(&[1]);
    run.key(Modifiers::COMMAND, Key::Y);
    run.frames(4);
    assert!(shown(&run));
    // What is in view already does not move.
    let before = run.view();
    run.undo();
    run.frames(4);
    assert_eq!(run.view().origin, before.origin);
}

#[test]
fn boxes_of_the_examples_stay_clear_of_lines_and_each_other() {
    for key in EXAMPLES {
        let run = Run::new("clear", key);
        let story = run.story();
        let rect = |node: &story::file::Node| run.drawn(node.id.0).rect(node.at);
        for (i, node) in story.nodes.iter().enumerate() {
            for other in &story.nodes[i + 1..] {
                let apart = !rect(node).intersects(rect(other));
                assert!(apart, "{key}: {} on {}", node.id, other.id);
            }
        }
        // A bit smaller: lines end on the edges.
        let mut rects: Vec<Rect> = story.nodes.iter().map(|n| rect(n).shrink(2.0)).collect();
        for node in &story.nodes {
            let empty = node.kind.slots().into_iter();
            let empty = empty.filter(|slot| slot.holds == Held::Empty);
            let drawn = run.drawn(node.id.0);
            rects.extend(empty.filter_map(|slot| drawn.always(node.at, slot.at)));
        }
        let mut lines = 0;
        for node in &story.nodes {
            let flows = graph::outputs(&node.kind).map(|(pin, _)| Wire::Flow(node.id, pin));
            let values = graph::attached(&node.kind).map(|(at, _)| Wire::Value(node.id, at));
            for wire in flows.chain(values) {
                let way = run.stories.canvas.way(wire).expect("a way");
                let through = rects.iter().find(|r| route::meets(way, &[**r]));
                assert!(through.is_none(), "{key}: {wire:?} at {through:?}");
                lines += 1;
            }
        }
        assert!(lines > 0, "{key}");
    }
}

// ------------------------------------------- groups, notes and the map ---

impl Run {
    fn choose(&mut self, ids: &[u16]) {
        let ids: Vec<NodeId> = ids.iter().map(|id| NodeId(*id)).collect();
        self.stories.with_story(|_, look| look.choose(ids));
        self.frames(1);
    }

    fn write(&mut self, text: &str) {
        self.frame(vec![Event::Text(text.to_owned())]);
        self.frames(1);
    }

    fn group(&self, at: usize) -> &story::Group {
        &self.story().canvas.groups[at]
    }

    /// On the bar of a group, or on its triangle.
    fn bar(&self, id: u32, by: f32) -> Pos2 {
        let story = self.story();
        let mut groups = story.canvas.groups.iter();
        let group = groups.find(|group| group.id == id).unwrap();
        let frame = groups::frame(story, &self.stories.canvas.boxes, group).unwrap();
        self.view().to_window(frame.min + vec2(by, 12.0))
    }
}

#[test]
fn a_group_is_made_moved_folded_and_deleted() {
    let mut run = Run::new("group", "flour_for_the_baker");
    run.near(&[1, 2, 3]);
    run.choose(&[1, 2]);
    run.key(Modifiers::COMMAND, Key::G);
    run.frames(2);
    assert_eq!(run.group(0).nodes, [NodeId(1), NodeId(2)]);
    let id = run.group(0).id;
    // Its name is written at once.
    run.key(Modifiers::COMMAND, Key::A);
    run.write("Hello");
    assert_eq!(run.group(0).name, "Hello");
    run.click(run.nothing());
    // Its bar moves all of it.
    let before = [run.at(1), run.at(2), run.at(3)];
    let bar = run.bar(id, 120.0);
    run.drag(bar, bar + vec2(0.0, 120.0));
    let after = [run.at(1), run.at(2), run.at(3)];
    let by = after[0][1] - before[0][1];
    assert!(by > 0 && after[1][1] - before[1][1] == by, "{after:?}");
    assert_eq!(after[2], before[2]);
    run.undo();
    assert_eq!([run.at(1), run.at(2), run.at(3)], before);
    // The triangle folds it: its boxes cannot be clicked any more.
    run.click(run.bar(id, 10.0));
    run.frames(2);
    assert!(run.group(0).folded);
    let folds = &run.stories.canvas.folds();
    assert!(folds.hides(NodeId(1)) && !folds.hides(NodeId(3)));
    assert!(!folds.blocks[0].pins.is_empty(), "the line to the next box");
    run.click(run.bar(id, 10.0));
    run.frames(2);
    assert!(!run.group(0).folded);
    // Deleting it keeps the boxes.
    let many = run.many();
    run.click(run.bar(id, 120.0));
    run.key(Modifiers::NONE, Key::Delete);
    assert!(run.story().canvas.groups.is_empty());
    assert_eq!(run.many(), many);
    run.undo();
    assert_eq!(run.story().canvas.groups.len(), 1);
}

#[test]
fn boxes_are_dragged_into_a_group_and_out_of_it() {
    let mut run = Run::new("group-drag", "flour_for_the_baker");
    run.near(&[1, 2, 3]);
    run.choose(&[1, 2]);
    run.key(Modifiers::COMMAND, Key::G);
    run.click(run.nothing());
    run.near(&[1, 2, 3]);
    // Into the middle of the frame, where some room is.
    let from = run.title(3);
    run.drag(from, run.title(2) + vec2(-20.0, 30.0));
    assert!(run.group(0).nodes.contains(&NodeId(3)));
    run.undo();
    assert!(!run.group(0).nodes.contains(&NodeId(3)));
    let from = run.title(2);
    run.drag(from, from + vec2(0.0, 420.0));
    assert_eq!(run.group(0).nodes, [NodeId(1)]);
}

#[test]
fn going_to_a_box_opens_the_folded_group_it_is_in() {
    let mut run = Run::new("group-go", "wolves_at_the_gate");
    run.stories.apply(Ask::FoldAll, None, None);
    run.frames(3);
    assert!(run.stories.canvas.folds().hides(NodeId(24)));
    run.stories.go(NodeId(24));
    run.frames(4);
    assert!(!run.stories.canvas.folds().hides(NodeId(24)));
    assert!(run.group(0).folded, "only looked into, not changed");
}

#[test]
fn a_note_is_written_moved_and_resized() {
    let mut run = Run::new("note", "flour_for_the_baker");
    let at = run.nothing();
    run.click_with(PointerButton::Secondary, at);
    run.press("A note: free text");
    run.write("Is he too friendly?");
    let note = run.story().canvas.notes[0].clone();
    assert_eq!(note.text, "Is he too friendly?");
    let rect = |run: &Run| {
        let note = &run.story().canvas.notes[0];
        let min = boxes::corner(note.at);
        let size = boxes::corner(note.size).to_vec2();
        run.view().rect(Rect::from_min_size(min, size))
    };
    let from = rect(&run).center();
    run.drag(from, from + vec2(60.0, -60.0));
    let moved = run.story().canvas.notes[0].clone();
    assert!(moved.at != note.at && moved.size == note.size);
    let corner = rect(&run).right_bottom() - vec2(3.0, 3.0);
    run.drag(corner, corner + vec2(80.0, 40.0));
    let sized = run.story().canvas.notes[0].clone();
    assert!(sized.at == moved.at && sized.size[0] > note.size[0] && sized.size[1] > note.size[1]);
    run.key(Modifiers::NONE, Key::Delete);
    assert!(run.story().canvas.notes.is_empty());
    for _ in 0..4 {
        run.undo();
    }
    assert!(!run.entry().changed());
}

#[test]
fn the_small_map_moves_the_view() {
    let mut run = Run::new("map", "wolves_at_the_gate");
    run.near(&[1]);
    let map = run
        .stories
        .canvas
        .map_rect(run.story(), run.view())
        .unwrap();
    let before = run.view().origin;
    let from = map.lerp_inside(vec2(0.2, 0.5));
    let to = map.lerp_inside(vec2(0.8, 0.5));
    run.drag(from, to);
    let middle = run.view().to_canvas(run.stories.canvas.space.center());
    assert_ne!(run.view().origin, before);
    assert!(middle.x > 3000.0, "{middle:?}");
    assert!(!run.entry().changed());
    run.key(Modifiers::NONE, Key::M);
    assert!(!run.stories.canvas.map);
}

// ------------------------------------------------------ pieces and search ---

#[test]
fn a_piece_is_dragged_from_the_list_and_opened_by_its_box() {
    let mut run = Run::new("piece-drag", "wolves_at_the_gate");
    run.frames(2);
    let from = run.row(entry_id("pieces/pay_for_it")).expect("in the list");
    let to = run.nothing();
    run.drag(from, to);
    let new = run.story().last_node.0;
    let Kind::Piece {
        piece,
        name,
        slots,
        exits,
    } = run.kind(new)
    else {
        panic!("{:?}", run.kind(new));
    };
    assert_eq!(
        (*piece, name.as_str(), slots.len(), exits.len()),
        (Some(testing::piece().id), "Take it and pay", 6, 1)
    );
    run.near(&[new]);
    let title = run.title(new);
    run.click(title);
    // The second click comes soon.
    run.button(PointerButton::Primary, title, true);
    run.button(PointerButton::Primary, title, false);
    run.frames(3);
    assert_eq!(run.stories.open, "pieces/pay_for_it");
    assert!(run.stories.open_is_piece());
}

#[test]
fn boxes_become_a_piece_and_it_says_when_that_cannot_be() {
    let mut run = Run::new("piece-cut", "wolves_at_the_gate");
    let many = run.many();
    // A stage cannot be in a piece.
    run.choose(&[8]);
    run.stories.make_piece(&run.ctx.clone(), "Not this", true);
    assert!(matches!(run.stories.dialog, Some(Dialog::Refused(_))));
    run.stories.dialog = None;
    assert_eq!(run.many(), many);
    run.choose(&[28, 67]);
    run.stories.make_piece(&run.ctx.clone(), "Pay by day", true);
    run.frames(3);
    if let Some(Dialog::Refused(why)) = &run.stories.dialog {
        panic!("{why}");
    }
    assert_eq!(run.many(), many - 1);
    let library = run.stories.library.as_ref().unwrap();
    assert!(library.position("pieces/pay_by_day").is_some());
    assert_eq!(run.entry().errors(), 0, "{:?}", run.entry().problems);
    // Saving the story writes the piece, too: the game needs both.
    run.key(Modifiers::COMMAND, Key::S);
    assert!(
        run.stories.note.starts_with("Saved"),
        "{}",
        run.stories.note
    );
    let again = Library::load(&run.stories.folder).unwrap();
    assert!(again.position("pieces/pay_by_day").is_some());
    assert_eq!(
        again
            .entries
            .iter()
            .map(library::Entry::errors)
            .sum::<usize>(),
        0
    );
}

#[test]
fn what_is_searched_is_shown_with_a_click() {
    let mut run = Run::new("search", "baker_greetings");
    run.key(Modifiers::COMMAND | Modifiers::SHIFT, Key::F);
    run.frames(2);
    run.write("night watchman");
    run.frames(2);
    let place = run.row(find::row_id(0)).expect("a result");
    run.click(place);
    run.frames(3);
    assert_eq!(run.stories.open, "wolves_at_the_gate");
    assert_eq!(run.stories.tab, Tab::Find, "the list stays");
    assert_eq!(run.chosen().len(), 1);
    // Where something is used, from a slot.
    run.near(&[24]);
    run.choose(&[24]);
    let sought = Sought::Thing(SlotType::Item, "iron_helm".into());
    run.stories.grant(NodeId(24), Wish::Used(sought));
    run.frames(2);
    run.click(run.row(find::row_id(0)).expect("a place"));
    assert_eq!(run.chosen(), [24]);
}

// ---------------------------------------- the rewards and the walk through ---

#[test]
fn a_reward_is_dragged_in_the_table_as_one_step() {
    let mut run = Run::new("rewards", "wolves_at_the_gate");
    run.stories.shown = Shown::Rewards;
    run.frames(3);
    let place = rewards::Place::Level("wolves_at_the_gate".into());
    let at = run.row(rewards::cell_id(&place)).expect("a level");
    let before = run.quest("wolves_at_the_gate").level;
    run.drag(at, at + vec2(24.0, 0.0));
    let after = run.quest("wolves_at_the_gate").level;
    assert!(after > before);
    run.undo();
    assert_eq!(run.quest("wolves_at_the_gate").level, before, "one step");
    // Gold that is plainly written, in the box of the story.
    let place = rewards::Place::Cell("wolves_at_the_gate".into(), NodeId(28), SlotAt::GiveXp);
    let at = run.row(rewards::cell_id(&place)).expect("experience");
    run.drag(at, at + vec2(40.0, 0.0));
    let Held::Number(now) = run.holds(28, SlotAt::GiveXp) else {
        panic!("a number");
    };
    assert!(now > 150, "{now}");
    run.undo();
    assert!(run.stories.unsaved().is_empty());
}

#[test]
fn a_walk_through_is_told_and_its_way_is_shown() {
    let mut run = Run::new("walk", "flour_for_the_baker");
    run.stories.with_story(|history, _| {
        for node in &mut history.story.nodes {
            if let Kind::Piece { exits, .. } = &mut node.kind {
                exits[0].to = None;
            }
        }
    });
    run.frames(2);
    run.stories.walks.ask(["flour_for_the_baker".to_owned()]);
    let library = run.stories.library.as_ref().unwrap();
    while run.stories.walks.go_on(library, true) {}
    run.frames(3);
    let rows = &run.stories.walks.results["flour_for_the_baker"].rows;
    let place = rows.iter().position(|row| row.way.is_some()).unwrap();
    run.stories.follow("flour_for_the_baker", place);
    run.frames(3);
    assert_eq!(run.stories.tab, Tab::Try);
    assert!(run.stories.play.replay.is_some());
}

#[test]
fn only_its_own_boxes_are_in_the_frame_of_a_group() {
    let run = Run::new("strangers", "wolves_at_the_gate");
    let story = run.story();
    assert_eq!(story.canvas.groups.len(), 2);
    for group in &story.canvas.groups {
        let frame = groups::frame(story, &run.stories.canvas.boxes, group).unwrap();
        for node in &story.nodes {
            let inside = frame.intersects(run.drawn(node.id.0).rect(node.at));
            assert_eq!(inside, group.nodes.contains(&node.id), "{}", node.id);
        }
    }
}

#[test]
fn trying_it_shows_every_value() {
    let mut run = Run::new("values", "wolves_at_the_gate");
    run.stories.tab = Tab::Try;
    run.frames(4);
    let lit = &run.stories.play.lit;
    for node in &run.story().nodes {
        if graph::offer(&node.kind).gives().is_some() {
            assert!(lit.values.contains_key(&node.id), "{}", node.id);
        }
    }
}

#[test]
fn an_entry_dragged_into_another_lane_belongs_there() {
    let mut run = Run::new("lanes", "flour_for_the_baker");
    run.key(Modifiers::NONE, Key::F);
    let (part, place) = (run.during(14), run.at(14));
    assert!(matches!(part, During::Stage { ready: false, .. }));
    let next = run.at(15);
    run.drag(run.title(14), run.free_in(Part::Active));
    assert_eq!(run.during(14), During::Active);
    assert!(
        run.stories.note.contains("At any time"),
        "{}",
        run.stories.note
    );
    // What follows it came along.
    assert_ne!(run.at(15), next);
    run.undo();
    assert_eq!(
        (run.during(14), run.at(14), run.at(15)),
        (part, place, next)
    );
    // Within its lane nothing changes but the place.
    run.key(Modifiers::NONE, Key::F);
    let from = run.title(14);
    run.drag(from, from + vec2(0.0, 30.0));
    assert_eq!(run.during(14), part);
    assert_ne!(run.at(14), place);
}

#[test]
fn a_new_entry_belongs_to_the_lane_it_is_made_in() {
    let mut run = Run::new("lane-new", "flour_for_the_baker");
    run.key(Modifiers::NONE, Key::F);
    run.click_with(PointerButton::Secondary, run.free_in(Part::Active));
    run.frames(2);
    run.click(run.row(menu::row_id("on_kill")).expect("kills are offered"));
    let new = run.story().last_node;
    assert!(matches!(run.kind(new.0), Kind::OnKill { .. }));
    assert_eq!(run.during(new.0), During::Active);
}

#[test]
fn a_click_in_the_outline_shows_the_box() {
    let mut run = Run::new("outline", "wolves_at_the_gate");
    run.click(run.row(outline_id(NodeId(10))).expect("the second stage"));
    run.frames(3);
    assert_eq!(run.chosen(), [10]);
    let shown = run.view().rect(run.drawn(10).rect(run.at(10)));
    assert!(run.stories.canvas.space.contains_rect(shown), "{shown:?}");
}

#[test]
fn the_examples_are_tidy() {
    for key in EXAMPLES {
        let mut run = Run::new("tidy", key);
        let before = run.story().clone();
        run.stories.arrange();
        assert_eq!(*run.story(), before, "{key}");
    }
}

/// Writes the examples as tidying up puts them, into the files of this
/// repository: `cargo test -p editor write_tidied -- --ignored`.
#[test]
#[ignore = "it writes the example files"]
fn write_tidied() {
    let pieces = std::fs::read_dir(data().join("stories/pieces")).unwrap();
    let pieces = pieces.map(|file| {
        let file = file.unwrap().path();
        format!("pieces/{}", file.file_stem().unwrap().to_str().unwrap())
    });
    let keys: Vec<String> = EXAMPLES.iter().map(|key| (*key).to_owned()).collect();
    for key in keys.into_iter().chain(pieces) {
        let mut run = Run::new("write", &key);
        // Notes and value boxes find their places in the first round.
        for _ in 0..2 {
            run.stories.arrange();
            run.frames(2);
        }
        let json = run.entry().history.as_ref().unwrap().to_json();
        std::fs::write(data().join(format!("stories/{key}.json")), json).unwrap();
    }
}

const LINE: &str = "Trouble at the gate";

#[test]
fn cards_are_dragged_within_and_out_of_a_storyline() {
    let mut run = Run::new("cards", "flour_for_the_baker");
    run.storylines();
    let before = run.line(LINE);
    let [flour, wolves, pelt, men] = &before[..] else {
        panic!("{before:?}");
    };
    let end = run.card(men).right_center() + vec2(12.0, 40.0);
    run.drag(run.card(pelt).center_top() + vec2(0.0, 12.0), end);
    let after = [flour, wolves, men, pelt].map(Clone::clone);
    assert_eq!(run.line(LINE), after);
    // One step, though several files have changed.
    run.undo();
    assert_eq!(run.line(LINE), before);
    run.key(Modifiers::COMMAND, Key::Y);
    assert_eq!(run.line(LINE), after);

    // Out of the line, and in again as the first.
    let single = |run: &Run| {
        let mut rows = run.stories.lines.table.rows.iter();
        let row = rows
            .find(|row| row.of == storylines::RowOf::Single)
            .unwrap();
        run.stories.lines.view.unwrap().rect(row.rect).center()
    };
    run.drag(run.card(pelt).center_top() + vec2(0.0, 12.0), single(&run));
    assert_eq!(run.quest(pelt).line, "");
    assert_eq!(run.line(LINE).len(), 3);
    let first = run.card(flour).left_center() + vec2(4.0, 40.0);
    run.drag(run.card(pelt).center_top() + vec2(0.0, 12.0), first);
    assert_eq!(run.line(LINE)[0], *pelt);
}

#[test]
fn quests_are_required_by_dragging_from_edge_to_edge() {
    let mut run = Run::new("arrows", "flour_for_the_baker");
    run.storylines();
    let (flour, men) = ("flour_for_the_baker", "the_men_behind_the_wolves");
    let before = run.quest(men).requires;
    assert!(!before.contains(&flour.to_owned()));
    run.drag(run.card(flour).right_center(), run.card(men).center());
    assert!(run.quest(men).requires.contains(&flour.to_owned()));
    run.undo();
    assert_eq!(run.quest(men).requires, before);
    // Not in a circle.
    run.drag(run.card(men).right_center(), run.card(flour).center());
    assert!(run.quest(flour).requires.is_empty());
    assert!(!run.stories.note.is_empty());

    // A click on an arrow and Del.
    let wolves = "wolves_at_the_gate";
    assert_eq!(run.quest(wolves).requires, [flour]);
    let (from, to) = (
        run.card(flour).right_center(),
        run.card(wolves).left_center(),
    );
    run.click(from + (to - from) * 0.5);
    assert!(run.stories.lines.arrow.is_some());
    run.key(Modifiers::NONE, Key::Delete);
    assert!(run.quest(wolves).requires.is_empty());
}

#[test]
fn a_storyline_is_renamed_and_made() {
    let mut run = Run::new("line-name", "flour_for_the_baker");
    run.storylines();
    let view = run.stories.lines.view.unwrap();
    let name = view.to_window(run.stories.lines.table.rows[0].rect.min + vec2(60.0, 20.0));
    run.click_with(PointerButton::Secondary, name);
    assert!(matches!(
        run.stories.dialog,
        Some(Dialog::Line { of: Some(_), .. })
    ));
    run.frame(vec![Event::Text(" (new)".to_owned())]);
    run.key(Modifiers::NONE, Key::Enter);
    let line = run.quest("wolves_at_the_gate").line;
    assert!(line.contains("(new)"), "{line}");
    assert_eq!(run.line(&line).len(), 4);
    run.undo();
    assert_eq!(run.line(LINE).len(), 4);

    let put = Some("the_scarred_pelt".to_owned());
    run.stories.name_line(None, "Side jobs", put);
    run.frames(2);
    assert_eq!(run.line("Side jobs"), ["the_scarred_pelt"]);
}

#[test]
fn a_double_click_on_a_card_opens_its_story() {
    let mut run = Run::new("card-open", "flour_for_the_baker");
    run.storylines();
    let at = run.card("the_scarred_pelt").center_top() + vec2(0.0, 12.0);
    run.time += 1.0;
    run.frame(vec![Event::PointerMoved(at)]);
    for pressed in [true, false, true, false] {
        run.button(PointerButton::Primary, at, pressed);
    }
    run.frames(3);
    assert_eq!(run.stories.open, "the_scarred_pelt");
    assert!(!run.stories.in_lines());
}

#[test]
fn the_pin_where_lines_arrive_is_clear_of_those_of_the_fields() {
    for key in EXAMPLES {
        let run = Run::new("pins", key);
        for node in &run.story().nodes {
            let drawn = run.stories.canvas.boxes.get(node.id).unwrap();
            let Some(input) = drawn.input(node.at) else {
                continue;
            };
            for (at, ..) in &drawn.slots {
                let slot = drawn.slot(node.at, *at).unwrap();
                assert!(slot.distance(input) > 11.0, "{key}, box {}", node.id);
            }
        }
    }
}

#[test]
fn lists_call_a_stage_by_the_number_that_is_on_it() {
    let run = Run::new("names", "flour_for_the_baker");
    let name = |id| graph::box_name(run.story(), NodeId(id));
    assert_eq!(name(8), "Stage 2 (box 8)");
    assert_eq!(name(24), "Line 24");
    assert_eq!(name(999), "Box 999");
}

#[test]
fn a_box_with_a_heading_is_described_by_what_it_holds() {
    let run = Run::new("brief", "wolves_at_the_gate");
    let library = run.stories.library.as_ref().unwrap();
    let words = words::Words {
        story: run.story(),
        facts: &library.facts,
    };
    assert_eq!(words.brief(run.kind(66)), "Berta Pike");
}
