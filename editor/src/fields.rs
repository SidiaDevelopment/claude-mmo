//! The side of the window: the fields of the chosen element, or the values
//! the screen is shown with.

use engine::egui::{
    self, vec2, Color32, ComboBox, DragValue, Rect, RichText, Sense, Stroke, StrokeKind, Ui,
};
use interface::catalogue::ValueKind;
use std::collections::BTreeMap;

use interface::component::Value;
use interface::screen::{within, Anchor, Attach, By, Element, Fill, Font, Kind, Tint};
use interface::script;
use interface::style;
use interface::{component, skin, Catalogue, Component};

use crate::canvas::ElementDrag;
use crate::editing::{Ask, Editing, Tab};
use crate::icons;
use crate::styling;
use crate::workspace::{Shared, CHOSEN};

impl Editing {
    pub fn side(&mut self, ui: &mut Ui, shared: &mut Shared) {
        crate::shell::header(ui, "Inspector", |_| {});
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.tab, Tab::Element, "Element");
            ui.selectable_value(&mut self.tab, Tab::Preview, "Preview values")
                .on_hover_text("What the screen is shown with in place of the values of the game");
        });
        ui.separator();
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| match self.tab {
                Tab::Element => self.fields(ui, shared),
                Tab::Preview => {
                    if self.catalogue().values.is_empty() {
                        ui.weak(
                            "The game offers this screen no values: it can only show fixed things.",
                        );
                        return;
                    }
                    ui.weak(
                        "Change a value to see the screen in another state. Nothing here is \
                         saved. Click a name to copy it; pasted into a text it shows the value.",
                    );
                    ui.add_space(6.0);
                    if let Some(key) = self.preview.panel(ui, self.catalogue()) {
                        shared.note = format!("Copied {{{key}}}.");
                    }
                }
            });
    }

    fn fields(&mut self, ui: &mut Ui, shared: &mut Shared) {
        let Some(chosen) = self.doc.selected.clone() else {
            card(ui, "Nothing is chosen", |ui| {
                ui.weak("Click an element on the screen or in the list to change it.");
                ui.weak("Right click on the screen adds one where the mouse is.");
            });
            self.problems(ui, shared);
            return;
        };
        if self.doc.screen.find(&chosen).is_none() {
            self.doc.selected = None;
            return;
        }
        let area = self.area(shared);
        let catalogue = self.catalogue();
        let full = self.full(&chosen);

        // What it is, and how to point at it.
        let (_, name) = interface::screen::split(&chosen);
        let mut text = match &self.naming {
            Some((of, text)) if *of == chosen => text.clone(),
            _ => name.to_owned(),
        };
        let kind = self.doc.screen.find(&chosen).map(|e| e.kind.clone());
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if let Some(kind) = &kind {
                let (rect, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                icons::kind(ui.painter(), rect, kind, CHOSEN);
                ui.label(RichText::new(kind.label()).color(CHOSEN));
            }
            let field = egui::TextEdit::singleline(&mut text)
                .desired_width(f32::INFINITY)
                .font(egui::TextStyle::Heading);
            let field = ui
                .add(field)
                .on_hover_text("The name: part of the reference (F2)");
            if std::mem::take(&mut self.focus_name) {
                field.request_focus();
            }
            if field.lost_focus() {
                self.naming = None;
                if text != name {
                    self.doc.rename(&text);
                }
            } else if field.has_focus() {
                self.naming = Some((chosen.clone(), text));
            }
        });
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            ui.monospace(RichText::new(&full).color(Color32::from_gray(150)));
            let hint = "Copies the reference: the name to give to code, or to Claude";
            if ui.small_button("Copy").on_hover_text(hint).clicked() {
                ui.ctx().copy_text(full.clone());
                shared.note = format!("Copied {full}.");
            }
        });
        let Some(chosen) = self.doc.selected.clone() else {
            return;
        };
        let references = self.doc.screen.references();
        // What a button can show: the elements that are drawn after it.
        let later = references.iter().skip_while(|r| **r != chosen).skip(1);
        let offered: Vec<(String, &'static str)> = later
            .filter_map(|r| Some((r.clone(), self.doc.screen.find(r)?.kind.label())))
            .collect();
        // What fits each slot of its script: also an instance that holds one.
        let script_of = self.doc.screen.find(&chosen);
        let script_of = script_of.and_then(|e| script::find(&e.script.as_ref()?.name));
        let fitting: Vec<Vec<(String, &'static str)>> = script_of.map_or_else(Vec::new, |found| {
            let shown = self.shown(shared);
            let fits = |slot: &script::Slot| {
                let fits = references
                    .iter()
                    .filter(|r| script::resolve(&shown, r, slot.wants).is_some());
                fits.filter_map(|r| Some((r.clone(), self.doc.screen.find(r)?.kind.label())))
                    .collect()
            };
            found.slots.iter().map(fits).collect()
        });
        let focus_text = std::mem::take(&mut self.focus_text);
        let Some(element) = self.doc.screen.find_mut(&chosen) else {
            return;
        };

        // Where it is and how big: first, as it is the same for every type.
        let mut anchor = element.anchor;
        let mut attach = element.attach.clone();
        card(ui, "Transform", |ui| {
            grid("place").show(ui, |ui| {
                let wide = element.fill.width();
                let high = element.fill.height();
                ui.label(if wide || high {
                    "Position / room"
                } else {
                    "Position"
                })
                .on_hover_text(
                    "How far from the point it is placed from. In a direction it fills: \
                         the room left free at both sides.",
                );
                pair(ui, &mut element.offset, ["X", "Y"], f32::MIN);
                ui.end_row();
                ui.label("Size");
                pair(ui, &mut element.size, ["W", "H"], 1.0);
                ui.end_row();
                ui.label("Fills").on_hover_text(
                    "As wide or as high as what it is in, whatever size that has: for what is \
                     in a component, so that it follows the size of every instance.",
                );
                ComboBox::from_id_salt("fill")
                    .selected_text(element.fill.label())
                    .width(FIELD)
                    .show_ui(ui, |ui| {
                        for fill in Fill::ALL {
                            ui.selectable_value(&mut element.fill, fill, fill.label());
                        }
                    });
                ui.end_row();
                ui.label("Anchor").on_hover_text(
                    "The corner, side or middle that the element holds on to. With the bottom \
                     right, it keeps its distance from the bottom right in every window.",
                );
                tall(ui, 52.0, |ui| {
                    nine(ui, "anchor", &mut anchor);
                    ui.weak(anchor.label());
                });
                ui.end_row();
                ui.label("Placed from").on_hover_text(
                    "Usually what the element is in. Another element can be chosen instead, \
                     to stay beside or below it. Only elements drawn earlier can be chosen.",
                );
                let shown = attach
                    .as_ref()
                    .map_or("what it is in", |a| a.element.as_str());
                ComboBox::from_id_salt("attach")
                    .selected_text(shown.to_owned())
                    .width(FIELD)
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_label(attach.is_none(), "what it is in")
                            .clicked()
                        {
                            attach = None;
                        }
                        let earlier = references.iter().take_while(|r| **r != chosen);
                        for reference in earlier.filter(|r| !within(&chosen, r)) {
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
                ui.end_row();
                if let Some(attach) = &mut attach {
                    ui.label("From its");
                    tall(ui, 52.0, |ui| {
                        nine(ui, "point", &mut attach.point);
                        ui.weak(attach.point.label());
                    });
                    ui.end_row();
                }
            });
        });

        let mut ask = None;
        let label = element.kind.label();
        card(ui, label, |ui| {
            if let Kind::Instance {
                component,
                component_name,
                set,
            } = &mut element.kind
            {
                let found = shared.components.get(component);
                let known = found.is_some();
                // As it is called now; what the file says is only for one that is gone.
                let name = found.map_or(component_name.as_str(), |found| found.name.as_str());
                ui.horizontal(|ui| {
                    ui.label("of");
                    ui.strong(name).on_hover_text(component.to_string());
                    if !known {
                        ui.colored_label(skin::PROBLEM, "missing");
                    }
                    let hint = "Opens the component. What is changed there changes every \
                                instance of it.";
                    let open = egui::Button::new("Open");
                    if ui.add_enabled(known, open).on_hover_text(hint).clicked() {
                        ask = Some(Ask::OpenComponent);
                    }
                    let hint = "Puts the elements of the component here. They no longer follow it.";
                    let unpack = egui::Button::new("Unpack");
                    if ui.add_enabled(known, unpack).on_hover_text(hint).clicked() {
                        ask = Some(Ask::Unpack);
                    }
                });
                if let Some(found) = found {
                    overrides(ui, found, set, catalogue);
                }
            }
            kind_fields(
                ui,
                element,
                catalogue,
                focus_text,
                &offered,
                &shared.pictures,
            );
        });

        // What an element only has when it is given it: not shown until then,
        // and offered by the button below.
        let mut offered = Vec::new();
        let used = element.script.is_some();
        let hint = "Lets code of the game work with this element and others of the screen";
        if optional(ui, "Script", &chosen, used, hint, &mut offered, |ui| {
            script_fields(ui, &mut element.script, &fitting)
        }) {
            element.script = None;
        }

        let used = element.arrange.is_some();
        let hint = "Puts what is in the element in a row, in a column or in a grid";
        let removed = optional(ui, "Children", &chosen, used, hint, &mut offered, |ui| {
            grid("arrange").show(ui, |ui| {
                ui.label("Arranged").on_hover_text(
                    "Puts what is in the element side by side, below each other or in a grid, \
                     in the order of the list. Their own position does not count then. In a \
                     row, one that fills the height is as high as the row.",
                );
                let shown = element.arrange.map_or("each by itself", |a| a.by.label());
                ComboBox::from_id_salt("arrange")
                    .selected_text(shown)
                    .width(FIELD)
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_label(element.arrange.is_none(), "each by itself")
                            .clicked()
                        {
                            element.arrange = None;
                        }
                        for by in By::ALL {
                            let is = element.arrange.is_some_and(|a| a.by == by);
                            if ui.selectable_label(is, by.label()).clicked() {
                                let mut arrange = element.arrange.unwrap_or_default();
                                arrange.by = by;
                                element.arrange = Some(arrange);
                            }
                        }
                    });
                ui.end_row();
                let Some(arrange) = &mut element.arrange else {
                    return;
                };
                ui.label("Gap")
                    .on_hover_text("The room between two of them");
                pair(ui, &mut arrange.gap, ["X", "Y"], 0.0);
                ui.end_row();
                ui.label("Padding")
                    .on_hover_text("The room left free at the sides, and at the top and bottom");
                pair(ui, &mut arrange.padding, ["X", "Y"], 0.0);
                ui.end_row();
                if arrange.by == By::Grid {
                    ui.label("In a line");
                    ui.add_sized(
                        [NUMBER, 20.0],
                        DragValue::new(&mut arrange.columns).range(1..=64),
                    );
                    ui.end_row();
                    ui.label("Each is")
                        .on_hover_text("The size every one is given");
                    pair(ui, &mut arrange.cell, ["W", "H"], 1.0);
                    ui.end_row();
                }
            });
        });
        if removed {
            element.arrange = None;
        }

        let used = !element.visible.is_empty() || !element.hint.is_empty();
        let hint = "Shows the element only at times, or gives it a hint for the mouse";
        let removed = optional(ui, "Visibility", &chosen, used, hint, &mut offered, |ui| {
            grid("behaviour").show(ui, |ui| {
                ui.label("Shown");
                pick(
                    ui,
                    "visible",
                    &mut element.visible,
                    catalogue,
                    ValueKind::Flag,
                    "always",
                    "when ",
                );
                ui.end_row();
                ui.label("Hint");
                ui.add(
                    egui::TextEdit::singleline(&mut element.hint)
                        .hint_text("Shown while the mouse rests on it")
                        .desired_width(FIELD),
                );
                ui.end_row();
            });
        });
        if removed {
            element.visible.clear();
            element.hint.clear();
        }
        add_behaviour(ui, &chosen, &offered);
        if anchor != element.anchor || attach != element.attach {
            self.doc.rehang(&chosen, area, |element| {
                element.anchor = anchor;
                element.attach = attach;
            });
        }
        self.problems(ui, shared);
        if let Some(ask) = ask {
            self.apply(ask, shared);
        }
    }

    fn problems(&mut self, ui: &mut Ui, shared: &Shared) {
        let mut problems = self.doc.screen.problems();
        // A component is for many screens: which values it may use is theirs to say.
        if self.component_size.is_none() {
            // With what its instances set: the actions of their buttons.
            problems.extend(self.catalogue().unknown(&self.shown(shared)));
        }
        let whole = self.component_size.is_none();
        problems.extend(script::problems(&self.shown(shared), whole));
        if problems.is_empty() {
            return;
        }
        card(ui, "Problems", |ui| {
            for problem in problems {
                ui.label(RichText::new(problem).color(skin::PROBLEM));
            }
        });
    }
}

