//! The controls that the side of the window is made of.

use std::hash::Hash;

use engine::egui::{
    self,
    text::{CCursor, CCursorRange},
    Color32, ComboBox, DragValue, PopupCloseBehavior, RichText, Stroke, Ui,
};
use engine::egui::{text_edit::TextEditState, Id};
use interface::skin;
use story::file::Var;
use story::NodeId;

use super::facts::{find, Thing};
use super::graph::{box_mark, var_mark};

/// How wide the names of the fields are, as in the other workspaces.
pub const LABEL: f32 = 96.0;

/// A part of the side with a title that folds it away.
pub fn card(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) {
    ui.add_space(8.0);
    egui::Frame::new()
        .fill(Color32::from_gray(33))
        .stroke(Stroke::new(1.0, Color32::from_gray(52)))
        .corner_radius(6.0)
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let words = RichText::new(title).strong().color(Color32::from_gray(225));
            egui::CollapsingHeader::new(words)
                .id_salt(("story card", title))
                .default_open(true)
                .show_unindented(ui, |ui| {
                    ui.add_space(4.0);
                    body(ui);
                });
        });
}

/// One of several of the same sort inside of a card.
pub fn inner(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(Color32::from_gray(26))
        .corner_radius(4.0)
        .inner_margin(egui::Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(ui);
        });
}

/// A name, and its field to the right of it.
pub fn field<R>(ui: &mut Ui, name: &str, body: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal(|ui| {
        let start = ui.cursor().left();
        ui.label(name);
        ui.add_space((start + LABEL - ui.cursor().left()).max(0.0));
        body(ui)
    })
    .inner
}

/// Chooses one of the things of the game, by typing or from the list. `more`:
/// what can be chosen besides, as key and name.
pub fn pick(
    ui: &mut Ui,
    salt: impl Hash,
    current: &mut String,
    things: &[Thing],
    more: &[(&str, &str)],
) -> bool {
    let mut changed = false;
    let salt = ui.scope_id().with(("pick", hash(&salt)));
    let search = salt.with("search");
    let known = things.iter().find(|thing| thing.key == *current);
    let special = more.iter().find(|(key, _)| key == current);
    let shown = match (special, known) {
        (Some((_, name)), _) => RichText::new(*name),
        (None, Some(thing)) => RichText::new(format!("{}  ({})", thing.label, thing.key)),
        (None, None) if current.is_empty() => RichText::new("choose one").color(skin::PROBLEM),
        (None, None) => RichText::new(format!("{current} is unknown")).color(skin::PROBLEM),
    };
    ComboBox::from_id_salt(salt)
        .selected_text(shown)
        .width(ui.available_width().min(290.0))
        .height(420.0)
        .truncate()
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            ui.set_min_width(280.0);
            let mut text: String = ui.data(|d| d.get_temp(search)).unwrap_or_default();
            let edit = egui::TextEdit::singleline(&mut text)
                .hint_text("Type to search")
                .desired_width(f32::INFINITY);
            let edit = ui.add(edit);
            if ui.memory(|m| m.focused().is_none()) {
                edit.request_focus();
            }
            let mut chosen = None;
            if text.is_empty() {
                for (key, name) in more {
                    if ui.selectable_label(current == key, *name).clicked() {
                        chosen = Some((*key).to_owned());
                    }
                }
            }
            let found = find(things, &text);
            if found.is_empty() {
                ui.weak("Nothing is called like that.");
            }
            for thing in &found {
                ui.horizontal(|ui| {
                    let label = ui.selectable_label(thing.key == *current, &thing.label);
                    let about = match thing.about.as_str() {
                        "" => thing.key.clone(),
                        about => format!("{}, {about}", thing.key),
                    };
                    ui.weak(RichText::new(about).small());
                    if label.clicked() {
                        chosen = Some(thing.key.clone());
                    }
                });
            }
            if ui.input(|i| i.key_pressed(egui::Key::Enter)) && !text.is_empty() {
                chosen = found.first().map(|thing| thing.key.clone());
            }
            if let Some(key) = chosen {
                text.clear();
                changed = key != *current;
                *current = key;
                ui.close();
            }
            ui.data_mut(|d| d.insert_temp(search, text));
        });
    changed
}

fn hash(value: &impl Hash) -> u64 {
    use std::hash::{DefaultHasher, Hasher};
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

/// Chooses one of a few values. True if another one was chosen.
pub fn one_of<T: PartialEq + Clone>(
    ui: &mut Ui,
    salt: impl Hash,
    width: f32,
    current: &mut T,
    values: &[(T, String)],
    unknown: &str,
) -> bool {
    let shown = values.iter().find(|(value, _)| value == current);
    let shown = match shown {
        Some((_, name)) => RichText::new(name),
        None => RichText::new(unknown).color(skin::PROBLEM),
    };
    let mut changed = false;
    ComboBox::from_id_salt(hash(&salt))
        .selected_text(shown)
        .width(width)
        .truncate()
        .show_ui(ui, |ui| {
            for (value, name) in values {
                let is = value == current;
                if ui.selectable_label(is, name).clicked() && !is {
                    *current = value.clone();
                    changed = true;
                }
            }
        });
    changed
}

/// A number. One that is there already stays as it is, even if it is outside
/// of the range: looking at a story must not change it.
pub fn number<N: egui::emath::Numeric>(
    ui: &mut Ui,
    value: &mut N,
    range: std::ops::RangeInclusive<N>,
) -> egui::Response {
    let speed = 0.1;
    let field = DragValue::new(value)
        .range(range)
        .speed(speed)
        .clamp_existing_to_range(false);
    ui.add(field)
}

/// What is done to one of a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Up(usize),
    Down(usize),
    Remove(usize),
}

