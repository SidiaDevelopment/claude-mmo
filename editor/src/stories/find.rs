//! Searching in the open story or in all of them, and all places that use
//! something: a list of which each line leads to its place.

use std::hash::{DefaultHasher, Hash, Hasher};

use engine::egui::{self, Color32, Id, RichText, Ui};
use story::{HitAt, NodeId, SlotType, Sought, Usage};

use super::canvas::Extra;
use super::facts::label;
use super::fields;
use super::graph;
use super::library::{key_in, Entry, Library};
use super::words::{self, Words};
use crate::workspace::CHOSEN;

/// More are not shown: then the words are too common to be of use.
const MOST: usize = 300;

#[derive(Default)]
pub struct Finder {
    pub text: String,
    /// In all stories and pieces, not only in the open one.
    pub all: bool,
    /// The field wants the keyboard.
    pub focus: bool,
    /// The places that use this are shown, not what was searched.
    pub used: Option<Sought>,
    found: Vec<Row>,
    /// For what they were found.
    of: Option<u64>,
}

/// A line of the results.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// The entry it is in.
    pub key: String,
    /// Which box, group or note it is.
    pub to: To,
    /// "Line 12", "the group".
    pub place: String,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum To {
    /// What is about the story as a whole.
    Story,
    Node(NodeId),
    Extra(Extra),
}

fn box_name(entry: &Entry, id: NodeId) -> String {
    let node = entry.story().and_then(|story| graph::node(story, id));
    let label = node.map_or("Box", |node| graph::offer(&node.kind).label);
    format!("{label} {id}")
}

/// All that has these words. `only`: just this entry.
pub fn searched(library: &Library, only: Option<&str>, text: &str) -> Vec<Row> {
    let here = |entry: &&Entry| only.is_none_or(|key| entry.key == key);
    let open = || library.entries.iter().filter(here);
    let stories = open().filter(|entry| !entry.is_piece());
    let stories = stories.filter_map(Entry::story);
    let pieces: Vec<&str> = open()
        .filter(|entry| entry.is_piece())
        .map(Entry::bare_key)
        .collect();
    let pieces = library
        .pieces()
        .filter(|p| pieces.contains(&p.key.as_str()));
    let hits = story::search(stories, pieces, &library.facts.titles, text);
    let rows = hits.into_iter().filter_map(|hit| {
        let key = key_in(&hit.file);
        let entry = library.entries.iter().find(|entry| entry.key == key)?;
        let (to, place) = match hit.at {
            HitAt::Node(id) => (To::Node(id), box_name(entry, id)),
            HitAt::Group(id) => (To::Extra(Extra::Group(id)), "Group".to_owned()),
            HitAt::Note(id) => (To::Extra(Extra::Note(id)), "Note".to_owned()),
            HitAt::Name => (To::Story, "Name".to_owned()),
            HitAt::Summary => (To::Story, "What it is about".to_owned()),
            HitAt::Line => (To::Story, "Storyline".to_owned()),
            HitAt::Var(_) => (To::Story, "Variable".to_owned()),
            HitAt::Input(_) => (To::Story, "Input".to_owned()),
        };
        Some(Row {
            key,
            to,
            place,
            text: words::short(&hit.text.replace('\n', " "), 160),
        })
    });
    rows.collect()
}

/// A place that uses something: "Flour for the baker, Take and give 11".
pub fn usage_label(library: &Library, usage: &Usage) -> String {
    let key = key_in(&usage.file);
    let entry = library.entries.iter().find(|entry| entry.key == key);
    let Some(entry) = entry else {
        return key;
    };
    match usage.node {
        Some(id) => format!("{}, {}", entry.name(), box_name(entry, id)),
        None => entry.name().to_owned(),
    }
}

