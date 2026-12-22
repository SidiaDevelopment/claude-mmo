//! The interface workspace: the tree of elements, the screen itself to drag
//! things on, and the fields of the chosen element.

use std::path::PathBuf;
use std::sync::Arc;

use engine::egui::{
    self, emath::TSTransform, pos2, vec2, Align, Color32, ComboBox, CursorIcon, DragValue, Id, Key,
    LayerId, Layout, Modifiers, Order, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Ui,
    UiBuilder,
};
use interface::hud::{self, ValueKind};
use interface::screen::{
    join, Anchor, Attach, Element, Font, FrameStyle, Icon, Kind, Layout as Places, Screen, Tint,
};
use interface::skin;

use crate::edit::Document;

/// The height every screen is laid out for.
const HEIGHT: f32 = 1440.0;
/// Half the side of a handle, on the monitor.
const HANDLE: f32 = 5.0;
const CHOSEN: Color32 = Color32::from_rgb(255, 196, 64);

/// The shapes of window the screen can be looked at in.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Wide,
    UltraWide,
    Classic,
}

impl Shape {
    const ALL: [Self; 3] = [Self::Wide, Self::UltraWide, Self::Classic];

    fn size(self) -> egui::Vec2 {
        match self {
            Self::Wide => vec2(2560.0, HEIGHT),
            Self::UltraWide => vec2(3440.0, HEIGHT),
            Self::Classic => vec2(1920.0, HEIGHT),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Wide => "16:9  (2560 x 1440)",
            Self::UltraWide => "21:9  (3440 x 1440)",
            Self::Classic => "4:3  (1920 x 1440)",
        }
    }
}

/// A corner or side of the chosen element that is being pulled; `(0, 0)` is
/// the whole element.
type Grip = (i8, i8);

struct Drag {
    reference: String,
    grip: Grip,
    /// On the screen, not on the monitor.
    from: Pos2,
    rect: Rect,
}

pub struct Workspace {
    pub doc: Document,
    path: PathBuf,
    shape: Shape,
    drag: Option<Drag>,
    /// The name field while it is written in: for which element, and the text.
    naming: Option<(String, String)>,
    /// What last happened, for the line at the bottom.
    note: String,
    game_style: Arc<egui::Style>,
}

impl Workspace {
    pub fn new(path: PathBuf, screen: Screen, note: String) -> Self {
        let mut style = egui::Style {
            visuals: egui::Visuals::dark(),
            ..Default::default()
        };
        skin::style(&mut style);
        Self {
            doc: Document::new(screen),
            path,
            shape: Shape::Wide,
            drag: None,
            naming: None,
            note,
            game_style: Arc::new(style),
        }
    }

    fn area(&self) -> Rect {
        Rect::from_min_size(Pos2::ZERO, self.shape.size())
    }

    /// The reference as code and other files name the element.
    fn full(&self, reference: &str) -> String {
        join(&self.doc.screen.name, reference)
    }

    pub fn title(&self) -> String {
        let mark = if self.doc.changed() { " *" } else { "" };
        format!("MMO editor - {}{mark}", self.path.display())
    }

    pub fn save(&mut self) {
        if let Some(problem) = self.doc.screen.problems().first() {
            self.note = format!("Not saved: {problem}.");
            return;
        }
        if let Some(folder) = self.path.parent() {
            // Fails again at the write below, with a message.
            let _ = std::fs::create_dir_all(folder);
        }
        match std::fs::write(&self.path, self.doc.screen.to_text()) {
            Ok(()) => {
                self.doc.mark_saved();
                self.note = format!(
                    "Saved {}. A running game shows it at once.",
                    self.path.display()
                );
            }
            Err(error) => self.note = format!("Cannot write {}: {error}", self.path.display()),
        }
    }

