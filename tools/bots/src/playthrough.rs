//! `bots loop`: one bot plays the whole game loop, and finds everything as it
//! left it after logging in again and after a restart of the whole backend.

use std::time::Duration;

use anyhow::{bail, ensure, Context, Result};
use collision::distance;
use protocol::{
    GameEvent, GameRequest, ItemLocation, ItemRequest, ItemView, ServerMsg, Vec3, BAG_SLOTS,
};
use tokio::time::Instant;

use crate::audit;
use crate::backend::Backend;
use crate::bot::{Bot, Interruption};
use crate::docker::{CORE, GATEWAY, LOGIN, POSTGRES, WORLD};
use crate::fighter::{play_frame, Fighter, Style};
use crate::view::Counters;

/// Loot is random, so gathering can take a while.
const GATHERING: Duration = Duration::from_secs(900);
const ITEMS_WANTED: usize = 3;

/// Everything about a character that must survive.
#[derive(Debug, Clone, PartialEq)]
pub struct State {
    position: Vec3,
    hp: u32,
    max_hp: u32,
    attack: u32,
    dead: bool,
    /// Sorted by id.
    items: Vec<ItemView>,
}

impl State {
    /// What the server last confirmed to the bot.
    fn of(bot: &Bot) -> Result<Self> {
        let me = bot.me()?;
        Ok(Self {
            position: me.position,
            hp: me.stats.hp,
            max_hp: me.stats.max_hp,
            attack: me.stats.attack,
            dead: me.dead,
            items: bot.belongings.items.values().cloned().collect(),
        })
    }

