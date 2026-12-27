//! The days of the people of a map: all of them below each other on one scale of hours, and
//! the day of one of them as a list with every field.

use engine::egui::{self, pos2, vec2, Align2, Color32, FontId, Rect, Sense, Ui};
use gamedata::map::days::{clock, whereabouts};
use gamedata::map::edit::{Entry, MapEdit};
use gamedata::map::file::{Home, Hour, MapFile, Person};
use gamedata::map::problem::At;
use gamedata::PersonKind;
use ids::PersonId;

use super::doc::Item;
use super::names::{self, Lists};
use super::Maps;
use crate::shell::{BAD, DOUBT};
use crate::stories::facts::Thing;
use crate::stories::pick::{card, field, pick, tools, Move};

pub const HOME: &str = "home";
/// Hours from one place of the scale to the next: a quarter.
const STEP: f64 = 0.25;
/// The last begin of an entry on the scale.
const LAST: f64 = 24.0 - STEP;
const ROW: f32 = 24.0;
const NAMES: f32 = 190.0;
/// Hours of the map that pass in a second while it plays.
const PACE: f32 = 0.5;

/// An entry of somebody's day.
pub type Chosen = (PersonId, usize);

#[derive(Default)]
pub struct Days {
    pub entry: Option<Chosen>,
    /// The next spot that is clicked in the scene becomes that of the chosen entry.
    pub picking: bool,
    /// The hours go by.
    pub plays: bool,
    /// The border that is held: which entry begins there.
    held: Option<Chosen>,
    /// Whom the list was last scrolled to.
    seen: Option<PersonId>,
}

/// Where a border may be between those before and after it.
fn begin_between(day: &[Hour], entry: usize, wanted: f64) -> f64 {
    let before = entry.checked_sub(1).and_then(|i| day.get(i));
    let low = before.map_or(0.0, |hour| hour.from + STEP);
    let high = day.get(entry + 1).map_or(LAST, |hour| hour.from - STEP);
    let snapped = (wanted / STEP).round() * STEP;
    if low > high {
        // They are closer to each other than the steps: it stays.
        return day.get(entry).map_or(low, |hour| hour.from);
    }
    snapped.clamp(low, high)
}

/// Which entry there is at an hour. The last one goes on after midnight.
pub fn entry_at(day: &[Hour], hour: f64) -> usize {
    let begun = day.iter().rposition(|entry| entry.from <= hour);
    begun.unwrap_or(day.len().saturating_sub(1))
}

/// Another entry that begins at an hour like the one that is there then. Which one it is.
pub fn split(day: &mut Vec<Hour>, hour: f64) -> Option<usize> {
    let from = ((hour / STEP).round() * STEP).clamp(0.0, LAST);
    if day.iter().any(|entry| (entry.from - from).abs() < 1e-6) {
        return None;
    }
    let like = day.get(entry_at(day, from))?.clone();
    let place = day.partition_point(|entry| entry.from < from);
    day.insert(place, Hour { from, ..like });
    Some(place)
}

/// In the middle of the longest entry, where there is most room for another one.
fn split_longest(day: &mut Vec<Hour>) -> Option<usize> {
    let ends = day.iter().skip(1).map(|entry| entry.from).chain([24.0]);
    let lengths = day.iter().zip(ends).map(|(entry, end)| (entry.from, end));
    let (from, end) = lengths.max_by(|a, b| (a.1 - a.0).total_cmp(&(b.1 - b.0)))?;
    split(day, (from + end) / 2.0)
}

/// "7:30", "7.5", "730" or "7".
fn read_clock(text: &str) -> Option<f64> {
    let text = text.trim();
    if let Some((hours, minutes)) = text.split_once(':') {
        let (hours, minutes): (f64, f64) = (hours.parse().ok()?, minutes.parse().ok()?);
        return Some(hours + minutes / 60.0);
    }
    let number: f64 = text.parse().ok()?;
    let whole = number >= 100.0 && number.fract() == 0.0;
    Some(if whole {
        (number / 100.0).floor() + (number % 100.0) / 60.0
    } else {
        number
    })
}