    /// One frame of the editor in the whole window.
    pub fn show(&mut self, ctx: &egui::Context) {
        let before = self.doc.screen.clone();
        let builder = UiBuilder::new()
            .layer_id(LayerId::background())
            .max_rect(ctx.content_rect());
        let mut root = Ui::new(ctx.clone(), Id::unique("editor"), builder);
        self.keys(ctx);
        egui::Panel::top("bar").show(&mut root, |ui| self.bar(ui));
        egui::Panel::bottom("note").show(&mut root, |ui| {
            ui.horizontal(|ui| {
                ui.label(&self.note);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.weak(
                        "Drag to move, corners to resize, arrows to nudge, Shift for steps of 10",
                    );
                });
            });
        });
        egui::Panel::left("tree")
            .exact_size(300.0)
            .show(&mut root, |ui| self.tree(ui));
        egui::Panel::right("fields")
            .exact_size(390.0)
            .show(&mut root, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| self.fields(ui));
            });
        egui::CentralPanel::default().show(&mut root, |ui| self.canvas(ui));
        let busy = ctx.input(|i| i.pointer.any_down()) || ctx.egui_wants_keyboard_input();
        self.doc.settle(before, busy);
    }

    fn keys(&mut self, ctx: &egui::Context) {
        let pressed = |modifiers, key| ctx.input_mut(|input| input.consume_key(modifiers, key));
        if pressed(Modifiers::COMMAND, Key::S) {
            self.save();
        }
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z)
            || pressed(Modifiers::COMMAND, Key::Y)
        {
            self.doc.redo();
        } else if pressed(Modifiers::COMMAND, Key::Z) {
            self.doc.undo();
        }
        if pressed(Modifiers::COMMAND, Key::D) {
            self.doc.duplicate();
        }
        if pressed(Modifiers::NONE, Key::Delete) {
            self.doc.delete();
        }
        if pressed(Modifiers::NONE, Key::Escape) {
            self.doc.selected = None;
        }
        let Some(chosen) = self.doc.selected.clone() else {
            return;
        };
        for (key, x, y) in [
            (Key::ArrowLeft, -1.0, 0.0),
            (Key::ArrowRight, 1.0, 0.0),
            (Key::ArrowUp, 0.0, -1.0),
            (Key::ArrowDown, 0.0, 1.0),
        ] {
            let step = if pressed(Modifiers::SHIFT, key) {
                10.0
            } else if pressed(Modifiers::NONE, key) {
                1.0
            } else {
                continue;
            };
            if let Some(element) = self.doc.screen.find_mut(&chosen) {
                element.offset[0] += x * step;
                element.offset[1] += y * step;
            }
        }
    }

    fn bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.strong("Interface");
            ui.label(format!("screen \"{}\"", self.doc.screen.name));
            ui.separator();
            let save = egui::Button::new("Save");
            if ui
                .add_enabled(self.doc.changed(), save)
                .on_hover_text("Ctrl+S")
                .clicked()
            {
                self.save();
            }
            let undo = egui::Button::new("Undo");
            if ui
                .add_enabled(self.doc.can_undo(), undo)
                .on_hover_text("Ctrl+Z")
                .clicked()
            {
                self.doc.undo();
            }
            let redo = egui::Button::new("Redo");
            if ui
                .add_enabled(self.doc.can_redo(), redo)
                .on_hover_text("Ctrl+Y")
                .clicked()
            {
                self.doc.redo();
            }
            ui.separator();
            ui.label("Window");
            ComboBox::from_id_salt("shape")
                .selected_text(self.shape.label())
                .show_ui(ui, |ui| {
                    for shape in Shape::ALL {
                        ui.selectable_value(&mut self.shape, shape, shape.label());
                    }
                });
            if self.doc.changed() {
                ui.label(RichText::new("not saved").color(CHOSEN));
            }
        });
    }

    // ---------------------------------------------------------- the tree ---

    fn tree(&mut self, ui: &mut Ui) {
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.menu_button("Add", |ui| self.add_menu(ui));
            let chosen = self.doc.selected.is_some();
            let area = self.area();
            let button = |ui: &mut Ui, text: &str, hint: &str| {
                ui.add_enabled(chosen, egui::Button::new(text))
                    .on_hover_text(hint)
                    .clicked()
            };
            if button(ui, "Copy", "A copy beside it (Ctrl+D)") {
                self.doc.duplicate();
            }
            if button(ui, "Delete", "Del") {
                self.doc.delete();
            }
            if button(ui, "Up", "Earlier: drawn behind its siblings") {
                self.doc.shift(true);
            }
            if button(ui, "Down", "Later: drawn in front of its siblings") {
                self.doc.shift(false);
            }
            if button(ui, "In", "Into the element above it") {
                self.doc.indent(area);
            }
            if button(ui, "Out", "Out of the element it is in") {
                self.doc.outdent(area);
            }
        });
        ui.separator();
        let mut clicked = None;
        egui::ScrollArea::vertical()
            .id_salt("elements")
            .max_height((ui.available_height() - 230.0).max(120.0))
            .auto_shrink(false)
            .show(ui, |ui| {
                rows(
                    ui,
                    &self.doc.screen.elements,
                    "",
                    0,
                    &self.doc.selected,
                    &mut clicked,
                );
            });
        if let Some(reference) = clicked {
            self.doc.selected = Some(reference);
        }
        ui.separator();
        ui.strong("Values of the game");
        ui.weak("Write them in braces into a text. Click copies.");
        egui::ScrollArea::vertical()
            .id_salt("values")
            .auto_shrink(false)
            .show(ui, |ui| {
                for value in hud::VALUES {
                    let kind = match value.kind {
                        ValueKind::Text => "text",
                        ValueKind::Part => "part",
                        ValueKind::Flag => "yes / no",
                    };
                    let label = format!("{}   {kind}", value.key);
                    let hint = format!("{}\nIn the editor: {}", value.about, value.sample);
                    if ui
                        .add(egui::Button::new(label).frame(false))
                        .on_hover_text(hint)
                        .clicked()
                    {
                        ui.ctx().copy_text(format!("{{{}}}", value.key));
                        self.note = format!("Copied {{{}}}.", value.key);
                    }
                }
            });
    }

    fn add_menu(&mut self, ui: &mut Ui) {
        let text = |text: &str, text_size: f32| Kind::Text {
            text: text.to_owned(),
            text_size,
            color: Tint::Text,
            font: Font::Body,
            align: Anchor::TopLeft,
            shadow: false,
        };
        let first = hud::COMPONENTS[0];
        let choices: [(&str, &str, [f32; 2], Kind); 8] = [
            (
                "Frame",
                "frame",
                [320.0, 160.0],
                Kind::Frame {
                    style: FrameStyle::Panel,
                },
            ),
            ("Text", "text", [220.0, 24.0], text("Text", 18.0)),
            (
                "Bar",
                "bar",
                [240.0, 20.0],
                Kind::Bar {
                    value: "player.health.part".to_owned(),
                    text: String::new(),
                    color: Tint::Health,
                },
            ),
            (
                "Button",
                "button",
                [120.0, 36.0],
                Kind::Button {
                    text: "Button".to_owned(),
                    action: hud::ACTIONS[0].0.to_owned(),
                    selected: String::new(),
                },
            ),
            (
                "Badge",
                "badge",
                [72.0, 72.0],
                Kind::Badge {
                    text: "{player.level}".to_owned(),
                    caption: String::new(),
                },
            ),
            (
                "Icon",
                "icon",
                [24.0, 24.0],
                Kind::Icon { icon: Icon::Coin },
            ),
            ("Group", "group", [320.0, 160.0], Kind::Group),
            (
                "Part of the game",
                first.name,
                first.size,
                Kind::Component {
                    component: first.name.to_owned(),
                },
            ),
        ];
        for (label, name, size, kind) in choices {
            if ui.button(label).clicked() {
                let reference = self.doc.add(name, size, kind);
                self.note = format!("Added {}.", self.full(&reference));
                ui.close();
            }
        }
    }

    // ------------------------------------------------------- the fields ---

    fn fields(&mut self, ui: &mut Ui) {
        ui.add_space(4.0);
        let Some(chosen) = self.doc.selected.clone() else {
            ui.weak("Click an element on the screen or in the list.");
            self.problems(ui);
            return;
        };
        if self.doc.screen.find(&chosen).is_none() {
            self.doc.selected = None;
            return;
        }
        let area = self.area();
        let full = self.full(&chosen);
        ui.horizontal(|ui| {
            ui.label("Reference");
            ui.monospace(&full);
            if ui
                .small_button("Copy")
                .on_hover_text("The name to give to code or to tell Claude")
                .clicked()
            {
                ui.ctx().copy_text(full.clone());
                self.note = format!("Copied {full}.");
            }
        });
        self.name_field(ui, &chosen);
        let Some(chosen) = self.doc.selected.clone() else {
            return;
        };
        let references = self.doc.screen.references();
        let Some(element) = self.doc.screen.find_mut(&chosen) else {
            return;
        };
        ui.horizontal(|ui| {
            ui.label("Type");
            ui.strong(element.kind.label());
        });
        ui.separator();
        kind_fields(ui, element);
        ui.separator();
        ui.strong("Place");
        egui::Grid::new("place").num_columns(2).show(ui, |ui| {
            ui.label("Offset");
            ui.horizontal(|ui| {
                ui.add(DragValue::new(&mut element.offset[0]).prefix("x "));
                ui.add(DragValue::new(&mut element.offset[1]).prefix("y "));
            });
            ui.end_row();
            ui.label("Size");
            ui.horizontal(|ui| {
                let at_least = 1.0..=f32::MAX;
                ui.add(
                    DragValue::new(&mut element.size[0])
                        .prefix("w ")
                        .range(at_least.clone()),
                );
                ui.add(
                    DragValue::new(&mut element.size[1])
                        .prefix("h ")
                        .range(at_least),
                );
            });
            ui.end_row();
        });
        let mut anchor = element.anchor;
        let mut attach = element.attach.clone();
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label("Anchor").on_hover_text(
                    "The point of the element that is placed, and the point of what it is in \
                     that it is placed from",
                );
                nine(ui, "anchor", &mut anchor);
            });
            ui.add_space(12.0);
            ui.vertical(|ui| {
                ui.label("Hangs on").on_hover_text(
                    "Another element to be placed from, instead of what it is in. Only \
                     elements that are drawn earlier can be chosen.",
                );
                let shown = attach
                    .as_ref()
                    .map_or("what it is in", |a| a.element.as_str());
                ComboBox::from_id_salt("attach")
                    .selected_text(shown.to_owned())
                    .width(170.0)
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_label(attach.is_none(), "what it is in")
                            .clicked()
                        {
                            attach = None;
                        }
                        let earlier = references.iter().take_while(|r| **r != chosen);
                        for reference in earlier.filter(|r| !interface::screen::within(&chosen, r))
                        {
                            let is = attach.as_ref().is_some_and(|a| a.element == *reference);
                            if ui.selectable_label(is, reference).clicked() {
                                let point = attach.as_ref().map_or(Anchor::BottomLeft, |a| a.point);
                                attach = Some(Attach {
                                    element: reference.clone(),
                                    point,
                                });
                            }
                        }
                    });
                if let Some(attach) = &mut attach {
                    ui.label("at its point");
                    nine(ui, "point", &mut attach.point);
                }
            });
        });
        ui.separator();
        ui.strong("Behaviour");
        ui.horizontal(|ui| {
            ui.label("Shown");
            pick(
                ui,
                "visible",
                &mut element.visible,
                ValueKind::Flag,
                "always",
                "when ",
            );
        });
        ui.horizontal(|ui| {
            ui.label("Hint");
            ui.text_edit_singleline(&mut element.hint)
                .on_hover_text("Shown while the mouse rests on the element");
        });
        if anchor != element.anchor || attach != element.attach {
            self.doc.rehang(&chosen, area, |element| {
                element.anchor = anchor;
                element.attach = attach;
            });
        }
        self.problems(ui);
    }

    fn name_field(&mut self, ui: &mut Ui, chosen: &str) {
        let (_, name) = interface::screen::split(chosen);
        let mut text = match &self.naming {
            Some((of, text)) if of == chosen => text.clone(),
            _ => name.to_owned(),
        };
        ui.horizontal(|ui| {
            ui.label("Name");
            let field = ui.text_edit_singleline(&mut text);
            if field.lost_focus() {
                self.naming = None;
                if text != name {
                    self.doc.rename(&text);
                }
            } else if field.has_focus() {
                self.naming = Some((chosen.to_owned(), text));
            }
        });
    }

    fn problems(&mut self, ui: &mut Ui) {
        let mut problems = self.doc.screen.problems();
        problems.extend(hud::unknown(&self.doc.screen));
        if problems.is_empty() {
            return;
        }
        ui.separator();
        ui.label(RichText::new("Problems").strong().color(skin::PROBLEM));
        for problem in problems {
            ui.label(RichText::new(problem).color(skin::PROBLEM));
        }
    }

    // ------------------------------------------------------- the screen ---

    fn canvas(&mut self, ui: &mut Ui) {
        let space = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(space, Sense::click_and_drag());
        let area = self.area();
        let room = space.shrink(14.0).size().max(vec2(64.0, 36.0));
        let scale = (room.x / area.width()).min(room.y / area.height());
        let shown = Rect::from_center_size(space.center(), area.size() * scale);
        let to_monitor = TSTransform::new(shown.min.to_vec2(), scale);
        let to_screen = to_monitor.inverse();

        let layer = LayerId::new(Order::Middle, Id::unique("the screen"));
        ui.ctx().set_transform_layer(layer, to_monitor);
        let builder = UiBuilder::new().layer_id(layer).max_rect(area);
        let mut child = ui.new_child(builder);
        child.set_clip_rect(area);
        child.set_style(self.game_style.clone());
        backdrop(&child, area);
        interface::design(&mut child, &self.doc.screen, area, &hud::Sample);

        let places = self.doc.screen.layout(area);
        let pointer = response.hover_pos().map(|at| to_screen * at);
        let grip_reach = (HANDLE + 3.0) / scale;
        let grip_room = 6.0 * HANDLE / scale;
        let over_grip = |at: Pos2, rect: Rect| {
            grips(rect, grip_room)
                .into_iter()
                .find(|(_, center)| (*center - at).abs().max_elem() <= grip_reach)
                .map(|(grip, _)| grip)
        };
        let chosen_rect = self
            .doc
            .selected
            .as_deref()
            .and_then(|chosen| places.rect(chosen));

        if response.drag_started() {
            let from = ui
                .input(|i| i.pointer.press_origin())
                .map(|at| to_screen * at);
            if let Some(from) = from {
                let grip = chosen_rect.and_then(|rect| over_grip(from, rect));
                let reference = match (grip, chosen_rect) {
                    (Some(_), _) => self.doc.selected.clone(),
                    (None, Some(rect)) if rect.contains(from) => self.doc.selected.clone(),
                    _ => topmost(&places, from),
                };
                self.drag = reference.and_then(|reference| {
                    let rect = places.rect(&reference)?;
                    Some(Drag {
                        reference,
                        grip: grip.unwrap_or((0, 0)),
                        from,
                        rect,
                    })
                });
                if let Some(drag) = &self.drag {
                    self.doc.selected = Some(drag.reference.clone());
                }
            }
        }
        if let (Some(drag), Some(at)) = (&self.drag, pointer) {
            if response.dragged() {
                let coarse = ui.input(|i| i.modifiers.shift);
                let rect = pulled(drag, at, if coarse { 10.0 } else { 1.0 });
                let reference = drag.reference.clone();
                self.doc.set_rect(&reference, rect, area);
            }
        }
        if response.drag_stopped() {
            self.drag = None;
        }
        if response.clicked() {
            self.doc.selected = pointer.and_then(|at| topmost(&places, at));
        }

        // Over the screen: what is chosen and what the mouse is on.
        let places = self.doc.screen.layout(area);
        let painter = child.painter();
        let thin = 1.0 / scale;
        if self.drag.is_none() {
            let under = pointer.and_then(|at| topmost(&places, at));
            if let Some(rect) = under.as_deref().and_then(|r| places.rect(r)) {
                let line = Stroke::new(thin, Color32::from_white_alpha(160));
                painter.rect_stroke(rect, 0.0, line, StrokeKind::Outside);
            }
        }
        let Some(chosen) = self.doc.selected.clone() else {
            return;
        };
        let (Some(rect), Some(element)) = (places.rect(&chosen), self.doc.screen.find(&chosen))
        else {
            return;
        };
        let from = places.hang_point(&chosen, element);
        let to = element.anchor.align().pos_in_rect(&rect);
        let guide = Stroke::new(thin, CHOSEN.gamma_multiply(0.7));
        painter.line_segment([from, to], guide);
        painter.circle_filled(from, 4.0 * thin, CHOSEN);
        painter.rect_stroke(
            rect,
            0.0,
            Stroke::new(2.0 * thin, CHOSEN),
            StrokeKind::Outside,
        );
        for (grip, center) in grips(rect, grip_room) {
            let square = Rect::from_center_size(center, egui::Vec2::splat(2.0 * HANDLE * thin));
            painter.rect_filled(square, 0.0, Color32::BLACK);
            painter.rect_filled(square.shrink(thin), 0.0, CHOSEN);
            if pointer.is_some_and(|at| over_grip(at, rect) == Some(grip))
                || self.drag.as_ref().is_some_and(|drag| drag.grip == grip)
            {
                ui.ctx().set_cursor_icon(cursor(grip));
            }
        }
        let size = format!(
            "{}   {:.0} x {:.0}",
            self.full(&chosen),
            rect.width(),
            rect.height()
        );
        let at = rect.left_top() - vec2(0.0, 6.0 * thin);
        let font = egui::FontId::proportional(13.0 * thin);
        skin::shadowed(painter, at, egui::Align2::LEFT_BOTTOM, &size, font, CHOSEN);
    }
}

