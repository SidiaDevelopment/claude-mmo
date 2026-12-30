//! The hierarchy: everything that is on the map, as a list that folds.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::hash::{Hash, Hasher};

use engine::egui::{self, pos2, vec2, Align2, Color32, FontId, Rect, Sense, Ui};
use gamedata::map::file::{MapFile, Thing};
use gamedata::map::problem::At;

use super::bench::CORE;
use super::doc::Item;
use super::names::{self, Sort};
use super::overlay;
use super::store::{Base, Store};
use super::Maps;
use crate::shell::{self, BAD, DOUBT};

const ROW: f32 = 22.0;
const STEP: f32 = 14.0;

/// What folds.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Fold {
    Instances,
    Group(u32),
    Category(String),
    /// Those of a component within its category.
    Component(String, String),
    /// Those that are in no group, in the list by groups.
    Single(String),
    Sort(Sort),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    Head {
        fold: Fold,
        name: String,
        count: usize,
        depth: usize,
        /// Folded, but not by hand: a search shows all.
        open: bool,
    },
    One {
        item: Item,
        name: String,
        depth: usize,
        /// Another way to find it: the number, the key.
        about: String,
    },
}

#[derive(Default)]
pub struct Tree {
    search: String,
    by_category: bool,
    open: HashSet<Fold>,
    /// This row is to be scrolled to.
    pub reveal: Option<Item>,
    /// From here Shift chooses.
    last: Option<Item>,
    /// The rows, and what they were made of.
    rows: Vec<Row>,
    of: u64,
}

fn hash(value: impl Hash) -> u64 {
    let mut hasher = std::hash::DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

fn key_of(map: &MapFile, at: At) -> String {
    let key = match at {
        At::Thing(n) => return n.to_string(),
        At::Area(id) => map.areas.iter().find(|a| a.id == id).map(|a| &a.key),
        At::Object(id) => map.objects.iter().find(|o| o.id == id).map(|o| &o.key),
        At::Spot(id) => map.spots.iter().find(|s| s.id == id).map(|s| &s.key),
        At::Person(id) => map.people.iter().find(|p| p.id == id).map(|p| &p.key),
        _ => None,
    };
    key.cloned().unwrap_or_default()
}

/// The name of a group: its own, or that of its house or another of its things.
pub fn group_name(base: &Base, map: &MapFile, group: u32) -> String {
    if let Some(name) = map.group(group).and_then(|group| group.name.as_ref()) {
        return name.clone();
    }
    let things = map.things.iter().filter(|thing| thing.group == Some(group));
    name_of(base, things)
}

/// Of a group without one of its own: `things` are those directly in it.
fn name_of<'a>(base: &Base, things: impl Iterator<Item = &'a Thing>) -> String {
    let first = things.min_by_key(|thing| {
        let component = base.components.get(thing.is);
        let is_main = component.is_some_and(|c| c.behaviour.is_some() || !c.marks.is_empty());
        let is_house = component
            .is_some_and(|c| c.behaviour == Some(gamedata::map::component::Behaviour::House));
        (!is_house, !is_main, thing.n)
    });
    first.map_or_else(String::new, |thing| {
        names::component(base, thing.is, &thing.name)
    })
}

