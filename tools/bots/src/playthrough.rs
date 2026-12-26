//! `bots loop`: one bot goes through everything a character can have, and
//! finds all of it as it left it after logging in again and after a restart
//! of the whole backend. `bots check play2`: one bot plays by itself until it
//! has used everything there is, and the books explain all it has.

use std::time::Duration;

use anyhow::{bail, ensure, Context, Result};
use collision::distance;
use gamedata::GameData;
use protocol::{
    EntityKind, GameEvent, GameRequest, ItemLocation, ItemRequest, ItemView, MapId, SelfStats,
    ServerMsg, ShopRequest, Vec3, BAG_SLOTS, EQUIP_SLOTS,
};
use tokio::time::Instant;

use crate::audit;
use crate::backend::Backend;
use crate::bot::{ground, Bot, Interruption};
use crate::crew::HUNTING_MAP;
use crate::docker::{CHAT, CORE_MEADOW, CORE_TOWN, GATEWAY, LOGIN, POSTGRES, SOCIAL, WORLD};
use crate::fighter::{is_ware, play_frame, Fighter, Style};
use crate::seed::{newcomer_with, Seed};
use crate::view::{Counters, Me};

const TOWN: &str = "town";
/// Loot is random, so gathering can take a while.
const GATHERING: Duration = Duration::from_secs(300);
/// `play2` usually needs less than two minutes.
const PLAYING: Duration = Duration::from_secs(150);
const UNITS_WANTED: u32 = 4;
const LEVEL_WANTED: u8 = 2;
/// Enough for one of everything in `SHOPPING`.
const PURSE: i64 = 500;
/// Enough for one thing for each slot and a few potions.
const SMALL_PURSE: i64 = 300;
/// What `play2` can only finish by going back to town.
const SELLING: &str = "selling";
const PORTALS: &str = "taking the portal both ways";
/// One thing for each equipment slot, and more potions than one stack holds.
const SHOPPING: [(&str, u16); 6] = [
    ("rusty_sword", 1),
    ("leather_cap", 1),
    ("leather_vest", 1),
    ("copper_ring", 1),
    ("health_potion", 12),
    ("mana_potion", 2),
];

/// Everything about a character that must survive.
#[derive(Debug, Clone, PartialEq)]
pub struct State {
    map: MapId,
    position: Vec3,
    stats: SelfStats,
    dead: bool,
    /// Sorted by id.
    items: Vec<ItemView>,
}

impl State {
    /// What the server last confirmed to the bot.
    fn of(bot: &Bot) -> Result<Self> {
        Ok(Self::told(bot.me()?, bot))
    }

    fn told(me: &Me, bot: &Bot) -> Self {
        Self {
            map: me.map,
            position: me.position,
            stats: me.stats,
            dead: me.dead,
            items: bot.belongings.items.values().cloned().collect(),
        }
    }

    /// In words; empty if everything is the same.
    fn differences(&self, now: &Self) -> Vec<String> {
        let mut all = Vec::new();
        if self.map != now.map {
            all.push(format!("the map was {} and is {}", self.map, now.map));
        }
        let moved = distance(self.position, now.position);
        if moved > 0.1 {
            all.push(format!("the position is {moved:.2} m away"));
        }
        let numbers = |s: &SelfStats| {
            [
                ("health", u64::from(s.hp)),
                ("maximum health", s.max_hp.into()),
                ("mana", s.mana.into()),
                ("maximum mana", s.max_mana.into()),
                ("attack", s.attack.into()),
                ("defense", s.defense.into()),
                ("level", s.level.into()),
                ("experience", s.xp.into()),
                ("experience needed", s.xp_next.into()),
                ("gold", s.gold),
            ]
        };
        for ((what, was), (_, is)) in numbers(&self.stats).into_iter().zip(numbers(&now.stats)) {
            if was != is {
                all.push(format!("{what} was {was} and is {is}"));
            }
        }
        if self.dead != now.dead {
            all.push(format!("dead was {} and is {}", self.dead, now.dead));
        }
        if self.items != now.items {
            all.push(format!(
                "items were {:?} and are {:?}",
                self.items, now.items
            ));
        }
        all
    }