fn color_of(doing: &str) -> Color32 {
    let hash = doing.bytes().fold(7_u32, |hash, byte| {
        hash.wrapping_mul(31).wrapping_add(u32::from(byte))
    });
    // Mixed once more: similar words would have similar colors.
    let hue = (hash.wrapping_mul(2_654_435_769) >> 20) as f32 / 4096.0;
    // Nights are the quiet part of a day.
    match doing {
        "sleep" | "inside" => Color32::from_rgb(54, 58, 74),
        _ => egui::ecolor::Hsva::new(hue, 0.62, 0.2, 1.0).into(),
    }
}

pub fn spot_name(map: &MapFile, key: &str) -> String {
    if key == HOME {
        return "at home".to_owned();
    }
    let spot = map.spots.iter().find(|spot| spot.key == key);
    spot.map_or_else(|| names::words(key), |spot| names::words(&spot.name))
}

fn spots(map: &MapFile) -> Vec<Thing> {
    let spots = map.spots.iter().map(|spot| Thing {
        key: spot.key.clone(),
        label: names::words(&spot.name),
        about: names::words(&spot.doing),
    });
    spots.collect()
}

fn change_person(id: PersonId, person: Person) -> MapEdit {
    MapEdit {
        changed: vec![(At::Person(id), Entry::Person(person))],
        ..MapEdit::default()
    }
}

/// Where the hours are in the window.
#[derive(Clone, Copy)]
struct Scale {
    left: f32,
    wide: f32,
}

impl Scale {
    fn x_of(self, hour: f64) -> f32 {
        self.left + (hour / 24.0) as f32 * self.wide
    }

    fn hour_at(self, x: f32) -> f64 {
        f64::from(((x - self.left) / self.wide).clamp(0.0, 1.0)) * 24.0
    }
}

/// What the scale is asked for.
enum Ask {
    Choose(PersonId, usize),
    Person(PersonId),
    Edit(PersonId, Box<Person>),
    Split(PersonId, f64),
    Remove(PersonId, usize),
    Spot(String),
}

impl Maps {
    /// The hours go by while it plays.
    pub(super) fn play(&mut self, seconds: f32) -> bool {
        if self.days.plays {
            self.hour = (self.hour + PACE * seconds.min(0.1)).rem_euclid(24.0);
        }
        self.days.plays
    }

    pub(super) fn days_bar(&mut self, ui: &mut Ui) {
        ui.add_space(12.0);
        if ui.button("Person  +").clicked() {
            self.add(super::acts::New::Person);
        }
        ui.add_space(8.0);
        let words = if self.days.plays { "Stop" } else { "Play" };
        if ui
            .add(egui::Button::new(words).selected(self.days.plays))
            .clicked()
        {
            self.days.plays = !self.days.plays;
        }
        if self.store.is_searching(&self.open) {
            ui.add_space(8.0);
            ui.spinner();
            ui.colored_label(DOUBT, "Finding the ways");
        }
    }