impl Tree {
    /// All rows as they are folded now.
    pub fn list(&self, store: &Store, map: &MapFile) -> Vec<Row> {
        let base = &store.base;
        let words = self.search.trim().to_lowercase();
        let searching = !words.is_empty();
        let is_open = |fold: &Fold| searching || self.open.contains(fold);
        let fits = |parts: &[&str]| {
            !searching
                || words
                    .split_whitespace()
                    .all(|word| parts.iter().any(|part| part.to_lowercase().contains(word)))
        };
        let one = |item: Item, name: String, depth: usize, about: String| Row::One {
            item,
            name,
            depth,
            about,
        };
        let mut rows = vec![];
        let spawn = names::item(store, map, Item::Spawn);
        let on_bench = store.bench.is_some();
        if !on_bench && fits(&[&spawn, "spawn"]) {
            rows.push(one(Item::Spawn, spawn, 0, String::new()));
        }
        let plural = |sort: Sort| match sort {
            Sort::Wall if on_bench => "Solid shapes",
            Sort::Spot if on_bench => "Marks",
            Sort::Bridge if on_bench => "Ground without grass",
            sort => sort.plural(),
        };
        // The instances, each with the heading that it is under.
        struct Found<'a> {
            thing: &'a Thing,
            category: &'a str,
        }
        // There may be tens of thousands: words are only made of those that are looked at.
        let named = |thing: &Thing| names::component(base, thing.is, &thing.name);
        let things = map.things.iter();
        let things = things.filter(|thing| !on_bench || thing.n != CORE);
        let things = things.filter_map(|thing| {
            let component = base.components.get(thing.is);
            let category = component.map_or("missing", |c| c.category.as_str());
            let is_found =
                !searching || fits(&[&named(thing), &thing.name, &thing.n.to_string(), category]);
            is_found.then_some(Found { thing, category })
        });
        let things: Vec<Found> = things.collect();
        let head = |rows: &mut Vec<Row>, fold: Fold, name: String, count, depth| {
            let open = is_open(&fold);
            rows.push(Row::Head {
                fold,
                name,
                count,
                depth,
                open,
            });
            open
        };
        let list = |rows: &mut Vec<Row>, found: &[&Found], depth: usize| {
            for found in found {
                let item = Item::Of(At::Thing(found.thing.n));
                let about = found.thing.n.to_string();
                rows.push(one(item, named(found.thing), depth, about));
            }
        };
        if !things.is_empty() || !searching {
            let open = head(
                &mut rows,
                Fold::Instances,
                if on_bench { "Parts" } else { "Instances" }.to_owned(),
                things.len(),
                0,
            );
            if open && !self.by_category {
                let mut groups: BTreeMap<u32, Vec<&Found>> = BTreeMap::new();
                for found in &things {
                    if let Some(group) = found.thing.group {
                        groups.entry(group).or_default().push(found);
                    }
                }
                // Those in others come after what lies there directly.
                let mut within: BTreeMap<Option<u32>, Vec<u32>> = BTreeMap::new();
                let all = groups.keys().flat_map(|n| map.groups_around(Some(*n)));
                for n in all.collect::<BTreeSet<u32>>() {
                    let outer = map.group(n).and_then(|group| group.within);
                    within.entry(outer).or_default().push(n);
                }
                // How many of the found ones are in each, also in the groups in it.
                let mut counts: BTreeMap<u32, usize> = BTreeMap::new();
                for (group, found) in &groups {
                    for around in map.groups_around(Some(*group)) {
                        *counts.entry(around).or_default() += found.len();
                    }
                }
                let mut grouped: BTreeMap<u32, Vec<&Thing>> = BTreeMap::new();
                for thing in &map.things {
                    if let Some(group) = thing.group {
                        grouped.entry(group).or_default().push(thing);
                    }
                }
                let below = |outer: Option<u32>, depth: usize| {
                    let groups = within.get(&outer).into_iter().flatten().rev();
                    groups.map(move |n| (*n, depth))
                };
                let mut next: Vec<(u32, usize)> = below(None, 1).collect();
                while let Some((group, depth)) = next.pop() {
                    let own = map.group(group).and_then(|group| group.name.clone());
                    let things = grouped.get(&group).into_iter().flatten().copied();
                    let name = own.unwrap_or_else(|| name_of(base, things));
                    let count = counts.get(&group).copied().unwrap_or_default();
                    if head(&mut rows, Fold::Group(group), name, count, depth) {
                        let direct = groups.get(&group).map_or(&[][..], Vec::as_slice);
                        list(&mut rows, direct, depth + 1);
                        next.extend(below(Some(group), depth + 1));
                    }
                }
            }
            if open {
                let mut categories: BTreeMap<String, Vec<&Found>> = BTreeMap::new();
                let mut by_words: BTreeMap<&str, String> = BTreeMap::new();
                for found in &things {
                    if self.by_category || found.thing.group.is_none() {
                        let category = by_words
                            .entry(found.category)
                            .or_insert_with(|| names::words(found.category));
                        match categories.get_mut(category) {
                            Some(all) => all.push(found),
                            None => {
                                categories.insert(category.clone(), vec![found]);
                            }
                        }
                    }
                }
                for (category, found) in &categories {
                    let fold = if self.by_category {
                        Fold::Category(category.clone())
                    } else {
                        Fold::Single(category.clone())
                    };
                    if !head(&mut rows, fold, category.clone(), found.len(), 1) {
                        continue;
                    }
                    let mut same: BTreeMap<_, Vec<&Found>> = BTreeMap::new();
                    for found in found {
                        let of = (found.thing.is, found.thing.name.as_str());
                        same.entry(of).or_default().push(found);
                    }
                    let mut kinds: BTreeMap<String, Vec<&Found>> = BTreeMap::new();
                    for found in same.into_values() {
                        kinds
                            .entry(named(found[0].thing))
                            .or_default()
                            .extend(found);
                    }
                    for (name, found) in &kinds {
                        if found.len() < 6 {
                            list(&mut rows, found, 2);
                            continue;
                        }
                        let fold = Fold::Component(category.clone(), name.clone());
                        if head(&mut rows, fold, name.clone(), found.len(), 2) {
                            list(&mut rows, found, 3);
                        }
                    }
                }
            }
        }
        for sort in Sort::ALL {
            let items = sort.items(map).into_iter().filter_map(|at| {
                let item = Item::Of(at);
                let name = names::item(store, map, item);
                let key = key_of(map, at);
                fits(&[&name, &key, plural(sort)]).then(|| one(item, name, 1, key))
            });
            let items: Vec<Row> = items.collect();
            if items.is_empty() {
                continue;
            }
            let fold = Fold::Sort(sort);
            if head(&mut rows, fold, plural(sort).to_owned(), items.len(), 0) {
                rows.extend(items);
            }
        }
        rows
    }

    /// Unfolds what an item is in, so that it has a row.
    fn unfold(&mut self, store: &Store, map: &MapFile, item: Item) {
        match item {
            Item::Of(At::Thing(n)) => {
                let Some(thing) = map.thing(n) else {
                    return;
                };
                self.open.insert(Fold::Instances);
                let component = store.base.components.get(thing.is);
                let category = component.map_or("missing", |c| c.category.as_str());
                let category = names::words(category);
                let name = names::component(&store.base, thing.is, &thing.name);
                match thing.group.filter(|_| !self.by_category) {
                    Some(group) => {
                        let around = map.groups_around(Some(group));
                        self.open.extend(around.into_iter().map(Fold::Group));
                    }
                    None => {
                        self.open.insert(if self.by_category {
                            Fold::Category(category.clone())
                        } else {
                            Fold::Single(category.clone())
                        });
                        self.open.insert(Fold::Component(category, name));
                    }
                }
            }
            Item::Of(at) => {
                if let Some(sort) = Sort::of(at) {
                    self.open.insert(Fold::Sort(sort));
                }
            }
            Item::Spawn => {}
        }
    }

    pub fn search_for(&mut self, text: &str) {
        text.clone_into(&mut self.search);
    }
}

