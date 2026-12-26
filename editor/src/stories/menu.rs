//! The menus of the canvas: adding a box, found by typing or in the groups,
//! and what can be done with the chosen boxes or a line.

use engine::egui::{
    self, Align2, Color32, FontId, Id, Key, Order, Pos2, Rect, RichText, Sense, Ui, UiKind,
};
use story::file::Kind;
use story::{NodeId, SlotAt, Sought};

use super::canvas::{color, type_color};
use super::facts::find;
use super::fields::{self, Field, Looks};
use super::graph::{self, End, Join, Offer, Wanted, Wire};
use super::words::Words;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum What {
    /// `from`: where the line begins that will lead to the new box.
    Add {
        from: Option<End>,
    },
    /// The chosen boxes. `only`: there is just this one.
    Boxes {
        only: Option<NodeId>,
    },
    Line(Wire),
    /// The pin has a condition already, and this is another one.
    Join {
        pin: (NodeId, SlotAt),
        logic: NodeId,
    },
    /// The list of a field on a box.
    Pick {
        id: NodeId,
        field: Field,
    },
    /// Its number is being written. How wide the field is, and how big its
    /// letters are.
    Write {
        id: NodeId,
        field: Field,
        size: egui::Vec2,
        letters: f32,
    },
    /// What can be done with a slot.
    Slot {
        id: NodeId,
        at: SlotAt,
    },
    Group(u32),
    Note(u32),
    /// The same is written in several slots: which of them get the new box?
    Same {
        id: NodeId,
        at: SlotAt,
        place: [i32; 2],
    },
}

