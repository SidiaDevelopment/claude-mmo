//! Two bots trading with each other, one step at a time.

use anyhow::{ensure, Context, Result};
use protocol::{EntityId, TradeClosed, TradeRequest, TradeView, Vec3};
use uuid::Uuid;

use crate::bot::Bot;
use crate::view::WorldView;

fn entity_of(view: &WorldView, name: &str) -> Option<(EntityId, Vec3)> {
    view.entities.iter().find_map(|(id, e)| match &e.kind {
        protocol::EntityKind::Player { name: n, .. } if n == name => Some((*id, e.position)),
        _ => None,
    })
}

/// Puts `b` next to `a` and opens a trade that `a` has asked for.
pub async fn open(a: &mut Bot, b: &mut Bot) -> Result<()> {
    meet(a, b).await?;
    invite(a, b).await?;
    let from = b
        .wait_until("an invitation to trade", |view| {
            view.trading.invitations.first().map(|(id, _)| *id)
        })
        .await?;
    b.trade_request(TradeRequest::Accept { from })?;
    let mut versions = Vec::new();
    for bot in [&mut *a, &mut *b] {
        let version = bot
            .wait_until("the trade to open", |view| {
                view.trading.partner.as_ref()?;
                view.trading.now.as_ref().map(|t| t.version)
            })
            .await?;
        versions.push(version);
    }
    ensure!(
        versions.first() == versions.last(),
        "the two see the new trade at different versions: {versions:?}"
    );
    Ok(())
}

/// Walks `b` to within two metres of `a`.
pub async fn meet(a: &mut Bot, b: &mut Bot) -> Result<()> {
    let map = a.me()?.map.clone();
    b.travel(&map).await?;
    let at = a.me()?.position;
    b.go_to(at, 2.0).await
}

pub async fn invite(a: &mut Bot, b: &Bot) -> Result<()> {
    let target = a
        .wait_until("the partner to be in view", |view| {
            entity_of(view, &b.name).map(|(id, _)| id)
        })
        .await?;
    a.trade_request(TradeRequest::Invite { target })
}

/// `giver` changes its offer; returns once both have seen it.
pub async fn offer(giver: &mut Bot, other: &mut Bot, items: &[Uuid], gold: u64) -> Result<u32> {
    let before = state(giver)?.version;
    giver.trade_request(TradeRequest::SetOffer {
        items: items.to_vec(),
        gold,
    })?;
    let newer = |view: &WorldView| view.trading.now.clone().filter(|t| t.version > before);
    let mine = giver.wait_until("its own new offer", newer).await?;
    let theirs = other
        .wait_until("the new offer of the other", newer)
        .await?;
    ensure!(
        mine.mine == theirs.theirs && mine.version == theirs.version,
        "the two see different trades: {mine:?} and {theirs:?}"
    );
    ensure!(
        mine.mine.gold == gold
            && mine
                .mine
                .items
                .iter()
                .map(|i| i.id)
                .eq(items.iter().copied()),
        "offered {items:?} and {gold} gold, but the trade shows {:?}",
        mine.mine
    );
    for view in [&mine, &theirs] {
        ensure!(
            !view.my_confirmed && !view.their_confirmed,
            "a confirmation survived a changed offer: {view:?}"
        );
    }
    Ok(mine.version)
}

pub fn state(bot: &Bot) -> Result<&TradeView> {
    let now = bot.view.trading.now.as_ref();
    now.with_context(|| format!("{} has no open trade", bot.name))
}

/// The first of the two confirmations, seen by both.
pub async fn confirm_first(first: &mut Bot, other: &mut Bot) -> Result<()> {
    confirm(first)?;
    let seen = |mine: bool| {
        move |view: &WorldView| {
            let trade = view.trading.now.as_ref()?;
            let (me, them) = (trade.my_confirmed, trade.their_confirmed);
            ((if mine { me } else { them }) && !(me && them)).then_some(())
        }
    };
    first.wait_until("its own confirmation", seen(true)).await?;
    other
        .wait_until("the confirmation of the other", seen(false))
        .await
}

pub fn confirm(bot: &mut Bot) -> Result<()> {
    let version = state(bot)?.version;
    bot.trade_request(TradeRequest::Confirm { version })
}

/// Waits for the news that the `number`th trade or invitation ended.
pub async fn closed(bot: &mut Bot, number: usize) -> Result<TradeClosed> {
    bot.wait_until("the end of the trade", |view| {
        view.trading.closed.get(number).copied()
    })
    .await
}