/// How wide the names of the fields are, and the fields themselves: the
/// same everywhere, so that they stand below each other.
const LABEL: f32 = 96.0;
const FIELD: f32 = 230.0;
const NUMBER: f32 = 111.0;

/// A part of the side with a title that folds it away.
fn card(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) {
    framed(ui, title, None, body);
}

/// The frame of a [`card`]. With a hint for it, a cross at the right of the
/// title takes the part away; true if it was clicked.
fn framed(ui: &mut Ui, title: &str, remove: Option<&str>, body: impl FnOnce(&mut Ui)) -> bool {
    ui.add_space(8.0);
    let mut removed = false;
    egui::Frame::new()
        .fill(Color32::from_gray(33))
        .stroke(Stroke::new(1.0, Color32::from_gray(52)))
        .corner_radius(6.0)
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let corner = ui.max_rect().right_top();
            let words = RichText::new(title).strong().color(Color32::from_gray(225));
            egui::CollapsingHeader::new(words)
                .id_salt(("card", title))
                .default_open(true)
                .show_unindented(ui, |ui| {
                    ui.add_space(4.0);
                    body(ui);
                });
            if let Some(hint) = remove {
                let place = egui::Rect::from_min_size(corner - vec2(22.0, 0.0), vec2(22.0, 20.0));
                let cross = egui::Button::new(RichText::new("×").size(15.0)).frame(false);
                removed = ui.put(place, cross).on_hover_text(hint).clicked();
            }
        });
    removed
}

