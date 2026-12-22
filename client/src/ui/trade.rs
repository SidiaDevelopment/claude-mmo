//! The window of a trade between two players. It shows both offers exactly as
//! the server sent them, who has confirmed them, and what became of a
//! confirmation that no longer counts.

use engine::egui::{self, Button, Color32, CornerRadius, Margin, RichText, TextEdit, Ui};
use protocol::{ItemView, TradeClosed, TradeOffer};

use super::{icons, theme, Action};
use crate::game::inventory::stack_name;
use crate::game::trade::{ConfirmState, Ended, OpenTrade, Side};
use crate::game::World;
use crate::text;

const WIDTH: f32 = 540.0;
/// Room for this many items before a side scrolls.
const LIST_HEIGHT: f32 = 240.0;

#[derive(Default)]
pub struct TradeWindow {
    /// What is typed into the gold field.
    gold: String,
}

impl TradeWindow {
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        world: &World,
        now: f64,
        actions: &mut Vec<Action>,
    ) {
        if let Some(trade) = &world.trade.open {
            theme::beside_dock(ctx, "trade", WIDTH, |ui| {
                self.open(ui, world, trade, now, actions);
            });
        } else {
            self.gold.clear();
            if let Some(ended) = &world.trade.ended {
                theme::beside_dock(ctx, "trade ended", WIDTH, |ui| {
                    summary(ui, world, ended, actions);
                });
            }
        }
    }

    fn open(
        &mut self,
        ui: &mut Ui,
        world: &World,
        trade: &OpenTrade,
        now: f64,
        actions: &mut Vec<Action>,
    ) {
        let title = format!("Trade with {}", trade.name);
        ui.label(theme::title_text(ui, &title));
        theme::divider(ui);
        let view = &trade.view;
        ui.columns(2, |columns| {
            let [mine, theirs] = columns else {
                return;
            };
            offer(
                mine,
                world,
                "You give",
                &view.mine,
                view.my_confirmed,
                "You",
            );
            self.gold_field(mine, trade, actions);
            let who = &trade.name;
            offer(
                theirs,
                world,
                "You get",
                &view.theirs,
                view.their_confirmed,
                who,
            );
        });
        ui.separator();
        notice(ui, world, trade, now);
        ui.horizontal(|ui| {
            let state = trade.confirm_state(now);
            let label = match state {
                ConfirmState::Confirmed => "Confirmed",
                ConfirmState::Sending => "Sending...",
                ConfirmState::LookFirst => "Look first...",
                ConfirmState::Ready | ConfirmState::NothingOffered => "Confirm this trade",
            };
            let button = Button::new(RichText::new(label).strong())
                .fill(theme::GREEN_BUTTON)
                .min_size(egui::vec2(250.0, 44.0));
            if ui
                .add_enabled(state == ConfirmState::Ready, button)
                .clicked()
            {
                // Exactly what is drawn in this frame.
                actions.push(Action::TradeConfirm(view.version));
            }
            theme::right(ui, |ui| {
                if ui.button("Cancel trade").clicked() {
                    actions.push(Action::TradeCancel);
                }
            });
        });
        theme::note(
            ui,
            "Nothing changes hands until both have confirmed the same offers.",
        );
    }

    fn gold_field(&mut self, ui: &mut Ui, trade: &OpenTrade, actions: &mut Vec<Action>) {
        ui.horizontal(|ui| {
            let field = TextEdit::singleline(&mut self.gold)
                .id_salt("offered gold")
                .hint_text("Gold")
                .desired_width(96.0);
            let enter = ui.add(field).lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            self.gold.retain(|c| c.is_ascii_digit());
            self.gold.truncate(12);
            let wanted = self.gold.parse::<u64>().ok();
            let changes = wanted.is_some_and(|gold| gold != trade.view.mine.gold);
            let clicked = ui.add_enabled(changes, Button::new("Offer gold")).clicked();
            if let (true, Some(gold)) = (clicked || (enter && changes), wanted) {
                actions.push(Action::TradeGold(gold));
                self.gold.clear();
            }
        });
    }
}

/// One side of the trade.
fn offer(ui: &mut Ui, world: &World, title: &str, offer: &TradeOffer, confirmed: bool, who: &str) {
    theme::caption(ui, title);
    let edge = if confirmed {
        Color32::from_rgb(110, 210, 110)
    } else {
        theme::TRIM_DARK
    };
    egui::Frame::new()
        .fill(Color32::from_rgb(15, 13, 11))
        .stroke(egui::Stroke::new(if confirmed { 2.0 } else { 1.0 }, edge))
        .corner_radius(CornerRadius::same(3))
        .inner_margin(Margin::same(9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_height(LIST_HEIGHT);
            egui::ScrollArea::vertical()
                .id_salt(title)
                .max_height(LIST_HEIGHT - 32.0)
                .min_scrolled_height(LIST_HEIGHT - 32.0)
                .auto_shrink([false, false])
                .show(ui, |ui| things(ui, world, &offer.items));
            if offer.gold > 0 {
                theme::gold_label(ui, offer.gold, theme::BODY);
            } else {
                ui.label(RichText::new("No gold").color(theme::MUTED));
            }
        });
    let (text, color) = if confirmed {
        let verb = if who == "You" { "have" } else { "has" };
        (format!("{who} {verb} confirmed"), theme::GAIN)
    } else {
        ("Not confirmed".to_owned(), theme::MUTED)
    };
    ui.label(RichText::new(text).size(theme::SMALL).color(color));
}