pub fn used(library: &Library, sought: &Sought) -> Vec<Row> {
    let rows = library.where_used(sought).into_iter().filter_map(|usage| {
        let key = key_in(&usage.file);
        let entry = library.entries.iter().find(|entry| entry.key == key)?;
        let story = entry.story()?;
        let node = usage.node.and_then(|id| graph::node(story, id));
        let to = node.map_or(To::Story, |node| To::Node(node.id));
        let place = match (node, usage.input) {
            (Some(node), _) => box_name(entry, node.id),
            (None, Some(_)) => "What an input has at first".to_owned(),
            (None, None) => "About the whole story".to_owned(),
        };
        let words = Words {
            story,
            facts: &library.facts,
        };
        let text = node.map_or_else(String::new, |node| {
            let slot = usage.at.map(|at| slot_name(words, &node.kind, at));
            let brief = words::short(&words.brief(&node.kind), 120);
            match (slot, brief.as_str()) {
                (Some(slot), "") => slot,
                (Some(slot), brief) => format!("{slot}: {brief}"),
                (None, brief) => brief.to_owned(),
            }
        });
        Some(Row {
            key,
            to,
            place,
            text,
        })
    });
    rows.collect()
}

fn slot_name(words: Words, kind: &story::file::Kind, at: story::SlotAt) -> String {
    match (at, kind) {
        (story::SlotAt::Piece(i), story::file::Kind::Piece { piece, slots, .. }) => {
            let input = slots.get(i).map_or(0, |slot| slot.input);
            words.input_name(piece, input)
        }
        _ => fields::slot_name(kind, at),
    }
}

/// What is sought, as a person calls it.
pub fn sought_name(library: &Library, sought: &Sought) -> String {
    let facts = &library.facts;
    match sought {
        Sought::Thing(takes, key) => {
            let things = match takes {
                SlotType::Item => &facts.items,
                SlotType::Monster => &facts.monsters,
                SlotType::Person => &facts.who,
                SlotType::Area => &facts.areas,
                SlotType::Object => &facts.objects,
                SlotType::Place => &facts.places,
                _ => {
                    let story = facts.story(key);
                    return story.map_or(key.clone(), |story| story.name.clone());
                }
            };
            label(things, key).to_owned()
        }
        Sought::Var(story, id) => {
            let entry = library.entries.iter().find(|entry| entry.key == *story);
            let story = entry.and_then(Entry::story);
            let name = story.and_then(|story| super::vars::name(story, *id));
            format!("the variable \"{}\"", name.unwrap_or("?"))
        }
        Sought::Piece(key) => {
            let piece = facts.piece(key);
            piece.map_or(key.clone(), |piece| piece.name.clone())
        }
    }
}

impl Finder {
    /// The results, worked out again only when something has changed.
    fn rows(&mut self, library: &Library, open: &str) -> &[Row] {
        let mut hasher = DefaultHasher::new();
        (&self.text, self.all, open, library.generation).hash(&mut hasher);
        format!("{:?}", self.used).hash(&mut hasher);
        for entry in &library.entries {
            entry.history.as_ref().map(|h| h.revision).hash(&mut hasher);
        }
        let of = hasher.finish();
        if self.of != Some(of) {
            self.of = Some(of);
            self.found = match &self.used {
                Some(sought) => used(library, sought),
                None => searched(library, (!self.all).then_some(open), &self.text),
            };
        }
        &self.found
    }