impl What {
    /// It stands at a field, and is of no use when that is elsewhere.
    pub fn is_at_field(self) -> bool {
        matches!(self, Self::Pick { .. } | Self::Write { .. })
    }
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    Add(&'static str),
    /// A box that uses the piece with this key.
    AddPiece(String),
    /// A box that gives an input of the piece it is in.
    AddInput(u16),
    AddNote,
    /// Put the chosen boxes into a new group.
    Group,
    Fold(u32),
    /// Folds all groups, or unfolds them.
    FoldAll,
    /// The group goes, its boxes stay.
    Ungroup(u32),
    /// Choose all boxes of the group.
    ChooseGroup(u32),
    DeleteNote(u32),
    /// Make a piece of the chosen boxes.
    CutOut,
    OpenPiece(String),
    Used(Sought),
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
    /// What was chosen from the list of a field.
    Choose(String),
    /// What was written into a field.
    Write(i64),
    /// The written value becomes a box, or it is asked for how many slots.
    TurnIntoBox,
    /// The answer to that: for all.
    Same(bool),
    /// What the box at the other end holds is written into this slot, or into
    /// all that it feeds.
    WriteIn,
    WriteInAll,
    /// Show this box.
    Go(NodeId),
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

    /// The one that belongs to a field: a list, or a place to write in.
    pub fn at_field(
        id: NodeId,
        field: Field,
        looks: Looks,
        rect: Rect,
        scale: f32,
        kind: &Kind,
    ) -> Option<Self> {
        let below = rect.left_bottom() + egui::vec2(0.0, 2.0);
        Some(match looks {
            Looks::List => Self::new(What::Pick { id, field }, below, Pos2::ZERO),
            Looks::Number => {
                let what = What::Write {
                    id,
                    field,
                    size: rect.size(),
                    letters: super::boxes::FIELD_TEXT * scale,
                };
                let mut menu = Self::new(what, rect.min, Pos2::ZERO);
                menu.search = fields::number(kind, field)?.to_string();
                menu
            }
            Looks::Fed(..) | Looks::Button => return None,
        })
    }

    /// What was asked for, and whether the menu stays open.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        copied: usize,
        words: Option<Words>,
    ) -> (Option<Ask>, bool) {
        if let What::Write {
            field,
            size,
            letters,
            ..
        } = self.what
        {
            return self.write(ctx, field, size, letters);
        }
        let mut ask = None;
        let node = |id| graph::node(words?.story, id).map(|node| &node.kind);
        let area = egui::Area::new(Id::unique("story menu"))
            .kind(UiKind::Menu)
            .order(Order::Foreground)
            .fixed_pos(self.window)
            .default_size(egui::vec2(420.0, 760.0))
            .constrain(true)
            .fade_in(false)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| match self.what {
                    What::Add { from } => self.offers(ui, from, copied, words, &mut ask),
                    What::Boxes { only } => boxes(ui, copied, words.zip(only), &mut ask),
                    What::Group(id) => group(ui, words, id, &mut ask),
                    What::Note(id) => {
                        ui.set_width(220.0);
                        item(ui, "Delete the note", "Del", &mut ask, || {
                            Ask::DeleteNote(id)
                        });
                    }
                    What::Line(line) => {
                        ui.set_width(200.0);
                        item(ui, "Take away this line", "Del", &mut ask, || {
                            Ask::Disconnect(line)
                        });
                    }
                    What::Join { .. } => joins(ui, &mut ask),
                    What::Pick { id, field } => {
                        if let Some((words, kind)) = words.zip(node(id)) {
                            self.list(ui, words, kind, field, &mut ask);
                        }
                    }
                    What::Slot { id, at } => {
                        if let Some((words, kind)) = words.zip(node(id)) {
                            slot(ui, words, (id, at), kind, &mut ask);
                        }
                    }
                    What::Same { id, at, .. } => {
                        if let Some((words, kind)) = words.zip(node(id)) {
                            same(ui, words, (id, at), kind, &mut ask);
                        }
                    }
                    What::Write { .. } => {}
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

    /// A number is written right where it stands. Enter or a click elsewhere
    /// takes it, Escape does not.
    fn write(
        &mut self,
        ctx: &egui::Context,
        field: Field,
        size: egui::Vec2,
        letters: f32,
    ) -> (Option<Ask>, bool) {
        let number = self.search.trim().parse::<i64>().ok();
        let range = fields::range(field);
        let fits = number.is_some_and(|number| range.contains(&number));
        let area = egui::Area::new(Id::unique("story number"))
            .order(Order::Foreground)
            .fixed_pos(self.window)
            .fade_in(false)
            .show(ctx, |ui| {
                let color = if fits {
                    Color32::WHITE
                } else {
                    interface::skin::PROBLEM
                };
                let edit = egui::TextEdit::singleline(&mut self.search)
                    .font(FontId::proportional(letters.max(12.0)))
                    .text_color(color)
                    .margin(egui::vec2(4.0, 0.0))
                    .min_size(size)
                    .align(egui::Align2::LEFT_CENTER)
                    .desired_width(size.x.max(60.0) - 8.0);
                let mut edit = edit.show(ui);
                if self.frames < 2 {
                    edit.response.request_focus();
                    // So that typing replaces it.
                    let all = egui::text::CCursorRange::select_all(&edit.galley);
                    edit.state.cursor.set_char_range(Some(all));
                    edit.state.store(ui.ctx(), edit.response.id);
                }
                if !fits {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.label(format!(
                            "A number from {} to {}",
                            range.start(),
                            range.end()
                        ));
                    });
                }
            });
        let rect = area.response.rect;
        let (elsewhere, enter, left) = ctx.input(|i| {
            let at = i.pointer.interact_pos();
            (
                i.pointer.any_pressed() && at.is_some_and(|at| !rect.contains(at)),
                i.key_pressed(Key::Enter) || i.key_pressed(Key::Tab),
                i.key_pressed(Key::Escape),
            )
        });
        self.frames += 1;
        if left {
            return (None, false);
        }
        let done = enter || elsewhere && self.frames > 1;
        if done && fits {
            return (number.map(Ask::Write), false);
        }
        (None, !elsewhere || self.frames <= 1)
    }

    /// The field to search in, and where the keys have moved the mark to.
    /// Returns whether it moved, and whether Enter was pressed.
    fn searching(&mut self, ui: &mut Ui, hint: &str) -> (bool, bool) {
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
            .hint_text(hint)
            .desired_width(f32::INFINITY);
        let field = ui.add(field);
        if self.frames < 2 {
            field.request_focus();
        }
        if field.changed() {
            self.marked = 0;
        }
        if down {
            self.marked += 1;
        }
        if up {
            self.marked = self.marked.saturating_sub(1);
        }
        (up || down, enter)
    }

