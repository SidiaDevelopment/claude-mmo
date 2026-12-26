//! What all quests give, as a table in which plain numbers can be changed, and
//! the way to a spreadsheet and back.

use std::path::PathBuf;

use engine::egui::{self, Align2, Color32, DragValue, FontId, Id, Rect, RichText, Sense, Ui};
use engine::egui::{pos2, vec2};
use interface::skin;
use story::{
    line_sums, rewards_from_csv, rewards_table, rewards_to_csv, Cell, LineSum, NodeId, RewardRow,
    SlotAt,
};

use super::library::Library;
use crate::workspace::CHOSEN;

const ROW: f32 = 34.0;
/// Quest, level, box, gold, experience, items.
const COLUMNS: [(&str, f32); 6] = [
    ("Quest", 290.0),
    ("Level", 120.0),
    ("Box", 80.0),
    ("Gold", 340.0),
    ("Experience", 210.0),
    ("Items", 500.0),
];

/// A number of the table that is being changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    Level(String),
    Cell(String, NodeId, SlotAt),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Asked {
    /// Show the quest, or this box of it.
    Open(String, Option<NodeId>),
    Level(String, u32),
    Reward(String, (NodeId, SlotAt), i64),
    Out,
    In,
    SaveAll,
}

pub struct Table {
    /// The file for a spreadsheet.
    pub path: String,
    /// What a table that was read says about why it is not taken.
    pub refused: Vec<String>,
    /// A number that is dragged or typed, and not written into the story yet.
    change: Option<(Place, i64)>,
}

impl Default for Table {
    fn default() -> Self {
        let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
        let folder = home.map(|home| home.join("Documents"));
        let folder = folder.filter(|folder| folder.is_dir()).unwrap_or_default();
        Self {
            path: folder.join("rewards.csv").display().to_string(),
            refused: Vec::new(),
            change: None,
        }
    }
}

/// Writes the table into a file.
pub fn write_out(library: &Library, path: &str) -> Result<(), String> {
    let rows = rewards_table(library.stories(), &library.names, &library.facts.titles);
    // With the mark by which spreadsheets know the letters.
    let text = format!("\u{feff}{}", rewards_to_csv(&rows));
    std::fs::write(path.trim(), text).map_err(|error| format!("{path}: {error}"))
}

/// Takes the changes of a table over, as one step. How many stories were
/// changed; Err: everything that does not fit, and nothing is changed.
pub fn read_in(library: &mut Library, path: &str) -> Result<usize, Vec<String>> {
    let text = std::fs::read(path.trim()).map_err(|error| vec![format!("{path}: {error}")])?;
    let text = String::from_utf8(text).map_err(|_| {
        vec![format!(
            "{path}: it is not written as UTF-8. Save it as \"CSV UTF-8\"."
        )]
    })?;
    let edits = rewards_from_csv(
        &text,
        library.stories(),
        &library.names,
        &library.facts.titles,
    )?;
    Ok(library.change_all(edits))
}

fn both_ends([least, most]: [i64; 2]) -> String {
    if least == most {
        most.to_string()
    } else {
        format!("{least} to {most}")
    }
}

/// "3 x Wolf Pelt, 1 x Iron Helm".
fn items_of(library: &Library, sum: &LineSum) -> String {
    let items = sum.items.iter().map(|(key, count)| {
        let name = super::facts::label(&library.facts.items, key);
        format!("{count} x {name}")
    });
    items.collect::<Vec<_>>().join(", ")
}

/// The left edges of the columns, and the right one of the last.
fn edges(left: f32, width: f32) -> [f32; 7] {
    let all: f32 = COLUMNS.iter().map(|(_, width)| width).sum();
    let scale = (width / all).min(1.25);
    let mut edges = [left; 7];
    for (i, (_, width)) in COLUMNS.iter().enumerate() {
        edges[i + 1] = edges[i] + width * scale;
    }
    edges
}

/// For tests: where a number of the table is.
pub fn cell_id(place: &Place) -> Id {
    Id::unique(("reward cell", format!("{place:?}")))
}