    pub(super) fn days_panel(&mut self, ui: &mut Ui) {
        let Some(map) = self.doc().map(|doc| doc.map.clone()) else {
            return;
        };
        let chosen = match self.doc().map(|doc| &doc.chosen[..]) {
            Some([Item::Of(At::Person(id))]) => Some(*id),
            _ => None,
        };
        let whole = ui.available_rect_before_wrap();
        let left = whole.left() + NAMES;
        let hours_wide = (whole.right() - left - 18.0).max(100.0);
        let hours = Scale {
            left,
            wide: hours_wide,
        };
        let x_of = |hour| hours.x_of(hour);

        // The scale, on which the hour of the map is pulled along.
        let (scale, _) = ui.allocate_exact_size(vec2(whole.width(), 20.0), Sense::hover());
        let track = Rect::from_min_max(pos2(left, scale.top()), pos2(x_of(24.0), scale.bottom()));
        let pulled = ui.interact(track, ui.scope_id().with("hours"), Sense::click_and_drag());
        if let Some(at) = pulled.interact_pointer_pos() {
            self.hour = (hours.hour_at(at.x) as f32).min(23.99);
            self.days.plays = false;
        }
        let painter = ui.painter_at(whole);
        let every = if hours_wide > 700.0 { 1 } else { 3 };
        for hour in (0..=24).step_by(every) {
            let x = x_of(f64::from(hour));
            let gray = Color32::from_gray(if hour % 6 == 0 { 200 } else { 130 });
            let words = hour.to_string();
            painter.text(
                pos2(x, scale.center().y),
                Align2::CENTER_CENTER,
                words,
                FontId::proportional(11.5),
                gray,
            );
        }

        let mut ask = Vec::new();
        let reveal = chosen.filter(|id| self.days.seen != Some(*id));
        self.days.seen = chosen;
        let wrong: Vec<(PersonId, bool)> = self
            .store
            .checked
            .iter()
            .flat_map(|checked| &checked.problems)
            .filter(|found| found.map == map.key)
            .filter_map(|found| match found.item {
                Some(Item::Of(At::Person(id))) => Some((id, found.error)),
                _ => None,
            })
            .collect();
        egui::ScrollArea::vertical()
            .id_salt("days")
            .auto_shrink(false)
            .show(ui, |ui| {
                for person in &map.people {
                    let is_chosen = chosen == Some(person.id);
                    let (row, name) =
                        ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
                    if reveal == Some(person.id) {
                        ui.scroll_to_rect(row.expand(ROW), None);
                    }
                    if !ui.is_rect_visible(row) {
                        continue;
                    }
                    if name.clicked() {
                        ask.push(Ask::Person(person.id));
                    }
                    if is_chosen {
                        ui.painter()
                            .rect_filled(row, 3.0, Color32::from_rgb(38, 52, 74));
                    }
                    let mine = wrong.iter().filter(|(id, _)| *id == person.id);
                    let color = match mine.map(|(_, error)| *error).max() {
                        Some(true) => BAD,
                        Some(false) => DOUBT,
                        None if is_chosen => Color32::WHITE,
                        None => Color32::from_gray(200),
                    };
                    let label = ui.painter().layout(
                        format!("{}, {}", person.name, person.role),
                        FontId::proportional(13.0),
                        color,
                        f32::INFINITY,
                    );
                    let clip = Rect::from_min_max(row.min, pos2(left - 8.0, row.bottom()));
                    ui.painter_at(clip).galley(
                        pos2(row.left() + 6.0, row.center().y - label.size().y / 2.0),
                        label,
                        color,
                    );
                    self.day_row(ui, &map, person, row, hours, &mut ask);
                }
            });
        // Over all rows: where the hour of the map is.
        let x = x_of(f64::from(self.hour));
        let line = [pos2(x, scale.top()), pos2(x, whole.bottom())];
        ui.painter_at(whole).line_segment(
            line,
            egui::Stroke::new(1.5, Color32::from_rgb(255, 196, 84)),
        );
        for ask in ask {
            self.answer(&map, ask);
        }
    }