/// The world behind the screen, roughly: sky and grass.
fn backdrop(ui: &Ui, area: Rect) {
    let horizon = area.top() + area.height() * 0.42;
    let sky = Rect::from_min_max(area.min, pos2(area.right(), horizon));
    let ground = Rect::from_min_max(pos2(area.left(), horizon), area.max);
    let painter = ui.painter();
    painter.add(skin::gradient(
        sky,
        Color32::from_rgb(96, 150, 204),
        Color32::from_rgb(176, 206, 226),
    ));
    painter.add(skin::gradient(
        ground,
        Color32::from_rgb(112, 160, 74),
        Color32::from_rgb(72, 120, 52),
    ));
}

/// The last element in the order of drawing that `at` is on.
fn topmost(places: &Places, at: Pos2) -> Option<String> {
    let on = places
        .order
        .iter()
        .rev()
        .find(|(_, rect)| rect.contains(at));
    on.map(|(reference, _)| reference.clone())
}

/// The places to pull an element by: its corners, and the middles of the
/// sides that are at least `room` long.
fn grips(rect: Rect, room: f32) -> Vec<(Grip, Pos2)> {
    let mut grips = Vec::with_capacity(8);
    for y in -1..=1_i8 {
        for x in -1..=1_i8 {
            // On a short side the corners are enough, and close together.
            let fits = (x != 0 || rect.width() >= room) && (y != 0 || rect.height() >= room);
            if (x, y) != (0, 0) && fits {
                let part = |side: i8| 0.5 + 0.5 * f32::from(side);
                let at = rect.min + vec2(rect.width() * part(x), rect.height() * part(y));
                grips.push(((x, y), at));
            }
        }
    }
    grips
}

