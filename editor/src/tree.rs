//! The list of the elements of a screen, each under what it is in. Elements
//! are chosen, renamed and dragged to another place here.

use std::collections::{HashMap, HashSet};

use engine::egui::{
    self, pos2, vec2, Align2, Color32, FontId, Rect, Sense, Shape, Stroke, StrokeKind, Ui,
};
use interface::screen::{join, within, Element, Kind};

use ids::AssetId;
use interface::Component;

use crate::edit::Drop;
use crate::editing::{menu, Ask, Editing};
use crate::icons;
use crate::workspace::{Shared, CHOSEN};

const ROW: f32 = 25.0;
const STEP: f32 = 16.0;

/// What happened in the list during a frame.
#[derive(Default)]
struct Happened {
    chosen: Option<String>,
    folded: Option<String>,
    dragged: Option<String>,
    rename: Option<String>,
    asked: Option<Ask>,
    /// Where the dragged element would land.
    drop: Option<(String, Drop)>,
    /// The name field lost the keyboard: the name is done.
    named: bool,
}

/// What the rows need to know.
struct Rows<'a> {
    chosen: Option<&'a str>,
    collapsed: &'a HashSet<String>,
    dragging: Option<&'a str>,
    naming: &'a mut Option<(String, String)>,
    focus_name: &'a mut bool,
    can_paste: bool,
    catalogue: &'static interface::Catalogue,
    components: &'a HashMap<AssetId, Component>,
}

impl Editing {
    pub fn tree(&mut self, ui: &mut Ui, shared: &mut Shared) {
        crate::shell::header(ui, "Hierarchy", |_| {});
        if let Some(size) = &mut self.component_size {
            ui.horizontal(|ui| {
                ui.weak("Size of an instance");
                ui.add(
                    egui::DragValue::new(&mut size[0])
                        .range(1.0..=4000.0)
                        .prefix("W "),
                );
                ui.add(
                    egui::DragValue::new(&mut size[1])
                        .range(1.0..=4000.0)
                        .prefix("H "),
                )
                .on_hover_text("How big a new instance of the component is");
            });
        }
        let mut happened = Happened::default();
        let mut rows = Rows {
            chosen: self.doc.selected.as_deref(),
            collapsed: &self.collapsed,
            dragging: self.list_drag.as_deref(),
            naming: &mut self.naming,
            focus_name: &mut self.focus_name,
            can_paste: shared.clipboard.is_some(),
            catalogue: interface::catalogue::of(&self.doc.screen.name),
            components: &shared.components,
        };
        egui::ScrollArea::vertical()
            .id_salt("elements")
            .auto_shrink(false)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                if self.doc.screen.elements.is_empty() {
                    ui.add_space(12.0);
                    ui.weak("Nothing here yet. Add an element with the tools at the top.");
                }
                rows.show(ui, &self.doc.screen.elements, "", 0, &mut happened);
            });

        if happened.named {
            if let Some((of, text)) = self.naming.take() {
                self.doc.selected = Some(of);
                self.doc.rename(&text);
            }
        }
        if let Some(reference) = happened.chosen {
            self.doc.selected = Some(reference);
        }
        if let Some(reference) = happened.folded {
            if !self.collapsed.remove(&reference) {
                self.collapsed.insert(reference);
            }
        }
        if let Some(reference) = happened.rename {
            self.doc.selected = Some(reference);
            self.start_naming();
        }
        if let Some(reference) = happened.dragged {
            // Also for the fields of a button that take an element.
            let carried = crate::canvas::ElementDrag(reference.clone());
            egui::DragAndDrop::set_payload(ui.ctx(), carried);
            // What is chosen stays: the dragged one may be for a field of it.
            self.list_drag = Some(reference);
        }
        if let Some(ask) = happened.asked {
            self.menu_at = None;
            self.apply(ask, shared);
        }
        if let Some(dragged) = self.list_drag.clone() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            if ui.input(|i| i.pointer.any_released()) {
                if let Some((target, drop)) = happened.drop {
                    let area = self.area(shared);
                    self.doc.drop_on(&dragged, &target, drop, area);
                    if drop == Drop::Into {
                        self.collapsed.remove(&target);
                    }
                }
                self.list_drag = None;
            } else if !ui.input(|i| i.pointer.any_down()) {
                self.list_drag = None;
            }
        }
    }
}