    fn ensure_same(&self, now: &Self) -> Result<()> {
        let differences = self.differences(now);
        ensure!(
            differences.is_empty(),
            "not everything is as before: {}",
            differences.join("; ")
        );
        Ok(())
    }

    fn describe(&self, data: &GameData) -> String {
        let worn = self
            .items
            .iter()
            .filter(|i| i.location == ItemLocation::Equipped);
        let worn: Vec<_> = worn.map(|i| data.items.label(i.template)).collect();
        let s = &self.stats;
        format!(
            "in {} at {:.2}/{:.2}, level {} with {} of {} experience, health {}/{}, mana {}/{}, attack {}, \
             defense {}, {} gold, {} units in {} places, wearing {worn:?}",
            data.maps.label(self.map),
            self.position.x,
            self.position.z,
            s.level,
            s.xp,
            s.xp_next,
            s.hp,
            s.max_hp,
            s.mana,
            s.max_mana,
            s.attack,
            s.defense,
            s.gold,
            self.items.iter().map(|i| u32::from(i.quantity)).sum::<u32>(),
            self.items.len(),
        )
    }
}

pub async fn run(backend: &'static Backend) -> Result<String> {
    // Before playing for minutes.
    backend.docker.ensure_ready_to_break().await?;
    let (mut bot, story) = play(backend).await?;
    if !backend.movement_only {
        // It has logged in again in town; the restart finds it on the other
        // map, hosted by the other core.
        bot.travel(HUNTING_MAP).await?;
        rest(&mut bot).await?;
    }
    let before = restart_everything(backend, &mut bot).await?;
    bot.recover(Duration::from_secs(90))
        .await
        .context("after the restart of the backend")?;
    let after = State::of(&bot)?;
    before
        .ensure_same(&after)
        .context("after the restart of the backend")?;
    ensure_stored(&bot).await?;
    println!(
        "after a restart of all containers: {}",
        after.describe(&backend.data)
    );
    bot.walk([1.0, 0.0], 5).await?;
    bot.disconnect().await;
    audit::check(&backend.database()?, &backend.data).await?;
    Ok(format!(
        "{story}; same after relogin in {TOWN} and after a full restart in {HUNTING_MAP}"
    ))
}

/// The loop up to and including the second login. Returns the bot, in the
/// world, and a summary.
pub async fn play(backend: &'static Backend) -> Result<(Bot, String)> {
    let start = Instant::now();
    let mut story = "movement only".to_owned();
    let mut bot = if backend.movement_only {
        let mut bot = Bot::newcomer(backend).await?;
        let style = Style {
            peaceful: true,
            ..Style::default()
        };
        let home = bot.me()?.position;
        let mut fighter = Fighter::new(bot.me()?.map, home, style);
        let until = Instant::now() + Duration::from_secs(15);
        while Instant::now() < until {
            play_frame(&mut bot, &mut fighter).await?;
        }
        bot
    } else {
        let seed = Seed {
            gold: PURSE,
            ..Seed::default()
        };
        let mut bot = newcomer_with(backend, seed).await?;
        println!(
            "{} entered: {}",
            bot.name,
            State::of(&bot)?.describe(&backend.data)
        );
        go_shopping(&mut bot).await?;
        use_items(&mut bot).await?;
        bot.travel(HUNTING_MAP).await?;
        gather(&mut bot).await?;
        go_home(&mut bot).await?;
        bot.travel(TOWN).await?;
        let c = &bot.view.counters;
        story = format!(
            "{} kills, level {}, {} deaths, {} units and {} gold looted, {} purchases, {} portals in {} s",
            c.kills,
            bot.me()?.stats.level,
            c.deaths,
            c.items_looted,
            c.gold_looted,
            c.shop_deals,
            c.map_changes,
            start.elapsed().as_secs()
        );
        bot
    };

    rest(&mut bot).await?;
    // Health may still come back during the countdown.
    let last = bot.leave_world().await?;
    let before = State::told(&last, &bot);
    let (character, account) = (bot.character.clone(), bot.account.clone());
    let errors = bot.prediction_errors();
    bot.disconnect().await;

    let mut bot = Bot::login(backend, account).await?;
    let list = bot.list_characters().await?;
    ensure!(
        list.iter().map(|c| c.id).eq(character.iter().map(|c| c.id)),
        "the character list is now {list:?}"
    );
    ensure!(
        list.iter().all(|c| c.map == before.map),
        "the character list says {list:?}, but it left {}",
        before.map
    );
    bot.character = character;
    bot.keep_errors(errors);
    bot.enter_world().await?;
    let after = State::of(&bot)?;
    before
        .ensure_same(&after)
        .context("after logging in again")?;
    ensure_stored(&bot).await?;
    println!("after logging in again: {}", after.describe(&backend.data));
    Ok((bot, story))
}

