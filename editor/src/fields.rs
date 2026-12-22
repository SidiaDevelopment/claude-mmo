//! The side of the window: the fields of the chosen element, or the values
//! the screen is shown with.

use engine::egui::{
    self, vec2, Color32, ComboBox, DragValue, Rect, RichText, Sense, Stroke, StrokeKind, Ui,
};
use interface::catalogue::ValueKind;
use interface::screen::{within, Anchor, Attach, Element, Font, Icon, Kind, Tint};
use interface::style::{self, Sort};
use interface::{skin, Catalogue};

use crate::editing::{Editing, Tab};
use crate::icons;
use crate::workspace::{Shared, CHOSEN};

impl Editing {
    pub fn side(&mut self, ui: &mut Ui, shared: &mut Shared) {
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
            ui.add_space(8.0);
            ui.label("Nothing is chosen.");
            ui.add_space(4.0);
            ui.weak("Click an element on the screen or in the list to change it.");
            ui.weak("Right click on the screen adds one where the mouse is.");
            self.problems(ui);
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
        ui.horizontal(|ui| {
            if let Some(kind) = &kind {
                let (rect, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                icons::kind(ui.painter(), rect, kind, CHOSEN);
                ui.label(RichText::new(kind.label()).strong());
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
        ui.horizontal(|ui| {
            ui.weak("Reference");
            ui.monospace(&full);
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
        let focus_text = std::mem::take(&mut self.focus_text);
        let Some(element) = self.doc.screen.find_mut(&chosen) else {
            return;
        };

        section(ui, element.kind.label());
        kind_fields(ui, element, catalogue, focus_text);

        section(ui, "Place");
        egui::Grid::new("place")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                ui.label("Position");
                ui.horizontal(|ui| {
                    ui.add(DragValue::new(&mut element.offset[0]).prefix("X  "));
                    ui.add(DragValue::new(&mut element.offset[1]).prefix("Y  "));
                })
                .response
                .on_hover_text("How far from the point it is placed from");
                ui.end_row();
                ui.label("Size");
                ui.horizontal(|ui| {
                    let least = 1.0..=f32::MAX;
                    ui.add(
                        DragValue::new(&mut element.size[0])
                            .prefix("W  ")
                            .range(least.clone()),
                    );
                    ui.add(
                        DragValue::new(&mut element.size[1])
                            .prefix("H  ")
                            .range(least),
                    );
                });
                ui.end_row();
            });
        ui.add_space(4.0);
        let mut anchor = element.anchor;
        let mut attach = element.attach.clone();
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label("Anchor").on_hover_text(
                    "The corner, side or middle that the element holds on to. With the bottom \
                     right, it keeps its distance from the bottom right in every window.",
                );
                nine(ui, "anchor", &mut anchor);
                ui.weak(anchor.label());
            });
            ui.add_space(16.0);
            ui.vertical(|ui| {
                ui.label("Placed from").on_hover_text(
                    "Usually what the element is in. Another element can be chosen instead, \
                     to stay beside or below it. Only elements drawn earlier can be chosen.",
                );
                let shown = attach
                    .as_ref()
                    .map_or("what it is in", |a| a.element.as_str());
                ComboBox::from_id_salt("attach")
                    .selected_text(shown.to_owned())
                    .width(190.0)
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
                if let Some(attach) = &mut attach {
                    ui.horizontal(|ui| {
                        nine(ui, "point", &mut attach.point);
                        ui.weak(format!("from its\n{}", attach.point.label()));
                    });
                }
            });
        });

        section(ui, "Behaviour");
        egui::Grid::new("behaviour")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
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
                        .desired_width(230.0),
                );
                ui.end_row();
            });
        if anchor != element.anchor || attach != element.attach {
            self.doc.rehang(&chosen, area, |element| {
                element.anchor = anchor;
                element.attach = attach;
            });
        }
        self.problems(ui);
    }

    fn problems(&mut self, ui: &mut Ui) {
        let mut problems = self.doc.screen.problems();
        problems.extend(self.catalogue().unknown(&self.doc.screen));
        if problems.is_empty() {
            return;
        }
        section(ui, "Problems");
        for problem in problems {
            ui.label(RichText::new(problem).color(skin::PROBLEM));
        }
    }
}