/// A part that an element only has once it is given it. Until then it is
/// not shown, and added to `offered` for [`add_behaviour`]; shown, it has a
/// cross that takes it away again. `used`: the element has it. True if it is
/// to be taken away: the caller then makes its values as if it had never
/// been there.
fn optional(
    ui: &mut Ui,
    title: &'static str,
    of: &str,
    used: bool,
    hint: &'static str,
    offered: &mut Vec<(&'static str, &'static str)>,
    body: impl FnOnce(&mut Ui),
) -> bool {
    // Added, and nothing set in it yet.
    let id = opened_id(title, of);
    let opened = ui
        .ctx()
        .data(|data| data.get_temp::<bool>(id))
        .unwrap_or(false);
    if !used && !opened {
        offered.push((title, hint));
        return false;
    }
    let removed = framed(ui, title, Some("Takes this away from the element"), body);
    if removed {
        ui.ctx().data_mut(|data| data.remove::<bool>(id));
    }
    removed
}

fn opened_id(title: &str, of: &str) -> egui::Id {
    egui::Id::unique(("opened part", title, of))
}

/// Set for a picture of the list of [`add_behaviour`]: it opens by itself once.
pub static OPEN_ADD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The button below the parts of an element, with what it does not have yet.
fn add_behaviour(ui: &mut Ui, of: &str, offered: &[(&'static str, &'static str)]) {
    if offered.is_empty() {
        return;
    }
    ui.add_space(12.0);
    let button = ui
        .vertical_centered(|ui| ui.add_sized([220.0, 28.0], egui::Button::new("Add behaviour")))
        .inner;
    #[cfg(test)]
    ui.ctx()
        .data_mut(|data| data.insert_temp(egui::Id::unique("add behaviour"), button.rect));
    if OPEN_ADD.swap(false, std::sync::atomic::Ordering::Relaxed) {
        egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&button));
    }
    // What is typed to find one, while the list is open.
    let sought = egui::Id::unique("sought behaviour");
    let popup = egui::Popup::menu(&button)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_width(240.0);
            let mut text: String = ui.data(|data| data.get_temp(sought)).unwrap_or_default();
            let field = egui::TextEdit::singleline(&mut text)
                .hint_text("Search")
                .desired_width(f32::INFINITY);
            let field = ui.add(field);
            if !field.has_focus() && ui.memory(|m| m.focused().is_none()) {
                field.request_focus();
            }
            ui.add_space(2.0);
            let wanted = text.trim().to_lowercase();
            let found = offered.iter().filter(|(title, hint)| {
                title.to_lowercase().contains(&wanted) || hint.to_lowercase().contains(&wanted)
            });
            let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
            let mut picked = None;
            let mut none = true;
            for (index, (title, hint)) in found.enumerate() {
                none = false;
                let item = ui.button(*title).on_hover_text(*hint);
                #[cfg(test)]
                ui.ctx().data_mut(|data| {
                    data.insert_temp(egui::Id::unique(("add", *title)), item.rect)
                });
                // Enter takes the first that is found.
                if item.clicked() || (enter && index == 0) {
                    picked = Some(*title);
                }
            }
            if none {
                ui.weak("Nothing is called so.");
            }
            ui.data_mut(|data| data.insert_temp(sought, text));
            if let Some(title) = picked {
                ui.ctx()
                    .data_mut(|data| data.insert_temp(opened_id(title, of), true));
                ui.close();
            }
        });
    if popup.is_none() {
        ui.data_mut(|data| data.remove::<String>(sought));
    }
}