/// The database must have exactly what the bot was told it has.
pub async fn ensure_stored(bot: &Bot) -> Result<()> {
    let pool = bot.backend().database()?;
    let [stored] = audit::holdings(&pool, [bot.character_id()?]).await?;
    let told: Vec<ItemView> = bot.belongings.items.values().cloned().collect();
    ensure!(
        stored.items == told,
        "{} was told {told:?}, but the database has {:?}",
        bot.name,
        stored.items
    );
    let gold = bot.me()?.stats.gold;
    ensure!(
        u64::try_from(stored.gold) == Ok(gold),
        "{} was told {gold} gold, but the database has {}",
        bot.name,
        stored.gold
    );
    Ok(())
}

// -------------------------------------------------------------------- shop

/// Walks to a merchant on this map and returns its entity.
pub async fn go_to_merchant(bot: &mut Bot) -> Result<protocol::EntityId> {
    let data = &bot.backend().data;
    let map = bot.map()?;
    let shop = map
        .npc
        .iter()
        .find(|n| data.npcs.get(n.npc).is_some_and(|d| !d.sells.is_empty()))
        .with_context(|| format!("there is no merchant on {}", map.key))?;
    bot.go_to(ground(shop.position), data.game.economy.shop_range * 0.6)
        .await?;
    bot.wait_until("the merchant to be in view", |view| {
        let is_it = |e: &crate::view::Entity| matches!(&e.kind, EntityKind::Npc { npc } if *npc == shop.npc);
        view.entities
            .iter()
            .find(|(_, e)| is_it(e))
            .map(|(id, _)| *id)
    })
    .await
}

async fn deal(bot: &mut Bot, op: ShopRequest) -> Result<()> {
    let what = format!("{op:?}");
    let req = bot.shop_request(op)?;
    let result = bot
        .wait_until(&format!("the result of {what}"), |view| {
            view.shop_results.get(&req).copied()
        })
        .await?;
    result.map_err(|error| anyhow::anyhow!("{what} was refused: {error:?}"))
}

/// Buys everything on the list and sells one thing, checking every coin.
async fn go_shopping(bot: &mut Bot) -> Result<()> {
    let backend = bot.backend();
    let data = &backend.data;
    let npc = go_to_merchant(bot).await?;
    let price = |id| data.items.get(id).map_or(0, |d| u64::from(d.value));
    let mana_potion = backend.item_id("mana_potion")?;
    let purse = bot.me()?.stats.gold;
    for (key, quantity) in SHOPPING {
        let item = backend.item_id(key)?;
        let (gold, had) = (bot.me()?.stats.gold, bot.belongings.units_of(item));
        let op = ShopRequest::Buy {
            npc,
            item,
            quantity,
        };
        deal(bot, op).await?;
        let paid = gold - bot.me()?.stats.gold;
        let got = bot.belongings.units_of(item) - had;
        ensure!(
            paid == price(item) * u64::from(quantity) && got == u32::from(quantity),
            "bought {quantity} {key} at {} gold each, paid {paid} and got {got}",
            price(item)
        );
    }
    let stack = bot
        .belongings
        .in_bag(mana_potion)
        .context("the mana potions are gone")?
        .id;
    let gold = bot.me()?.stats.gold;
    let op = ShopRequest::Sell {
        npc,
        item: stack,
        quantity: 1,
    };
    deal(bot, op).await?;
    let earned = bot.me()?.stats.gold - gold;
    let fair = (price(mana_potion) / 4).max(1);
    ensure!(
        earned == fair && bot.belongings.units_of(mana_potion) == 1,
        "sold one mana potion for {earned} gold instead of {fair}, {} left",
        bot.belongings.units_of(mana_potion)
    );
    ensure_stored(bot).await?;
    println!(
        "went shopping with {purse} gold, has {} left and {} things in the bag; every price was right",
        bot.me()?.stats.gold,
        bot.belongings.bag().count()
    );
    Ok(())
}