impl Maps {
    pub(super) fn hierarchy(&mut self, ui: &mut Ui) {
        let mut by_category = self.tree.by_category;
        shell::header(ui, "Hierarchy", |ui| {
            let words = if by_category {
                "By category"
            } else {
                "By group"
            };
            let button = ui.small_button(words);
            if button
                .on_hover_text("How the instances are listed")
                .clicked()
            {
                by_category = !by_category;
            }
        });
        self.tree.by_category = by_category;
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let field = egui::TextEdit::singleline(&mut self.tree.search)
                .hint_text("Search the map")
                .desired_width(ui.available_width() - 30.0);
            ui.add(field);
            if !self.tree.search.is_empty() && ui.small_button("×").clicked() {
                self.tree.search.clear();
            }
        });
        ui.add_space(2.0);
        let Some(index) = self.index() else {
            return;
        };
        let map = self.store.docs[index].map.clone();
        if let Some(item) = self.tree.reveal {
            self.tree.unfold(&self.store, &map, item);
        }
        let tree = &self.tree;
        let mut open: Vec<u64> = tree.open.iter().map(hash).collect();
        open.sort_unstable();
        let of = hash((
            &self.open,
            self.store.docs[index].revision,
            &tree.search,
            tree.by_category,
            open,
        ));
        // What is dragged stays in its row.
        let is_new = of != self.tree.of && self.drag.is_none();
        // A list that has just grown can be scrolled in the next picture only.
        let grown = is_new || self.tree.rows.is_empty();
        if grown {
            let list = || self.tree.list(&self.store, &map);
            self.tree.rows = assets::laps::timed("tree", list);
            self.tree.of = of;
        }
        let rows = std::mem::take(&mut self.tree.rows);
        let chosen: HashSet<Item> = self.store.docs[index].chosen.iter().copied().collect();
        // Problems have a colour here as well.
        let checked = self.store.checked.iter().flat_map(|c| &c.problems);
        let checked = checked.filter(|found| found.map == map.key);
        let wrong: Vec<(Item, bool)> = checked
            .filter_map(|found| Some((found.item?, found.error)))
            .collect();
        let mut area = egui::ScrollArea::vertical()
            .id_salt("hierarchy")
            .auto_shrink(false);
        if grown {
            ui.ctx().request_repaint();
        } else if let Some(item) = self.tree.reveal.take() {
            let row = rows
                .iter()
                .position(|row| matches!(row, Row::One { item: one, .. } if *one == item));
            if let Some(row) = row {
                let to = row as f32 * ROW - ui.available_height() / 2.0;
                area = area.vertical_scroll_offset(to.max(0.0));
            }
        }
        let mut asked = None;
        ui.spacing_mut().item_spacing.y = 0.0;
        area.show_rows(ui, ROW, rows.len(), |ui, range| {
            for i in range {
                let row = &rows[i];
                if let Some(response) = draw(ui, row, &chosen, &wrong) {
                    asked = Some((i, response));
                }
            }
        });
        if let Some((i, response)) = asked {
            self.row_clicked(ui, &rows, i, &response);
        }
        if rows.is_empty() {
            ui.weak("Nothing on this map is called like that.");
        }
        self.tree.rows = rows;
    }

    fn row_clicked(&mut self, ui: &Ui, rows: &[Row], i: usize, response: &egui::Response) {
        let modifiers = ui.input(|input| input.modifiers);
        match &rows[i] {
            Row::Head {
                fold, open, depth, ..
            } => {
                let pointer = response.interact_pointer_pos();
                let left = response.rect.left() + *depth as f32 * STEP + 20.0;
                let on_triangle = pointer.is_some_and(|at| at.x < left);
                // A group is chosen by its name and folds at its triangle.
                if let (Fold::Group(group), false) = (fold, on_triangle) {
                    let things = self.doc().map(|doc| super::acts::all_in(&doc.map, *group));
                    self.choose(things.unwrap_or_default(), modifiers);
                    if let Some(doc) = self.doc_mut() {
                        doc.inside = doc.map.group(*group).and_then(|group| group.within);
                    }
                    if response.double_clicked() {
                        self.frame_chosen();
                    }
                    return;
                }
                if *open {
                    self.tree.open.remove(fold);
                } else {
                    self.tree.open.insert(fold.clone());
                }
            }
            Row::One { item, .. } => {
                let place = |item: Item| {
                    rows.iter()
                        .position(|row| matches!(row, Row::One { item: one, .. } if *one == item))
                };
                let from = self.tree.last.filter(|_| modifiers.shift).and_then(place);
                if let Some(from) = from {
                    let range = from.min(i)..=from.max(i);
                    let items = rows[range].iter().filter_map(|row| match row {
                        Row::One { item, .. } => Some(*item),
                        Row::Head { .. } => None,
                    });
                    self.choose(items.collect(), modifiers);
                } else {
                    self.tree.last = Some(*item);
                    self.choose(vec![*item], modifiers);
                }
                let one = *item;
                if let Some(doc) = self.doc_mut() {
                    // One of a group was chosen: a click in the scene goes on in there.
                    doc.inside = match one {
                        Item::Of(At::Thing(n)) => doc.map.thing(n).and_then(|t| t.group),
                        _ => None,
                    };
                }
                if response.double_clicked() {
                    self.frame_chosen();
                }
            }
        }
    }
}