    /// What can be chosen in a field.
    fn list(
        &mut self,
        ui: &mut Ui,
        words: Words,
        kind: &Kind,
        field: Field,
        ask: &mut Option<Ask>,
    ) {
        let all = fields::choices(words, kind, field);
        let now = fields::chosen(kind, field);
        ui.set_width(300.0);
        let (moved, enter) = if all.len() > 8 {
            self.searching(ui, "Type to search, Enter to choose")
        } else {
            (false, false)
        };
        let found = find(&all, &self.search);
        self.marked = self.marked.min(found.len().saturating_sub(1));
        if enter {
            *ask = found
                .get(self.marked)
                .map(|thing| Ask::Choose(thing.key.clone()));
        }
        if all.is_empty() {
            ui.weak(match field {
                Field::Slot(SlotAt::Variable) => {
                    "The story has no variables yet. Add one under \"Story\"."
                }
                Field::Which => "There is none yet.",
                _ => "There is nothing to choose.",
            });
        } else if found.is_empty() {
            ui.weak("Nothing is called like that.");
        }
        ui.spacing_mut().item_spacing.y = 1.0;
        // Numbers are how the editor keeps them, and say nothing to a person.
        let keys = matches!(field, Field::Slot(_) | Field::Thing);
        // As long as there is room, so that it does not cover the field.
        let room = ui.ctx().content_rect().bottom() - ui.cursor().top() - 14.0;
        egui::ScrollArea::vertical()
            .max_height(room.clamp(160.0, 420.0))
            .show(ui, |ui| {
                for (index, thing) in found.iter().enumerate() {
                    let size = egui::vec2(ui.available_width(), 24.0);
                    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
                    // For tests: where it is.
                    ui.data_mut(|d| d.insert_temp(row_id(&thing.key), rect));
                    let marked = index == self.marked && all.len() > 8;
                    let is_now = now.as_ref() == Some(&thing.key);
                    let painter = ui.painter();
                    if response.hovered() || marked {
                        painter.rect_filled(rect, 4.0, ui.visuals().selection.bg_fill);
                    }
                    if is_now {
                        let at = rect.left_center() + egui::vec2(7.0, 0.0);
                        painter.circle_filled(at, 3.0, crate::workspace::CHOSEN);
                    }
                    let name = painter.text(
                        rect.left_center() + egui::vec2(16.0, 0.0),
                        Align2::LEFT_CENTER,
                        &thing.label,
                        FontId::proportional(13.5),
                        Color32::WHITE,
                    );
                    let about = match (keys && !thing.key.is_empty(), thing.about.as_str()) {
                        (true, "") => thing.key.clone(),
                        (true, about) => format!("{}, {about}", thing.key),
                        (false, about) => about.to_owned(),
                    };
                    let font = FontId::proportional(11.0);
                    let gray = Color32::from_gray(150);
                    let room = rect.right() - name.right() - 16.0;
                    let about = super::paint::elided(painter, &about, font, gray, room.max(10.0));
                    let at = egui::pos2(name.right() + 10.0, rect.center().y);
                    let at = at - egui::vec2(0.0, about.size().y * 0.5);
                    painter.galley(at, about, gray);
                    if marked && moved {
                        response.scroll_to_me(None);
                    }
                    if response.clicked() {
                        *ask = Some(Ask::Choose(thing.key.clone()));
                    }
                }
            });
    }

    fn offers(
        &mut self,
        ui: &mut Ui,
        from: Option<End>,
        copied: usize,
        words: Option<Words>,
        ask: &mut Option<Ask>,
    ) {
        ui.set_width(400.0);
        let (moved, enter) = self.searching(ui, "Type to search, Enter to add");
        let mut offers = graph::search(&self.search);
        if let Some(words) = words {
            let wanted = graph::wanted(words.story, from);
            offers.retain(|offer| graph::fits(offer, wanted, words.story));
            if let Wanted::Gives { type_, constant } = wanted {
                let what = if constant {
                    "that is chosen in a box"
                } else {
                    ""
                };
                let words = format!("Gives {type_} {what}");
                ui.label(RichText::new(words.trim()).color(type_color(type_)));
            }
        }
        // Every group once, beginning with that of the best.
        let groups: Vec<_> = offers.iter().map(|offer| offer.group).collect();
        offers.sort_by_key(|offer| groups.iter().position(|group| *group == offer.group));
        let own = words.map_or_else(Vec::new, |words| own_rows(words, from, &self.search));
        let many = offers.len() + own.len();
        self.marked = self.marked.min(many.saturating_sub(1));
        if enter {
            let offer = offers.get(self.marked).map(|offer| Ask::Add(offer.name));
            let own = || Some(own.get(self.marked.checked_sub(offers.len())?)?.ask.clone());
            *ask = offer.or_else(own);
        }
        if many == 0 {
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
                    if index == self.marked && moved {
                        row.scroll_to_me(None);
                    }
                    if row.clicked() {
                        *ask = Some(Ask::Add(offer.name));
                    }
                }
                for (index, own) in (offers.len()..).zip(&own) {
                    if index == offers.len() {
                        ui.add_space(5.0);
                        let words = RichText::new(own.group).small().strong();
                        ui.label(words.color(Color32::from_gray(170)));
                    }
                    let look = (own.color, own.label.as_str(), own.about.as_str());
                    let row = line(ui, &own.label, look, index == self.marked);
                    if row.hovered() && ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO) {
                        self.marked = index;
                    }
                    if index == self.marked && moved {
                        row.scroll_to_me(None);
                    }
                    if row.clicked() {
                        *ask = Some(own.ask.clone());
                    }
                }
            });
        if from.is_none() && self.search.is_empty() {
            ui.separator();
            item(ui, "A note: free text", "", ask, || Ask::AddNote);
        }
        if copied > 0 && from.is_none() && self.search.is_empty() {
            ui.separator();
            let text = format!("Paste {copied} copied");
            item(ui, &text, "Ctrl+V", ask, || Ask::Paste);
        }
    }
}

