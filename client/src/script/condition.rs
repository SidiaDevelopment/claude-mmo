//! Things a script can wait for or check.

use crate::game::entities::Kind;
use crate::game::{ground_distance, World};
use engine::Vec3;

#[derive(Debug, Clone, PartialEq)]
pub enum Condition {
    Not(Box<Condition>),
    AtLogin,
    AtCharacters,
    InWorld,
    /// Another player is in view, optionally within a distance.
    Player(String, Option<f32>),
    Monster(Option<String>),
    /// A drop of one's own is in view.
    Loot,
    HasTarget,
    TargetDead,
    Attacking,
    Dead,
    Item(String),
    Equipped(String),
    HpBelow(u32),
    HpAbove(u32),
    AttackAbove(u32),
    Near {
        x: f32,
        z: f32,
        radius: f32,
    },
}

/// Which screen is shown; the world if there is one.
pub enum Place<'a> {
    Login,
    Characters,
    World(&'a World),
}

impl Condition {
    /// It says something about the game, so it means nothing (and can never
    /// come true) outside the world. That goes for its opposite too.
    pub fn needs_world(&self) -> bool {
        match self {
            Self::Not(inner) => inner.needs_world(),
            Self::AtLogin | Self::AtCharacters | Self::InWorld => false,
            _ => true,
        }
    }

    pub fn holds(&self, place: &Place) -> bool {
        let world = match (self, place) {
            (Self::Not(inner), _) => return !inner.holds(place),
            (Self::AtLogin, _) => return matches!(place, Place::Login),
            (Self::AtCharacters, _) => return matches!(place, Place::Characters),
            (_, Place::World(world)) => world,
            _ => return false,
        };
        match self {
            Self::Not(_) | Self::AtLogin | Self::AtCharacters => false,
            Self::InWorld => true,
            Self::Player(name, within) => world.player_named(name).is_some_and(|(_, e)| {
                within.is_none_or(|distance| world.distance_to(e) <= distance)
            }),
            Self::Monster(wanted) => world
                .nearest(|e| is_monster(e, wanted.as_deref()))
                .is_some(),
            Self::Loot => world.nearest(|e| e.is_my_loot()).is_some(),
            Self::HasTarget => world.target().is_some(),
            Self::TargetDead => world.target_died,
            Self::Attacking => world.attacking(),
            Self::Dead => world.dead,
            Self::Item(t) => world.inventory.first_in_bag(&world.data, t).is_some(),
            Self::Equipped(t) => world.inventory.is_equipped(&world.data, t),
            Self::HpBelow(n) => world.stats.hp < *n,
            Self::HpAbove(n) => world.stats.hp > *n,
            Self::AttackAbove(n) => world.stats.attack > *n,
            Self::Near { x, z, radius } => {
                ground_distance(world.me.position(), Vec3::new(*x, 0.0, *z)) <= *radius
            }
        }
    }
}

/// A living monster, of the given key if there is one.
pub fn is_monster(entity: &crate::game::entities::Entity, wanted: Option<&str>) -> bool {
    match &entity.kind {
        Kind::Monster { key } => !entity.dead && wanted.is_none_or(|w| w == key),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::testing::*;
    use protocol::{EntityKind, GameEvent, SelfStats};

    #[test]
    fn conditions_follow_the_world() {
        let mut w = world();
        let holds = |c: Condition, w: &World| c.holds(&Place::World(w));
        assert!(holds(Condition::InWorld, &w));
        assert!(!holds(Condition::Monster(None), &w));
        w.on_event(wolf(7, 5.0), 0.0);
        assert!(holds(Condition::Monster(None), &w));
        assert!(holds(Condition::Monster(Some("wolf".into())), &w));
        assert!(!holds(Condition::Monster(Some("bear".into())), &w));

        let bob = EntityKind::Player {
            name: "Bob".into(),
            hp: 1,
            max_hp: 1,
            dead: false,
            weapon: None,
        };
        w.on_event(spawn(8, 10.0, bob), 0.0);
        assert!(holds(Condition::Player("bob".into(), None), &w));
        assert!(!holds(Condition::Player("Bob".into(), Some(9.0)), &w));
        assert!(!holds(Condition::Player("Eve".into(), None), &w));

        assert!(!holds(Condition::Loot, &w));
        w.on_event(loot(9, 1.0, false), 0.0);
        assert!(!holds(Condition::Loot, &w), "someone else's");
        w.on_event(loot(10, 1.0, true), 0.0);
        assert!(holds(Condition::Loot, &w));

        w.on_event(
            GameEvent::InventoryChanged {
                upserts: vec![item("rusty_sword", 0)],
                removed: vec![],
            },
            0.0,
        );
        assert!(holds(Condition::Item("rusty_sword".into()), &w));
        assert!(!holds(Condition::Equipped("rusty_sword".into()), &w));

        w.on_event(
            GameEvent::Stats(SelfStats {
                hp: 50,
                max_hp: 100,
                attack: 9,
            }),
            0.0,
        );
        assert!(holds(Condition::HpBelow(51), &w) && !holds(Condition::HpBelow(50), &w));
        assert!(holds(Condition::HpAbove(49), &w) && !holds(Condition::HpAbove(50), &w));
        assert!(holds(Condition::AttackAbove(5), &w));
        assert!(holds(Condition::Not(Box::new(Condition::Dead)), &w));
    }

    #[test]
    fn outside_the_world_only_screens_count() {
        assert!(Condition::AtLogin.holds(&Place::Login));
        assert!(Condition::AtCharacters.holds(&Place::Characters));
        assert!(!Condition::InWorld.holds(&Place::Characters));
        assert!(!Condition::HpBelow(500).holds(&Place::Login));
        assert!(Condition::Not(Box::new(Condition::InWorld)).holds(&Place::Login));
    }

    #[test]
    fn game_conditions_and_their_opposites_need_the_world() {
        let not = |c| Condition::Not(Box::new(c));
        assert!(Condition::HpBelow(5).needs_world());
        assert!(not(Condition::Dead).needs_world());
        assert!(!not(Condition::InWorld).needs_world());
        assert!(!Condition::AtLogin.needs_world());
    }
}