    /// In words; empty if everything is the same.
    fn differences(&self, now: &Self) -> Vec<String> {
        let mut all = Vec::new();
        let moved = distance(self.position, now.position);
        if moved > 0.1 {
            all.push(format!("the position is {moved:.2} m away"));
        }
        for (what, was, is) in [
            ("health", self.hp, now.hp),
            ("maximum health", self.max_hp, now.max_hp),
            ("attack", self.attack, now.attack),
        ] {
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

    fn describe(&self) -> String {
        let worn = self
            .items
            .iter()
            .find(|i| i.location == ItemLocation::Equipped);
        format!(
            "at {:.2}/{:.2}, health {}/{}, attack {}, {} items, wearing {}",
            self.position.x,
            self.position.z,
            self.hp,
            self.max_hp,
            self.attack,
            self.items.len(),
            worn.map_or("nothing", |i| &i.template)
        )
    }
}

pub async fn run(backend: &'static Backend) -> Result<String> {
    // Before playing for minutes.
    backend.docker.ensure_ready_to_break().await?;
    let (mut bot, story) = play(backend).await?;
    let before = restart_everything(backend, &mut bot).await?;
    bot.recover(Duration::from_secs(90))
        .await
        .context("after the restart of the backend")?;
    let after = State::of(&bot)?;
    before
        .ensure_same(&after)
        .context("after the restart of the backend")?;
    ensure_stored(&bot).await?;
    println!("after a restart of all containers: {}", after.describe());
    bot.walk([0.0, 1.0], 5).await?;
    bot.disconnect().await;
    audit::check(&backend.database()?, &backend.data).await?;
    Ok(format!(
        "{story}; same after relogin and after a full restart"
    ))
}

/// The loop up to and including the second login. Returns the bot, in the
/// world, and a summary.
pub async fn play(backend: &'static Backend) -> Result<(Bot, String)> {
    let start = Instant::now();
    let mut bot = Bot::newcomer(backend).await?;
    println!(
        "{} registered, created a character and entered: {}",
        bot.name,
        State::of(&bot)?.describe()
    );
    let mut story = "movement only".to_owned();
    if backend.movement_only {
        let style = Style {
            peaceful: true,
            ..Style::default()
        };
        let mut fighter = Fighter::at_spawner(&backend.data, &bot.me()?.map, 0, style);
        let until = Instant::now() + Duration::from_secs(15);
        while Instant::now() < until {
            play_frame(&mut bot, &mut fighter).await?;
        }
    } else {
        gather(&mut bot).await?;
        use_items(&mut bot).await?;
        let c = &bot.view.counters;
        story = format!(
            "{} kills, {} skill hits, {} deaths, {} items looted in {} s",
            c.kills,
            c.skill_hits,
            c.deaths,
            c.items_looted,
            start.elapsed().as_secs()
        );
    }

    rest(&mut bot).await?;
    let before = State::of(&bot)?;
    bot.leave_world().await?;
    let (character, account) = (bot.character.clone(), bot.account.clone());
    let errors = bot.prediction_errors();
    bot.disconnect().await;

    let mut bot = Bot::login(backend, account).await?;
    let list = bot.list_characters().await?;
    ensure!(
        list.iter().map(|c| c.id).eq(character.iter().map(|c| c.id)),
        "the character list is now {list:?}"
    );
    bot.character = character;
    bot.keep_errors(errors);
    bot.enter_world().await?;
    let after = State::of(&bot)?;
    before
        .ensure_same(&after)
        .context("after logging in again")?;
    ensure_stored(&bot).await?;
    println!("after logging in again: {}", after.describe());
    Ok((bot, story))
}

async fn ensure_stored(bot: &Bot) -> Result<()> {
    let stored = audit::items_of(&bot.backend().database()?, bot.character_id()?).await?;
    let told: Vec<ItemView> = bot.belongings.items.values().cloned().collect();
    ensure!(
        stored == told,
        "the bot was told {told:?}, but the database has {stored:?}"
    );
    Ok(())
}

/// What a bot that has gathered enough has not done yet. Other players may
/// finish its monsters, or finish them for it: loot goes to whoever did the
/// most damage, the kill to whoever hit last. So having loot does not imply
/// a kill, and the bot goes on until it has done everything itself.
fn still_to_do(c: &Counters, items: usize, has_weapon: bool) -> Option<&'static str> {
    if c.kills == 0 {
        Some("a kill of its own")
    } else if c.hits_dealt <= c.skill_hits {
        Some("a hit by automatic attack")
    } else if c.skill_hits == 0 {
        Some("a hit with the skill")
    } else if !has_weapon {
        Some("a weapon")
    } else if items < ITEMS_WANTED {
        Some("more loot")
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
    let mut fighter = Fighter::at_spawner(&bot.backend().data, &bot.me()?.map, 0, style);
    let deadline = Instant::now() + GATHERING;
    loop {
        let has_weapon = bot.belongings.bag().any(|i| is_weapon(bot, i));
        let c = &bot.view.counters;
        let Some(missing) = still_to_do(c, bot.belongings.items.len(), has_weapon) else {
            break;
        };
        ensure!(
            Instant::now() < deadline,
            "after {} s still without {missing}: {c:?}",
            GATHERING.as_secs()
        );
        play_frame(bot, &mut fighter).await?;
    }
    let c = &bot.view.counters;
    println!(
        "fought: {} kills with {} hits ({} with the skill), {} more monsters finished by others, {} hits taken, \
         {} deaths and {} respawns; looted {} items",
        c.kills,
        c.hits_dealt,
        c.skill_hits,
        c.kills_by_others,
        c.hits_taken,
        c.deaths,
        c.respawns,
        c.items_looted
    );
    Ok(())
}

fn is_weapon(bot: &Bot, item: &ItemView) -> bool {
    bot.backend()
        .data
        .items
        .get(&item.template)
        .is_some_and(|def| def.kind == gamedata::ItemKind::Weapon)
}

/// Back to the spawn point, alive and out of combat.
async fn go_home(bot: &mut Bot) -> Result<()> {
    let map = bot
        .backend()
        .data
        .maps
        .get(&bot.me()?.map)
        .context("unknown map")?;
    let home = Vec3::new(map.spawn[0], 0.0, map.spawn[1]);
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

async fn operate(bot: &mut Bot, op: ItemRequest) -> Result<()> {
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

/// Rearranges, equips, unequips and destroys, and sees the effects.
async fn use_items(bot: &mut Bot) -> Result<()> {
    go_home(bot).await?;
    let base = bot.me()?.stats.attack;
    let weapon = bot
        .belongings
        .bag()
        .find(|i| is_weapon(bot, i))
        .cloned()
        .context("the weapon is gone")?;
    let power = bot
        .backend()
        .data
        .items
        .get(&weapon.template)
        .map_or(0, |def| def.attack);
    let at = |bot: &Bot, id| bot.belongings.items.get(&id).map(|i| (i.location, i.slot));

    operate(bot, ItemRequest::Equip { item: weapon.id }).await?;
    ensure!(
        at(bot, weapon.id) == Some((ItemLocation::Equipped, 0)),
        "the weapon was not equipped"
    );
    let armed = bot.me()?.stats.attack;
    ensure!(
        power > 0 && armed == base + power,
        "attack was {base} and is {armed} with a weapon of {power}"
    );

    operate(bot, ItemRequest::Unequip { item: weapon.id }).await?;
    ensure!(
        matches!(at(bot, weapon.id), Some((ItemLocation::Bag, _))),
        "the weapon was not taken off"
    );
    ensure!(
        bot.me()?.stats.attack == base,
        "attack did not fall back to {base}"
    );
    operate(bot, ItemRequest::Equip { item: weapon.id }).await?;
    ensure!(
        bot.me()?.stats.attack == armed,
        "attack is not {armed} the second time"
    );

    let bag: Vec<ItemView> = bot.belongings.bag().cloned().collect();
    let [moving, doomed, ..] = bag.as_slice() else {
        bail!("fewer than two items left in the bag")
    };
    // To an empty slot, then onto the other item, which swaps them.
    operate(
        bot,
        ItemRequest::MoveInBag {
            item: moving.id,
            to_slot: BAG_SLOTS - 1,
        },
    )
    .await?;
    ensure!(
        at(bot, moving.id) == Some((ItemLocation::Bag, BAG_SLOTS - 1)),
        "the item was not moved"
    );
    operate(
        bot,
        ItemRequest::MoveInBag {
            item: moving.id,
            to_slot: doomed.slot,
        },
    )
    .await?;
    ensure!(
        at(bot, doomed.id) == Some((ItemLocation::Bag, BAG_SLOTS - 1)),
        "the items were not swapped"
    );
    operate(bot, ItemRequest::Destroy { item: doomed.id }).await?;
    ensure!(
        at(bot, doomed.id).is_none(),
        "the destroyed item is still there"
    );
    ensure_stored(bot).await?;
    println!(
        "equipped a {} (attack {base} to {armed}), took it off and on, moved and swapped items, destroyed a {}",
        weapon.template, doomed.template
    );
    Ok(())
}

/// Stands still until nothing is under way that could change the state while
/// the bot is not told: health regenerates every few seconds, so this
/// returns right after that happened.
async fn rest(bot: &mut Bot) -> Result<()> {
    bot.settle().await?;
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
    // The core first: it saves the character when it stops, and until then
    // the bot hears about every change.
    let mut last = State::of(bot)?;
    let stopping = docker.stop(CORE);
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
    for service in [WORLD, GATEWAY, LOGIN, POSTGRES] {
        docker.stop(service).await?;
    }
    ensure!(
        bot.account.ticket(backend).await.is_err(),
        "everything is stopped, but logging in works"
    );
    Ok(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loot_from_a_monster_somebody_else_finished_is_not_enough() {
        // Seen in a real run: three items, but the last hit was another's.
        let mut c = Counters {
            hits_dealt: 5,
            skill_hits: 1,
            items_looted: 3,
            ..Counters::default()
        };
        assert_eq!(still_to_do(&c, 3, true), Some("a kill of its own"));
        c.kills = 1;
        assert_eq!(still_to_do(&c, 3, true), None);
        assert_eq!(still_to_do(&c, 3, false), Some("a weapon"));
        assert_eq!(still_to_do(&c, 2, true), Some("more loot"));
        c.skill_hits = 5;
        assert_eq!(still_to_do(&c, 3, true), Some("a hit by automatic attack"));
    }

    #[test]
    fn every_difference_is_found() {
        let item = ItemView {
            id: uuid::Uuid::from_u128(1),
            template: "rusty_sword".into(),
            location: ItemLocation::Equipped,
            slot: 0,
        };
        let state = State {
            position: Vec3::default(),
            hp: 50,
            max_hp: 100,
            attack: 9,
            dead: false,
            items: vec![item],
        };
        assert!(state.ensure_same(&state.clone()).is_ok());
        let mut other = state.clone();
        other.position.x = 0.5;
        other.hp = 51;
        other.attack = 5;
        other.dead = true;
        other.items[0].location = ItemLocation::Bag;
        assert_eq!(state.differences(&other).len(), 5);
        other = state.clone();
        other.items.clear();
        assert!(state.ensure_same(&other).is_err());
    }
}