/// What can be added besides the boxes that there are in every story: the
/// pieces, or in a piece its inputs.
struct Own {
    group: &'static str,
    label: String,
    about: String,
    color: Color32,
    ask: Ask,
}

fn own_rows(words: Words, from: Option<End>, search: &str) -> Vec<Own> {
    let wanted = graph::wanted(words.story, from);
    let search: Vec<String> = search.split_whitespace().map(str::to_lowercase).collect();
    let found = |name: &str, more: &str| {
        let all = format!("{name} {more}").to_lowercase();
        search.iter().all(|word| all.contains(word))
    };
    let mut rows = Vec::new();
    let here = words.facts.piece_of(words.story);
    for input in here.into_iter().flat_map(|piece| &piece.inputs) {
        let fits = match wanted {
            Wanted::Anything => true,
            Wanted::Gives { type_, .. } => type_ == input.takes,
            Wanted::Step | Wanted::Takes { .. } => false,
        };
        if fits && found(&input.name, "input") {
            rows.push(Own {
                group: "Inputs of this piece",
                label: input.name.clone(),
                about: format!("Gives {} that a story puts in.", input.takes),
                color: type_color(input.takes),
                ask: Ask::AddInput(input.id),
            });
        }
    }
    let step = matches!(wanted, Wanted::Anything | Wanted::Step);
    for piece in words.facts.pieces.iter().filter(|_| step) {
        let itself = here.is_some_and(|here| here.key == piece.key);
        if !itself && found(&piece.name, &format!("{} piece", piece.key)) {
            rows.push(Own {
                group: "Pieces",
                label: piece.name.clone(),
                about: "A piece that several stories can use.".to_owned(),
                color: color(graph::Group::Pieces),
                ask: Ask::AddPiece(piece.key.clone()),
            });
        }
    }
    // The inputs first, then the pieces, each under its own title.
    if rows.iter().any(|row| row.group != rows[0].group) {
        for row in &mut rows {
            if row.group == "Pieces" {
                row.about = "Another piece, used in this one.".to_owned();
            }
        }
    }
    rows
}

/// An offer: its colour, its name, and a line about it.
fn row(ui: &mut Ui, offer: &Offer, marked: bool) -> egui::Response {
    let of = offer.gives().map_or(color(offer.group), type_color);
    let look = (of, offer.label, offer.about);
    line(ui, offer.name, look, marked)
}