// ------------------------------------------------------------------- fight

/// What a bot that has gathered enough has not done yet. Other players may
/// finish its monsters, or finish them for it: loot goes to whoever did the
/// most damage, the kill to whoever hit last. So having loot does not imply
/// a kill, and the bot goes on until it has done everything itself.
fn still_to_do(c: &Counters, level: u8) -> Option<&'static str> {
    if c.kills == 0 {
        Some("a kill of its own")
    } else if c.hits_dealt <= c.skill_hits {
        Some("a hit by automatic attack")
    } else if c.skill_hits == 0 {
        Some("a hit with a skill")
    } else if c.gold_looted == 0 {
        Some("gold")
    } else if c.items_looted < UNITS_WANTED {
        Some("more loot")
    } else if level < LEVEL_WANTED {
        Some("a higher level")
    } else {
        None
    }
}

/// Fights until everything has been done and there is enough loot.
async fn gather(bot: &mut Bot) -> Result<()> {
    let style = Style {
        keep_items: true,
        ..Style::default()
    };
    let mut fighter = Fighter::at_spawner(&bot.backend().data, 0, style);
    let deadline = Instant::now() + GATHERING;
    while let Some(missing) = still_to_do(&bot.view.counters, bot.me()?.stats.level) {
        ensure!(
            Instant::now() < deadline,
            "after {} s still without {missing}: {:?}",
            GATHERING.as_secs(),
            bot.view.counters
        );
        play_frame(bot, &mut fighter).await?;
    }
    let c = &bot.view.counters;
    println!(
        "fought: {} kills with {} hits ({} with skills: {:?}), {} more monsters finished by others, {} hits \
         taken, {} deaths and {} respawns; looted {} units and {} gold; {} experience, level {}",
        c.kills,
        c.hits_dealt,
        c.skill_hits,
        c.skills_used,
        c.kills_by_others,
        c.hits_taken,
        c.deaths,
        c.respawns,
        c.items_looted,
        c.gold_looted,
        c.xp_gained,
        bot.me()?.stats.level
    );
    Ok(())
}

/// Back to the spawn point, alive and out of combat.
pub async fn go_home(bot: &mut Bot) -> Result<()> {
    let home = ground(bot.map()?.spawn);
    let deadline = Instant::now() + Duration::from_secs(120);
    let mut hits = u32::MAX;
    let mut quiet_since = Instant::now();
    loop {
        ensure!(
            Instant::now() < deadline,
            "{} did not get home and out of combat in two minutes",
            bot.name
        );
        if bot.me()?.dead {
            bot.request(GameRequest::Respawn)?;
            bot.idle(Duration::from_secs(1)).await?;
            continue;
        }
        if bot.view.counters.hits_taken != hits {
            hits = bot.view.counters.hits_taken;
            quiet_since = Instant::now();
        }
        if distance(bot.position()?, home) < 1.0 && quiet_since.elapsed() > Duration::from_secs(4) {
            return Ok(());
        }
        bot.frame_toward(home, 0.5).await?;
    }
}

// ------------------------------------------------------------------- items

pub async fn operate(bot: &mut Bot, op: ItemRequest) -> Result<()> {
    let what = format!("{op:?}");
    let req = bot.item_request(op)?;
    let result = bot
        .answer(&format!("the result of {what}"), |msg| match msg {
            ServerMsg::Game(GameEvent::ItemResult { req: r, result }) if *r == req => Some(*result),
            _ => None,
        })
        .await?;
    result.map_err(|error| anyhow::anyhow!("{what} was refused: {error:?}"))
}