fn things(ui: &mut Ui, world: &World, items: &[ItemView]) {
    if items.is_empty() {
        theme::note(ui, "No items");
    }
    for item in items {
        let row = ui.horizontal(|ui| {
            icons::inline(ui, &world.data, &item.template, item.quantity, 36.0);
        });
        super::inventory::tooltip(&row.response, &world.data, item);
    }
}

/// Always takes the same space, so that the button below stays where it is.
fn notice(ui: &mut Ui, world: &World, trade: &OpenTrade, now: f64) {
    let changed = their_change(world, trade);
    let (text, warning) = match (trade.cleared, trade.confirm_state(now)) {
        (Some(Side::Theirs), _) if trade.view.their_confirmed => (
            format!(
                "{changed} {} has confirmed this. Check it first.",
                trade.name
            ),
            true,
        ),
        (Some(Side::Theirs), _) => (
            format!("{changed} All confirmations were cleared: look again."),
            true,
        ),
        (None, ConfirmState::LookFirst) => (changed, false),
        (Some(Side::Mine), _) => (
            "You changed your offer. All confirmations were cleared.".to_owned(),
            true,
        ),
        (None, ConfirmState::Confirmed) => {
            (format!("Waiting for {} to confirm.", trade.name), false)
        }
        (None, _) if trade.view.their_confirmed => (
            format!("{} has confirmed. Now it is up to you.", trade.name),
            false,
        ),
        (None, _) => ("Click things in your bag to offer them.".to_owned(), false),
    };
    let fill = if warning {
        Color32::from_rgb(104, 62, 14)
    } else {
        Color32::from_rgb(15, 13, 11)
    };
    egui::Frame::new()
        .fill(fill)
        .stroke(egui::Stroke::new(1.0, theme::TRIM_DARK))
        .corner_radius(CornerRadius::same(3))
        .inner_margin(Margin::symmetric(11, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(62.0);
            let color = if warning {
                Color32::from_rgb(255, 224, 160)
            } else {
                theme::TEXT
            };
            ui.label(RichText::new(text).size(theme::SMALL).color(color));
        });
}

/// "Bob took back Chain Mail."
fn their_change(world: &World, trade: &OpenTrade) -> String {
    let change = &trade.their_change;
    let names = |things: &[(String, u32)]| {
        let names = things.iter().map(|(t, n)| stack_name(&world.data, t, *n));
        names.collect::<Vec<_>>().join(", ")
    };
    let mut parts = Vec::new();
    if !change.taken_back.is_empty() {
        parts.push(format!("took back {}", names(&change.taken_back)));
    }
    if !change.added.is_empty() {
        parts.push(format!("added {}", names(&change.added)));
    }
    if let Some((before, now)) = change.gold {
        parts.push(format!("offers {} instead of {before}", theme::gold(now)));
    }
    if parts.is_empty() {
        parts.push("changed the offer".into());
    }
    format!("{} {}.", trade.name, parts.join(" and "))
}

fn summary(ui: &mut Ui, world: &World, ended: &Ended, actions: &mut Vec<Action>) {
    let done = ended.reason == TradeClosed::Completed;
    let title = if done { "Trade completed" } else { "No trade" };
    let color = if done { theme::GAIN } else { theme::PROBLEM };
    ui.label(theme::title_text(ui, title).color(color));
    theme::divider(ui);
    ui.label(text::trade_closed(ended.reason, Some(&ended.name)));
    if done {
        ui.columns(2, |columns| {
            let sides = [
                ("You gave", &ended.gave, ended.gave_gold),
                ("You received", &ended.got, ended.got_gold),
            ];
            for (ui, (title, items, gold)) in columns.iter_mut().zip(sides) {
                theme::caption(ui, title);
                if items.is_empty() && gold == 0 {
                    theme::note(ui, "Nothing");
                }
                if !items.is_empty() {
                    things(ui, world, items);
                }
                if gold > 0 {
                    theme::gold_label(ui, gold, theme::BODY);
                }
            }
        });
    }
    ui.add_space(8.0);
    let ok = ui.vertical_centered(|ui| theme::main_button(ui, "OK", true));
    if ok.inner.clicked() {
        actions.push(Action::TradeDismiss);
    }
}
