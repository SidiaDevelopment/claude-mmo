//! The bag and the weapon slot.
//!
//! Items move by dragging, or by clicking the item and then the place. A
//! double click or right click equips or unequips. Nothing changes on the
//! screen until the server has confirmed it.

use engine::egui::{
    self, Align2, Color32, CornerRadius, FontId, Id, Pos2, Rect, Response, RichText, Sense, Stroke,
    StrokeKind, Ui,
};
use gamedata::{GameData, ItemKind};
use protocol::{ItemLocation, ItemRequest, ItemView, BAG_SLOTS};
use uuid::Uuid;

use super::{theme, Action};
use crate::game::inventory::{item_name, item_stats, Inventory};
use crate::game::World;

const SLOT: f32 = 46.0;
const COLUMNS: u16 = 6;
const GAP: f32 = 4.0;

#[derive(Default)]
pub struct InventoryWindow {
    pub open: bool,
    selected: Option<Uuid>,
    /// Asking whether to destroy this item.
    confirming: Option<Uuid>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Bag(u16),
    Weapon,
}

impl InventoryWindow {
    pub fn toggle(&mut self) {
        self.open = !self.open;
        self.selected = None;
        self.confirming = None;
    }

    /// Closes the topmost part. False if nothing was open.
    pub fn close_one(&mut self) -> bool {
        if self.confirming.take().is_some() || self.selected.take().is_some() {
            return true;
        }
        std::mem::take(&mut self.open)
    }

    pub fn show(&mut self, ctx: &egui::Context, world: &World, actions: &mut Vec<Action>) {
        let inventory = &world.inventory;
        // Items may disappear while they are selected.
        self.selected = self.selected.filter(|id| inventory.get(*id).is_some());
        self.confirming = self.confirming.filter(|id| inventory.get(*id).is_some());
        if !self.open {
            return;
        }
        let mut requests = Vec::new();
        egui::Area::new(Id::unique("inventory"))
            .anchor(Align2::RIGHT_CENTER, [-12.0, 0.0])
            .show(ctx, |ui| {
                theme::panel().show(ui, |ui| {
                    ui.set_width(f32::from(COLUMNS) * (SLOT + GAP) - GAP);
                    self.header(ui, inventory);
                    self.weapon_row(ui, world, &mut requests);
                    self.bag(ui, world, &mut requests);
                    ui.separator();
                    self.details(ui, world, &mut requests);
                });
            });
        drag_picture(ctx, world);
        if let Some(id) = self.confirming {
            self.confirm_destroy(ctx, world, id, &mut requests);
        }
        actions.extend(requests.into_iter().map(Action::Item));
    }