impl Table {
    pub fn show(&mut self, ui: &mut Ui, library: &Library) -> Option<Asked> {
        let mut asked = None;
        let rows = rewards_table(library.stories(), &library.names, &library.facts.titles);
        self.top(ui, library, &mut asked);
        let frame = egui::Frame::new().inner_margin(egui::Margin::symmetric(16, 4));
        frame.show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("rewards")
                .auto_shrink(false)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let edges = edges(ui.cursor().left(), ui.available_width() - 12.0);
                    header(ui, &edges);
                    let sums = line_sums(&rows);
                    let mut sums = sums.iter();
                    for line in rows.chunk_by(|a, b| a.line == b.line) {
                        title(ui, &line[0].line);
                        let mut before = "";
                        let mut quests = 0;
                        for row in line {
                            let first = row.story != before;
                            before = &row.story;
                            quests += usize::from(first);
                            self.row(ui, &edges, row, first, quests % 2 == 1, &mut asked);
                        }
                        if let Some(sum) = sums.next() {
                            total(ui, &edges, sum, &items_of(library, sum));
                        }
                        ui.add_space(16.0);
                    }
                    if rows.is_empty() {
                        ui.weak("There is no quest yet.");
                    }
                });
        });
        // Written into the story once the hand is off it: one step to undo.
        let busy = ui.input(|i| i.pointer.any_down());
        if let Some((place, number)) = self.change.take_if(|_| !busy) {
            asked = Some(match place {
                Place::Level(key) => {
                    let level = u32::try_from(number.max(0)).unwrap_or(u32::MAX);
                    Asked::Level(key, level)
                }
                Place::Cell(key, node, at) => Asked::Reward(key, (node, at), number),
            });
        }
        asked
    }

    fn top(&mut self, ui: &mut Ui, library: &Library, asked: &mut Option<Asked>) {
        ui.horizontal(|ui| {
            ui.add_space(16.0);
            ui.label("For a spreadsheet:");
            let edit = egui::TextEdit::singleline(&mut self.path).desired_width(430.0);
            ui.add(edit).on_hover_text("The file, in the form CSV");
            let hint = "Writes this table into the file";
            if ui.button("Write it").on_hover_text(hint).clicked() {
                *asked = Some(Asked::Out);
            }
            let hint = "Takes over the levels and numbers that were changed in the file. If one \
                        of them does not fit, nothing is changed.";
            if ui.button("Read it").on_hover_text(hint).clicked() {
                *asked = Some(Asked::In);
            }
            ui.separator();
            let unsaved = library.unsaved().len();
            let save = egui::Button::new(if unsaved == 0 {
                "Save all".to_owned()
            } else {
                format!("Save all ({unsaved}) *")
            });
            let hint = "Writes all stories that were changed to their files";
            if ui
                .add_enabled(unsaved > 0, save)
                .on_hover_text(hint)
                .clicked()
            {
                *asked = Some(Asked::SaveAll);
            }
        });
        if !self.refused.is_empty() {
            egui::Frame::new()
                .fill(Color32::from_rgb(58, 28, 28))
                .corner_radius(6.0)
                .outer_margin(egui::Margin::symmetric(16, 4))
                .inner_margin(egui::Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.strong("The table was not taken over, and nothing was changed:");
                        if ui.small_button("Close").clicked() {
                            self.refused.clear();
                        }
                    });
                    egui::ScrollArea::vertical()
                        .id_salt("refused table")
                        .max_height(150.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            for reason in &self.refused {
                                ui.label(super::words::capital(reason));
                            }
                        });
                });
        }
        ui.add_space(4.0);
    }

    fn row(
        &mut self,
        ui: &mut Ui,
        edges: &[f32; 7],
        row: &RewardRow,
        first: bool,
        dark: bool,
        asked: &mut Option<Asked>,
    ) {
        // As high as the most that is in one of its cells.
        let mut words = 0.0_f32;
        for (i, cell) in [(3, &row.gold), (4, &row.experience)] {
            if cell.is_computed() {
                let font = egui::TextStyle::Body.resolve(ui.style());
                let room = edges[i + 1] - edges[i] - 18.0;
                let text = ui.painter().layout(cell.text.clone(), font, CHOSEN, room);
                words = words.max(text.size().y + 10.0);
            }
        }
        #[expect(clippy::cast_precision_loss, reason = "there are not many")]
        let high = (ROW * row.items.len().max(1) as f32).max(words);
        let rect = strip(ui, edges, high);
        if dark {
            let color = Color32::from_white_alpha(5);
            ui.painter().rect_filled(rect, 3.0, color);
        }
        let part = |i: usize| {
            Rect::from_min_max(
                pos2(edges[i] + 6.0, rect.top()),
                pos2(edges[i + 1] - 10.0, rect.bottom()),
            )
        };
        let key = &row.story;
        if first {
            put(ui, part(0), |ui| {
                let hint = "Shows the boxes of the quest";
                if ui.link(&row.name).on_hover_text(hint).clicked() {
                    *asked = Some(Asked::Open(key.clone(), None));
                }
            });
            put(ui, part(1), |ui| {
                let place = Place::Level(key.clone());
                self.number(ui, place, i64::from(row.level), 0..=1000);
            });
        }
        let Some(at) = &row.at else {
            put(ui, part(3), |ui| {
                ui.weak("nothing");
            });
            return;
        };
        put(ui, part(2), |ui| {
            let hint = "Shows the box that gives it";
            if ui.link(&at.name).on_hover_text(hint).clicked() {
                *asked = Some(Asked::Open(key.clone(), Some(at.node)));
            }
        });
        put(ui, part(3), |ui| {
            self.cell(ui, key, &row.gold, 0..=u32::MAX.into());
        });
        put(ui, part(4), |ui| {
            self.cell(ui, key, &row.experience, 0..=u32::MAX.into());
        });
        let all = part(5);
        if row.items.is_empty() {
            put(ui, all, |ui| {
                ui.weak("none");
            });
        }
        #[expect(clippy::cast_precision_loss, reason = "there are not many")]
        let mut top = all.center().y - ROW * row.items.len() as f32 * 0.5;
        for item in &row.items {
            let line = Rect::from_min_size(pos2(all.left(), top), vec2(all.width(), ROW));
            put(ui, line, |ui| {
                self.cell(ui, key, &item.count, 1..=u16::MAX.into());
                ui.label(format!("x {}", item.name));
            });
            top += ROW;
        }
    }

    fn cell(&mut self, ui: &mut Ui, key: &str, cell: &Cell, range: std::ops::RangeInclusive<i64>) {
        match (cell.number, cell.edit) {
            (Some(number), Some((node, at))) => {
                let place = Place::Cell(key.to_owned(), node, at);
                self.number(ui, place, number, range);
            }
            (Some(number), None) => {
                let hint = "A piece or another box gives it: it is changed there";
                ui.weak(number.to_string()).on_hover_text(hint);
            }
            (None, _) => {
                let words = RichText::new(&cell.text).color(CHOSEN);
                let hint = "It is worked out while the quest is played, so it is changed at \
                            the boxes";
                ui.add(egui::Label::new(words).wrap()).on_hover_text(hint);
            }
        }
    }

    fn number(
        &mut self,
        ui: &mut Ui,
        place: Place,
        number: i64,
        range: std::ops::RangeInclusive<i64>,
    ) {
        let mut now = match &self.change {
            Some((changed, now)) if *changed == place => *now,
            _ => number,
        };
        let drag = DragValue::new(&mut now)
            .range(range)
            .speed(0.25)
            .update_while_editing(false)
            .clamp_existing_to_range(false);
        let field = ui.add_sized(vec2(72.0, 22.0), drag);
        ui.data_mut(|d| d.insert_temp(cell_id(&place), field.rect));
        if field.changed() {
            self.change = Some((place, now));
        }
    }
}