fn cursor(grip: Grip) -> CursorIcon {
    match grip {
        (0, _) => CursorIcon::ResizeVertical,
        (_, 0) => CursorIcon::ResizeHorizontal,
        (x, y) if x == y => CursorIcon::ResizeNwSe,
        _ => CursorIcon::ResizeNeSw,
    }
}

/// Where the dragged element is with the mouse at `at`: moved as a whole, or
/// with the pulled sides moved. Whole steps only.
fn pulled(drag: &Drag, at: Pos2, step: f32) -> Rect {
    let delta = ((at - drag.from) / step).round() * step;
    let mut rect = drag.rect;
    match drag.grip {
        (0, 0) => rect = rect.translate(delta),
        (x, y) => {
            if x < 0 {
                rect.min.x = (rect.min.x + delta.x).min(rect.max.x - 1.0);
            } else if x > 0 {
                rect.max.x = (rect.max.x + delta.x).max(rect.min.x + 1.0);
            }
            if y < 0 {
                rect.min.y = (rect.min.y + delta.y).min(rect.max.y - 1.0);
            } else if y > 0 {
                rect.max.y = (rect.max.y + delta.y).max(rect.min.y + 1.0);
            }
        }
    }
    rect
}

/// The list of elements, each under what it is in.
fn rows(
    ui: &mut Ui,
    elements: &[Element],
    parent: &str,
    depth: usize,
    chosen: &Option<String>,
    clicked: &mut Option<String>,
) {
    for element in elements {
        let reference = join(parent, &element.name);
        ui.horizontal(|ui| {
            ui.add_space(depth as f32 * 16.0);
            let is = chosen.as_deref() == Some(reference.as_str());
            if ui.selectable_label(is, &element.name).clicked() {
                *clicked = Some(reference.clone());
            }
            ui.weak(match &element.kind {
                Kind::Component { component } => format!("game: {component}"),
                kind => kind.label().to_lowercase(),
            });
        });
        rows(
            ui,
            &element.children,
            &reference,
            depth + 1,
            chosen,
            clicked,
        );
    }
}

