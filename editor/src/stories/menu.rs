//! The menus of the canvas: adding a box, found by typing or in the groups,
//! and what can be done with the chosen boxes or a line.

use engine::egui::{
    self, Align2, Color32, FontId, Id, Key, Order, Pos2, Rect, RichText, Sense, Ui, UiKind,
};
use story::NodeId;

use super::canvas::color;
use super::graph::{self, End, Join, Offer, Slot, Wire};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum What {
    /// `from`: where the line begins that will lead to the new box.
    Add {
        from: Option<End>,
    },
    /// The chosen boxes.
    Boxes,
    Line(Wire),
    /// The pin has a condition already, and this is another one.
    Join {
        pin: (NodeId, Slot),
        logic: NodeId,
    },
}

pub struct Menu {
    pub what: What,
    /// Where it was opened, in the window and on the canvas.
    window: Pos2,
    pub canvas: Pos2,
    pub search: String,
    /// The offer that Enter takes.
    marked: usize,
    frames: u32,
}

/// What was asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    Add(&'static str),
    Copy,
    Cut,
    Paste,
    Duplicate,
    Delete,
    /// Take away all lines of the chosen boxes.
    Isolate,
    Disconnect(Wire),
    Join(Join),
    FrameChosen,
}

impl Menu {
    pub fn new(what: What, window: Pos2, canvas: Pos2) -> Self {
        Self {
            what,
            window,
            canvas,
            search: String::new(),
            marked: 0,
            frames: 0,
        }
    }

    /// What was asked for, and whether the menu stays open.
    pub fn show(&mut self, ctx: &egui::Context, copied: usize) -> (Option<Ask>, bool) {
        let mut ask = None;
        let area = egui::Area::new(Id::unique("story menu"))
            .kind(UiKind::Menu)
            .order(Order::Foreground)
            .fixed_pos(self.window)
            .constrain(true)
            .fade_in(false)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| match self.what {
                    What::Add { from } => self.offers(ui, from, copied, &mut ask),
                    What::Boxes => boxes(ui, copied, &mut ask),
                    What::Line(line) => {
                        ui.set_width(200.0);
                        item(ui, "Take away this line", "Del", &mut ask, || {
                            Ask::Disconnect(line)
                        });
                    }
                    What::Join { .. } => joins(ui, &mut ask),
                });
            });
        let rect: Rect = area.response.rect;
        let elsewhere = ctx.input(|i| {
            let at = i.pointer.interact_pos();
            i.pointer.any_pressed() && at.is_some_and(|at| !rect.contains(at))
        });
        let left = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape));
        self.frames += 1;
        // The click that opened it is not one beside it.
        let open = ask.is_none() && !left && !(elsewhere && self.frames > 1);
        (ask, open)
    }

    fn offers(&mut self, ui: &mut Ui, from: Option<End>, copied: usize, ask: &mut Option<Ask>) {
        ui.set_width(380.0);
        // Before the field gets them.
        let (up, down, enter) = ui.input_mut(|i| {
            let mut pressed = |key| i.consume_key(egui::Modifiers::NONE, key);
            (
                pressed(Key::ArrowUp),
                pressed(Key::ArrowDown),
                pressed(Key::Enter),
            )
        });
        let field = egui::TextEdit::singleline(&mut self.search)
            .hint_text("Type to search, Enter to add")
            .desired_width(f32::INFINITY);
        let field = ui.add(field);
        if self.frames < 2 {
            field.request_focus();
        }
        let mut offers = graph::search(&self.search);
        offers.retain(|offer| graph::fits(offer, from));
        if field.changed() {
            self.marked = 0;
        }
        if down {
            self.marked += 1;
        }
        if up {
            self.marked = self.marked.saturating_sub(1);
        }
        self.marked = self.marked.min(offers.len().saturating_sub(1));
        if enter {
            *ask = offers.get(self.marked).map(|offer| Ask::Add(offer.name));
        }
        if offers.is_empty() {
            ui.weak("There is no such box.");
        }
        ui.spacing_mut().item_spacing.y = 1.0;
        let mut group = None;
        egui::ScrollArea::vertical()
            .max_height(640.0)
            .show(ui, |ui| {
                for (index, offer) in offers.iter().enumerate() {
                    if group != Some(offer.group) {
                        group = Some(offer.group);
                        ui.add_space(5.0);
                        let words = RichText::new(offer.group.label());
                        ui.label(words.small().strong().color(Color32::from_gray(170)));
                    }
                    let row = row(ui, offer, index == self.marked);
                    if row.hovered() && ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO) {
                        self.marked = index;
                    }
                    if index == self.marked && (up || down) {
                        row.scroll_to_me(None);
                    }
                    if row.clicked() {
                        *ask = Some(Ask::Add(offer.name));
                    }
                }
            });
        if copied > 0 && from.is_none() && self.search.is_empty() {
            ui.separator();
            let text = format!("Paste {copied} copied");
            item(ui, &text, "Ctrl+V", ask, || Ask::Paste);
        }
    }
}