/// Wears something in every slot, rearranges, merges stacks, drinks and
/// destroys, and sees the effects.
async fn use_items(bot: &mut Bot) -> Result<()> {
    let data = &bot.backend().data;
    let at = |bot: &Bot, id| bot.belongings.items.get(&id).map(|i| (i.location, i.slot));
    let power =
        |bot: &Bot| Ok::<_, anyhow::Error>((bot.me()?.stats.attack, bot.me()?.stats.defense));

    let naked = power(bot)?;
    for slot in 0..EQUIP_SLOTS {
        let fits = |i: &&ItemView| {
            data.items
                .get(i.template)
                .is_some_and(|d| d.kind.equip_slot() == Some(slot))
        };
        let item = bot.belongings.bag().find(fits).cloned();
        let item = item.with_context(|| format!("nothing to wear in slot {slot}"))?;
        let def = data.items.get(item.template).context("unknown item")?;
        let before = power(bot)?;
        let better = (before.0 + def.attack, before.1 + def.defense);
        for _ in 0..2 {
            operate(bot, ItemRequest::Equip { item: item.id }).await?;
            ensure!(
                at(bot, item.id) == Some((ItemLocation::Equipped, slot)) && power(bot)? == better,
                "after equipping item {}: it is at {:?}, attack and defense were {before:?} and are {:?}",
                item.template,
                at(bot, item.id),
                power(bot)?
            );
            operate(bot, ItemRequest::Unequip { item: item.id }).await?;
            ensure!(
                matches!(at(bot, item.id), Some((ItemLocation::Bag, _))) && power(bot)? == before,
                "after taking off item {}: it is at {:?}, attack and defense are {:?} instead of {before:?}",
                item.template,
                at(bot, item.id),
                power(bot)?
            );
        }
        operate(bot, ItemRequest::Equip { item: item.id }).await?;
    }
    let armed = power(bot)?;
    ensure!(
        armed.0 > naked.0 && armed.1 > naked.1,
        "fully equipped, attack and defense went from {naked:?} to {armed:?}"
    );

    // Two stacks of potions: 10 and 2. One is drunk, then the small one is
    // put onto the big one, which has room for one.
    let health_potion = bot.backend().item_id("health_potion")?;
    let mut stacks: Vec<ItemView> = bot
        .belongings
        .bag()
        .filter(|i| i.template == health_potion)
        .cloned()
        .collect();
    stacks.sort_by_key(|i| std::cmp::Reverse(i.quantity));
    let [big, small] = stacks.as_slice() else {
        bail!("expected two stacks of health potions, not {stacks:?}")
    };
    operate(bot, ItemRequest::Use { item: big.id }).await?;
    operate(
        bot,
        ItemRequest::MoveInBag {
            item: small.id,
            to_slot: big.slot,
        },
    )
    .await?;
    let units = |bot: &Bot, id| bot.belongings.items.get(&id).map(|i| i.quantity);
    ensure!(
        units(bot, big.id) == Some(big.quantity)
            && units(bot, small.id) == Some(small.quantity - 1),
        "after drinking one of {} potions and adding {}: {:?} and {:?}",
        big.quantity,
        small.quantity,
        units(bot, big.id),
        units(bot, small.id)
    );

    // To an empty slot, then onto something else, which swaps them.
    let mana_potion = bot.backend().item_id("mana_potion")?;
    let other = bot
        .belongings
        .in_bag(mana_potion)
        .context("no mana potion")?
        .clone();
    let last = BAG_SLOTS - 1;
    for to_slot in [last, other.slot] {
        let op = ItemRequest::MoveInBag {
            item: small.id,
            to_slot,
        };
        operate(bot, op).await?;
        ensure!(
            at(bot, small.id) == Some((ItemLocation::Bag, to_slot)),
            "the item was not moved to slot {to_slot}"
        );
    }
    ensure!(
        at(bot, other.id) == Some((ItemLocation::Bag, last)),
        "the items were not swapped"
    );
    operate(bot, ItemRequest::Destroy { item: other.id }).await?;
    ensure!(
        at(bot, other.id).is_none(),
        "the destroyed item is still there"
    );
    ensure_stored(bot).await?;
    println!(
        "wore something in all {EQUIP_SLOTS} slots (attack and defense {naked:?} to {armed:?}), drank, merged \
         stacks, moved, swapped and destroyed"
    );
    Ok(())
}