/// Nine small buttons for the nine points of a rectangle.
fn nine(ui: &mut Ui, id: &str, anchor: &mut Anchor) {
    egui::Grid::new(id).spacing(vec2(2.0, 2.0)).show(ui, |ui| {
        for (index, point) in Anchor::ALL.into_iter().enumerate() {
            let button = egui::Button::new("").selected(*anchor == point);
            let button = ui.add_sized([20.0, 20.0], button);
            if button.on_hover_text(point.label()).clicked() {
                *anchor = point;
            }
            if index % 3 == 2 {
                ui.end_row();
            }
        }
    });
}

/// Chooses a value of the game of one kind, or none.
fn pick(ui: &mut Ui, id: &str, key: &mut String, kind: ValueKind, none: &str, lead: &str) {
    let shown = if key.is_empty() {
        none.to_owned()
    } else {
        format!("{lead}{key}")
    };
    ComboBox::from_id_salt(id)
        .selected_text(shown)
        .width(210.0)
        .show_ui(ui, |ui| {
            if !none.is_empty() && ui.selectable_label(key.is_empty(), none).clicked() {
                key.clear();
            }
            for value in hud::VALUES.iter().filter(|v| v.kind == kind) {
                let label = ui.selectable_label(*key == value.key, value.key);
                if label.on_hover_text(value.about).clicked() {
                    value.key.clone_into(key);
                }
            }
        });
}

