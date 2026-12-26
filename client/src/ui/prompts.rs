//! What waits for an answer: invitations to trade, to a party or to a guild,
//! and quests of the party.
//! And the player's own open question.

use engine::egui::{self, vec2};
use interface::{Show, Values};
use protocol::SocialRequest;

use super::{window, Action};
use crate::game::World;
use crate::social::Social;

/// From the top of one card to the top of the next.
const PITCH: f32 = 100.0;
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
    let mut down = 0.0;
    if let Some(asked) = asked {
        let left = (asked.until - now).max(0.0).ceil();
        let values = Values::new()
            .text("asked.name", &asked.name)
            .text("asked.seconds", format!("{left:.0}"));
        let script: interface::script::Asking = window::script(ctx, "asking");
        let clicked = window::show(ctx, "asking", &values, |_, _| {});
        if script.cancel.clicked(&clicked) {
            actions.push(Action::TradeCancel);
        }
        down += PITCH;
    }
    for (instance, card) in cards.into_iter().take(MAX_CARDS).enumerate() {
        let values = Values::new()
            .text("invite.text", &card.text)
            .text(
                "invite.seconds",
                format!("{:.0}", card.seconds.max(0.0).ceil()),
            )
            .flag("invite.open", !card.waiting);
        let how = Show {
            shift: vec2(0.0, down),
            instance,
            ..Show::default()
        };
        let script: interface::script::Invitation = window::script(ctx, "invitation");
        let clicked = window::show_at(ctx, "invitation", &values, how, |_, _| {});
        if script.accept.clicked(&clicked) {
            actions.push(card.yes.clone());
        }
        if script.decline.clicked(&clicked) {
            actions.push(card.no.clone());
        }
        down += PITCH;
    }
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
    let quests = world.offers.iter().map(|offer| {
        let story = offer.story;
        let answer = |accept| Action::QuestAnswer { story, accept };
        Card {
            text: format!("{} asks you to join \"{}\"", offer.from, offer.name),
            seconds: offer.until - now,
            waiting: false,
            yes: answer(true),
            no: answer(false),
        }
    });
    trades.chain(groups).chain(quests).collect()
}
