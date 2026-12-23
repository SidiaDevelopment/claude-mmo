//! The merchant's window: buy and sell.

use engine::egui::{self, RichText, ScrollArea, Ui};
use gamedata::ItemDef;
use interface::Values;
use uuid::Uuid;

use super::{icons, theme, window, Action};
use crate::game::inventory::{item_stats, stack_name};
use crate::game::shop::{buy_price, goods, sell_price, OpenShop, MAX_QUANTITY};
use crate::game::World;

const LIST_HEIGHT: f32 = 470.0;
const PICTURE: f32 = 46.0;

#[derive(Default)]
pub struct ShopWindow {
    selling: bool,
    /// Units per click when buying.
    quantity: Quantity,
}

struct Quantity(u16);

impl Default for Quantity {
    fn default() -> Self {
        Self(1)
    }
}

/// Something in the bag as the merchant sees it.
struct ForSale {
    item: Uuid,
    quantity: u16,
    one: u64,
    all: u64,
}

impl ShopWindow {
    pub fn sell_tab(&mut self, selling: bool) {
        self.selling = selling;
    }

    pub fn show(&mut self, ctx: &egui::Context, world: &World, actions: &mut Vec<Action>) {
        let Some(shop) = &world.shop else {
            self.selling = false;
            return;
        };
        let name = world.data.npcs.get(&shop.key).map_or("Shop", |n| &n.name);
        let gold = theme::gold(world.stats.gold);
        let values = Values::new()
            .text("shop.name", name)
            .text("player.gold", gold.trim_end_matches(" gold"))
            .flag("tab.buy", !self.selling)
            .flag("tab.sell", self.selling);
        let clicked = window::show(ctx, "shop", &values, |ui, part| {
            if part.part != "goods" {
                return;
            }
            if self.selling {
                sell_list(ui, world, actions);
            } else {
                self.buy_list(ui, world, shop, actions);
            }
        });
        let script: interface::script::Shop = window::script(ctx, "shop");
        if script.close.clicked(&clicked) {
            actions.push(Action::CloseShop);
        }
        if script.buy.clicked(&clicked) {
            self.selling = false;
        }
        if script.sell.clicked(&clicked) {
            self.selling = true;
        }
    }

    fn buy_list(&mut self, ui: &mut Ui, world: &World, shop: &OpenShop, out: &mut Vec<Action>) {
        ui.horizontal(|ui| {
            theme::note(ui, "How many");
            for n in [1, 5, 10] {
                ui.selectable_value(&mut self.quantity.0, n, format!("{n}"));
            }
        });
        scroll(ui, |ui| {
            for def in goods(&world.data, &shop.key) {
                // One ring is enough for anybody; potions come in numbers.
                let quantity = if def.max_stack > 1 {
                    self.quantity.0
                } else {
                    1
                };
                let price = buy_price(def, quantity);
                row(ui, world, def, 1, |ui| {
                    let affordable = price <= world.stats.gold;
                    let label = match quantity {
                        1 => format!("Buy for {price} g"),
                        n => format!("Buy {n} for {price} g"),
                    };
                    let button = ui.add_enabled(affordable, egui::Button::new(label));
                    if button.clicked() {
                        out.push(Action::Buy {
                            item: def.key.clone(),
                            quantity,
                        });
                    }
                    button.on_disabled_hover_text("You do not have enough gold.");
                });
            }
        });
    }
}

fn scroll(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ScrollArea::vertical()
        .max_height(LIST_HEIGHT)
        .min_scrolled_height(LIST_HEIGHT)
        .auto_shrink([false, true])
        .show(ui, add);
}

/// Picture, name and qualities at the left, buttons at the right.
fn row(ui: &mut Ui, world: &World, def: &ItemDef, quantity: u16, buttons: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        let size = egui::vec2(PICTURE, PICTURE);
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        theme::slot(ui.painter(), rect, false, false);
        icons::item(
            ui.painter(),
            rect.shrink(3.0),
            &world.data,
            &def.key,
            1,
            1.0,
        );
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            let name = stack_name(&world.data, &def.key, quantity.into());
            ui.label(RichText::new(name).size(theme::BODY));
            ui.label(
                RichText::new(item_stats(def))
                    .size(theme::TINY)
                    .color(theme::MUTED),
            );
        });
        theme::right(ui, buttons);
    });
}

/// What of the bag the merchant takes. Things in an open offer are left out.
fn for_sale(world: &World) -> Vec<(&ItemDef, ForSale)> {
    let offer = |item: &protocol::ItemView| {
        let def = world.data.items.get(&item.template)?;
        let quantity = item.quantity.min(MAX_QUANTITY);
        let offer = ForSale {
            item: item.id,
            quantity,
            one: sell_price(&world.data, def, 1)?,
            all: sell_price(&world.data, def, quantity)?,
        };
        (!world.trade.offers(item.id)).then_some((def, offer))
    };
    world
        .inventory
        .bag()
        .into_iter()
        .filter_map(offer)
        .collect()
}

fn sell_list(ui: &mut Ui, world: &World, actions: &mut Vec<Action>) {
    let offers = for_sale(world);
    if offers.is_empty() {
        theme::note(ui, "You have nothing in your bag that can be sold.");
        return;
    }
    theme::note(ui, "What you wear is not in this list.");
    scroll(ui, |ui| {
        for (def, offer) in offers {
            row(ui, world, def, offer.quantity, |ui| {
                let mut sell = |ui: &mut Ui, label: String, quantity: u16| {
                    if ui.button(label).clicked() {
                        let item = offer.item;
                        actions.push(Action::Sell { item, quantity });
                    }
                };
                if offer.quantity > 1 {
                    sell(ui, format!("All for {} g", offer.all), offer.quantity);
                    sell(ui, format!("1 for {} g", offer.one), 1);
                } else {
                    sell(ui, format!("Sell for {} g", offer.one), 1);
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::inventory::Inventory;
    use crate::game::testing::{stack, world_on};

    #[test]
    fn the_prices_on_the_sell_buttons() {
        let mut world = world_on("town");
        world.inventory = Inventory::new(vec![stack("wolf_pelt", 0, 12)]);
        let offers = for_sale(&world);
        assert_eq!(offers.len(), 1);
        // A quarter of 8.
        assert_eq!((offers[0].1.one, offers[0].1.all), (2, 24));
    }
}
