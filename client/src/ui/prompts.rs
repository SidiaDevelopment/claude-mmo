//! What waits for an answer: invitations to trade, to a party or to a guild.
//! And the player's own open question.

use engine::egui::{self, Align2, Button, RichText};
use protocol::SocialRequest;

use super::{theme, Action};
use crate::game::World;
use crate::social::Social;

const WIDTH: f32 = 420.0;
/// Below the target's frame.
const TOP: f32 = 176.0;
/// More would cover the view.
const MAX_CARDS: usize = 3;

struct Card {
    text: String,
    seconds: f64,
    /// The answer is on its way.
    waiting: bool,
    yes: Action,
    no: Action,
}

pub fn show(
    ctx: &egui::Context,
    world: &World,
    social: &Social,
    now: f64,
    actions: &mut Vec<Action>,
) {
    let cards = cards(world, social, now);
    let asked = world.trade.asked.as_ref();
    if cards.is_empty() && asked.is_none() {
        return;
    }
    egui::Area::new(egui::Id::unique("prompts"))
        .anchor(Align2::CENTER_TOP, [-56.0, TOP])
        .show(ctx, |ui| {
            if let Some(asked) = asked {
                theme::panel().show(ui, |ui| {
                    ui.set_width(WIDTH);
                    let left = (asked.until - now).max(0.0).ceil();
                    ui.label(format!("Asked {} to trade... ({left:.0} s)", asked.name));
                    if ui.button("Never mind").clicked() {
                        actions.push(Action::TradeCancel);
                    }
                });
            }
            for card in cards.into_iter().take(MAX_CARDS) {
                theme::panel().show(ui, |ui| {
                    ui.set_width(WIDTH);
                    ui.label(RichText::new(card.text).strong());
                    ui.horizontal(|ui| {
                        let accept = Button::new("Accept").fill(theme::GREEN_BUTTON);
                        if ui.add_enabled(!card.waiting, accept).clicked() {
                            actions.push(card.yes);
                        }
                        if ui.button("Decline").clicked() {
                            actions.push(card.no);
                        }
                        let left = format!("{:.0} s", card.seconds.max(0.0).ceil());
                        theme::right(ui, |ui| theme::note(ui, &left));
                    });
                });
            }
        });
}

fn cards(world: &World, social: &Social, now: f64) -> Vec<Card> {
    let answer = |from, accept| Action::TradeAnswer { from, accept };
    let trades = world.trade.invites.iter().map(|i| Card {
        text: format!("{} wants to trade with you", i.name),
        seconds: i.until - now,
        waiting: world.trade.open.is_some(),
        yes: answer(i.from, true),
        no: answer(i.from, false),
    });
    let groups = social.invites.iter().map(|i| {
        let from = i.from.clone();
        let (text, yes, no) = match &i.guild {
            None => (
                format!("{from} invites you to a party"),
                SocialRequest::PartyAccept { from: from.clone() },
                SocialRequest::PartyDecline { from },
            ),
            Some(guild) => (
                format!("{from} invites you to the guild {guild}"),
                SocialRequest::GuildAccept {
                    guild: guild.clone(),
                },
                SocialRequest::GuildDecline {
                    guild: guild.clone(),
                },
            ),
        };
        Card {
            text,
            seconds: i.until - now,
            waiting: i.waiting(now),
            yes: Action::Social(yes),
            no: Action::Social(no),
        }
    });
    trades.chain(groups).collect()
}
