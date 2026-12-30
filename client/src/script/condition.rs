//! Things a script can wait for or check.

use engine::Vec3;
use gamedata::GameData;
use protocol::{QuestPhase, TradeClosed};

use crate::game::entities::{Entity, Kind};
use crate::game::inventory::Wanted;
use crate::game::marks::Business;
use crate::game::skills::Readiness;
use crate::game::talk::Conversation;
use crate::game::{ground_distance, World};
use crate::social::Social;

#[derive(Debug, Clone, PartialEq)]
pub enum Condition {
    Not(Box<Condition>),
    AtLogin,
    AtCharacters,
    InWorld,
    /// Another player is in view, optionally within a distance.
    Player(String, Option<f32>),
    Monster(Option<String>),
    Npc(Option<String>),
    Portal,
    /// A drop of one's own is in view.
    Loot,
    HasTarget,
    TargetDead,
    Attacking,
    /// The countdown runs.
    Leaving,
    Dead,
    Item(String),
    /// At least this many units in the bag.
    Count(String, u32),
    Equipped(String),
    Number {
        what: Number,
        above: bool,
        limit: u64,
    },
    /// At least.
    Level(u8),
    SkillReady(u8),
    Near {
        x: f32,
        z: f32,
        radius: f32,
    },
    Map(String),
    ShopOpen,
    /// A conversation is open.
    Talking,
    /// The E key would use an object.
    Usable,
    /// Somebody of the party asks the player to join a quest.
    QuestOffer,
    /// There is something to choose in it, in which this occurs.
    Option(Option<String>),
    /// How a quest stands: by the key of its story.
    Quest(String, QuestIs),
    Trade(TradeState),
    /// Something in the partner's offer.
    TheirItem(String),
    TheirGold(u64),
    /// Part of a line in the chat window.
    Chat(String),
    /// Part of a message at the edge of the screen.
    Log(String),
    /// Part of the last refusal since the last step that asked for something.
    Refused(String),
    Friend(String),
    FriendOnline(String),
    Ignored(String),
    /// In a party, with this player if there is a name.
    Party(Option<String>),
    /// In a guild, of this name if there is one.
    Guild(Option<String>),
    PartyInvite,
    GuildInvite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Number {
    Health,
    Mana,
    Attack,
    Defense,
    Gold,
    Xp,
}

impl Number {
    fn of(self, world: &World) -> u64 {
        let stats = &world.stats;
        match self {
            Self::Health => stats.hp.into(),
            Self::Mana => stats.mana.into(),
            Self::Attack => stats.attack.into(),
            Self::Defense => stats.defense.into(),
            Self::Gold => stats.gold,
            Self::Xp => stats.xp.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuestIs {
    /// Never begun.
    None,
    Active,
    /// Active, and in this stage.
    Stage(u16),
    Done,
    Failed,
}

fn quest_is(world: &World, key: &str, wanted: QuestIs) -> bool {
    let story = world.data.stories.by_key(key);
    let quest = story.and_then(|s| world.quests.get(&s.id));
    match (wanted, quest.map(|q| (q.phase, q.stage))) {
        (QuestIs::None, None) => story.is_some(),
        (QuestIs::Active, Some((phase, _))) => phase == QuestPhase::Active,
        (QuestIs::Stage(wanted), Some((_, stage))) => stage == Some(wanted),
        (QuestIs::Done, Some((phase, _))) => phase == QuestPhase::Done,
        (QuestIs::Failed, Some((phase, _))) => phase == QuestPhase::Failed,
        _ => false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TradeState {
    /// Somebody has asked the player.
    Invited,
    Open,
    IConfirmed,
    TheyConfirmed,
    /// A change has cleared the confirmations.
    Cleared,
    Completed,
    /// Over without anything changing hands.
    Cancelled,
}

/// Which screen is shown; the world if there is one.
pub enum Place<'a> {
    Login,
    Characters,
    World(&'a World, &'a Social),
}

impl Condition {
    /// Its place on the map, which the script counts from its `origin`.
    pub fn move_by(&mut self, origin: [f32; 2]) {
        match self {
            Self::Not(other) => other.move_by(origin),
            Self::Near { x, z, .. } => {
                *x += origin[0];
                *z += origin[1];
            }
            _ => {}
        }
    }

    /// It says something about the game, so it means nothing (and can never
    /// come true) outside the world. That goes for its opposite too.
    pub fn needs_world(&self) -> bool {
        match self {
            Self::Not(inner) => inner.needs_world(),
            Self::AtLogin | Self::AtCharacters | Self::InWorld => false,
            _ => true,
        }
    }

    /// Why waiting for it is in vain, if it is.
    pub fn hopeless(&self, place: &Place) -> Option<String> {
        let Place::World(world, _) = place else {
            return None;
        };
        let ended = world.trade.ended.as_ref()?;
        let done = ended.reason == TradeClosed::Completed;
        let waiting_in_vain = match self {
            Self::Trade(TradeState::Completed) => !done,
            Self::Trade(TradeState::Cancelled) => done,
            _ => false,
        };
        waiting_in_vain.then(|| crate::text::trade_closed(ended.reason, Some(&ended.name)))
    }

    pub fn holds(&self, place: &Place) -> bool {
        let (world, social) = match (self, place) {
            (Self::Not(inner), _) => return !inner.holds(place),
            (Self::AtLogin, _) => return matches!(place, Place::Login),
            (Self::AtCharacters, _) => return matches!(place, Place::Characters),
            (_, Place::World(world, social)) => (world, social),
            _ => return false,
        };
        let state = &social.state;
        match self {
            Self::Not(_) | Self::AtLogin | Self::AtCharacters => false,
            Self::InWorld => true,
            Self::Player(name, within) => world.player_named(name).is_some_and(|(_, e)| {
                within.is_none_or(|distance| world.distance_to(e) <= distance)
            }),
            Self::Monster(wanted) => world
                .nearest(|e| is_monster(&world.data, e, wanted.as_deref()))
                .is_some(),
            Self::Npc(wanted) => world
                .nearest(|e| is_npc(&world.data, e, wanted.as_deref()))
                .is_some(),
            Self::Portal => world.nearest(Entity::is_portal).is_some(),
            Self::Loot => world.nearest(Entity::is_my_loot).is_some(),
            Self::HasTarget => world.target().is_some(),
            Self::TargetDead => world.target_died,
            Self::Attacking => world.attacking(),
            Self::Leaving => world.leaving.is_some(),
            Self::Dead => world.dead,
            Self::Item(t) => {
                let wanted = Wanted::named(&world.data, t);
                wanted.is_some_and(|w| world.inventory.first_in_bag(&world.data, w).is_some())
            }
            Self::Count(t, n) => {
                let wanted = Wanted::named(&world.data, t);
                wanted.map_or(0, |w| world.inventory.count(&world.data, w)) >= *n
            }
            Self::Equipped(t) => {
                let wanted = Wanted::named(&world.data, t);
                wanted.is_some_and(|w| world.inventory.is_equipped(&world.data, w))
            }
            Self::Number { what, above, limit } => {
                let number = what.of(world);
                if *above {
                    number > *limit
                } else {
                    number < *limit
                }
            }
            Self::Level(n) => world.stats.level >= *n,
            // Only its own cooldown; mana is another condition.
            Self::SkillReady(key) => world.skills.with_hotkey(*key).is_some_and(|i| {
                let readiness = world.skills.0[i].readiness(u32::MAX, world.now);
                readiness == Readiness::Ready
            }),
            Self::Near { x, z, radius } => {
                ground_distance(world.me.position(), Vec3::new(*x, 0.0, *z)) <= *radius
            }
            Self::Map(key) => world.data.maps.id_of(key) == Some(world.map.id),
            Self::ShopOpen => world.shop.is_some(),
            Self::Talking => world.talk.as_ref().is_some_and(Conversation::is_open),
            Self::Usable => matches!(world.business(), Some(Business::Use(_))),
            Self::QuestOffer => !world.offers.is_empty(),
            Self::Option(wanted) => {
                let wanted = wanted.as_deref().unwrap_or_default();
                let talk = world.talk.iter().filter(|t| t.can_choose());
                let mut options = talk.flat_map(|t| &t.options);
                options.any(|o| o.contains(wanted))
            }
            Self::Quest(key, wanted) => quest_is(world, key, *wanted),
            Self::Trade(state) => trade_is(world, *state),
            Self::TheirItem(t) => world.trade.open.as_ref().is_some_and(|open| {
                let mut items = open.view.theirs.items.iter();
                let wanted = world.data.items.id_of(t);
                items.any(|i| Some(i.template) == wanted)
            }),
            Self::TheirGold(n) => {
                let open = world.trade.open.as_ref();
                open.is_some_and(|open| open.view.theirs.gold == *n)
            }
            Self::Chat(text) => social.chat.lines().any(|line| {
                let from = line.from.as_deref().unwrap_or_default();
                contains(&format!("{from}: {}", line.text), text)
            }),
            Self::Log(text) => {
                let mut lines = world.log.recent(world.now, f64::INFINITY, usize::MAX);
                lines.any(|line| contains(&line.text, text))
            }
            Self::Refused(text) => world
                .refused
                .as_ref()
                .is_some_and(|why| contains(why, text)),
            Self::Friend(name) => social.is_friend(name),
            Self::FriendOnline(name) => state
                .friends
                .iter()
                .any(|f| f.online && f.name.eq_ignore_ascii_case(name)),
            Self::Ignored(name) => social.is_ignored(name),
            Self::Party(None) => state.party.is_some(),
            Self::Party(Some(name)) => social.is_in_party(name),
            Self::Guild(None) => state.guild.is_some(),
            Self::Guild(Some(name)) => state.guild.as_ref().is_some_and(|g| g.name == *name),
            Self::PartyInvite => social.invites.iter().any(|i| i.guild.is_none()),
            Self::GuildInvite => social.invites.iter().any(|i| i.guild.is_some()),
        }
    }
}

fn contains(line: &str, part: &str) -> bool {
    line.to_lowercase().contains(&part.to_lowercase())
}

fn trade_is(world: &World, state: TradeState) -> bool {
    let trade = &world.trade;
    let open = trade.open.as_ref();
    let ended = trade.ended.as_ref().map(|e| e.reason);
    match state {
        TradeState::Invited => !trade.invites.is_empty(),
        TradeState::Open => open.is_some(),
        TradeState::IConfirmed => open.is_some_and(|t| t.view.my_confirmed),
        TradeState::TheyConfirmed => open.is_some_and(|t| t.view.their_confirmed),
        TradeState::Cleared => open.is_some_and(|t| t.cleared.is_some()),
        TradeState::Completed => ended == Some(TradeClosed::Completed),
        TradeState::Cancelled => ended.is_some_and(|r| r != TradeClosed::Completed),
    }
}

/// A living monster, of the given key if there is one.
pub fn is_monster(data: &GameData, entity: &Entity, wanted: Option<&str>) -> bool {
    let named = |id| wanted.is_none_or(|key| data.monsters.id_of(key) == Some(id));
    match entity.kind {
        Kind::Monster { id, .. } => !entity.dead && named(id),
        _ => false,
    }
}

/// An NPC or one of the people of the map, by its key.
pub fn is_somebody(world: &World, entity: &Entity, key: &str) -> bool {
    match entity.kind {
        Kind::Townsperson { person, .. } => {
            let people = world.data.people.get(world.map.id);
            people.is_some_and(|p| p.persons.id_of(key) == Some(person))
        }
        _ => is_npc(&world.data, entity, Some(key)),
    }
}

pub fn is_npc(data: &GameData, entity: &Entity, wanted: Option<&str>) -> bool {
    match entity.kind {
        Kind::Npc { id, .. } => wanted.is_none_or(|key| data.npcs.id_of(key) == Some(id)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::testing::{stack, world};
    use crate::game::trade::Ended;

    #[test]
    fn conditions_about_the_game() {
        let (mut world, social) = (world(), Social::default());
        world.inventory = crate::game::inventory::Inventory::new(vec![stack("wolf_pelt", 0, 4)]);
        world.stats.gold = 50;
        world.refuse("Walk closer to Bob.", 0.0);
        let gold = |above, limit| Condition::Number {
            what: Number::Gold,
            above,
            limit,
        };
        let place = Place::World(&world, &social);
        for (condition, expected) in [
            (Condition::Count("wolf_pelt".into(), 4), true),
            (Condition::Count("wolf_pelt".into(), 5), false),
            (gold(true, 49), true),
            (gold(false, 50), false),
            (Condition::Map("meadow".into()), true),
            (Condition::Level(2), false),
            (Condition::SkillReady(1), true),
            (Condition::Refused("closer to bob".into()), true),
            (Condition::Log("walk".into()), true),
            (Condition::Party(None), false),
        ] {
            assert_eq!(condition.holds(&place), expected, "{condition:?}");
        }
        assert!(!Condition::Map("meadow".into()).holds(&Place::Characters));
    }

    #[test]
    fn a_trade_that_failed_is_not_waited_for() {
        let (mut world, social) = (world(), Social::default());
        let completed = Condition::Trade(TradeState::Completed);
        assert!(completed.hopeless(&Place::World(&world, &social)).is_none());
        world.trade.ended = Some(Ended {
            name: "Bob".into(),
            reason: TradeClosed::TooFar,
            gave: vec![],
            gave_gold: 0,
            got: vec![],
            got_gold: 0,
        });
        let place = Place::World(&world, &social);
        assert!(completed.hopeless(&place).unwrap().contains("too far"));
        assert!(Condition::Trade(TradeState::Cancelled).holds(&place));
    }
}