/// A text of the screen, with a menu that puts in a value of the game.
fn text_field(ui: &mut Ui, id: &str, text: &mut String) {
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(text).desired_width(190.0));
        ui.menu_button("Value", |ui| {
            for value in hud::VALUES.iter().filter(|v| v.kind == ValueKind::Text) {
                let hint = format!("{}\nIn the editor: {}", value.about, value.sample);
                if ui.button(value.key).on_hover_text(hint).clicked() {
                    text.push_str(&format!("{{{}}}", value.key));
                    ui.close();
                }
            }
        })
        .response
        .on_hover_text("Puts a value of the game into the text");
    });
    let _ = id;
}

fn tint(ui: &mut Ui, id: &str, tint: &mut Tint) {
    ui.horizontal(|ui| {
        ComboBox::from_id_salt(id)
            .selected_text(tint.label())
            .show_ui(ui, |ui| {
                for named in Tint::NAMED {
                    ui.selectable_value(tint, named, named.label());
                }
                let own = matches!(tint, Tint::Custom(_));
                if ui.selectable_label(own, "Own colour").clicked() && !own {
                    *tint = Tint::Custom(tint.color().to_srgba_unmultiplied());
                }
            });
        match tint {
            Tint::Custom(color) => {
                ui.color_edit_button_srgba_unmultiplied(color);
            }
            named => {
                let (rect, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                ui.painter().rect_filled(rect, 3.0, named.color());
            }
        }
    });
}

/// The fields that only one type of element has.
fn kind_fields(ui: &mut Ui, element: &mut Element) {
    egui::Grid::new("kind")
        .num_columns(2)
        .show(ui, |ui| match &mut element.kind {
            Kind::Group => {
                ui.weak("Holds other elements together.");
                ui.end_row();
            }
            Kind::Frame { style } => {
                ui.label("Style");
                ComboBox::from_id_salt("style")
                    .selected_text(format!("{style:?}"))
                    .show_ui(ui, |ui| {
                        for choice in FrameStyle::ALL {
                            ui.selectable_value(style, choice, format!("{choice:?}"));
                        }
                    });
                ui.end_row();
            }
            Kind::Text {
                text,
                text_size,
                color,
                font,
                align,
                shadow,
            } => {
                ui.label("Text");
                text_field(ui, "text", text);
                ui.end_row();
                ui.label("Text size");
                ui.add(DragValue::new(text_size).range(6.0..=200.0).speed(0.25));
                ui.end_row();
                ui.label("Colour");
                tint(ui, "color", color);
                ui.end_row();
                ui.label("Font");
                ui.horizontal(|ui| {
                    ui.selectable_value(font, Font::Body, "Body");
                    ui.selectable_value(font, Font::Display, "Title");
                    ui.checkbox(shadow, "Shadow");
                });
                ui.end_row();
                ui.label("Stands at");
                nine(ui, "align", align);
                ui.end_row();
            }
            Kind::Bar { value, text, color } => {
                ui.label("Shows");
                pick(ui, "value", value, ValueKind::Part, "", "");
                ui.end_row();
                ui.label("Text on it");
                text_field(ui, "text", text);
                ui.end_row();
                ui.label("Colour");
                tint(ui, "color", color);
                ui.end_row();
            }
            Kind::Badge { text, caption } => {
                ui.label("Number");
                text_field(ui, "text", text);
                ui.end_row();
                ui.label("Caption");
                ui.text_edit_singleline(caption);
                ui.end_row();
            }
            Kind::Icon { icon } => {
                ui.label("Icon");
                ComboBox::from_id_salt("icon")
                    .selected_text(format!("{icon:?}"))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(icon, Icon::Coin, "Coin");
                    });
                ui.end_row();
            }
            Kind::Button {
                text,
                action,
                selected,
            } => {
                ui.label("Text");
                text_field(ui, "text", text);
                ui.end_row();
                ui.label("Does");
                ComboBox::from_id_salt("action")
                    .selected_text(action.clone())
                    .show_ui(ui, |ui| {
                        for (name, about) in hud::ACTIONS {
                            let label = ui.selectable_label(action == name, *name);
                            if label.on_hover_text(*about).clicked() {
                                (*name).clone_into(action);
                            }
                        }
                    });
                ui.end_row();
                ui.label("Lit");
                pick(ui, "selected", selected, ValueKind::Flag, "never", "when ");
                ui.end_row();
            }
            Kind::Component { component } => {
                ui.label("Part");
                let mut size = None;
                ComboBox::from_id_salt("component")
                    .selected_text(component.clone())
                    .show_ui(ui, |ui| {
                        for part in hud::COMPONENTS {
                            let label = ui.selectable_label(component == part.name, part.name);
                            if label.on_hover_text(part.about).clicked() {
                                part.name.clone_into(component);
                                size = Some(part.size);
                            }
                        }
                    });
                ui.end_row();
                ui.label("");
                ui.weak(
                    "The game draws it and decides its size.\nThe anchor is the point that stays.",
                );
                ui.end_row();
                if let Some(size) = size {
                    element.size = size;
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: egui::Vec2 = vec2(1600.0, 900.0);

    struct Run {
        ctx: egui::Context,
        workspace: Workspace,
        time: f64,
    }

    impl Run {
        fn new() -> Self {
            let screen = hud::built_in();
            Self {
                ctx: egui::Context::default(),
                workspace: Workspace::new(PathBuf::from("unused.json"), screen, String::new()),
                time: 0.0,
            }
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            self.time += 0.016;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, WINDOW)),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let workspace = &mut self.workspace;
            let mut output = self.ctx.run_ui(input, |ui| workspace.show(ui.ctx()));
            output.textures_delta.clear();
        }

        /// Where a point of the screen is in the window.
        fn on_monitor(&self, at: Pos2) -> Pos2 {
            let layer = LayerId::new(Order::Middle, Id::unique("the screen"));
            let to_monitor = self.ctx.layer_transform_to_global(layer);
            to_monitor.expect("the screen was drawn") * at
        }

        fn button(at: Pos2, pressed: bool) -> egui::Event {
            egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }
        }

        fn drag(&mut self, from: Pos2, to: Pos2) {
            let (from, to) = (self.on_monitor(from), self.on_monitor(to));
            self.frame(vec![egui::Event::PointerMoved(from)]);
            self.frame(vec![Self::button(from, true)]);
            for part in [0.3, 0.7, 1.0] {
                self.frame(vec![egui::Event::PointerMoved(from + (to - from) * part)]);
            }
            self.frame(vec![Self::button(to, false)]);
            self.frame(Vec::new());
        }

        fn rect(&self, reference: &str) -> Rect {
            let places = self.workspace.doc.screen.layout(self.workspace.area());
            places.rect(reference).unwrap()
        }
    }

    #[test]
    fn dragging_moves_and_a_corner_resizes() {
        let mut run = Run::new();
        for _ in 0..4 {
            run.frame(Vec::new());
        }
        let before = run.rect("action_bar");
        run.drag(before.center(), before.center() + vec2(-200.0, -100.0));
        assert_eq!(run.workspace.doc.selected.as_deref(), Some("action_bar"));
        let moved = run.rect("action_bar");
        let by = moved.min - before.min;
        assert!((by - vec2(-200.0, -100.0)).length() < 3.0, "{by:?}");
        assert_eq!(moved.size(), before.size());

        run.drag(
            moved.right_bottom(),
            moved.right_bottom() + vec2(60.0, 30.0),
        );
        let sized = run.rect("action_bar");
        assert!((sized.size() - moved.size() - vec2(60.0, 30.0)).length() < 3.0);
        assert!(
            (sized.min - moved.min).length() < 0.01,
            "the other corner stays"
        );

        // One step back for each drag.
        run.workspace.doc.undo();
        assert_eq!(run.rect("action_bar"), moved);
        run.workspace.doc.undo();
        assert_eq!(run.rect("action_bar"), before);
    }

    #[test]
    fn a_click_chooses_what_is_on_top() {
        let mut run = Run::new();
        for _ in 0..4 {
            run.frame(Vec::new());
        }
        let at = run.on_monitor(run.rect("own/health").center());
        run.frame(vec![egui::Event::PointerMoved(at)]);
        run.frame(vec![Run::button(at, true)]);
        run.frame(vec![Run::button(at, false)]);
        assert_eq!(run.workspace.doc.selected.as_deref(), Some("own/health"));
        assert!(!run.workspace.doc.changed());
    }
}