    /// Returns the line that was clicked.
    pub fn show(&mut self, ui: &mut Ui, library: &Library, open: &str) -> Option<Row> {
        if let Some(sought) = &self.used {
            ui.horizontal(|ui| {
                ui.label("Where is this used:");
                let name = sought_name(library, sought);
                ui.label(RichText::new(name).strong().color(CHOSEN));
            });
            if ui.button("Search for words instead").clicked() {
                self.used = None;
                self.focus = true;
            }
        } else {
            let hint = "Words, names, or a kind of box";
            let edit = egui::TextEdit::singleline(&mut self.text)
                .id(Id::unique("story search"))
                .hint_text(hint)
                .desired_width(f32::INFINITY);
            let edit = ui.add(edit);
            if std::mem::take(&mut self.focus) {
                edit.request_focus();
            }
            ui.horizontal(|ui| {
                ui.radio_value(&mut self.all, false, "In this story")
                    .on_hover_text("Ctrl+F");
                ui.radio_value(&mut self.all, true, "In all stories and pieces")
                    .on_hover_text("Ctrl+Shift+F");
            });
        }
        ui.separator();
        let nothing = self.used.is_none() && self.text.trim().is_empty();
        let asked = self.used.is_some();
        let rows = self.rows(library, open);
        ui.weak(match rows.len() {
            _ if nothing => "Write something above.".to_owned(),
            0 if asked => "Nowhere.".to_owned(),
            0 => "Nothing has these words.".to_owned(),
            1 => "1 place".to_owned(),
            many => format!("{many} places"),
        });
        let mut clicked = None;
        egui::ScrollArea::vertical()
            .id_salt("story results")
            .auto_shrink(false)
            .show(ui, |ui| {
                let mut file = None;
                for (index, row) in rows.iter().take(MOST).enumerate() {
                    if file != Some(&row.key) {
                        file = Some(&row.key);
                        let entry = library.entries.iter().find(|entry| entry.key == row.key);
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(entry.map_or("", Entry::name)).strong());
                            if entry.is_some_and(Entry::is_piece) {
                                ui.weak("piece");
                            }
                        });
                    }
                    let mut job = egui::text::LayoutJob::default();
                    let font = egui::FontId::proportional(12.5);
                    let place = egui::TextFormat::simple(font.clone(), CHOSEN);
                    let gray = egui::TextFormat::simple(font, Color32::from_gray(205));
                    job.append(&row.place, 0.0, place);
                    job.append(&row.text, 10.0, gray);
                    let button = egui::Button::selectable(false, job).wrap();
                    let button = ui.add(button);
                    ui.data_mut(|d| d.insert_temp(row_id(index), button.rect));
                    if button.clicked() {
                        clicked = Some(row.clone());
                    }
                }
                if rows.len() > MOST {
                    ui.weak(format!("Only the first {MOST} are shown."));
                }
            });
        clicked
    }
}

/// For tests: where a result is.
pub fn row_id(index: usize) -> Id {
    Id::unique(("story result", index))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stories::testing::Folder;

    #[test]
    fn words_are_found_here_and_everywhere() {
        let folder = Folder::new("find");
        let library = folder.library();
        let here = searched(&library, Some("wolves_at_the_gate"), "wolf pelt");
        assert!(!here.is_empty());
        assert!(here.iter().all(|row| row.key == "wolves_at_the_gate"));
        let all = searched(&library, None, "wolf pelt");
        assert!(all.len() > here.len());
        assert!(searched(&library, None, "  ").is_empty());
        let piece = searched(&library, Some("pieces/pay_for_it"), "brought");
        assert!(!piece.is_empty());
    }

    #[test]
    fn a_piece_and_an_item_are_found_where_they_are_used() {
        let folder = Folder::new("used");
        let library = folder.library();
        let piece = used(&library, &Sought::Piece("pay_for_it".into()));
        let keys: Vec<&str> = piece.iter().map(|row| row.key.as_str()).collect();
        assert_eq!(keys, ["flour_for_the_baker", "the_scarred_pelt"]);
        assert!(piece.iter().all(|row| matches!(row.to, To::Node(_))));
        let flour = Sought::Thing(SlotType::Item, "flour_sack".into());
        assert_eq!(sought_name(&library, &flour), "Sack of Flour");
        let flour = used(&library, &flour);
        assert!(flour.iter().any(|row| row.key == "flour_for_the_baker"));
        let input = flour.iter().find(|row| row.key == "pieces/pay_for_it");
        assert_eq!(input.map(|row| row.to), Some(To::Story));
    }
}
