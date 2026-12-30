//! The lower part of the window: the components that can be placed, and what is wrong.

use std::collections::BTreeSet;

use engine::egui::{self, pos2, vec2, Color32, CornerRadius, FontId, Rect, RichText, Sense, Ui};
use gamedata::map::component::{Behaviour, Component};
use gamedata::map::problem::At;
use gamedata::map::uses;
use gamedata::map::{Draft, MapFiles};
use ids::AssetId;

use super::doc::Item;
use super::store::Found;
use super::{acts, names, severity, InstanceDrag, Lower, Maps};

const TILE: egui::Vec2 = vec2(104.0, 118.0);
const PICTURE: f32 = 84.0;

#[derive(Default)]
pub struct Shelf {
    search: String,
    /// None: all of them.
    category: Option<String>,
    chosen: Option<AssetId>,
    /// To be scrolled to in so many pictures: the list has its new size only in the next.
    reveal: u8,
    /// Where the chosen one is used, and the state of the maps that this is of.
    uses: Option<(AssetId, u64, Vec<Use>)>,
}

#[derive(Clone, Debug)]
struct Use {
    map: String,
    /// None: another component has it as a part.
    thing: Option<u32>,
    text: String,
}

/// Those with these words in their names, in the order of the list.
fn found<'a>(
    components: impl Iterator<Item = &'a std::sync::Arc<Component>>,
    search: &str,
    category: Option<&str>,
) -> Vec<&'a std::sync::Arc<Component>> {
    let search = search.trim().to_lowercase();
    let found = components.filter(|component| {
        let fits = |word: &str| {
            let names = [component.shown(), &component.name, &component.category];
            names.iter().any(|name| {
                let name = name.to_lowercase();
                name.contains(word) || name.replace('_', " ").contains(word)
            })
        };
        // A search goes over all categories.
        let here = !search.is_empty() || category.is_none_or(|c| c == component.category);
        // What only stands for the one at the bench has none.
        let is_real = !component.category.is_empty();
        is_real && here && search.split_whitespace().all(fits)
    });
    let mut found: Vec<_> = found.collect();
    found.sort_by_key(|component| {
        let category = component.category.clone();
        (category, names::words(component.shown()).to_lowercase())
    });
    found
}

fn does(behaviour: Behaviour) -> &'static str {
    match behaviour {
        Behaviour::House => "a house",
        Behaviour::Tavern => "a tavern, people are heard in it in the evening",
        Behaviour::Church => "a church, its bell strikes the hours",
        Behaviour::Mill => "a mill",
        Behaviour::Sails => "turns in the wind",
        Behaviour::Fountain => "a fountain",
        Behaviour::Market => "the market is heard around it",
        Behaviour::MarketStall => "a stall of the market, one sees through it",
        Behaviour::Stall => "one sees through it",
        Behaviour::Tree => "a tree, not drawn while it hides the player",
        Behaviour::Boat => "a boat, tied to the nearest post of a pier",
        Behaviour::Pier => "a pier, boats are tied to it",
        Behaviour::Rock => "waves break at it with spray",
        Behaviour::Stones => "waves break at it with a little foam",
        Behaviour::Posts => "foam around thin posts",
    }
}

pub fn behaviour_name(behaviour: Behaviour) -> String {
    names::words(does(behaviour))
}

impl Shelf {
    pub fn search_for(&mut self, text: &str) {
        text.clone_into(&mut self.search);
    }

    pub fn choose(&mut self, id: AssetId) {
        self.chosen = Some(id);
        self.search.clear();
        self.category = None;
        self.reveal = 2;
    }
}

impl Maps {
    pub(super) fn lower_panel(&mut self, ui: &mut Ui) {
        let problems = self.store.checked.as_ref();
        let problems = problems.map_or(&[][..], |checked| &checked.problems);
        let errors = problems.iter().filter(|found| found.error).count();
        let warnings = problems.len() - errors;
        ui.horizontal(|ui| {
            for tab in [Lower::Components, Lower::Days, Lower::Problems] {
                if tab == Lower::Days && self.is_bench() {
                    continue;
                }
                let words = match tab {
                    Lower::Components => RichText::new("Components"),
                    Lower::Days => RichText::new("Days"),
                    Lower::Problems if errors > 0 => {
                        RichText::new(format!("Problems  {errors}")).color(crate::shell::BAD)
                    }
                    Lower::Problems if warnings > 0 => {
                        RichText::new(format!("Problems  {warnings}")).color(crate::shell::DOUBT)
                    }
                    Lower::Problems => RichText::new("Problems"),
                };
                let button = egui::Button::new(words).selected(self.lower == tab);
                if ui.add(button.min_size(vec2(96.0, 24.0))).clicked() {
                    self.lower = tab;
                }
            }
            if self.lower == Lower::Days {
                self.days_bar(ui);
            }
            if self.lower == Lower::Components {
                ui.add_space(12.0);
                let field = egui::TextEdit::singleline(&mut self.shelf.search)
                    .hint_text("Search components")
                    .desired_width(240.0);
                ui.add(field);
                if !self.shelf.search.is_empty() && ui.small_button("×").clicked() {
                    self.shelf.search.clear();
                }
                ui.add_space(8.0);
                ui.weak("Drag one into the scene. A double click places it in the middle.");
            }
        });
        ui.add_space(2.0);
        ui.separator();
        match self.lower {
            Lower::Components => self.components(ui),
            Lower::Days => self.days_panel(ui),
            Lower::Problems => self.problems(ui),
        }
    }