/// Stands still until nothing is under way that could change the state while
/// the bot is not told: mana comes back until it is full, and health every
/// few seconds, so this returns right after that happened.
async fn rest(bot: &mut Bot) -> Result<()> {
    bot.settle().await?;
    let deadline = Instant::now() + Duration::from_secs(150);
    while bot.me()?.stats.mana < bot.me()?.stats.max_mana {
        ensure!(
            Instant::now() < deadline,
            "mana is still {} of {} after {} s of rest",
            bot.me()?.stats.mana,
            bot.me()?.stats.max_mana,
            150
        );
        bot.frame([0.0, 0.0]).await?;
    }
    let me = bot.me()?;
    if me.stats.hp < me.stats.max_hp && !me.dead {
        let seen = bot.view.counters.regenerations;
        let deadline = Instant::now() + Duration::from_secs(30);
        while bot.view.counters.regenerations == seen {
            ensure!(
                Instant::now() < deadline,
                "no health regenerated in 30 s out of combat"
            );
            bot.frame([0.0, 0.0]).await?;
        }
        bot.settle().await?;
    }
    Ok(())
}

// ----------------------------------------------------------------- restart

/// Stops every container, never touching their data, and starts them again.
/// Returns what the bot, which stays in the world, was last told.
async fn restart_everything(backend: &'static Backend, bot: &mut Bot) -> Result<State> {
    bot.walk([1.0, 0.0], 10).await?;
    println!("stopping and starting all containers while the bot is in the world");
    let result = stop_everything(backend, bot).await;
    backend.docker.restore().await?;
    let last = result?;
    // The connection ended while the containers were down.
    bot.wait_closed(Duration::from_secs(20)).await?;
    Ok(last)
}

async fn stop_everything(backend: &'static Backend, bot: &mut Bot) -> Result<State> {
    let docker = &backend.docker;
    // The bot's core first: it saves the character when it stops, and until
    // then the bot hears about every change.
    let mut last = State::of(bot)?;
    let (first, second) = if last.map == backend.map_id(HUNTING_MAP)? {
        (CORE_MEADOW, CORE_TOWN)
    } else {
        (CORE_TOWN, CORE_MEADOW)
    };
    let stopping = docker.stop(first);
    tokio::pin!(stopping);
    let mut stopped = false;
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        tokio::select! {
            result = &mut stopping, if !stopped => {
                result?;
                stopped = true;
            }
            lived = bot.frame([0.0, 0.0]) => match lived {
                Ok(_) => last = State::of(bot)?,
                Err(error) if error.downcast_ref::<Interruption>().is_some() => break,
                Err(error) => return Err(error),
            },
        }
        ensure!(
            Instant::now() < deadline,
            "the bot did not notice that the core stopped"
        );
    }
    if !stopped {
        stopping.await?;
    }
    for service in [second, WORLD, SOCIAL, CHAT, GATEWAY, LOGIN, POSTGRES] {
        docker.stop(service).await?;
    }
    ensure!(
        bot.account.ticket(backend).await.is_err(),
        "everything is stopped, but logging in works"
    );
    Ok(last)
}

// ------------------------------------------------------------------- play2

/// What a character has not achieved yet, for `play2`.
fn not_yet(bot: &Bot) -> Result<Vec<String>> {
    let c = &bot.view.counters;
    let mut missing = Vec::new();
    let level = bot.me()?.stats.level;
    if level < LEVEL_WANTED {
        missing.push(format!("level {LEVEL_WANTED} (is {level})"));
    }
    for skill in &bot.backend().data.skills {
        if !c.skills_used.contains_key(&skill.id) {
            missing.push(format!("using {}", skill.key));
        }
    }
    for slot in 0..EQUIP_SLOTS {
        if bot.belongings.worn(slot).is_none() {
            missing.push(format!("something to wear in slot {slot}"));
        }
    }
    if c.map_changes < 2 {
        missing.push(PORTALS.into());
    }
    Ok(missing)
}