/// One row. What was clicked.
fn draw(
    ui: &mut Ui,
    row: &Row,
    chosen: &HashSet<Item>,
    wrong: &[(Item, bool)],
) -> Option<egui::Response> {
    let size = vec2(ui.available_width(), ROW);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let painter = ui.painter().clone();
    let (depth, name) = match row {
        Row::Head { depth, name, .. } | Row::One { depth, name, .. } => (*depth, name),
    };
    #[cfg(test)]
    ui.ctx().data_mut(|data| {
        let key = match row {
            Row::Head { .. } => name.clone(),
            Row::One { item, .. } => format!("{item:?}"),
        };
        data.insert_temp(egui::Id::unique(("map row", key.as_str())), rect);
    });
    let is_chosen = matches!(row, Row::One { item, .. } if chosen.contains(item));
    if is_chosen {
        painter.rect_filled(rect, 3.0, ui.visuals().selection.bg_fill);
    } else if response.hovered() {
        painter.rect_filled(rect, 3.0, ui.visuals().widgets.hovered.weak_bg_fill);
    }
    let left = rect.left() + 4.0 + depth as f32 * STEP;
    let middle = rect.center().y;
    let weak = ui.visuals().weak_text_color();
    let usual = if is_chosen {
        Color32::WHITE
    } else {
        ui.visuals().text_color()
    };
    let mut right = rect.right() - 8.0;
    match row {
        Row::Head { open, count, .. } => {
            let c = pos2(left + 6.0, middle);
            let points = if *open {
                [vec2(-4.0, -2.5), vec2(4.0, -2.5), vec2(0.0, 3.5)]
            } else {
                [vec2(-2.5, -4.0), vec2(3.5, 0.0), vec2(-2.5, 4.0)]
            };
            let points = points.map(|by| c + by).to_vec();
            let line = egui::Stroke::NONE;
            painter.add(egui::Shape::convex_polygon(points, weak, line));
            let font = FontId::proportional(12.0);
            let at = pos2(right, middle);
            let drawn = painter.text(at, Align2::RIGHT_CENTER, count.to_string(), font, weak);
            right = drawn.left() - 6.0;
        }
        Row::One { item, about, .. } => {
            let sort = match item {
                Item::Spawn => Some(None),
                Item::Of(at) => Sort::of(*at).map(Some),
            };
            let c = pos2(left + 7.0, middle);
            match sort {
                Some(sort) => {
                    let color = sort.map_or(Color32::WHITE, overlay::color);
                    overlay::picture(&painter, c, sort, color);
                }
                None => {
                    let square = Rect::from_center_size(c, vec2(8.0, 8.0));
                    let color = Color32::from_rgb(110, 200, 190);
                    painter.rect_filled(square, 1.5, color.gamma_multiply(0.8));
                }
            }
            let error = wrong.iter().filter(|(one, _)| one == item).map(|(_, e)| *e);
            if let Some(error) = error.max() {
                let color = if error { BAD } else { DOUBT };
                let font = FontId::proportional(14.0);
                painter.text(pos2(right, middle), Align2::RIGHT_CENTER, "!", font, color);
                right -= 10.0;
            }
            if !about.is_empty() {
                let font = FontId::proportional(11.5);
                let at = pos2(right, middle);
                let color = if is_chosen { usual } else { weak };
                let drawn = painter.text(at, Align2::RIGHT_CENTER, about, font, color);
                right = drawn.left() - 6.0;
            }
        }
    }
    let at = pos2(left + 19.0, middle);
    let mut job =
        egui::text::LayoutJob::simple_singleline(name.clone(), FontId::proportional(13.5), usual);
    job.wrap = egui::text::TextWrapping::truncate_at_width((right - at.x).max(20.0));
    let words = painter.layout_job(job);
    painter.galley(at - vec2(0.0, words.size().y * 0.5), words, usual);
    response.clicked().then_some(response)
}