impl Rows<'_> {
    fn show(
        &mut self,
        ui: &mut Ui,
        elements: &[Element],
        parent: &str,
        depth: usize,
        happened: &mut Happened,
    ) {
        for element in elements {
            let reference = join(parent, &element.name);
            self.row(ui, element, &reference, depth, happened);
            if !self.collapsed.contains(&reference) {
                self.show(ui, &element.children, &reference, depth + 1, happened);
            }
        }
    }

    fn row(
        &mut self,
        ui: &mut Ui,
        element: &Element,
        reference: &str,
        depth: usize,
        happened: &mut Happened,
    ) {
        let size = vec2(ui.available_width(), ROW);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
        let is_chosen = self.chosen == Some(reference);
        let painter = ui.painter().clone();
        if is_chosen {
            painter.rect_filled(rect, 4.0, ui.visuals().selection.bg_fill);
        } else if response.hovered() && self.dragging.is_none() {
            painter.rect_filled(rect, 4.0, ui.visuals().widgets.hovered.weak_bg_fill);
        }
        let left = rect.left() + 6.0 + depth as f32 * STEP;
        let fold = Rect::from_min_size(pos2(left, rect.top()), vec2(14.0, ROW));
        let text_color = if is_chosen {
            Color32::WHITE
        } else {
            ui.visuals().text_color()
        };
        if !element.children.is_empty() {
            let c = fold.center();
            let points = if self.collapsed.contains(reference) {
                vec![
                    c + vec2(-3.0, -5.0),
                    c + vec2(4.0, 0.0),
                    c + vec2(-3.0, 5.0),
                ]
            } else {
                vec![
                    c + vec2(-5.0, -3.0),
                    c + vec2(5.0, -3.0),
                    c + vec2(0.0, 4.0),
                ]
            };
            painter.add(Shape::convex_polygon(points, text_color, Stroke::NONE));
        }
        let picture = Rect::from_min_size(pos2(left + 16.0, rect.top() + 3.5), vec2(18.0, 18.0));
        icons::kind(&painter, picture, &element.kind, text_color);
        let name_left = left + 40.0;

        let naming_this = self.naming.as_ref().is_some_and(|(of, _)| of == reference);
        if naming_this {
            if let Some((_, text)) = self.naming.as_mut() {
                let field = Rect::from_min_max(
                    pos2(name_left - 4.0, rect.top() + 2.0),
                    pos2(rect.right() - 6.0, rect.bottom() - 2.0),
                );
                let edit = ui.put(field, egui::TextEdit::singleline(text));
                if std::mem::take(self.focus_name) {
                    edit.request_focus();
                } else if edit.lost_focus() {
                    happened.named = true;
                }
            }
        } else {
            let at = pos2(name_left, rect.center().y);
            let font = FontId::proportional(14.0);
            let name = painter.text(at, Align2::LEFT_CENTER, &element.name, font, text_color);
            let kind = match &element.kind {
                Kind::GamePart { part } => format!("game: {part}"),
                Kind::Instance {
                    component,
                    component_name,
                    ..
                } => {
                    let found = self.components.get(component);
                    let name = found.map_or(component_name, |found| &found.name);
                    format!("instance of {name}")
                }
                kind => kind.label().to_lowercase(),
            };
            let at = pos2(rect.right() - 8.0, rect.center().y);
            if rect.right() - 8.0 - name.right() > 70.0 {
                let weak = ui.visuals().weak_text_color();
                let font = FontId::proportional(12.0);
                painter.text(at, Align2::RIGHT_CENTER, kind, font, weak);
            }
        }

        let pointer = ui.input(|i| i.pointer.interact_pos());
        if response.clicked() {
            let on_fold = pointer.is_some_and(|at| fold.expand(3.0).contains(at));
            if on_fold && !element.children.is_empty() {
                happened.folded = Some(reference.to_owned());
            } else {
                happened.chosen = Some(reference.to_owned());
            }
        }
        if response.double_clicked() {
            happened.rename = Some(reference.to_owned());
        }
        if response.drag_started() {
            happened.dragged = Some(reference.to_owned());
        }
        #[cfg(test)]
        ui.ctx()
            .data_mut(|data| data.insert_temp(egui::Id::unique(("row", reference)), response.rect));
        if response.secondary_clicked() {
            happened.chosen = Some(reference.to_owned());
        }
        response.context_menu(|ui| {
            if let Some(ask) = menu(ui, self.catalogue, Some(element), self.can_paste) {
                happened.asked = Some(ask);
            }
        });

        // Where the dragged element would land if it were let go here.
        let Some(dragging) = self.dragging else {
            return;
        };
        let Some(at) = pointer.filter(|at| rect.contains(*at)) else {
            return;
        };
        if within(reference, dragging) {
            return;
        }
        let holds = matches!(element.kind, Kind::Group | Kind::Image { .. });
        let part = (at.y - rect.top()) / rect.height();
        let drop = match (holds, part) {
            (true, part) if part < 0.28 => Drop::Before,
            (true, part) if part > 0.72 => Drop::After,
            (true, _) => Drop::Into,
            (false, part) if part < 0.5 => Drop::Before,
            (false, _) => Drop::After,
        };
        let line = Stroke::new(2.0, CHOSEN);
        match drop {
            Drop::Into => {
                painter.rect_stroke(rect.shrink(1.0), 4.0, line, StrokeKind::Inside);
            }
            Drop::Before => {
                painter.hline(left..=rect.right(), rect.top(), line);
            }
            Drop::After => {
                painter.hline(left..=rect.right(), rect.bottom(), line);
            }
        }
        happened.drop = Some((reference.to_owned(), drop));
    }
}