    fn day_row(
        &mut self,
        ui: &mut Ui,
        map: &MapFile,
        person: &Person,
        row: Rect,
        hours: Scale,
        ask: &mut Vec<Ask>,
    ) {
        let x_of = |hour| hours.x_of(hour);
        let hour_at = |x| hours.hour_at(x);
        let bar = Rect::from_min_max(
            pos2(x_of(0.0), row.top() + 2.0),
            pos2(x_of(24.0), row.bottom() - 2.0),
        );
        let id = ui.scope_id().with(("day", person.id.0));
        let whole = ui.interact(bar, id, Sense::click());
        #[cfg(test)]
        ui.ctx().data_mut(|data| {
            let id = egui::Id::unique(("day of", person.key.as_str()));
            data.insert_temp(id, bar);
        });
        let day = &person.day;
        let painter = ui.painter_at(bar.expand2(vec2(2.0, 1.0)));
        let block = |from: f64, to: f64, entry: &Hour, is_chosen: bool| {
            let rect = Rect::from_min_max(
                pos2(x_of(from) + 0.5, bar.top()),
                pos2(x_of(to) - 0.5, bar.bottom()),
            );
            painter.rect_filled(rect, 3.0, color_of(&entry.doing));
            if is_chosen {
                painter.rect_stroke(
                    rect,
                    3.0,
                    egui::Stroke::new(2.0, Color32::WHITE),
                    egui::StrokeKind::Inside,
                );
            }
            let words = names::words(&entry.doing);
            if rect.width() > 26.0 {
                ui.painter_at(rect.shrink2(vec2(4.0, 0.0))).text(
                    pos2(rect.left() + 5.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    words,
                    FontId::proportional(11.5),
                    Color32::from_gray(235),
                );
            }
        };
        for (i, entry) in day.iter().enumerate() {
            let is_chosen = self.days.entry == Some((person.id, i));
            let to = day.get(i + 1).map_or(24.0, |next| next.from);
            block(entry.from, to, entry, is_chosen);
            let first = day.first().map_or(0.0, |first| first.from);
            if i + 1 == day.len() && first > 0.0 {
                block(0.0, first, entry, is_chosen);
            }
        }
        // The borders lie over the blocks: where an entry begins is pulled along.
        let mut over_border = false;
        for (i, entry) in day.iter().enumerate() {
            let x = x_of(entry.from);
            let grip = Rect::from_min_max(pos2(x - 4.0, bar.top()), pos2(x + 4.0, bar.bottom()));
            let border = ui.interact(grip, id.with(("border", i)), Sense::drag());
            if border.drag_started() {
                self.days.held = Some((person.id, i));
                ask.push(Ask::Choose(person.id, i));
            }
            if border.hovered() || border.dragged() {
                over_border = true;
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
            let held = self.days.held == Some((person.id, i));
            if let Some(at) = border.interact_pointer_pos().filter(|_| held) {
                let from = begin_between(day, i, hour_at(at.x));
                if (from - entry.from).abs() > 1e-6 {
                    let mut person = person.clone();
                    person.day[i].from = from;
                    ask.push(Ask::Edit(person.id, Box::new(person)));
                }
                // Its hour over it, also where the row above is.
                let over = egui::LayerId::new(egui::Order::Foreground, id);
                let painter = ui.ctx().layer_painter(over);
                let words =
                    painter.layout_no_wrap(clock(from), FontId::proportional(13.0), Color32::WHITE);
                let middle = pos2(x_of(from), bar.top() - 12.0);
                let room = Rect::from_center_size(middle, words.size());
                painter.rect_filled(room.expand2(vec2(6.0, 2.0)), 3.0, Color32::from_gray(18));
                painter.galley(room.min, words, Color32::WHITE);
            }
            if border.drag_stopped() {
                self.days.held = None;
            }
        }
        if over_border || day.is_empty() {
            return;
        }
        if whole.clicked() || whole.secondary_clicked() {
            if let Some(at) = whole.interact_pointer_pos() {
                let hour = hour_at(at.x);
                ask.push(Ask::Choose(person.id, entry_at(day, hour)));
                ui.data_mut(|data| data.insert_temp(id, hour));
            }
        }
        whole.context_menu(|ui| {
            let hour: f64 = ui.data(|data| data.get_temp(id)).unwrap_or_default();
            let entry = entry_at(day, hour);
            let begin = ((hour / STEP).round() * STEP).min(LAST);
            if ui
                .button(format!("Something else from {} on", clock(begin)))
                .clicked()
            {
                ask.push(Ask::Split(person.id, hour));
                ui.close();
            }
            if ui
                .add_enabled(day.len() > 1, egui::Button::new("Remove from the day"))
                .clicked()
            {
                ask.push(Ask::Remove(person.id, entry));
                ui.close();
            }
            let spot = day.get(entry).map(|entry| entry.spot.clone());
            if let Some(spot) = spot.filter(|spot| spot != HOME) {
                if ui.button("Choose the spot").clicked() {
                    ask.push(Ask::Spot(spot));
                    ui.close();
                }
            }
        });
        whole.on_hover_ui_at_pointer(|ui| {
            let Some(at) = ui.ctx().pointer_hover_pos() else {
                return;
            };
            let i = entry_at(day, hour_at(at.x));
            let Some(entry) = day.get(i) else { return };
            let next = day.get(i + 1).or(day.first()).map_or(0.0, |e| e.from);
            ui.strong(format!("{} to {}", clock(entry.from), clock(next)));
            ui.label(format!(
                "{}, {}",
                names::words(&entry.doing),
                spot_name(map, &entry.spot)
            ));
        });
    }

    fn answer(&mut self, map: &MapFile, ask: Ask) {
        let person = |id: PersonId| map.people.iter().find(|p| p.id == id).cloned();
        let choose = |maps: &mut Self, id: PersonId| {
            maps.days.seen = Some(id);
            if let Some(doc) = maps.doc_mut() {
                doc.choose(vec![Item::Of(At::Person(id))]);
            }
            maps.tree.reveal = Some(Item::Of(At::Person(id)));
        };
        match ask {
            Ask::Person(id) => {
                self.days.entry = None;
                choose(self, id);
            }
            Ask::Choose(id, entry) => {
                self.days.entry = Some((id, entry));
                choose(self, id);
            }
            Ask::Edit(id, person) => {
                let tag = u64::from(id.0) | (0xda << 32);
                if let Some(doc) = self.doc_mut() {
                    doc.adjust(tag, change_person(id, *person));
                }
            }
            Ask::Split(id, hour) => {
                let Some(mut person) = person(id) else { return };
                if let Some(entry) = split(&mut person.day, hour) {
                    self.change(change_person(id, person));
                    self.days.entry = Some((id, entry));
                }
            }
            Ask::Remove(id, entry) => {
                let Some(mut person) = person(id) else { return };
                if person.day.len() > 1 && entry < person.day.len() {
                    person.day.remove(entry);
                    self.days.entry = None;
                    self.change(change_person(id, person));
                }
            }
            Ask::Spot(key) => {
                let spot = map.spots.iter().find(|spot| spot.key == key);
                if let Some((spot, doc)) = spot.zip(self.doc_mut()) {
                    doc.choose(vec![Item::Of(At::Spot(spot.id))]);
                    self.frame_chosen();
                }
            }
        }
    }

    /// A spot was clicked while one was looked for. False: it was not looked for.
    pub(super) fn picked(&mut self, item: Option<Item>) -> bool {
        if !std::mem::take(&mut self.days.picking) {
            return false;
        }
        let (Some(Item::Of(At::Spot(spot))), Some((id, entry))) = (item, self.days.entry) else {
            self.note = "That is no spot; nothing was changed.".to_owned();
            return true;
        };
        let changed = self.doc().and_then(|doc| {
            let spot = doc.map.spots.iter().find(|one| one.id == spot)?;
            let mut person = doc.map.people.iter().find(|p| p.id == id)?.clone();
            let hour = person.day.get_mut(entry)?;
            hour.spot.clone_from(&spot.key);
            hour.doing.clone_from(&spot.doing);
            Some(person)
        });
        if let Some(person) = changed {
            self.note = format!("{} goes there.", person.name);
            self.change(change_person(id, person));
        }
        true
    }

    pub(super) fn is_picking(&self) -> bool {
        self.days.picking
    }

    /// Where everybody is at the hour that is shown, with a color of their own.
    pub(super) fn folk(&self) -> Vec<(PersonId, [f32; 2], bool)> {
        let Some((people, ways)) = self.store.walkers(&self.open) else {
            return Vec::new();
        };
        let game = &self.store.base.data.game;
        let there = people.persons.iter().filter_map(|person| {
            let is = whereabouts(person, people, ways, game, f64::from(self.hour))?;
            Some((person.id, is.at, is.walks))
        });
        there.collect()
    }
}

/// The day of a person with all of its fields.
pub fn fields(ui: &mut Ui, map: &MapFile, lists: &Lists, person: &mut Person, days: &mut Days) {
    let spots = spots(map);
    let at_home = [(HOME, "at home")];
    let more: &[(&str, &str)] = if person.home.is_some() { &at_home } else { &[] };
    let id = person.id;
    card(ui, "Their day", |ui| {
        let mut wish = None;
        let len = person.day.len();
        for i in 0..len {
            let is_chosen = days.entry == Some((id, i));
            let frame = egui::Frame::new()
                .fill(Color32::from_gray(26))
                .stroke(egui::Stroke::new(
                    1.0,
                    if is_chosen {
                        Color32::from_rgb(120, 160, 220)
                    } else {
                        Color32::TRANSPARENT
                    },
                ))
                .corner_radius(4.0)
                .inner_margin(egui::Margin::symmetric(6, 4));
            let shown = frame.show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.push_id(i, |ui| {
                    ui.horizontal(|ui| {
                        let begin = person.day[i].from;
                        let mut from = begin;
                        let time = egui::DragValue::new(&mut from)
                            .range(0.0..=LAST)
                            .speed(0.02)
                            .clamp_existing_to_range(false)
                            .custom_formatter(|hour, _| clock(hour))
                            .custom_parser(read_clock);
                        let time = ui.add_sized([52.0, 20.0], time);
                        #[cfg(test)]
                        ui.ctx().data_mut(|data| {
                            data.insert_temp(
                                egui::Id::unique(("begin of", i.to_string().as_str())),
                                time.rect,
                            );
                        });
                        if time.changed() {
                            person.day[i].from = if time.dragged() {
                                begin_between(&person.day, i, from)
                            } else {
                                (from * 60.0).round() / 60.0
                            };
                        }
                        ui.scope(|ui| {
                            ui.set_max_width(ui.available_width() - 40.0);
                            let doing = &mut person.day[i].doing;
                            pick(ui, ("does", i), doing, &lists.activities, &[]);
                        });
                        let remove = ui.add_enabled(len > 1, egui::Button::new("X").small());
                        if remove.on_hover_text("Remove from the day").clicked() {
                            wish = Some(i);
                        }
                    });
                    ui.horizontal(|ui| {
                        let picking = days.picking && is_chosen;
                        let aim = egui::Button::new("Pick").small().selected(picking);
                        let aim = ui.add_sized([52.0, 20.0], aim);
                        #[cfg(test)]
                        ui.ctx().data_mut(|data| {
                            data.insert_temp(
                                egui::Id::unique(("pick for", i.to_string().as_str())),
                                aim.rect,
                            );
                        });
                        if aim.on_hover_text("Click the spot in the scene").clicked() {
                            days.entry = Some((id, i));
                            days.picking = !picking;
                        }
                        let entry = &mut person.day[i];
                        let old = entry.spot.clone();
                        if pick(ui, ("goes", i), &mut entry.spot, &spots, more) && entry.spot != old
                        {
                            let spot = map.spots.iter().find(|spot| spot.key == entry.spot);
                            if let Some(spot) = spot {
                                entry.doing.clone_from(&spot.doing);
                            }
                        }
                    });
                });
            });
            if ui
                .ctx()
                .input(|input| input.pointer.primary_pressed())
                .then(|| ui.ctx().pointer_interact_pos())
                .flatten()
                .is_some_and(|at| shown.response.rect.contains(at))
            {
                days.entry = Some((id, i));
            }
            ui.add_space(3.0);
        }
        if let Some(i) = wish {
            person.day.remove(i);
            days.entry = None;
        }
        ui.horizontal(|ui| {
            if ui.button("+ Something else").clicked() {
                if let Some(entry) = split_longest(&mut person.day) {
                    days.entry = Some((id, entry));
                }
            }
        });
    });
    card(ui, "Round, weather", |ui| {
        let mut wish = None;
        let len = person.round.len();
        for (i, key) in person.round.iter_mut().enumerate() {
            ui.push_id(i, |ui| {
                ui.horizontal(|ui| {
                    ui.weak(format!("{}.", i + 1));
                    ui.scope(|ui| {
                        ui.set_max_width(ui.available_width() - 96.0);
                        pick(ui, ("round", i), key, &spots, &[]);
                    });
                    tools(ui, i, len, &mut wish);
                });
            });
        }
        if let Some(wish) = wish {
            Move::apply(wish, &mut person.round);
        }
        let add = ui.small_button("+ Spot of the round");
        if add
            .on_hover_text("From its first spot on they go round all of them again and again")
            .clicked()
        {
            // It begins with a spot of the day; others are chosen then.
            let first = person.day.iter().map(|hour| &hour.spot);
            let first = first.filter(|spot| *spot != HOME && !person.round.contains(spot));
            let other = map.spots.iter().map(|spot| &spot.key);
            let other = other.filter(|key| !person.round.contains(key));
            let next = first.chain(other).next().cloned();
            person.round.extend(next);
        }
        ui.add_space(6.0);
        shelter(ui, "In the rain", &mut person.rain, &spots, more);
        shelter(
            ui,
            "Storm at night",
            &mut person.storm_at_night,
            &spots,
            more,
        );
    });
}