fn strip(ui: &mut Ui, edges: &[f32; 7], high: f32) -> Rect {
    let size = vec2(edges[6] - edges[0], high);
    ui.allocate_exact_size(size, Sense::hover()).0
}

fn put(ui: &mut Ui, rect: Rect, body: impl FnOnce(&mut Ui)) {
    let builder = egui::UiBuilder::new()
        .max_rect(rect)
        .layout(egui::Layout::left_to_right(egui::Align::Center));
    ui.scope_builder(builder, body);
}

fn header(ui: &mut Ui, edges: &[f32; 7]) {
    let rect = strip(ui, edges, 26.0);
    for (i, (name, _)) in COLUMNS.iter().enumerate() {
        let at = pos2(edges[i] + 6.0, rect.center().y);
        let font = FontId::proportional(13.0);
        let gray = Color32::from_gray(150);
        ui.painter().text(at, Align2::LEFT_CENTER, name, font, gray);
    }
}

fn title(ui: &mut Ui, line: &str) {
    ui.add_space(4.0);
    let name = if line.is_empty() {
        "Without a storyline"
    } else {
        line
    };
    ui.label(RichText::new(name).size(17.0).color(skin::NPC_NAME));
    ui.add_space(6.0);
}

/// The sums of a storyline.
fn total(ui: &mut Ui, edges: &[f32; 7], sum: &LineSum, items: &str) {
    // The items take as many lines as they need.
    let items = {
        let room = edges[6] - edges[5] - 12.0;
        let font = FontId::proportional(14.0);
        let white = Color32::from_gray(235);
        ui.painter().layout(items.to_owned(), font, white, room)
    };
    let least = if sum.is_open { 50.0 } else { ROW };
    let above = (ROW - 18.0) * 0.5;
    let high = least.max(items.size().y + above * 2.0);
    let rect = strip(ui, edges, high);
    let line = egui::Stroke::new(1.0, Color32::from_gray(80));
    ui.painter().hline(rect.x_range(), rect.top(), line);
    let y = rect.top() + ROW * 0.5;
    let at = pos2(edges[5] + 6.0, rect.top() + above);
    ui.painter().galley(at, items, Color32::WHITE);
    let quests = match sum.quests {
        1 => "All together: 1 quest".to_owned(),
        many => format!("All together: {many} quests"),
    };
    let cells = [
        (0, quests),
        (3, both_ends(sum.gold)),
        (4, both_ends(sum.experience)),
    ];
    for (i, text) in cells {
        let font = FontId::proportional(14.0);
        let white = Color32::from_gray(235);
        let room = edges[i + 1] - edges[i] - 12.0;
        let mut job = egui::text::LayoutJob::simple_singleline(text, font, white);
        job.wrap = egui::text::TextWrapping::truncate_at_width(room);
        let text = ui.painter().layout_job(job);
        let at = pos2(edges[i] + 6.0, y - text.size().y * 0.5);
        ui.painter().galley(at, text, white);
    }
    if sum.is_open {
        let at = pos2(edges[3] + 6.0, y + ROW * 0.5 + 4.0);
        let words = "and what is worked out while a quest is played";
        let font = FontId::proportional(12.0);
        ui.painter()
            .text(at, Align2::LEFT_CENTER, words, font, CHOSEN);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stories::testing::Folder;

    #[test]
    fn a_table_goes_out_and_comes_back() {
        let folder = Folder::new("table");
        let mut library = folder.library();
        let path = folder.path.join("rewards.csv").display().to_string();
        write_out(&library, &path).unwrap();
        assert_eq!(read_in(&mut library, &path), Ok(0), "nothing was changed");
        assert!(library.unsaved().is_empty());
        let text = std::fs::read_to_string(&path).unwrap();
        let of_flour = |line: &&str| line.contains("flour_for_the_baker");
        let row = text.lines().find(of_flour).unwrap();
        let more = row.replacen(",80,", ",95,", 1);
        assert_ne!(more, row);
        std::fs::write(&path, text.replace(row, &more)).unwrap();
        assert_eq!(read_in(&mut library, &path), Ok(1));
        assert_eq!(library.unsaved().len(), 1);
        library.step(None, false).unwrap();
        assert!(library.unsaved().is_empty(), "one step back");
        // One that does not fit: nothing is changed, and it is said where.
        let bad = more.replacen(",95,", ",many,", 1);
        std::fs::write(&path, text.replace(row, &bad)).unwrap();
        let refused = read_in(&mut library, &path).unwrap_err();
        assert!(refused[0].starts_with("line "), "{refused:?}");
        assert!(library.unsaved().is_empty());
        assert!(read_in(&mut library, "no such file").is_err());
    }

    #[test]
    fn sums_are_said_from_the_least_to_the_most() {
        assert_eq!(both_ends([5, 5]), "5");
        assert_eq!(both_ends([5, 9]), "5 to 9");
    }
}
