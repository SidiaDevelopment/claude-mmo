//! The whole workspace, used with a pretended mouse and keyboard.

use engine::egui::{Event, PointerButton, Pos2, RawInput, Rect, Vec2};
use story::file::{Kind, StoryFile};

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

    /// On the title of a box.
    fn title(&self, id: u16) -> Pos2 {
        let rect = self.drawn(id).rect(self.at(id));
        self.view().to_window(rect.left_top() + vec2(60.0, 12.0))
    }

    fn output(&self, id: u16, pin: Pin) -> Pos2 {
        let at = self.drawn(id).output(self.at(id), pin).unwrap();
        self.view().to_window(at)
    }

    /// Where nothing is: below all boxes, at the left.
    fn nothing(&self) -> Pos2 {
        self.stories.canvas.space.left_bottom() + vec2(20.0, -60.0)
    }

    fn chosen(&self) -> Vec<u16> {
        self.entry().look.chosen.iter().map(|id| id.0).collect()
    }
}

#[test]
fn looking_at_every_box_changes_nothing() {
    for key in EXAMPLES {
        let mut run = Run::new(&format!("look-{key}"), key);
        for tab in [Tab::Story, Tab::Try, Tab::Box] {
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
        assert_eq!(run.story().to_json(), file.replace("\r\n", "\n"));
    }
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
    assert_eq!(new, [28, 29]);
    // The line between them was copied too.
    assert_eq!(graph::target(run.kind(28), Pin::Next), Some(NodeId(29)));
    run.key(Modifiers::NONE, Key::Delete);
    assert_eq!(run.story().nodes.len(), many);
    // Their numbers are not used again.
    assert_eq!(run.story().last_node, NodeId(29));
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
fn saving_writes_the_file_and_closing_asks() {
    let mut run = Run::new("save", "merchant_shop");
    assert!(run.stories.may_close());
    let id = run.story().nodes[0].id.0;
    let from = run.title(id);
    run.drag(from, from + vec2(0.0, 200.0));
    assert!(run.stories.title().ends_with('*'));
    assert!(!run.stories.may_close());
    assert!(matches!(run.stories.dialog, Some(Dialog::Close(_))));
    run.key(Modifiers::NONE, Key::Escape);
    assert!(!run.stories.leave);
    run.key(Modifiers::COMMAND, Key::S);
    assert!(!run.entry().changed());
    let path = run.stories.folder.join("stories/merchant_shop.json");
    let text = std::fs::read_to_string(path).unwrap();
    assert_eq!(text, run.story().to_json());
    assert_ne!(run.story(), &example("merchant_shop"));
    assert!(run.stories.may_close());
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
        }
        look.frame = Some(Frame::All);
    });
    run.frames(3);
    assert!(run.story().nodes.len() > 500);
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