    fn header(&mut self, ui: &mut Ui, inventory: &Inventory) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Inventory").size(18.0).strong());
            let count = format!("{} / {BAG_SLOTS}", inventory.bag_count());
            ui.label(RichText::new(count).color(theme::MUTED));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("Close (I)").clicked() {
                    self.toggle();
                }
            });
        });
    }

    fn weapon_row(&mut self, ui: &mut Ui, world: &World, requests: &mut Vec<ItemRequest>) {
        ui.horizontal(|ui| {
            self.slot(ui, world, Place::Weapon, requests);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(RichText::new("Weapon").size(13.0).color(theme::MUTED));
                match world.inventory.weapon() {
                    Some(item) => ui.label(item_name(&world.data, &item.template)),
                    None => ui.label(RichText::new("Empty hands").color(theme::MUTED)),
                };
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let attack = format!("Attack {}", world.stats.attack);
                ui.label(RichText::new(attack).strong().color(theme::GOLD));
            });
        });
    }

    fn bag(&mut self, ui: &mut Ui, world: &World, requests: &mut Vec<ItemRequest>) {
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(GAP, GAP);
            for row in 0..BAG_SLOTS.div_ceil(COLUMNS) {
                ui.horizontal(|ui| {
                    for slot in row * COLUMNS..((row + 1) * COLUMNS).min(BAG_SLOTS) {
                        self.slot(ui, world, Place::Bag(slot), requests);
                    }
                });
            }
        });
    }

    fn slot(&mut self, ui: &mut Ui, world: &World, place: Place, requests: &mut Vec<ItemRequest>) {
        let item = match place {
            Place::Bag(slot) => world.inventory.in_bag(slot),
            Place::Weapon => world.inventory.weapon(),
        };
        let size = egui::vec2(SLOT, SLOT);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
        let hovering_drop = response.dnd_hover_payload::<Uuid>().is_some();
        let selected = item.is_some_and(|i| self.selected == Some(i.id));
        paint_slot(ui, rect, &response, selected, hovering_drop);

        if let Some(item) = item {
            let dragged = egui::DragAndDrop::payload::<Uuid>(ui.ctx()).map(|id| *id);
            let faint = dragged == Some(item.id);
            let opacity = if faint { 0.3 } else { 1.0 };
            paint_item(ui.painter(), rect, &world.data, &item.template, opacity);
            response.dnd_set_drag_payload(item.id);
            if dragged.is_none() {
                tooltip(&response, &world.data, item);
            }
        }
        if let Some(dropped) = response.dnd_release_payload::<Uuid>() {
            self.selected = None;
            requests.extend(put(&world.inventory, *dropped, place));
        } else if response.double_clicked() || response.secondary_clicked() {
            self.selected = None;
            requests.extend(item.and_then(|i| wear(&world.data, i)));
        } else if response.clicked() {
            match (self.selected.take(), item) {
                (Some(chosen), Some(item)) if chosen == item.id => {}
                (Some(chosen), _) => requests.extend(put(&world.inventory, chosen, place)),
                (None, item) => self.selected = item.map(|i| i.id),
            }
        }
    }

    fn details(&mut self, ui: &mut Ui, world: &World, requests: &mut Vec<ItemRequest>) {
        // Always the same height, so that nothing jumps when selecting.
        let size = egui::vec2(ui.available_width(), 74.0);
        ui.allocate_ui(size, |ui| {
            ui.set_min_size(size);
            let item = self.selected.and_then(|id| world.inventory.get(id));
            let Some(item) = item else {
                let hint = "Click an item to select it. Drag it, or click another slot, \
                            to move it. Double click to equip or unequip.";
                ui.label(RichText::new(hint).size(13.0).color(theme::MUTED));
                return;
            };
            ui.horizontal(|ui| {
                ui.label(RichText::new(item_name(&world.data, &item.template)).strong());
                if let Some(def) = world.data.items.get(&item.template) {
                    let stats = RichText::new(item_stats(def)).size(13.0);
                    ui.label(stats.color(theme::MUTED));
                }
            });
            ui.horizontal(|ui| {
                let label = match item.location {
                    ItemLocation::Bag => "Equip",
                    ItemLocation::Equipped => "Unequip",
                };
                if let Some(request) = wear(&world.data, item) {
                    if ui.button(label).clicked() {
                        requests.push(request);
                        self.selected = None;
                    }
                }
                if item.location == ItemLocation::Bag && ui.button("Destroy...").clicked() {
                    self.confirming = Some(item.id);
                }
            });
        });
    }

    fn confirm_destroy(
        &mut self,
        ctx: &egui::Context,
        world: &World,
        id: Uuid,
        requests: &mut Vec<ItemRequest>,
    ) {
        let Some(item) = world.inventory.get(id) else {
            return;
        };
        let modal = egui::Modal::new(Id::unique("destroy"))
            .frame(theme::panel().inner_margin(egui::Margin::same(18)))
            .show(ctx, |ui| {
                ui.set_width(280.0);
                let name = item_name(&world.data, &item.template);
                let question = RichText::new(format!("Destroy {name}?")).size(18.0);
                ui.label(question.strong());
                ui.label("It is gone for good. This cannot be undone.");
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let red = Color32::from_rgb(140, 40, 32);
                    if ui.add(egui::Button::new("Destroy").fill(red)).clicked() {
                        requests.push(ItemRequest::Destroy { item: id });
                        self.selected = None;
                        self.confirming = None;
                    }
                    if ui.button("Keep it").clicked() {
                        self.confirming = None;
                    }
                });
            });
        if modal.backdrop_response.clicked() {
            self.confirming = None;
        }
    }
}

/// The dragged item under the mouse.
fn drag_picture(ctx: &egui::Context, world: &World) {
    let dragged = egui::DragAndDrop::payload::<Uuid>(ctx);
    let item = dragged.and_then(|id| world.inventory.get(*id));
    if let (Some(item), Some(at)) = (item, ctx.pointer_interact_pos()) {
        let layer = egui::LayerId::new(egui::Order::Tooltip, Id::unique("dragged item"));
        let rect = Rect::from_center_size(at, egui::vec2(SLOT, SLOT));
        let painter = ctx.layer_painter(layer);
        paint_item(&painter, rect, &world.data, &item.template, 0.9);
    }
}