    fn components(&mut self, ui: &mut Ui) {
        let all = self.store.base.components.clone();
        let categories: BTreeSet<&str> = all
            .iter()
            .map(|c| c.category.as_str())
            .filter(|category| !category.is_empty())
            .collect();
        let whole = ui.available_rect_before_wrap();
        let left = Rect::from_min_max(whole.min, pos2(whole.left() + 128.0, whole.bottom()));
        let has_right = self.shelf.chosen.is_some() && whole.width() > 760.0;
        let right = whole.right() - if has_right { 250.0 } else { 0.0 };
        let middle = Rect::from_min_max(
            pos2(left.right() + 10.0, whole.top()),
            pos2(right, whole.bottom()),
        );
        ui.advance_cursor_after_rect(whole);
        let child = |ui: &mut Ui, rect: Rect| {
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
            child.set_clip_rect(rect.intersect(ui.clip_rect()));
            child
        };
        let mut at_left = child(ui, left);
        egui::ScrollArea::vertical()
            .id_salt("component categories")
            .auto_shrink(false)
            .show(&mut at_left, |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                let count = all.len() - usize::from(self.is_bench());
                let mut one = |ui: &mut Ui, category: Option<&str>, name: String| {
                    let is = self.shelf.category.as_deref() == category
                        && self.shelf.search.trim().is_empty();
                    if ui.selectable_label(is, name).clicked() {
                        self.shelf.category = category.map(str::to_owned);
                        self.shelf.search.clear();
                    }
                };
                one(ui, None, format!("All  {}", count));
                for category in &categories {
                    one(ui, Some(category), names::words(category));
                }
            });
        let shown = found(
            all.iter(),
            &self.shelf.search,
            self.shelf.category.as_deref(),
        );
        let mut at_middle = child(ui, middle);
        let columns = ((middle.width() - 14.0) / (TILE.x + 6.0)).floor().max(1.0) as usize;
        let mut area = egui::ScrollArea::vertical()
            .id_salt("components")
            .auto_shrink(false);
        let reveal = self.shelf.reveal == 1;
        if self.shelf.reveal > 0 {
            self.shelf.reveal -= 1;
            ui.ctx().request_repaint();
        }
        if reveal {
            let place = shown.iter().position(|c| Some(c.id) == self.shelf.chosen);
            if let Some(place) = place {
                let to = (place / columns) as f32 * (TILE.y + 6.0);
                area = area.vertical_scroll_offset(to);
            }
        }
        let mut placed = None;
        at_middle.spacing_mut().item_spacing = vec2(6.0, 6.0);
        let rows = shown.len().div_ceil(columns);
        area.show_rows(&mut at_middle, TILE.y, rows, |ui, range| {
            for row in range {
                ui.horizontal(|ui| {
                    let from = row * columns;
                    for component in &shown[from..(from + columns).min(shown.len())] {
                        if self.tile(ui, component) {
                            placed = Some(component.id);
                        }
                    }
                });
            }
        });
        if shown.is_empty() {
            at_middle.weak("No component is called like that.");
        }
        if has_right {
            let rect = Rect::from_min_max(pos2(right + 12.0, whole.top()), whole.max);
            let mut at_right = child(ui, rect);
            self.about_component(&mut at_right);
        }
        if let Some(id) = placed {
            let at = self.view_middle();
            if let Some(thing) = acts::instance(&self.store, id, [at.x, at.z], 0.0) {
                self.place(thing);
            }
        }
    }

    /// One component. True: it is to be placed.
    fn tile(&mut self, ui: &mut Ui, component: &Component) -> bool {
        // By its component: what is dragged stays the same when the list scrolls.
        let (_, rect) = ui.allocate_space(TILE);
        let id = egui::Id::unique(("component tile", component.id.to_string()));
        let response = ui.interact(rect, id, Sense::click_and_drag());
        #[cfg(test)]
        ui.ctx().data_mut(|data| {
            let name = component.name.as_str();
            data.insert_temp(egui::Id::unique(("component", name)), rect);
        });
        if !ui.is_rect_visible(rect) {
            return false;
        }
        let is_chosen = self.shelf.chosen == Some(component.id);
        let painter = ui.painter_at(rect);
        let fill = if is_chosen {
            ui.visuals().selection.bg_fill.gamma_multiply(0.7)
        } else if response.hovered() {
            Color32::from_gray(58)
        } else {
            Color32::from_gray(41)
        };
        painter.rect_filled(rect, CornerRadius::same(5), fill);
        let picture = Rect::from_center_size(
            pos2(rect.center().x, rect.top() + 4.0 + PICTURE / 2.0),
            vec2(PICTURE, PICTURE),
        );
        let components = self.store.base.components.clone();
        let texture = self
            .thumbs
            .as_mut()
            .and_then(|thumbs| thumbs.get(&components, component.id));
        match texture {
            Some(texture) => {
                let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                painter.image(texture.id(), picture, uv, Color32::WHITE);
            }
            None => {
                let c = picture.center();
                painter.circle_filled(c, 3.0, Color32::from_gray(70));
            }
        }
        let title = names::words(component.shown());
        let mut job = egui::text::LayoutJob::simple(
            title.clone(),
            FontId::proportional(11.5),
            Color32::from_gray(222),
            TILE.x - 8.0,
        );
        job.wrap.max_rows = 2;
        job.halign = egui::Align::Center;
        let words = painter.layout_job(job);
        let top = rect.top() + PICTURE + 5.0 + (27.0 - words.size().y).max(0.0) / 2.0;
        painter.galley(pos2(rect.center().x, top), words, Color32::WHITE);
        if response.drag_started() {
            egui::DragAndDrop::set_payload(ui.ctx(), InstanceDrag(component.id));
        }
        if response.clicked() {
            self.shelf.chosen = Some(component.id);
        }
        let double = response.double_clicked();
        response.on_hover_text(format!("{title}\n{}", names::words(&component.category)));
        double
    }

    /// What is known of the chosen component, and where it is used.
    fn about_component(&mut self, ui: &mut Ui) {
        let components = self.store.base.components.clone();
        let Some(component) = self.shelf.chosen.and_then(|id| components.get(id)) else {
            return;
        };
        self.look_up_uses(component.id);
        ui.spacing_mut().item_spacing.y = 3.0;
        ui.strong(names::words(component.shown()));
        let mut said = vec![component.name.clone(), names::words(&component.category)];
        if !component.solid.is_empty() {
            let soft = component.solid.iter().all(|solid| solid.is_soft());
            said.push(
                if soft {
                    "people walk around it"
                } else {
                    "blocks"
                }
                .to_owned(),
            );
        }
        if let Some(behaviour) = component.behaviour {
            said.push(does(behaviour).to_owned());
        }
        ui.label(RichText::new(said.join(", ")).weak().small());
        let uses = self.shelf.uses.as_ref();
        let uses: Vec<Use> = uses.map_or_else(Vec::new, |(_, _, uses)| uses.clone());
        if self.open != component.id.to_string() {
            ui.add_space(2.0);
            if ui.button("Edit").clicked() {
                self.edit = Some(component.id);
            }
        }
        ui.add_space(3.0);
        ui.label(match uses.len() {
            0 => "It is used nowhere.".to_owned(),
            1 => "Used once:".to_owned(),
            many => format!("Used {many} times:"),
        });
        let here = uses.iter().filter(|u| u.map == self.open);
        let here: Vec<Item> = here
            .filter_map(|u| Some(Item::Of(At::Thing(u.thing?))))
            .collect();
        if here.len() > 1 && ui.small_button("Choose all on this map").clicked() {
            if let Some(doc) = self.doc_mut() {
                doc.choose(here);
            }
            self.frame_chosen();
        }
        let mut go = None;
        egui::ScrollArea::vertical()
            .id_salt("component uses")
            .auto_shrink(false)
            .show_rows(ui, 17.0, uses.len(), |ui, range| {
                for one in &uses[range] {
                    match one.thing {
                        Some(n) => {
                            let link = ui.link(RichText::new(&one.text).small());
                            if link.clicked() {
                                go = Some((one.map.clone(), Item::Of(At::Thing(n))));
                            }
                        }
                        None => {
                            ui.label(RichText::new(&one.text).small());
                        }
                    }
                }
            });
        if let Some((map, item)) = go {
            self.go(&map, Some(item));
        }
    }

    fn look_up_uses(&mut self, id: AssetId) {
        let revision = self.store.revision();
        let known = self.shelf.uses.as_ref();
        let is_dragged = self.drag.is_some();
        if known.is_some_and(|(of, at, _)| *of == id && (*at == revision || is_dragged)) {
            return;
        }
        let files = MapFiles {
            components: self.store.base.components.clone(),
            // Only their things count.
            drafts: (self.store.real_maps().iter())
                .map(|state| Draft::new((*state.map).clone()))
                .collect(),
        };
        let uses = uses::of_component(&files, id).into_iter().map(|one| {
            let map = one.file.trim_end_matches(".map").to_owned();
            let text = match one.thing {
                Some(n) => {
                    let name = self.store.map_name(&map);
                    format!("{}, number {n}", name.unwrap_or_else(|| map.clone()))
                }
                None => {
                    let file = one.file.rsplit('/').next().unwrap_or_default();
                    let name = file.trim_end_matches(".component");
                    format!("a part of {}", names::words(name))
                }
            };
            Use {
                map,
                thing: one.thing,
                text,
            }
        });
        self.shelf.uses = Some((id, revision, uses.collect()));
    }

    fn problems(&mut self, ui: &mut Ui) {
        let Some(checked) = &self.store.checked else {
            ui.weak("The maps are being checked…");
            return;
        };
        let mut all: Vec<Found> = checked.problems.clone();
        let mut stale: Vec<String> = checked.stale.iter().cloned().collect();
        // Those of the open map first, and what is worst.
        all.sort_by_key(|found| (!found.error, found.map != self.open));
        stale.retain(|key| self.store.by_key(key).is_some());
        let mut go = None;
        egui::ScrollArea::vertical()
            .id_salt("map problems")
            .auto_shrink(false)
            .show(ui, |ui| {
                if all.is_empty() {
                    ui.label("Nothing is wrong with the maps.");
                }
                for found in all.iter().take(300) {
                    ui.horizontal(|ui| {
                        let color = severity(found);
                        let (dot, _) = ui.allocate_exact_size(vec2(12.0, 18.0), Sense::hover());
                        ui.painter().circle_filled(dot.center(), 4.0, color);
                        let place = self.store.map_name(&found.map);
                        let place = place.unwrap_or_else(|| "Stories".to_owned());
                        ui.add_sized(
                            [120.0, 18.0],
                            egui::Label::new(RichText::new(place).weak())
                                .halign(egui::Align::Min)
                                .truncate(),
                        );
                        let text = names::words(&self.said(found));
                        if found.item.is_some() {
                            let line = ui.link(RichText::new(text).color(color));
                            #[cfg(test)]
                            ui.ctx().data_mut(|data| {
                                let id = egui::Id::unique(("map problem", "first"));
                                data.insert_temp(id, line.rect);
                            });
                            let line = line.on_hover_text("Choose it and look at it");
                            if line.clicked() {
                                go = Some(found.clone());
                            }
                        } else {
                            ui.colored_label(color, text);
                        }
                    });
                }
                for key in &stale {
                    let name = match self.store.by_key(key) {
                        Some(i) => &self.store.docs[i].map.name,
                        None => key,
                    };
                    ui.horizontal(|ui| {
                        let (dot, _) = ui.allocate_exact_size(vec2(12.0, 18.0), Sense::hover());
                        let gray = Color32::from_gray(130);
                        ui.painter()
                            .circle_stroke(dot.center(), 3.5, egui::Stroke::new(1.2, gray));
                        ui.weak(format!(
                            "The ways of the people of {name} are found again when it is saved."
                        ));
                    });
                }
            });
        if let Some(found) = go {
            self.go(&found.map, found.item);
        }
    }
}

#[cfg(test)]
mod tests {
    use gamedata::map::component::Components;

    use super::*;

    #[test]
    fn components_are_found_by_title_name_and_category() {
        let folder = crate::stories::testing::data().join("maps/components");
        let all = Components::load(&folder).unwrap();
        let names = |search: &str, category: Option<&str>| -> Vec<String> {
            let found = found(all.iter(), search, category);
            found.iter().map(|c| c.shown().to_owned()).collect()
        };
        assert_eq!(names("", None).len(), all.len());
        assert_eq!(names("old oak", None), ["Crown of the old oak", "Old oak"]);
        assert_eq!(names("mill sails", None), ["Sails of the mill"]);
        let one = all.iter().next().unwrap().category.clone();
        let of_one = names("", Some(&one)).len();
        assert!(of_one > 0 && of_one < all.len());
        assert!(names("no such thing", None).is_empty());
    }
}