fn line(
    ui: &mut Ui,
    name: &str,
    (of, label, about): (Color32, &str, &str),
    marked: bool,
) -> egui::Response {
    let size = egui::vec2(ui.available_width(), 34.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    // For tests: where it is.
    ui.data_mut(|d| d.insert_temp(row_id(name), rect));
    let painter = ui.painter();
    if marked {
        painter.rect_filled(rect, 4.0, ui.visuals().selection.bg_fill);
    }
    let square =
        Rect::from_center_size(rect.left_center() + egui::vec2(13.0, 0.0), [10.0; 2].into());
    painter.rect_filled(square, 3.0, of);
    painter.text(
        rect.left_top() + egui::vec2(28.0, 3.0),
        Align2::LEFT_TOP,
        label,
        FontId::proportional(13.5),
        Color32::WHITE,
    );
    painter.text(
        rect.left_bottom() + egui::vec2(28.0, -3.0),
        Align2::LEFT_BOTTOM,
        about,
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
    let button = ui.add(button);
    // For tests: where it is.
    ui.data_mut(|d| d.insert_temp(row_id(text), button.rect));
    if button.clicked() {
        *ask = Some(what());
    }
}

/// What can be done with a group.
fn group(ui: &mut Ui, words: Option<Words>, id: u32, ask: &mut Option<Ask>) {
    ui.set_width(260.0);
    let mut groups = words.into_iter().flat_map(|w| &w.story.canvas.groups);
    let folded = groups.any(|group| group.id == id && group.folded);
    let fold = if folded { "Unfold it" } else { "Fold it" };
    item(ui, fold, "", ask, || Ask::Fold(id));
    item(ui, "Choose its boxes", "", ask, || Ask::ChooseGroup(id));
    ui.separator();
    item(ui, "Delete the group, keep its boxes", "Del", ask, || {
        Ask::Ungroup(id)
    });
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

/// What can be done with what is in a slot.
fn slot(ui: &mut Ui, words: Words, (id, at): (NodeId, SlotAt), kind: &Kind, ask: &mut Option<Ask>) {
    ui.set_width(260.0);
    let used = kind.slot(at);
    let used = used.and_then(|slot| super::inspector::sought_in(words.story, &slot));
    if let Some(sought) = used {
        item(ui, "Where is this used?", "", ask, || {
            Ask::Used(sought.clone())
        });
    }
    let Some(from) = graph::fed(kind, at) else {
        let can = !words.story.same_written(id, at).is_empty();
        ui.add_enabled_ui(can, |ui| {
            item(ui, "Turn into a box", "", ask, || Ask::TurnIntoBox);
        });
        if !can {
            ui.weak("What is written here cannot be a box.");
        }
        return;
    };
    let value = graph::node(words.story, from);
    item(ui, "Show the box that feeds it", "", ask, || Ask::Go(from));
    if value.is_some_and(|node| node.kind.is_constant()) {
        item(ui, "Write into the slot", "", ask, || Ask::WriteIn);
    }
    item(ui, "Take away the line", "Del", ask, || {
        Ask::Disconnect(Wire::Value(id, at))
    });
}

/// The question when the same is written in several slots.
fn same(ui: &mut Ui, words: Words, (id, at): (NodeId, SlotAt), kind: &Kind, ask: &mut Option<Ask>) {
    ui.set_width(330.0);
    let slots = words.story.same_written(id, at);
    let what = kind.slot(at).map(|slot| words.plain().slot(&slot));
    let what = what.unwrap_or_default();
    ui.strong(format!("{what} is written in {} slots.", slots.len()));
    ui.weak("Which of them does the new box feed?");
    ui.add_space(4.0);
    let all = format!("All {}", slots.len());
    for (key, name, all) in [("one", "Only this one", false), ("all", all.as_str(), true)] {
        let button = egui::Button::new(RichText::new(name).size(15.0));
        let button = ui.add(button.min_size(egui::vec2(ui.available_width(), 28.0)));
        // For tests: where it is.
        ui.data_mut(|d| d.insert_temp(row_id(key), button.rect));
        if button.clicked() {
            *ask = Some(Ask::Same(all));
        }
    }
    let mut boxes: Vec<NodeId> = slots.iter().map(|(id, _)| *id).collect();
    boxes.dedup();
    for id in boxes.iter().take(8) {
        if let Some(node) = graph::node(words.story, *id) {
            let label = graph::offer(&node.kind).label;
            ui.weak(format!("{label} {id}"));
        }
    }
}

fn boxes(ui: &mut Ui, copied: usize, only: Option<(Words, NodeId)>, ask: &mut Option<Ask>) {
    ui.set_width(220.0);
    let writes = only.is_some_and(|(words, id)| {
        let node = graph::node(words.story, id);
        node.is_some_and(|node| node.kind.is_constant()) && !words.story.fed_from(id).is_empty()
    });
    let kind = only.and_then(|(words, id)| graph::node(words.story, id));
    let kind = kind.map(|node| &node.kind);
    if let Some(Kind::Piece { piece, .. }) = kind {
        item(ui, "Open the piece", "", ask, || {
            Ask::OpenPiece(piece.clone())
        });
    }
    if let Some(sought) = kind.and_then(super::inspector::sought_by) {
        item(ui, "Where is this used?", "", ask, || {
            Ask::Used(sought.clone())
        });
    }
    if writes {
        item(ui, "Write into its slots", "", ask, || Ask::WriteInAll);
        ui.separator();
    }
    item(ui, "Copy", "Ctrl+C", ask, || Ask::Copy);
    item(ui, "Cut", "Ctrl+X", ask, || Ask::Cut);
    if copied > 0 {
        item(ui, "Paste", "Ctrl+V", ask, || Ask::Paste);
    }
    item(ui, "Duplicate", "Ctrl+D", ask, || Ask::Duplicate);
    ui.separator();
    item(ui, "Make a group", "Ctrl+G", ask, || Ask::Group);
    item(ui, "Make a piece of it...", "", ask, || Ask::CutOut);
    ui.separator();
    item(ui, "Take away its lines", "", ask, || Ask::Isolate);
    item(ui, "Show it closely", "Shift+F", ask, || Ask::FrameChosen);
    ui.separator();
    item(ui, "Delete", "Del", ask, || Ask::Delete);
}