/// The request that puts an item into a place, if that is a change.
fn put(inventory: &Inventory, item: Uuid, place: Place) -> Option<ItemRequest> {
    let view = inventory.get(item)?;
    match (view.location, place) {
        (ItemLocation::Bag, Place::Bag(slot)) if slot == view.slot => None,
        (ItemLocation::Bag, Place::Bag(to_slot)) => Some(ItemRequest::MoveInBag { item, to_slot }),
        (ItemLocation::Bag, Place::Weapon) => Some(ItemRequest::Equip { item }),
        // The server chooses the bag slot.
        (ItemLocation::Equipped, Place::Bag(_)) => Some(ItemRequest::Unequip { item }),
        (ItemLocation::Equipped, Place::Weapon) => None,
    }
}

/// Equip or unequip, if the item can be worn at all.
fn wear(data: &GameData, item: &ItemView) -> Option<ItemRequest> {
    match item.location {
        ItemLocation::Equipped => Some(ItemRequest::Unequip { item: item.id }),
        ItemLocation::Bag => data
            .items
            .get(&item.template)
            .is_some_and(|d| d.kind == ItemKind::Weapon)
            .then_some(ItemRequest::Equip { item: item.id }),
    }
}

fn tooltip(response: &Response, data: &GameData, item: &ItemView) {
    let show = |ui: &mut Ui| {
        ui.label(RichText::new(item_name(data, &item.template)).strong());
        if let Some(def) = data.items.get(&item.template) {
            ui.label(RichText::new(item_stats(def)).color(theme::MUTED));
        }
    };
    response.clone().on_hover_ui(show);
}

fn paint_slot(ui: &Ui, rect: Rect, response: &Response, selected: bool, drop: bool) {
    let round = CornerRadius::same(4);
    let fill = if response.hovered() || drop {
        Color32::from_rgb(58, 54, 48)
    } else {
        Color32::from_rgb(34, 33, 32)
    };
    let edge = if selected || drop {
        Stroke::new(2.0, theme::GOLD)
    } else {
        Stroke::new(1.0, Color32::from_rgb(74, 68, 58))
    };
    ui.painter()
        .rect(rect, round, fill, edge, StrokeKind::Inside);
}