/// Starts in town with a little gold, and shops, fights, loots and sells
/// until it has done everything at least once.
pub async fn play2(backend: &'static Backend) -> Result<String> {
    ensure!(!backend.movement_only, "this check needs fighting and loot");
    let pool = backend.database()?;
    let start = Instant::now();
    let seed = Seed {
        gold: SMALL_PURSE,
        ..Seed::default()
    };
    let mut bot = newcomer_with(backend, seed).await?;
    let style = Style {
        brisk: true,
        ..Style::default()
    };
    let mut fighter = Fighter::at_spawner(&backend.data, 1, style);
    fighter.go_to_town();
    let deadline = start + PLAYING;
    let mut reported = Instant::now();
    loop {
        let books = Ledger::of(backend, bot.character_id()?).await?;
        let missing = [not_yet(&bot)?, books.not_yet()].concat();
        if missing.is_empty() && bot.view.trading.partner.is_none() {
            break;
        }
        let has_ware = bot
            .belongings
            .bag()
            .any(|i| is_ware(i, &bot.belongings, &backend.data));
        if has_ware && missing.iter().all(|m| m == SELLING || m == PORTALS) {
            fighter.go_to_town();
        }
        let missing = missing.join(", ");
        ensure!(
            Instant::now() < deadline,
            "after {} s still missing: {missing}",
            PLAYING.as_secs()
        );
        if reported.elapsed() > Duration::from_secs(30) {
            reported = Instant::now();
            println!(
                "{:4} s: {} kills, {} deaths, level {}, {} gold; still missing: {missing}",
                start.elapsed().as_secs(),
                bot.view.counters.kills,
                bot.view.counters.deaths,
                bot.me()?.stats.level,
                bot.me()?.stats.gold
            );
        }
        for _ in 0..protocol::TICK_HZ {
            play_frame(&mut bot, &mut fighter).await?;
        }
    }
    // Whatever is still being stored has to arrive.
    bot.idle(Duration::from_secs(2)).await?;
    go_home(&mut bot).await?;
    ensure_stored(&bot).await?;
    let (character, c) = (bot.character_id()?, bot.view.counters.clone());
    let stats = bot.me()?.stats;
    let books = Ledger::of(backend, character).await?;
    bot.leave_world().await?;
    bot.disconnect().await;

    // Every number the bot was told, against the books.
    let xp: i64 = sqlx::query_scalar("SELECT xp FROM characters WHERE id = $1")
        .bind(character)
        .fetch_one(&pool)
        .await?;
    let xp = u64::try_from(xp)?;
    ensure!(
        xp == c.xp_gained,
        "the bot was told of {} experience, but {xp} is stored",
        c.xp_gained
    );
    let level = backend.data.game.progression.level_for(xp);
    ensure!(
        level == (stats.level, stats.xp, stats.xp_next),
        "{xp} experience is level {level:?}, but the bot was told {stats:?}"
    );
    ensure!(
        u64::try_from(books.looted - SMALL_PURSE) == Ok(c.gold_looted),
        "the bot started with {SMALL_PURSE} gold and was told of {} gold looted, but the books have {}",
        c.gold_looted,
        books.looted
    );
    ensure!(
        u64::try_from(books.looted + books.sales - books.purchases + books.trades)
            == Ok(stats.gold),
        "{} gold do not follow from {books:?}",
        stats.gold
    );
    audit::check(&pool, &backend.data).await?;
    println!(
        "started with {SMALL_PURSE} gold; {} kills, {} deaths, level {}; skills {:?}; {books:?}; {} portals taken; \
         experience and gold add up to the last point",
        c.kills, c.deaths, stats.level, c.skills_used, c.map_changes
    );
    Ok(format!(
        "from {SMALL_PURSE} gold and nothing else to level {} in {} s: {} kills, all 4 skills, {} + {} potions drunk, {} gold looted, \
         {} earned and {} spent at the merchant, 4 slots equipped, {} portals",
        stats.level,
        start.elapsed().as_secs(),
        c.kills,
        books.health_potions,
        books.mana_potions,
        c.gold_looted,
        books.sales,
        books.purchases,
        c.map_changes
    ))
}

