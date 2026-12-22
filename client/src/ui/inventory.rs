//! The bag and what is worn.
//!
//! Items move by dragging, or by clicking the item and then the place. A
//! double click or right click wears, takes off or drinks. While trading, a
//! click puts an item into the offer or takes it out. Nothing changes on the
//! screen until the server has confirmed it.

use engine::egui::{self, Id, Rect, Response, RichText, Sense, Ui};
use gamedata::{GameData, ItemKind};
use protocol::{ItemLocation, ItemRequest, ItemView, BAG_SLOTS, EQUIP_SLOTS};
use uuid::Uuid;

use super::{icons, theme, Action, Dock};
use crate::game::inventory::{item_name, item_stats, slot_name, stack_name, Inventory};
use crate::game::{shop, World};

const SLOT: f32 = 62.0;
const COLUMNS: u16 = 6;
const GAP: f32 = 6.0;

#[derive(Default)]
pub struct InventoryWindow {
    selected: Option<Uuid>,
    /// Asking whether to destroy this item.
    confirming: Option<Uuid>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Bag(u16),
    /// One of the `EQUIP_SLOT_...`.
    Worn(u16),
}

impl InventoryWindow {
    /// Forgets the selection.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Closes the topmost part. False if nothing was open.
    pub fn close_one(&mut self) -> bool {
        self.confirming.take().is_some() || self.selected.take().is_some()
    }

    pub fn show(&mut self, ctx: &egui::Context, world: &World, actions: &mut Vec<Action>) {
        let inventory = &world.inventory;
        // Items may disappear while they are selected.
        self.selected = self.selected.filter(|id| inventory.get(*id).is_some());
        self.confirming = self.confirming.filter(|id| inventory.get(*id).is_some());
        let mut requests = Vec::new();
        theme::dock(ctx, "inventory", |ui| {
            theme::dock_title(ui, "Inventory", "Close (I)", Dock::Inventory, &mut requests);
            self.worn(ui, world, &mut requests);
            ui.horizontal(|ui| {
                let count = format!("Bag {} / {BAG_SLOTS}", inventory.bag_count());
                theme::caption(ui, &count);
                theme::right(ui, |ui| {
                    theme::gold_label(ui, world.stats.gold, theme::BODY)
                });
            });
            self.bag(ui, world, &mut requests);
            theme::divider(ui);
            self.details(ui, world, &mut requests);
        });
        drag_picture(ctx, world);
        if let Some(id) = self.confirming {
            self.confirm_destroy(ctx, world, id, &mut requests);
        }
        actions.extend(requests);
    }