/// A simple picture of an item, drawn from its kind and strength.
fn paint_item(painter: &egui::Painter, rect: Rect, data: &GameData, template: &str, opacity: f32) {
    let tone = |r, g, b| Color32::from_rgb(r, g, b).gamma_multiply(opacity);
    let at =
        |x: f32, y: f32| -> Pos2 { rect.min + egui::vec2(x * rect.width(), y * rect.height()) };
    match data.items.get(template) {
        Some(def) if def.kind == ItemKind::Weapon => {
            let blade = match def.attack {
                0..=5 => tone(181, 131, 90),
                6..=10 => tone(205, 212, 222),
                _ => tone(255, 240, 190),
            };
            painter.line_segment([at(0.36, 0.64), at(0.82, 0.18)], Stroke::new(5.0, blade));
            let guard = Stroke::new(3.5, tone(200, 160, 70));
            painter.line_segment([at(0.25, 0.53), at(0.47, 0.75)], guard);
            let grip = Stroke::new(4.0, tone(110, 74, 46));
            painter.line_segment([at(0.36, 0.64), at(0.2, 0.8)], grip);
            painter.text(
                rect.max - egui::vec2(4.0, 2.0),
                Align2::RIGHT_BOTTOM,
                format!("+{}", def.attack),
                FontId::proportional(12.0),
                theme::GOLD.gamma_multiply(opacity),
            );
        }
        _ => {
            // A stretched hide.
            let hide = [
                (0.2, 0.2),
                (0.4, 0.3),
                (0.6, 0.3),
                (0.8, 0.2),
                (0.72, 0.5),
                (0.8, 0.8),
                (0.5, 0.7),
                (0.2, 0.8),
                (0.28, 0.5),
            ];
            let mut mesh = egui::Mesh::default();
            mesh.colored_vertex(at(0.5, 0.5), tone(150, 146, 142));
            for (x, y) in hide {
                mesh.colored_vertex(at(x, y), tone(112, 108, 106));
            }
            let n = hide.len() as u32;
            for i in 0..n {
                mesh.add_triangle(0, i + 1, (i + 1) % n + 1);
            }
            painter.add(egui::Shape::mesh(mesh));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::testing::{data, item, world};

    #[test]
    fn places_become_requests() {
        let (sword, pelt) = (item("iron_sword", 3), item("wolf_pelt", 4));
        let worn = ItemView {
            location: ItemLocation::Equipped,
            slot: 0,
            ..item("rusty_sword", 0)
        };
        let inv = Inventory::new(vec![sword.clone(), pelt.clone(), worn.clone()]);
        let id = sword.id;
        assert_eq!(put(&inv, id, Place::Bag(3)), None);
        let to_slot = 9;
        assert_eq!(
            put(&inv, id, Place::Bag(9)),
            Some(ItemRequest::MoveInBag { item: id, to_slot })
        );
        assert_eq!(
            put(&inv, id, Place::Weapon),
            Some(ItemRequest::Equip { item: id })
        );
        assert_eq!(
            put(&inv, worn.id, Place::Bag(9)),
            Some(ItemRequest::Unequip { item: worn.id })
        );
        assert_eq!(put(&inv, Uuid::nil(), Place::Weapon), None);
        assert_eq!(wear(&data(), &pelt), None);
        assert!(wear(&data(), &sword).is_some() && wear(&data(), &worn).is_some());
    }

    #[test]
    fn escape_closes_one_thing_at_a_time() {
        let mut window = InventoryWindow {
            open: true,
            selected: Some(Uuid::nil()),
            confirming: Some(Uuid::nil()),
        };
        assert!(window.close_one() && window.confirming.is_none() && window.open);
        assert!(window.close_one() && window.selected.is_none() && window.open);
        assert!(window.close_one() && !window.open);
        assert!(!window.close_one());
    }

    /// Shows the window for one frame; the area is anchored at the right.
    fn frame(
        ctx: &egui::Context,
        window: &mut InventoryWindow,
        world: &World,
        events: Vec<egui::Event>,
        time: &mut f64,
    ) -> Vec<Action> {
        *time += 0.016;
        let screen = Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 640.0));
        let input = egui::RawInput {
            screen_rect: Some(screen),
            time: Some(*time),
            events,
            ..Default::default()
        };
        let mut actions = Vec::new();
        let mut output = ctx.run_ui(input, |ui| window.show(ui.ctx(), world, &mut actions));
        output.textures_delta.clear();
        actions
    }

    fn button(pos: Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        }
    }

    /// Centres of the bag slots 5 and 13 in a window of 900 x 640.
    const SLOT_5: Pos2 = Pos2::new(854.0, 214.0);
    const SLOT_13: Pos2 = Pos2::new(654.0, 314.0);

    #[test]
    fn dragging_moves_an_item_and_clicks_work_afterwards() {
        for pointer_leaves in [false, true] {
            let sword = item("iron_sword", 5);
            let id = sword.id;
            let mut world = world();
            world.inventory = Inventory::new(vec![sword]);
            let ctx = egui::Context::default();
            let mut window = InventoryWindow {
                open: true,
                ..Default::default()
            };
            let mut time = 0.0;
            let mut step = |window: &mut InventoryWindow, events| {
                frame(&ctx, window, &world, events, &mut time)
            };
            for _ in 0..20 {
                step(&mut window, vec![]);
            }
            step(&mut window, vec![egui::Event::PointerMoved(SLOT_5)]);
            step(&mut window, vec![button(SLOT_5, true)]);
            for i in 1..=20 {
                let at = SLOT_5.lerp(SLOT_13, i as f32 / 20.0);
                step(&mut window, vec![egui::Event::PointerMoved(at)]);
                if pointer_leaves {
                    step(&mut window, vec![egui::Event::PointerGone]);
                }
            }
            step(&mut window, vec![egui::Event::PointerMoved(SLOT_13)]);
            let dropped = step(&mut window, vec![button(SLOT_13, false)]);
            let request = ItemRequest::MoveInBag {
                item: id,
                to_slot: 13,
            };
            assert_eq!(dropped, [Action::Item(request)], "leaves: {pointer_leaves}");

            for _ in 0..40 {
                step(&mut window, vec![]);
            }
            step(&mut window, vec![egui::Event::PointerMoved(SLOT_5)]);
            step(&mut window, vec![button(SLOT_5, true)]);
            step(&mut window, vec![button(SLOT_5, false)]);
            assert_eq!(window.selected, Some(id), "leaves: {pointer_leaves}");
        }
    }
}