/// Names at the left, fields at the right.
fn grid(id: &str) -> egui::Grid {
    egui::Grid::new(id)
        .num_columns(2)
        .spacing([12.0, 7.0])
        .min_col_width(LABEL)
}

/// A field that is higher than a line: the row of its grid is as high.
fn tall(ui: &mut Ui, height: f32, body: impl FnOnce(&mut Ui)) {
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    ui.allocate_ui_with_layout(vec2(FIELD, height), layout, body);
}

/// Two numbers side by side, together as wide as a field.
fn pair(ui: &mut Ui, values: &mut [f32; 2], names: [&str; 2], least: f32) {
    ui.horizontal(|ui| {
        for (value, name) in values.iter_mut().zip(names) {
            let number = DragValue::new(value)
                .prefix(format!("{name}  "))
                .range(least..=f32::MAX);
            ui.add_sized([NUMBER, 20.0], number);
        }
    });
}

/// A small picture of a rectangle with its nine points, to choose one.
fn nine(ui: &mut Ui, id: &str, anchor: &mut Anchor) {
    let (rect, _) = ui.allocate_exact_size(vec2(66.0, 50.0), Sense::hover());
    let inner = rect.shrink(8.0);
    let painter = ui.painter().clone();
    painter.rect_filled(rect, 4.0, ui.visuals().extreme_bg_color);
    let line = Stroke::new(1.0, ui.visuals().weak_text_color());
    painter.rect_stroke(inner, 0.0, line, StrokeKind::Middle);
    for point in Anchor::ALL {
        let at = point.align().pos_in_rect(&inner);
        let spot = Rect::from_center_size(at, vec2(16.0, 14.0));
        let response = ui.interact(
            spot,
            ui.scope_id().with((id, point.label())),
            Sense::click(),
        );
        let chosen = *anchor == point;
        let (radius, color) = if chosen {
            (5.0, CHOSEN)
        } else if response.hovered() {
            (4.5, Color32::WHITE)
        } else {
            (3.0, ui.visuals().text_color())
        };
        painter.circle_filled(at, radius, color);
        if response.on_hover_text(point.label()).clicked() {
            *anchor = point;
        }
    }
}

/// Chooses a value of the game of one kind, or none.
fn pick(
    ui: &mut Ui,
    id: &str,
    key: &mut String,
    catalogue: &Catalogue,
    kind: ValueKind,
    none: &str,
    lead: &str,
) {
    let shown = if key.is_empty() {
        none.to_owned()
    } else {
        format!("{lead}{key}")
    };
    ComboBox::from_id_salt(id)
        .selected_text(shown)
        .width(FIELD)
        .show_ui(ui, |ui| {
            if ui.selectable_label(key.is_empty(), none).clicked() {
                key.clear();
            }
            let mut any = false;
            for value in catalogue.values.iter().filter(|v| v.kind == kind) {
                any = true;
                let label = ui.selectable_label(*key == value.key, value.key);
                if label.on_hover_text(value.about).clicked() {
                    value.key.clone_into(key);
                }
            }
            if !any {
                ui.weak("The game offers this screen nothing of the kind.");
            }
        });
}