fn section(ui: &mut Ui, title: &str) {
    ui.add_space(10.0);
    ui.label(RichText::new(title).strong().color(Color32::from_gray(210)));
    ui.separator();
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
        .width(230.0)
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
            .desired_width(230.0);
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
            .width(170.0)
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

/// Chooses the style of an element among those there are, and opens it.
fn style_pick(ui: &mut Ui, sort: Sort, name: &mut String) {
    let styles = style::current(ui.ctx());
    ui.horizontal(|ui| {
        let known = styles.has(sort, name);
        let shown = if known {
            name.clone()
        } else {
            format!("{name} (missing)")
        };
        ComboBox::from_id_salt(("style", sort.label()))
            .selected_text(shown)
            .width(170.0)
            .show_ui(ui, |ui| {
                for choice in styles.names(sort) {
                    ui.selectable_value(name, choice.clone(), choice);
                }
            });
        let hint = "Opens the style, to change how it looks everywhere";
        if ui.small_button("Edit").on_hover_text(hint).clicked() {
            let wanted = Some((sort, name.clone()));
            ui.ctx().data_mut(|d| d.insert_temp(wanted_style(), wanted));
        }
    });
}

/// The fields that only one type of element has.
fn kind_fields(ui: &mut Ui, element: &mut Element, catalogue: &Catalogue, focus: bool) {
    let mut new_size = None;
    egui::Grid::new("kind")
        .num_columns(2)
        .spacing([12.0, 6.0])
        .show(ui, |ui| match &mut element.kind {
            Kind::Group => {
                ui.weak("Holds other elements together;\nnothing of its own is drawn.");
                ui.end_row();
            }
            Kind::Divider { style } => {
                ui.label("Style");
                style_pick(ui, Sort::Divider, style);
                ui.end_row();
            }
            Kind::Frame { style } => {
                ui.label("Style");
                style_pick(ui, Sort::Frame, style);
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
            Kind::Bar {
                value,
                text,
                color,
                style,
            } => {
                ui.label("Style");
                style_pick(ui, Sort::Bar, style);
                ui.end_row();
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
                ui.label("Text on it");
                text_field(ui, text, catalogue, focus);
                ui.end_row();
                ui.label("Colour");
                tint(ui, "color", color);
                ui.end_row();
            }
            Kind::Badge { text, caption } => {
                ui.label("Number");
                text_field(ui, text, catalogue, focus);
                ui.end_row();
                ui.label("Caption");
                ui.text_edit_singleline(caption);
                ui.end_row();
            }
            Kind::Icon { icon } => {
                ui.label("Icon");
                ui.selectable_value(icon, Icon::Coin, "Coin");
                ui.end_row();
            }
            Kind::Button {
                text,
                action,
                selected,
                style,
                enabled,
            } => {
                ui.label("Text");
                text_field(ui, text, catalogue, focus);
                ui.end_row();
                ui.label("Style");
                style_pick(ui, Sort::Button, style);
                ui.end_row();
                ui.label("On click");
                let shown = if action.is_empty() {
                    "nothing"
                } else {
                    action.as_str()
                };
                ComboBox::from_id_salt("action")
                    .selected_text(shown.to_owned())
                    .width(230.0)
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
            }
            Kind::Component { component } => {
                ui.label("Part");
                ComboBox::from_id_salt("component")
                    .selected_text(component.clone())
                    .width(230.0)
                    .show_ui(ui, |ui| {
                        for part in catalogue.components {
                            let label = ui.selectable_label(component == part.name, part.name);
                            if label.on_hover_text(part.about).clicked() {
                                part.name.clone_into(component);
                                new_size = Some(part.size);
                            }
                        }
                    });
                ui.end_row();
                ui.label("");
                ui.weak(
                    "The game draws it and decides its size.\nThe anchor is the point that stays.",
                );
                ui.end_row();
            }
        });
    if let Some(size) = new_size {
        element.size = size;
    }
}