fn shelter(
    ui: &mut Ui,
    name: &str,
    to: &mut Option<String>,
    spots: &[Thing],
    more: &[(&str, &str)],
) {
    const AS_ALWAYS: &str = "";
    let mut key = to.clone().unwrap_or_default();
    let mut all = vec![(AS_ALWAYS, "goes on as always")];
    all.extend(more);
    if field(ui, name, |ui| pick(ui, name, &mut key, spots, &all)) {
        *to = (key != AS_ALWAYS).then_some(key);
    }
}

/// Who somebody is, besides name and role.
pub fn kind(ui: &mut Ui, person: &mut Person) {
    field(ui, "Is a", |ui| {
        ui.radio_value(&mut person.kind, PersonKind::Person, "person");
        ui.radio_value(&mut person.kind, PersonKind::Child, "child");
        ui.radio_value(&mut person.kind, PersonKind::Cat, "cat");
    });
    field(ui, "Carries", |ui| {
        let mut text = person.carries.clone().unwrap_or_default();
        let edit = egui::TextEdit::singleline(&mut text).desired_width(ui.available_width());
        if ui.add(edit).changed() {
            person.carries = (!text.is_empty()).then_some(text);
        }
    });
}

/// Whether somebody has a home; without one they are always on the map. `at`: where a new
/// one is.
pub fn has_home(ui: &mut Ui, person: &mut Person, at: [f32; 2]) {
    let mut has = person.home.is_some();
    let goes = |spot: &String| spot == HOME;
    let needed = person.day.iter().any(|hour| goes(&hour.spot))
        || person.rain.as_ref().is_some_and(goes)
        || person.storm_at_night.as_ref().is_some_and(goes);
    let home = ui.add_enabled(!needed, egui::Checkbox::new(&mut has, "Has a home"));
    if home
        .on_disabled_hover_text("Their day leads there")
        .changed()
    {
        person.home = has.then_some(Home {
            at: Some(at),
            of: None,
            mark: None,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(begins: &[f64]) -> Vec<Hour> {
        let hours = begins.iter().map(|from| Hour {
            from: *from,
            spot: format!("spot_{from}"),
            doing: "stand".to_owned(),
        });
        hours.collect()
    }

    #[test]
    fn borders_stay_between_their_neighbours() {
        let day = day(&[6.0, 12.0, 18.0]);
        assert_eq!(begin_between(&day, 1, 13.1), 13.0);
        assert_eq!(begin_between(&day, 1, 2.0), 6.25);
        assert_eq!(begin_between(&day, 1, 23.0), 17.75);
        assert_eq!(begin_between(&day, 0, -3.0), 0.0);
        assert_eq!(begin_between(&day, 2, 24.0), 23.75);
        // Closer than the steps: nothing moves.
        let close = super::tests::day(&[6.0, 6.1, 6.2]);
        assert_eq!(begin_between(&close, 1, 9.0), 6.1);
    }

    #[test]
    fn a_day_is_split_where_one_points_also_after_midnight() {
        let mut hours = day(&[6.0, 18.0]);
        assert_eq!(split(&mut hours, 9.1), Some(1));
        assert_eq!((hours[1].from, hours[1].spot.as_str()), (9.0, "spot_6"));
        // At 2 in the night they are where the evening led them.
        assert_eq!(split(&mut hours, 2.0), Some(0));
        assert_eq!((hours[0].from, hours[0].spot.as_str()), (2.0, "spot_18"));
        assert_eq!(split(&mut hours, 9.0), None);
        assert_eq!(split_longest(&mut hours), Some(3));
        assert_eq!(hours[3].from, 13.5);
    }

    #[test]
    fn hours_are_read_as_people_write_them() {
        for (text, hour) in [("7:30", 7.5), ("7.5", 7.5), ("730", 7.5), (" 22 ", 22.0)] {
            assert_eq!(read_clock(text), Some(hour), "{text}");
        }
        assert_eq!(read_clock("noon"), None);
    }
}