/// A text of the screen, with a menu that puts in a value of the game.
fn text_field(ui: &mut Ui, text: &mut String, catalogue: &Catalogue, focus: bool) {
    ui.vertical(|ui| {
        let field = egui::TextEdit::multiline(text)
            .desired_rows(1)
            .desired_width(FIELD);
        let field = ui.add(field);
        if focus {
            field.request_focus();
        }
        let values: Vec<_> = catalogue
            .values
            .iter()
            .filter(|v| v.kind == ValueKind::Text)
            .collect();
        if !values.is_empty() {
            ui.menu_button("Insert a value of the game", |ui| {
                for value in values {
                    let hint = format!("{}\nShown here as: {}", value.about, value.sample);
                    if ui.button(value.key).on_hover_text(hint).clicked() {
                        text.push_str(&format!("{{{}}}", value.key));
                        ui.close();
                    }
                }
            });
        }
    });
}

fn tint(ui: &mut Ui, id: &str, tint: &mut Tint) {
    ui.horizontal(|ui| {
        if let Tint::Custom(color) = tint {
            ui.color_edit_button_srgba_unmultiplied(color);
        } else {
            let (rect, _) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
            ui.painter().rect_filled(rect, 3.0, tint.color());
        }
        ComboBox::from_id_salt(id)
            .selected_text(tint.label())
            .width(FIELD - 52.0)
            .show_ui(ui, |ui| {
                for named in Tint::NAMED {
                    ui.horizontal(|ui| {
                        let (rect, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                        ui.painter().rect_filled(rect, 2.0, named.color());
                        ui.selectable_value(tint, named, named.label());
                    });
                }
                let own = matches!(tint, Tint::Custom(_));
                if ui.selectable_label(own, "Own colour").clicked() && !own {
                    *tint = Tint::Custom(tint.color().to_srgba_unmultiplied());
                }
            });
    });
}

/// Where the inspector asks for a style to be opened on the styles page.
pub fn wanted_style() -> egui::Id {
    egui::Id::unique("open this style")
}

/// Chooses the look of an image among those there are, and opens it.
fn look_pick(ui: &mut Ui, name: &mut String) {
    let styles = style::current(ui.ctx());
    ui.horizontal(|ui| {
        ComboBox::from_id_salt("look")
            .selected_text(name.clone())
            .width(FIELD - 52.0)
            .show_ui(ui, |ui| {
                for choice in styles.looks() {
                    ui.selectable_value(name, choice.clone(), choice);
                }
            });
        let Some(sort) = styles.sort_of(name) else {
            return;
        };
        let hint = "Opens the look, to change it everywhere";
        if ui.small_button("Edit").on_hover_text(hint).clicked() {
            let wanted = Some((sort, name.clone()));
            ui.ctx().data_mut(|d| d.insert_temp(wanted_style(), wanted));
        }
    });
}

/// Chooses what the game does on a click.
fn action_pick(ui: &mut Ui, id: &str, action: &mut String, catalogue: &Catalogue) {
    let shown = if action.is_empty() {
        "nothing"
    } else {
        action.as_str()
    };
    ComboBox::from_id_salt(id)
        .selected_text(shown.to_owned())
        .width(FIELD)
        .show_ui(ui, |ui| {
            for (name, about) in catalogue.actions {
                let label = ui.selectable_label(action == name, *name);
                if label.on_hover_text(*about).clicked() {
                    (*name).clone_into(action);
                }
            }
            if catalogue.actions.is_empty() {
                ui.weak("The game offers this screen no actions yet.");
            }
        });
}

/// The script of an element and what is in its slots. `fitting`: for each
/// slot of the script, the elements that can be put in it.
fn script_fields(
    ui: &mut Ui,
    attached: &mut Option<script::Attached>,
    fitting: &[Vec<(String, &'static str)>],
) {
    grid("script").show(ui, |ui| {
        ui.label("Runs").on_hover_text(
            "Code of the game that works with elements of this screen. Its slots say with \
             which: drag them from the list of elements onto the slots.",
        );
        let now = attached.as_ref().map(|a| a.name.clone());
        let shown = match &now {
            None => "none".to_owned(),
            Some(name) => match script::find(name) {
                Some(found) => found.title().to_owned(),
                None => format!("{name} (unknown)"),
            },
        };
        let mut picked = None;
        let menu = ui.menu_button(format!("{shown}  ⏷"), |ui| {
            if ui.selectable_label(now.is_none(), "none").clicked() {
                picked = Some(None);
                ui.close();
            }
            ui.separator();
            script_menu(ui, "", now.as_deref(), &mut picked);
        });
        if let Some(found) = now.as_deref().and_then(script::find) {
            let hint = format!(
                "{}\n{}\nIn files: \"{}\"",
                found.path, found.about, found.name
            );
            menu.response.on_hover_text(hint);
        }
        match picked {
            Some(None) => *attached = None,
            Some(Some(found)) if now.as_deref() != Some(found.name) => {
                *attached = Some(script::Attached {
                    name: found.name.to_owned(),
                    refs: BTreeMap::new(),
                });
            }
            _ => {}
        }
        ui.end_row();
        let Some(attached) = attached else {
            return;
        };
        let Some(found) = script::find(&attached.name) else {
            return;
        };
        for (index, wanted) in found.slots.iter().enumerate() {
            let hint = format!("{}\nTakes {}.", wanted.about, wanted.wants.label());
            ui.label(wanted.name.replace('_', " ")).on_hover_text(hint);
            let none = Vec::new();
            let offered = fitting.get(index).unwrap_or(&none);
            let kinds: Vec<&str> = offered.iter().map(|(_, kind)| *kind).collect();
            let before = attached.refs.get(wanted.name).cloned().unwrap_or_default();
            let mut reference = before.clone();
            let id = format!("slot {}", wanted.name);
            slot(ui, &id, &mut reference, offered, &kinds);
            ui.end_row();
            if reference == before {
                continue;
            }
            if reference.is_empty() {
                attached.refs.remove(wanted.name);
            } else {
                attached.refs.insert(wanted.name.to_owned(), reference);
            }
        }
    });
}

/// The scripts under `folder` ("" or `Popup/`), folders first. `picked`:
/// what was clicked.
fn script_menu(
    ui: &mut Ui,
    folder: &str,
    now: Option<&str>,
    picked: &mut Option<Option<&'static script::Script>>,
) {
    let inside = script::SCRIPTS
        .iter()
        .filter_map(|found| Some((found, found.path.strip_prefix(folder)?)));
    let mut folders: Vec<&str> = Vec::new();
    let mut here = Vec::new();
    for (found, rest) in inside {
        match rest.split_once('/') {
            Some((name, _)) if !folders.contains(&name) => folders.push(name),
            Some(_) => {}
            None => here.push((found, rest)),
        }
    }
    folders.sort_unstable();
    here.sort_by_key(|(_, name)| *name);
    for name in folders {
        ui.menu_button(name, |ui| {
            script_menu(ui, &format!("{folder}{name}/"), now, picked);
        });
    }
    for (found, name) in here {
        let is = now == Some(found.name);
        let choice = ui.selectable_label(is, name);
        if choice.on_hover_text(found.about).clicked() {
            *picked = Some(Some(found));
            ui.close();
        }
    }
}

/// A field that holds another element: one is dragged onto it from the list
/// of elements, or chosen. `kinds` are the types that fit.
fn slot(
    ui: &mut Ui,
    id: &str,
    reference: &mut String,
    offered: &[(String, &'static str)],
    kinds: &[&str],
) {
    let fits = |wanted: &str| {
        offered
            .iter()
            .any(|(reference, kind)| reference == wanted && kinds.contains(kind))
    };
    // A box as in the list of elements: what is in it, and of what type.
    let (rect, field) = ui.allocate_exact_size(vec2(FIELD, 22.0), Sense::click());
    #[cfg(test)]
    ui.ctx()
        .data_mut(|data| data.insert_temp(egui::Id::unique(("slot", id)), rect));
    let carried = egui::DragAndDrop::payload::<ElementDrag>(ui.ctx());
    let over = field.dnd_hover_payload::<ElementDrag>().is_some();
    // While one is carried, every field says whether it would take it.
    let line = match &carried {
        Some(carried) if fits(&carried.0) && over => Stroke::new(2.0, skin::GAIN),
        Some(carried) if fits(&carried.0) => Stroke::new(1.0, skin::GAIN.gamma_multiply(0.6)),
        Some(_) if over => Stroke::new(2.0, skin::PROBLEM),
        _ => Stroke::new(1.0, Color32::from_gray(70)),
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 4.0, Color32::from_gray(18));
    painter.rect_stroke(rect, 4.0, line, StrokeKind::Inside);
    let font = egui::TextStyle::Body.resolve(ui.style());
    let left = rect.left_center() + vec2(8.0, 0.0);
    let kind = offered
        .iter()
        .find(|(r, _)| r == reference)
        .map(|(_, k)| *k);
    let (words, color) = match (reference.is_empty(), kind) {
        (true, _) => ("none: drag one here".to_owned(), Color32::from_gray(120)),
        (false, Some(_)) => (reference.clone(), Color32::from_gray(225)),
        (false, None) => (format!("{reference} (does not fit)"), skin::PROBLEM),
    };
    let clip = rect.with_max_x(rect.right() - 26.0);
    painter
        .with_clip_rect(clip)
        .text(left, egui::Align2::LEFT_CENTER, words, font, color);
    if let Some(dropped) = field.dnd_release_payload::<ElementDrag>() {
        if fits(&dropped.0) {
            dropped.0.clone_into(reference);
        }
    }
    let hint = match kind {
        Some(kind) => format!("{reference}, {}. Drag another here.", kind.to_lowercase()),
        None => "Drag an element from the list of elements here.".to_owned(),
    };
    field.on_hover_text(hint);
    // The list of what fits, for choosing without dragging.
    let corner = Rect::from_min_max(egui::pos2(rect.right() - 24.0, rect.top()), rect.max);
    let builder = egui::UiBuilder::new().max_rect(corner).id_salt(id);
    ui.scope_builder(builder, |ui| {
        ui.visuals_mut().widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
        ui.menu_button("⏷", |ui| {
            if ui.selectable_label(reference.is_empty(), "none").clicked() {
                reference.clear();
                ui.close();
            }
            let fitting = offered.iter().filter(|(_, kind)| kinds.contains(kind));
            for (choice, kind) in fitting {
                let label = format!("{choice}   ({})", kind.to_lowercase());
                if ui.selectable_label(reference == choice, label).clicked() {
                    choice.clone_into(reference);
                    ui.close();
                }
            }
        });
    });
}

/// What an instance has of its own: the words of the texts and what the
/// buttons of its component do. What is the same as in the component is not
/// kept.
fn overrides(
    ui: &mut Ui,
    found: &Component,
    set: &mut BTreeMap<String, Value>,
    catalogue: &Catalogue,
) {
    fn walk<'a>(elements: &'a [Element], parent: &str, all: &mut Vec<(String, &'a Element)>) {
        for element in elements {
            let reference = interface::screen::join(parent, &element.name);
            all.push((reference.clone(), element));
            walk(&element.children, &reference, all);
        }
    }
    let mut all = Vec::new();
    walk(&found.elements, "", &mut all);
    let mut rows: Vec<(String, &Element, &str, &str)> = Vec::new();
    for (reference, element) in &all {
        match &element.kind {
            Kind::Text { .. } => rows.push((reference.clone(), element, "text", "Text")),
            Kind::Image { color: Some(_), .. } => {
                rows.push((reference.clone(), element, "color", "Colour"));
            }
            Kind::Bar { .. } => rows.push((reference.clone(), element, "value", "Shows")),
            Kind::Button { .. } => {
                rows.push((reference.clone(), element, "action", "On click"));
                rows.push((reference.clone(), element, "selected", "Lit"));
                rows.push((reference.clone(), element, "enabled", "Works"));
                rows.push((reference.clone(), element, "hint", "Hint"));
            }
            _ => {}
        }
    }
    if rows.is_empty() {
        return;
    }
    ui.add_space(6.0);
    ui.label(RichText::new("In this instance").color(Color32::from_gray(160)))
        .on_hover_text("What this instance has of its own. The rest is as in the component.");
    ui.add_space(2.0);
    grid("overrides").show(ui, |ui| {
        for (reference, element, field, label) in rows {
            let key = component::key_of(&reference, field);
            let usual = component::field(element, field).unwrap_or(Value::String(String::new()));
            let own = set.get(&key).cloned();
            let before = own.clone().unwrap_or_else(|| usual.clone());
            let mut value = before.clone();
            // Its own values stand out; the arrow beside takes them back.
            let mut reset = false;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let name = RichText::new(label);
                let name = if own.is_some() {
                    name.color(CHOSEN)
                } else {
                    name
                };
                ui.label(name).on_hover_text(format!("Of {reference}"));
                let hint = "Its own in this instance. Click: as in the component again";
                reset = own.is_some() && ui.small_button("⟲").on_hover_text(hint).clicked();
            });
            ui.horizontal(|ui| {
                if field == "color" {
                    let was = component::value_tint(&value).unwrap_or_default();
                    let mut color = was;
                    tint(ui, &key, &mut color);
                    if color != was {
                        value = component::tint_value(color);
                    }
                } else {
                    let mut text = value.as_str().unwrap_or_default().to_owned();
                    let flag = ValueKind::Flag;
                    match field {
                        "text" => text_field(ui, &mut text, catalogue, false),
                        "action" => action_pick(ui, &key, &mut text, catalogue),
                        "selected" => pick(ui, &key, &mut text, catalogue, flag, "never", "when "),
                        "enabled" => pick(ui, &key, &mut text, catalogue, flag, "always", "when "),
                        "value" => {
                            pick(
                                ui,
                                &key,
                                &mut text,
                                catalogue,
                                ValueKind::Part,
                                "nothing",
                                "",
                            );
                        }
                        _ => {
                            let hint = "Shown while the mouse rests on it";
                            let field = egui::TextEdit::singleline(&mut text).hint_text(hint);
                            ui.add(field.desired_width(FIELD));
                        }
                    }
                    value = Value::String(text);
                }
            });
            if reset {
                value = usual.clone();
            }
            ui.end_row();
            // Only what was changed here: nothing is tidied behind the back.
            if value == before {
                continue;
            }
            if value == usual {
                set.remove(&key);
            } else {
                set.insert(key, value);
            }
        }
    });
}

/// The fields that only one type of element has.
fn kind_fields(
    ui: &mut Ui,
    element: &mut Element,
    catalogue: &Catalogue,
    focus: bool,
    offered: &[(String, &'static str)],
    pictures: &[String],
) {
    let mut new_size = None;
    grid("kind").show(ui, |ui| match &mut element.kind {
        Kind::Group => {
            ui.weak("Holds other elements together;\nnothing of its own is drawn.");
            ui.end_row();
        }
        Kind::Image {
            look,
            picture,
            borders,
            color,
        } => {
            ui.label("Picture").on_hover_text(
                "A PNG file of assets/ui/images. Put a file there and it is in this list. \
                     None: a drawn look instead.",
            );
            let known = picture.is_empty() || pictures.contains(picture);
            let shown = match (picture.is_empty(), known) {
                (true, _) => "none: a drawn look".to_owned(),
                (false, true) => picture.clone(),
                (false, false) => format!("{picture} (missing)"),
            };
            ComboBox::from_id_salt("picture")
                .selected_text(shown)
                .width(FIELD)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(picture.is_empty(), "none: a drawn look")
                        .clicked()
                    {
                        picture.clear();
                    }
                    for choice in pictures {
                        ui.selectable_value(picture, choice.clone(), choice);
                    }
                    if pictures.is_empty() {
                        ui.weak("There are no PNG files in assets/ui/images yet.");
                    }
                });
            ui.end_row();
            if picture.is_empty() {
                ui.label("Look").on_hover_text(
                    "What is drawn: a box or a line of the styles, or a fixed shape \
                         (coin, cross, medallion).",
                );
                look_pick(ui, look);
                ui.end_row();
            } else {
                if let Some(texture) = interface::picture::get(ui.ctx(), picture) {
                    ui.label("");
                    tall(ui, 58.0, |ui| {
                        let size = texture.resolution_vec2();
                        let small = egui::Image::new(&texture).max_size(vec2(96.0, 56.0));
                        ui.add(small);
                        ui.weak(format!("{} x {}", size.x, size.y));
                    });
                    ui.end_row();
                }
                ui.label("Borders").on_hover_text(
                    "Left, top, right and bottom, in points of the picture: they keep \
                         their size when the picture is stretched, only the middle grows. \
                         All 0: the whole picture is stretched.",
                );
                ui.horizontal(|ui| {
                    for (border, name) in borders.iter_mut().zip(["L", "T", "R", "B"]) {
                        let number = DragValue::new(border)
                            .prefix(format!("{name} "))
                            .range(0.0..=4096.0);
                        ui.add_sized([52.0, 20.0], number);
                    }
                });
                ui.end_row();
            }
            ui.label("Colour").on_hover_text(
                "Tints a picture. Of a drawn look, it takes the place of the fill of a \
                     box or of the lines of a cross.",
            );
            ui.horizontal(|ui| {
                let mut own = color.is_some();
                ui.checkbox(&mut own, "");
                match (own, &mut *color) {
                    (true, Some(color)) => tint(ui, "color", color),
                    (true, None) => *color = Some(Tint::White),
                    (false, _) => {
                        *color = None;
                        ui.weak("as it is");
                    }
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
            wrap,
        } => {
            ui.label("Text");
            text_field(ui, text, catalogue, focus);
            ui.end_row();
            ui.label("Font");
            ui.horizontal(|ui| {
                ui.selectable_value(font, Font::Body, "Body");
                ui.selectable_value(font, Font::Display, "Title");
                ui.add(
                    DragValue::new(text_size)
                        .range(6.0..=200.0)
                        .speed(0.25)
                        .suffix(" px"),
                );
            });
            ui.end_row();
            ui.label("Colour");
            tint(ui, "color", color);
            ui.end_row();
            ui.label("Stands");
            ui.horizontal(|ui| {
                nine(ui, "align", align);
                ui.vertical(|ui| {
                    ui.weak(format!("at the {}\nof its box", align.label()));
                    ui.checkbox(shadow, "Shadow");
                    ui.checkbox(wrap, "Several lines")
                        .on_hover_text("Long text goes on in the next line of its box");
                });
            });
            ui.end_row();
        }
        Kind::Bar { value, fill } => {
            ui.label("Shows");
            pick(
                ui,
                "value",
                value,
                catalogue,
                ValueKind::Part,
                "nothing",
                "",
            );
            ui.end_row();
            ui.label("Fill").on_hover_text(
                "The element that is shown as much of its width as the value says. Drag \
                     an image here from the list of elements.",
            );
            slot(ui, "fill", fill, offered, &["Image"]);
            ui.end_row();
        }
        Kind::Button {
            action,
            selected,
            enabled,
            image,
            label,
            tints,
        } => {
            ui.label("On click");
            action_pick(ui, "action", action, catalogue);
            ui.end_row();
            ui.label("Lit");
            pick(
                ui,
                "selected",
                selected,
                catalogue,
                ValueKind::Flag,
                "never",
                "when ",
            );
            ui.end_row();
            ui.label("Works");
            pick(
                ui,
                "enabled",
                enabled,
                catalogue,
                ValueKind::Flag,
                "always",
                "when ",
            );
            ui.end_row();
            ui.label("Image").on_hover_text(
                "The element that shows the button: it changes with the mouse on the \
                     button. Drag an image here from the list of elements.",
            );
            slot(ui, "image", image, offered, &["Image"]);
            ui.end_row();
            ui.label("Label").on_hover_text(
                "The words or the icon of the button. Drag a text or an image here from \
                     the list of elements.",
            );
            slot(ui, "label", label, offered, &["Text", "Image"]);
            ui.end_row();
            ui.label(RichText::new("Laid over").color(Color32::from_gray(160)))
                .on_hover_text(
                    "The colours the button lays over its image and its label. The \
                         opacity of a colour is how much of it; 0 changes nothing.",
                );
            ui.end_row();
            styling::tint_fields(ui, tints);
        }
        Kind::Instance { .. } => {}
        Kind::GamePart { part } => {
            ui.label("Part");
            ComboBox::from_id_salt("part")
                .selected_text(part.clone())
                .width(FIELD)
                .show_ui(ui, |ui| {
                    for offered in catalogue.game_parts {
                        let label = ui.selectable_label(part == offered.name, offered.name);
                        if label.on_hover_text(offered.about).clicked() {
                            offered.name.clone_into(part);
                            new_size = Some(offered.size);
                        }
                    }
                });
            ui.end_row();
            ui.label("");
            ui.weak("The game draws it and decides its size.\nThe anchor is the point that stays.");
            ui.end_row();
        }
    });
    if let Some(size) = new_size {
        element.size = size;
    }
}