/// Where the gold of a character came from and went, and what it drank.
#[derive(Debug, sqlx::FromRow)]
struct Ledger {
    looted: i64,
    sales: i64,
    purchases: i64,
    trades: i64,
    health_potions: i64,
    mana_potions: i64,
}

impl Ledger {
    async fn of(backend: &Backend, character: uuid::Uuid) -> Result<Self> {
        let ledger = sqlx::query_as(
            "SELECT COALESCE(SUM(delta) FILTER (WHERE reason = 'loot'), 0)::BIGINT AS looted,
                    COALESCE(SUM(delta) FILTER (WHERE reason = 'shop_sell'), 0)::BIGINT AS sales,
                    COALESCE(-SUM(delta) FILTER (WHERE reason = 'shop_buy'), 0)::BIGINT AS purchases,
                    COALESCE(SUM(delta) FILTER (WHERE reason = 'trade'), 0)::BIGINT AS trades,
                    (SELECT count(*) FROM item_audit WHERE character_id = $1 AND reason = 'use'
                         AND template_id = $2) AS health_potions,
                    (SELECT count(*) FROM item_audit WHERE character_id = $1 AND reason = 'use'
                         AND template_id = $3) AS mana_potions
             FROM gold_audit WHERE character_id = $1",
        )
        .bind(character)
        .bind(i32::from(backend.item_id("health_potion")?))
        .bind(i32::from(backend.item_id("mana_potion")?))
        .fetch_one(&backend.database()?)
        .await?;
        Ok(ledger)
    }

    fn not_yet(&self) -> Vec<String> {
        let all = [
            ("buying", self.purchases),
            (SELLING, self.sales),
            ("drinking a health potion", self.health_potions),
            ("drinking a mana potion", self.mana_potions),
        ];
        let missing = all.into_iter().filter(|(_, count)| *count == 0);
        missing.map(|(what, _)| what.to_owned()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::ItemId;

    #[test]
    fn loot_from_a_monster_somebody_else_finished_is_not_enough() {
        // Seen in a real run: three items, but the last hit was another's.
        let mut c = Counters {
            hits_dealt: 5,
            skill_hits: 1,
            items_looted: 4,
            ..Counters::default()
        };
        assert_eq!(still_to_do(&c, 2), Some("a kill of its own"));
        c.kills = 1;
        assert_eq!(still_to_do(&c, 2), Some("gold"));
        c.gold_looted = 3;
        assert_eq!(still_to_do(&c, 2), None);
        assert_eq!(still_to_do(&c, 1), Some("a higher level"));
        c.items_looted = 3;
        assert_eq!(still_to_do(&c, 2), Some("more loot"));
        c.skill_hits = 5;
        assert_eq!(still_to_do(&c, 2), Some("a hit by automatic attack"));
    }

    #[test]
    fn every_difference_is_found() {
        let item = ItemView {
            id: uuid::Uuid::from_u128(1),
            template: ItemId(1),
            location: ItemLocation::Equipped,
            slot: 0,
            quantity: 1,
        };
        let state = State {
            map: MapId(1),
            position: Vec3::default(),
            stats: SelfStats {
                hp: 50,
                max_hp: 100,
                mana: 20,
                max_mana: 50,
                attack: 9,
                defense: 1,
                level: 2,
                xp: 7,
                xp_next: 220,
                gold: 30,
            },
            dead: false,
            items: vec![item],
        };
        assert!(state.ensure_same(&state.clone()).is_ok());
        let mut other = state.clone();
        other.position.x = 0.5;
        other.map = MapId(2);
        other.stats = SelfStats {
            hp: 51,
            max_hp: 101,
            mana: 21,
            max_mana: 51,
            attack: 5,
            defense: 0,
            level: 3,
            xp: 8,
            xp_next: 1,
            gold: 29,
        };
        other.dead = true;
        other.items[0].location = ItemLocation::Bag;
        assert_eq!(state.differences(&other).len(), 14);
        other = state.clone();
        other.items.clear();
        assert!(state.ensure_same(&other).is_err());
    }
}