    /// The equipment slots with their names, and what they add up to.
    fn worn(&mut self, ui: &mut Ui, world: &World, requests: &mut Vec<Action>) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = GAP * 2.5;
            for slot in 0..EQUIP_SLOTS {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    self.slot(ui, world, Place::Worn(slot), requests);
                    ui.allocate_ui(egui::vec2(SLOT, 18.0), |ui| {
                        ui.set_width(SLOT);
                        let name = RichText::new(slot_name(slot)).size(theme::TINY);
                        ui.vertical_centered(|ui| ui.label(name.color(theme::MUTED)));
                    });
                });
            }
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 5.0;
                for (what, amount) in [
                    ("Attack", world.stats.attack),
                    ("Defense", world.stats.defense),
                ] {
                    theme::note(ui, what);
                    let font = theme::display(ui.ctx(), 20.0);
                    let amount = RichText::new(amount.to_string()).font(font);
                    ui.label(amount.color(theme::GOLD));
                }
            });
        });
    }

    fn bag(&mut self, ui: &mut Ui, world: &World, requests: &mut Vec<Action>) {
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

    fn slot(&mut self, ui: &mut Ui, world: &World, place: Place, requests: &mut Vec<Action>) {
        let item = match place {
            Place::Bag(slot) => world.inventory.in_bag(slot),
            Place::Worn(slot) => world.inventory.worn(slot),
        };
        let size = egui::vec2(SLOT, SLOT);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
        let hovering_drop = response.dnd_hover_payload::<Uuid>().is_some();
        let selected = item.is_some_and(|i| self.selected == Some(i.id));
        paint_slot(ui, rect, &response, selected, hovering_drop);

        if let Some(item) = item {
            let dragged = egui::DragAndDrop::payload::<Uuid>(ui.ctx()).map(|id| *id);
            let offered = world.trade.offers(item.id);
            let faint = dragged == Some(item.id) || offered;
            let opacity = if faint { 0.35 } else { 1.0 };
            let (template, quantity) = (&item.template, item.quantity);
            icons::item(
                ui.painter(),
                rect.shrink(4.0),
                &world.data,
                template,
                quantity,
                opacity,
            );
            if offered {
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "OFFER",
                    egui::FontId::proportional(theme::TINY),
                    theme::GOLD,
                );
            }
            response.dnd_set_drag_payload(item.id);
            if dragged.is_none() {
                tooltip(&response, &world.data, item);
            }
        }
        if let Some(dropped) = response.dnd_release_payload::<Uuid>() {
            self.selected = None;
            requests.extend(put(&world.inventory, *dropped, place).map(Action::Item));
        } else if let (true, Some(_)) = (response.clicked(), &world.trade.open) {
            // Worn things have to be taken off first.
            let item = item.filter(|i| i.location == ItemLocation::Bag);
            requests.extend(item.map(|i| Action::TradeToggle(i.id)));
        } else if response.double_clicked() || response.secondary_clicked() {
            self.selected = None;
            requests.extend(item.and_then(|i| wear(&world.data, i)).map(Action::Item));
        } else if response.clicked() {
            match (self.selected.take(), item) {
                (Some(chosen), Some(item)) if chosen == item.id => {}
                (Some(chosen), _) => {
                    requests.extend(put(&world.inventory, chosen, place).map(Action::Item));
                }
                (None, item) => self.selected = item.map(|i| i.id),
            }
        }
    }

    fn details(&mut self, ui: &mut Ui, world: &World, requests: &mut Vec<Action>) {
        // Always the same height, so that nothing jumps when selecting.
        let size = egui::vec2(ui.available_width(), 104.0);
        ui.allocate_ui(size, |ui| {
            ui.set_min_size(size);
            let item = self.selected.and_then(|id| world.inventory.get(id));
            let Some(item) = item else {
                let hint = if world.trade.open.is_some() {
                    "You are trading. Click an item to offer it, click it again to take it back."
                } else {
                    "Click an item for more. Drag it, or click another slot, to move it. \
                     Double click to wear it, take it off or drink it."
                };
                theme::note(ui, hint);
                return;
            };
            ui.horizontal(|ui| {
                let font = theme::display(ui.ctx(), 20.0);
                let name = RichText::new(item_name(&world.data, &item.template));
                ui.label(name.font(font).color(theme::TITLE));
            });
            ui.horizontal(|ui| {
                if let Some(def) = world.data.items.get(&item.template) {
                    let stats = RichText::new(item_stats(def)).size(theme::SMALL);
                    ui.label(stats.color(theme::MUTED));
                }
            });
            ui.horizontal(|ui| {
                if let Some(request) = wear(&world.data, item) {
                    let label = match &request {
                        ItemRequest::Use { .. } => "Drink",
                        ItemRequest::Unequip { .. } => "Take off",
                        _ => "Wear",
                    };
                    if ui.button(label).clicked() {
                        requests.push(Action::Item(request));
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
        requests: &mut Vec<Action>,
    ) {
        let Some(item) = world.inventory.get(id) else {
            return;
        };
        let frame = theme::panel().inner_margin(egui::Margin::same(24));
        let modal = egui::Modal::new(Id::unique("destroy"))
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                frame.show(ui, |ui| {
                    ui.set_width(400.0);
                    let count = u32::from(item.quantity);
                    let name = stack_name(&world.data, &item.template, count);
                    ui.label(theme::title_text(ui, &format!("Destroy {name}?")));
                    theme::divider(ui);
                    ui.label("It is gone for good. This cannot be undone.");
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let button = egui::Button::new("Destroy").fill(theme::RED_BUTTON);
                        if ui.add(button).clicked() {
                            requests.push(Action::Item(ItemRequest::Destroy { item: id }));
                            self.selected = None;
                            self.confirming = None;
                        }
                        if ui.button("Keep it").clicked() {
                            self.confirming = None;
                        }
                    });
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
        icons::item(
            &painter,
            rect.shrink(4.0),
            &world.data,
            &item.template,
            item.quantity,
            0.9,
        );
    }
}

/// The request that puts an item into a place, if that is a change.
fn put(inventory: &Inventory, item: Uuid, place: Place) -> Option<ItemRequest> {
    let view = inventory.get(item)?;
    match (view.location, place) {
        (ItemLocation::Bag, Place::Bag(slot)) if slot == view.slot => None,
        (ItemLocation::Bag, Place::Bag(to_slot)) => Some(ItemRequest::MoveInBag { item, to_slot }),
        // The server knows which slot it belongs to.
        (ItemLocation::Bag, Place::Worn(_)) => Some(ItemRequest::Equip { item }),
        // The server chooses the bag slot.
        (ItemLocation::Equipped, Place::Bag(_)) => Some(ItemRequest::Unequip { item }),
        (ItemLocation::Equipped, Place::Worn(_)) => None,
    }
}

/// What a double click does: wear, take off or drink. `None` for materials.
fn wear(data: &GameData, item: &ItemView) -> Option<ItemRequest> {
    match item.location {
        ItemLocation::Equipped => Some(ItemRequest::Unequip { item: item.id }),
        ItemLocation::Bag => match data.items.get(&item.template)?.kind {
            ItemKind::Material => None,
            ItemKind::Consumable => Some(ItemRequest::Use { item: item.id }),
            ItemKind::Weapon | ItemKind::Head | ItemKind::Chest | ItemKind::Ring => {
                Some(ItemRequest::Equip { item: item.id })
            }
        },
    }
}

pub fn tooltip(response: &Response, data: &GameData, item: &ItemView) {
    let show = |ui: &mut Ui| {
        let font = theme::display(ui.ctx(), 19.0);
        let name = RichText::new(item_name(data, &item.template)).font(font);
        ui.label(name.color(theme::TITLE));
        if let Some(def) = data.items.get(&item.template) {
            ui.label(RichText::new(item_stats(def)).color(theme::MUTED));
            if let Some(price) = shop::sell_price(data, def, 1) {
                let text = format!("The merchant pays {} each.", theme::gold(price));
                theme::note(ui, &text);
            }
        }
    };
    response.clone().on_hover_ui(show);
}

fn paint_slot(ui: &Ui, rect: Rect, response: &Response, selected: bool, drop: bool) {
    let hovered = response.hovered() || drop;
    theme::slot(ui.painter(), rect, hovered, selected || drop);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::testing::{data, item, world};
    use engine::egui::Pos2;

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
            put(&inv, id, Place::Worn(0)),
            Some(ItemRequest::Equip { item: id })
        );
        assert_eq!(
            put(&inv, worn.id, Place::Bag(9)),
            Some(ItemRequest::Unequip { item: worn.id })
        );
        assert_eq!(put(&inv, Uuid::nil(), Place::Worn(0)), None);
        let potion = item("health_potion", 5);
        let drink = ItemRequest::Use { item: potion.id };
        assert_eq!(wear(&data(), &potion), Some(drink));
        assert_eq!(wear(&data(), &pelt), None);
        assert!(wear(&data(), &sword).is_some() && wear(&data(), &worn).is_some());
    }

    #[test]
    fn escape_closes_one_thing_at_a_time() {
        let mut window = InventoryWindow {
            selected: Some(Uuid::nil()),
            confirming: Some(Uuid::nil()),
        };
        assert!(window.close_one() && window.confirming.is_none());
        assert!(window.selected.is_some());
        assert!(window.close_one() && window.selected.is_none());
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
    const SLOT_5: Pos2 = Pos2::new(839.0, 217.0);
    const SLOT_13: Pos2 = Pos2::new(567.0, 353.0);

    #[test]
    fn dragging_moves_an_item_and_clicks_work_afterwards() {
        for pointer_leaves in [false, true] {
            let sword = item("iron_sword", 5);
            let id = sword.id;
            let mut world = world();
            world.inventory = Inventory::new(vec![sword]);
            let ctx = egui::Context::default();
            let mut window = InventoryWindow::default();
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