impl Move {
    pub fn apply<T>(self, list: &mut Vec<T>) {
        match self {
            Self::Up(i) if i > 0 && i < list.len() => list.swap(i, i - 1),
            Self::Down(i) if i + 1 < list.len() => list.swap(i, i + 1),
            Self::Remove(i) if i < list.len() => {
                list.remove(i);
            }
            _ => {}
        }
    }
}

/// The small buttons at the right end of one of a list.
pub fn tools(ui: &mut Ui, index: usize, len: usize, wish: &mut Option<Move>) {
    tools_for(ui, index, len, true, wish);
}

/// The same for one that maybe cannot be removed.
pub fn tools_for(ui: &mut Ui, index: usize, len: usize, can_go: bool, wish: &mut Option<Move>) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        let remove = ui.add_enabled(can_go, egui::Button::new("X").small());
        if remove.on_hover_text("Remove").clicked() {
            *wish = Some(Move::Remove(index));
        }
        let down = egui::Button::new("\u{23f7}").small();
        if ui
            .add_enabled(index + 1 < len, down)
            .on_hover_text("Further down")
            .clicked()
        {
            *wish = Some(Move::Down(index));
        }
        let up = egui::Button::new("\u{23f6}").small();
        if ui
            .add_enabled(index > 0, up)
            .on_hover_text("Further up")
            .clicked()
        {
            *wish = Some(Move::Up(index));
        }
    });
}

/// What can be filled into a text besides the name of the player.
#[derive(Clone, Copy)]
pub struct Fill<'a> {
    pub vars: &'a [Var],
    /// The boxes that give a number, and what each says.
    pub boxes: &'a [(NodeId, String)],
}

/// A text that the player reads, with buttons for what is filled in.
pub fn text(ui: &mut Ui, salt: impl Hash, text: &mut String, fill: Fill, focus: bool, hint: &str) {
    let id = Id::unique(("story text", hash(&salt)));
    let edit = egui::TextEdit::multiline(text)
        .id(id)
        .hint_text(hint.to_owned())
        .desired_rows(2)
        .desired_width(f32::INFINITY);
    let edit = ui.add(edit);
    if focus {
        edit.request_focus();
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(4.0, 3.0);
        ui.weak("insert");
        let mut insert = |ui: &mut Ui, name: &str, mark: String, about: &str| {
            if ui.small_button(name).on_hover_text(about).clicked() {
                let mut state = TextEditState::load(ui.ctx(), id).unwrap_or_default();
                let end = text.chars().count();
                let range = state.cursor.char_range();
                let at = range.map_or(end, |range| usize::from(range.primary.index).min(end));
                let after = insert_at(text, at, &mark);
                let cursor = CCursorRange::one(CCursor::new(after));
                state.cursor.set_char_range(Some(cursor));
                state.store(ui.ctx(), id);
                ui.memory_mut(|m| m.request_focus(id));
            }
        };
        let about = "The name of the player's character";
        insert(ui, "player's name", "{player}".to_owned(), about);
        for var in fill.vars {
            let about = "The number that the story remembers under this name";
            insert(ui, &var.name, var_mark(var.id), about);
        }
        if !fill.boxes.is_empty() {
            ui.menu_button("a value", |ui| {
                ui.weak("The number that one of these boxes gives");
                for (id, says) in fill.boxes {
                    insert(ui, says, box_mark(*id), &format!("Box {id}"));
                }
            });
        }
    });
}

/// Puts something into a text before the letter `at`, and returns the place
/// after it.
fn insert_at(text: &mut String, at: usize, what: &str) -> usize {
    let byte = text.char_indices().nth(at).map_or(text.len(), |(i, _)| i);
    text.insert_str(byte, what);
    at + what.chars().count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_go_where_the_cursor_is() {
        let mut text = "Grüß dich!".to_owned();
        assert_eq!(insert_at(&mut text, 4, " {player}"), 13);
        assert_eq!(text, "Grüß {player} dich!");
        insert_at(&mut text, 999, "?");
        assert!(text.ends_with("!?"));
    }

    #[test]
    fn lists_are_put_in_order() {
        let mut list = vec![1, 2, 3];
        Move::Up(2).apply(&mut list);
        Move::Up(0).apply(&mut list);
        Move::Down(2).apply(&mut list);
        assert_eq!(list, [1, 3, 2]);
        Move::Remove(0).apply(&mut list);
        Move::Remove(7).apply(&mut list);
        assert_eq!(list, [3, 2]);
    }
}