/// An offer: its colour, its name, and a line about it.
fn row(ui: &mut Ui, offer: &Offer, marked: bool) -> egui::Response {
    let size = egui::vec2(ui.available_width(), 34.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    // For tests: where it is.
    ui.data_mut(|d| d.insert_temp(row_id(offer.name), rect));
    let painter = ui.painter();
    if marked {
        painter.rect_filled(rect, 4.0, ui.visuals().selection.bg_fill);
    }
    let square =
        Rect::from_center_size(rect.left_center() + egui::vec2(13.0, 0.0), [10.0; 2].into());
    painter.rect_filled(square, 2.0, color(offer.group));
    painter.text(
        rect.left_top() + egui::vec2(28.0, 3.0),
        Align2::LEFT_TOP,
        offer.label,
        FontId::proportional(13.5),
        Color32::WHITE,
    );
    painter.text(
        rect.left_bottom() + egui::vec2(28.0, -3.0),
        Align2::LEFT_BOTTOM,
        offer.about,
        FontId::proportional(11.0),
        Color32::from_gray(175),
    );
    response
}

pub fn row_id(name: &str) -> Id {
    Id::unique(("story offer", name))
}

fn item(ui: &mut Ui, text: &str, keys: &str, ask: &mut Option<Ask>, what: impl Fn() -> Ask) {
    let button = egui::Button::new(text).shortcut_text(keys).frame(false);
    let button = button.min_size(egui::vec2(ui.available_width(), 0.0));
    if ui.add(button).clicked() {
        *ask = Some(what());
    }
}

/// The question when a pin has a condition already.
fn joins(ui: &mut Ui, ask: &mut Option<Ask>) {
    ui.set_width(330.0);
    ui.strong("There is a condition already.");
    ui.weak("How do the two belong together?");
    ui.add_space(4.0);
    for (join, name, about) in [
        (Join::And, "and", "Only if both say yes"),
        (Join::Or, "or", "If at least one of them says yes"),
        (Join::Replace, "replace", "Only the new one counts"),
    ] {
        ui.horizontal(|ui| {
            let button = egui::Button::new(RichText::new(name).size(15.0));
            let button = ui.add(button.min_size(egui::vec2(90.0, 28.0)));
            // For tests: where it is.
            ui.data_mut(|d| d.insert_temp(row_id(name), button.rect));
            if button.clicked() {
                *ask = Some(Ask::Join(join));
            }
            ui.weak(about);
        });
    }
}

fn boxes(ui: &mut Ui, copied: usize, ask: &mut Option<Ask>) {
    ui.set_width(220.0);
    item(ui, "Copy", "Ctrl+C", ask, || Ask::Copy);
    item(ui, "Cut", "Ctrl+X", ask, || Ask::Cut);
    if copied > 0 {
        item(ui, "Paste", "Ctrl+V", ask, || Ask::Paste);
    }
    item(ui, "Duplicate", "Ctrl+D", ask, || Ask::Duplicate);
    ui.separator();
    item(ui, "Take away its lines", "", ask, || Ask::Isolate);
    item(ui, "Show it closely", "Shift+F", ask, || Ask::FrameChosen);
    ui.separator();
    item(ui, "Delete", "Del", ask, || Ask::Delete);
}
