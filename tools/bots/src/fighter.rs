//! Plays the game: finds monsters, fights them, takes the loot, respawns.
//! [`Fighter::decide`] is a pure function of what the bot knows, so it can be
//! tested without a server; [`play_frame`] carries its decisions out.

use std::collections::HashMap;
use std::time::Duration;

use anyhow::Result;
use collision::distance;
use gamedata::{GameData, ItemKind};
use protocol::{
    ActionError, ActionKind, EntityId, EntityKind, GameEvent, GameRequest, ItemRequest, ItemView,
    Vec3, BAG_SLOTS,
};
use rand::seq::IteratorRandom;
use rand::RngExt;
use tokio::time::Instant;

use crate::belongings::Belongings;
use crate::bot::Bot;
use crate::view::{Entity, WorldView};

/// How a bot plays.
#[derive(Debug, Clone, Copy, Default)]
pub struct Style {
    /// Leave loot on the ground for now, and wait next to it.
    pub hoard: bool,
    /// Leave items alone except for picking them up.
    pub keep_items: bool,
    /// Constantly rearrange, equip and destroy items at random, with up to
    /// this many requests under way.
    pub churn: usize,
    /// Only walk around.
    pub peaceful: bool,
}

/// What to do in one frame.
#[derive(Debug, Default, PartialEq)]
pub struct Intent {
    /// Walk here, up to this distance. `None`: stand still.
    pub goal: Option<(Vec3, f32)>,
    pub actions: Vec<GameRequest>,
    pub item: Option<ItemRequest>,
}

pub struct Fighter {
    pub style: Style,
    /// Where this bot hunts.
    home: Vec3,
    target: Option<EntityId>,
    last_attack_request: Option<Instant>,
    skill_ready: HashMap<String, Instant>,
    picking: Option<(EntityId, Instant)>,
    /// Things not worth trying again before a certain time.
    avoid: HashMap<EntityId, Instant>,
    last_respawn_request: Option<Instant>,
    last_item_request: Option<Instant>,
    wander_to: Option<Vec3>,
    /// Where the bot was a while ago, to notice being stuck.
    progress: Option<(Instant, Vec3)>,
    pub times_stuck: u32,
}

/// An unanswered pick-up blocks the next one for this long.
const PICK_UP_PATIENCE: Duration = Duration::from_secs(5);
/// Loot farther away than this is left alone.
const LOOT_REACH: f32 = 25.0;
const HUNTING_RADIUS: f32 = 14.0;
/// Bag slots kept free by throwing away the least useful items.
const FREE_SLOTS: usize = 6;

impl Fighter {
    pub fn new(home: Vec3, style: Style) -> Self {
        Self {
            style,
            home,
            target: None,
            last_attack_request: None,
            skill_ready: HashMap::new(),
            picking: None,
            avoid: HashMap::new(),
            last_respawn_request: None,
            last_item_request: None,
            wander_to: None,
            progress: None,
            times_stuck: 0,
        }
    }

    /// Hunts at one of the map's spawners, chosen by `number`.
    pub fn at_spawner(data: &GameData, map: &str, number: usize, style: Style) -> Self {
        let spawners = data
            .maps
            .get(map)
            .map(|m| m.spawner.as_slice())
            .unwrap_or_default();
        let center = spawners
            .get(number % spawners.len().max(1))
            .map_or([0.0, 0.0], |s| s.center);
        Self::new(Vec3::new(center[0], 0.0, center[1]), style)
    }

    /// Entity ids mean something else after entering the world again.
    pub fn entered_world(&mut self) {
        let fresh = Self::new(self.home, self.style);
        let times_stuck = self.times_stuck;
        *self = Self {
            times_stuck,
            ..fresh
        };
    }

    /// Learns from what happened in the last frame.
    pub fn observe(&mut self, events: &[GameEvent], me: Option<EntityId>, now: Instant) {
        let mut avoid = |id: Option<EntityId>, secs| {
            if let Some(id) = id {
                self.avoid.insert(id, now + Duration::from_secs(secs));
            }
        };
        for event in events {
            match event {
                GameEvent::ActionRejected {
                    action: ActionKind::StartAttack,
                    reason,
                } => {
                    if *reason == ActionError::InvalidTarget {
                        avoid(self.target.take(), 5);
                    }
                }
                GameEvent::ActionRejected {
                    action: ActionKind::UseSkill,
                    reason,
                } => {
                    let wait = if *reason == ActionError::OnCooldown {
                        1000
                    } else {
                        200
                    };
                    for ready in self.skill_ready.values_mut() {
                        *ready = now + Duration::from_millis(wait);
                    }
                    if *reason == ActionError::InvalidTarget {
                        avoid(self.target.take(), 3);
                    }
                }
                GameEvent::ActionRejected {
                    action: ActionKind::PickUp,
                    reason,
                } => {
                    let id = self.picking.take().map(|p| p.0);
                    match reason {
                        ActionError::NotYours | ActionError::InvalidTarget => avoid(id, 120),
                        _ => avoid(id, 1),
                    }
                }
                GameEvent::Died { id, .. } if self.target == Some(*id) || me == Some(*id) => {
                    self.target = None
                }
                _ => {}
            }
        }
    }

    pub fn decide(
        &mut self,
        view: &WorldView,
        belongings: &Belongings,
        at: Vec3,
        data: &GameData,
        now: Instant,
    ) -> Intent {
        let mut intent = Intent::default();
        let Some(me) = &view.me else { return intent };
        if me.dead {
            self.target = None;
            self.progress = None;
            if due(&mut self.last_respawn_request, now, 1000) {
                intent.actions.push(GameRequest::Respawn);
            }
            return intent;
        }
        self.avoid.retain(|_, until| *until > now);
        if !self.style.peaceful {
            if self.picking.is_some_and(|(id, since)| {
                !view.entities.contains_key(&id) || now.duration_since(since) > PICK_UP_PATIENCE
            }) {
                self.picking = None;
            }
            intent.item = self.item_request(belongings, data, now);
            if self.loot(view, belongings, at, data, now, &mut intent)
                || self.fight(view, at, data, now, &mut intent)
            {
                self.notice_stuck(at, &intent, now);
                return intent;
            }
        }
        if self.style.hoard {
            // Waits next to its loot, ready to take it.
            let own = |e: &&Entity| matches!(e.kind, EntityKind::Loot { yours: true, .. });
            let far = |e: &&Entity| distance(at, e.position);
            let loot = view.entities.values().filter(own);
            if let Some(nearest) = loot.min_by(|a, b| far(a).total_cmp(&far(b))) {
                intent.goal = Some((nearest.position, 1.0));
                self.notice_stuck(at, &intent, now);
                return intent;
            }
        }
        // Nothing to do here: walk around the hunting ground.
        let goal = match self.wander_to {
            Some(goal) if distance(at, goal) > 1.0 => goal,
            _ => {
                let mut rng = rand::rng();
                let (sin, cos) = rng.random_range(0.0..std::f32::consts::TAU).sin_cos();
                let far = rng.random_range(0.0..HUNTING_RADIUS);
                Vec3::new(self.home.x + cos * far, 0.0, self.home.z + sin * far)
            }
        };
        self.wander_to = Some(goal);
        intent.goal = Some((goal, 0.5));
        self.notice_stuck(at, &intent, now);
        intent
    }

    fn loot(
        &mut self,
        view: &WorldView,
        belongings: &Belongings,
        at: Vec3,
        data: &GameData,
        now: Instant,
        intent: &mut Intent,
    ) -> bool {
        if self.style.hoard || belongings.bag().count() >= usize::from(BAG_SLOTS) {
            return false;
        }
        let nearest = view
            .entities
            .iter()
            .filter(|(id, e)| {
                matches!(e.kind, EntityKind::Loot { yours: true, .. })
                    && !self.avoid.contains_key(id)
            })
            .filter(|(id, _)| self.picking.is_none_or(|(picking, _)| picking != **id))
            .map(|(id, e)| (*id, e.position, distance(at, e.position)))
            .filter(|(_, _, far)| *far < LOOT_REACH)
            .min_by(|a, b| a.2.total_cmp(&b.2));
        let Some((id, position, far)) = nearest else {
            return false;
        };
        let reach = data.game.world.loot_pickup_range * 0.7;
        if far <= reach && self.picking.is_none() {
            self.picking = Some((id, now));
            intent.actions.push(GameRequest::PickUp { drop: id });
        }
        intent.goal = Some((position, reach * 0.8));
        true
    }

    fn fight(
        &mut self,
        view: &WorldView,
        at: Vec3,
        data: &GameData,
        now: Instant,
        intent: &mut Intent,
    ) -> bool {
        let alive = |id: &EntityId| {
            view.entities
                .get(id)
                .filter(|e| e.living_monster().is_some())
        };
        if self.target.is_none_or(|t| alive(&t).is_none()) {
            self.target = view
                .entities
                .iter()
                .filter(|(id, e)| e.living_monster().is_some() && !self.avoid.contains_key(id))
                // Close to the bot, but not far from its hunting ground.
                .map(|(id, e)| {
                    (
                        *id,
                        distance(at, e.position)
                            + (distance(self.home, e.position) - 20.0).max(0.0) * 5.0,
                    )
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(id, _)| id);
            self.last_attack_request = None;
        }
        let Some((id, monster)) = self.target.and_then(|t| Some((t, alive(&t)?))) else {
            return false;
        };
        let far = distance(at, monster.position);
        let range = data.game.player.attack_range;
        intent.goal = Some((monster.position, range * 0.6));
        if far <= range {
            // Repeated now and then, in case the server stopped the attack.
            if due(&mut self.last_attack_request, now, 3000) {
                intent.actions.push(GameRequest::StartAttack { target: id });
            }
            let ready = data.skills.values().find(|skill| {
                far <= skill.range * 0.9
                    && self
                        .skill_ready
                        .get(&skill.key)
                        .is_none_or(|ready| *ready <= now)
            });
            if let Some(skill) = ready {
                let cooldown = Duration::from_millis(u64::from(skill.cooldown_ms) + 100);
                self.skill_ready.insert(skill.key.clone(), now + cooldown);
                intent.actions.push(GameRequest::UseSkill {
                    skill: skill.key.clone(),
                    target: id,
                });
            }
        }
        true
    }

    fn item_request(
        &mut self,
        belongings: &Belongings,
        data: &GameData,
        now: Instant,
    ) -> Option<ItemRequest> {
        if self.style.keep_items {
            return None;
        }
        if self.style.churn > 0 {
            // Stays below the gateway's limit of 30 messages per second.
            let busy = belongings.pending.len() >= self.style.churn;
            if busy || !due(&mut self.last_item_request, now, 90) {
                return None;
            }
            return random_operation(belongings);
        }
        if !belongings.pending.is_empty() || !due(&mut self.last_item_request, now, 500) {
            return None;
        }
        tidy_up(belongings, data)
    }

    /// Goes somewhere else after wanting to walk for a while and not getting
    /// anywhere.
    fn notice_stuck(&mut self, at: Vec3, intent: &Intent, now: Instant) {
        let walking = intent
            .goal
            .is_some_and(|(goal, near)| distance(at, goal) > near);
        match self.progress {
            Some((since, from)) if walking && distance(from, at) < 1.0 => {
                if now.duration_since(since) > Duration::from_secs(4) {
                    self.times_stuck += 1;
                    self.progress = None;
                    self.wander_to = None;
                    if let Some(target) = self.target.take() {
                        self.avoid.insert(target, now + Duration::from_secs(10));
                    }
                }
            }
            _ => self.progress = Some((now, at)),
        }
    }
}

/// Whether `interval` has passed since the last time; if so, it is now.
fn due(last: &mut Option<Instant>, now: Instant, interval_ms: u64) -> bool {
    let due = last.is_none_or(|t| now.duration_since(t) >= Duration::from_millis(interval_ms));
    if due {
        *last = Some(now);
    }
    due
}

fn attack_of(item: &ItemView, data: &GameData) -> u32 {
    data.items
        .get(&item.template)
        .filter(|d| d.kind == ItemKind::Weapon)
        .map_or(0, |d| d.attack)
}

/// Equips the best weapon; makes room when the bag gets full.
fn tidy_up(belongings: &Belongings, data: &GameData) -> Option<ItemRequest> {
    let worn = belongings.weapon().map_or(0, |w| attack_of(w, data));
    let best = belongings.bag().max_by_key(|i| attack_of(i, data))?;
    if attack_of(best, data) > worn {
        return Some(ItemRequest::Equip { item: best.id });
    }
    if belongings.bag().count() + FREE_SLOTS > usize::from(BAG_SLOTS) {
        let worst = belongings.bag().min_by_key(|i| attack_of(i, data))?;
        return Some(ItemRequest::Destroy { item: worst.id });
    }
    None
}

/// Any operation a player could do, most of them sensible.
fn random_operation(belongings: &Belongings) -> Option<ItemRequest> {
    let mut rng = rand::rng();
    let bag = belongings.bag().count();
    let item = belongings.bag().choose(&mut rng).map(|i| i.id);
    Some(match rng.random_range(0..100) {
        0..12 => ItemRequest::Unequip {
            item: belongings.weapon()?.id,
        },
        12..35 => ItemRequest::Equip { item: item? },
        35..45 if bag > 5 => ItemRequest::Destroy { item: item? },
        _ => ItemRequest::MoveInBag {
            item: item?,
            to_slot: rng.random_range(0..BAG_SLOTS),
        },
    })
}

/// Lets the fighter decide, does it, and lives one frame.
pub async fn play_frame(bot: &mut Bot, fighter: &mut Fighter) -> Result<()> {
    let at = bot.position()?;
    let intent = fighter.decide(
        &bot.view,
        &bot.belongings,
        at,
        &bot.backend().data,
        Instant::now(),
    );
    for action in intent.actions {
        bot.request(action)?;
    }
    if let Some(op) = intent.item {
        bot.item_request(op)?;
    }
    let events = match intent.goal {
        Some((goal, near)) => bot.frame_toward(goal, near).await?,
        None => bot.frame([0.0, 0.0]).await?,
    };
    let me = bot.view.me.as_ref().map(|me| me.id);
    let stuck = fighter.times_stuck;
    fighter.observe(&events, me, Instant::now());
    if fighter.times_stuck > stuck {
        bot.steering.turn_around();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::{EnteredWorld, EntitySpawn, ItemLocation, SelfStats, ServerMsg};
    use uuid::Uuid;

    struct Scene {
        view: WorldView,
        belongings: Belongings,
        data: GameData,
        fighter: Fighter,
        now: Instant,
    }

    impl Scene {
        fn new(style: Style) -> Self {
            let data = GameData::load(concat!(env!("CARGO_MANIFEST_DIR"), "/../../data")).unwrap();
            let mut view = WorldView::default();
            view.apply_msg(&ServerMsg::EnteredWorld(Box::new(EnteredWorld {
                character_id: Uuid::nil(),
                map: "meadow".into(),
                you: EntityId(1),
                position: Vec3::default(),
                yaw: 0.0,
                stats: SelfStats {
                    hp: 100,
                    max_hp: 100,
                    attack: 5,
                },
                dead: false,
                items: vec![],
                next_input_seq: 1,
            })));
            let fighter = Fighter::new(Vec3::default(), style);
            Self {
                view,
                belongings: Belongings::default(),
                data,
                fighter,
                now: Instant::now(),
            }
        }

        fn spawn(&mut self, id: u32, x: f32, kind: EntityKind) {
            let spawn = EntitySpawn {
                id: EntityId(id),
                position: Vec3::new(x, 0.0, 0.0),
                yaw: 0.0,
                kind,
            };
            self.view
                .apply_msg(&ServerMsg::Game(GameEvent::Spawn(spawn)));
        }

        fn wolf(&mut self, id: u32, x: f32) {
            self.spawn(
                id,
                x,
                EntityKind::Monster {
                    monster: "wolf".into(),
                    hp: 40,
                    max_hp: 40,
                },
            );
        }

        fn loot(&mut self, id: u32, x: f32, yours: bool) {
            self.spawn(
                id,
                x,
                EntityKind::Loot {
                    item: "wolf_pelt".into(),
                    yours,
                },
            );
        }

        fn has(&mut self, template: &str, location: ItemLocation, slot: u16) -> Uuid {
            let item = ItemView {
                id: Uuid::new_v4(),
                template: template.into(),
                location,
                slot,
            };
            self.belongings.items.insert(item.id, item.clone());
            item.id
        }

        fn decide_after(&mut self, ms: u64) -> Intent {
            self.now += Duration::from_millis(ms);
            self.fighter.decide(
                &self.view,
                &self.belongings,
                Vec3::default(),
                &self.data,
                self.now,
            )
        }
    }

    #[test]
    fn attacks_the_nearest_monster_and_respects_the_cooldown() {
        let mut s = Scene::new(Style::default());
        s.wolf(5, 10.0);
        s.wolf(6, 2.0);
        let intent = s.decide_after(0);
        let target = EntityId(6);
        assert_eq!(intent.actions.len(), 2, "{intent:?}");
        assert_eq!(intent.actions[0], GameRequest::StartAttack { target });
        assert!(
            matches!(&intent.actions[1], GameRequest::UseSkill { target: t, .. } if *t == target)
        );
        assert_eq!(s.decide_after(50).actions, vec![]);
        assert!(s
            .decide_after(3000)
            .actions
            .iter()
            .all(|a| !matches!(a, GameRequest::UseSkill { .. })));
        assert!(s
            .decide_after(3200)
            .actions
            .iter()
            .any(|a| matches!(a, GameRequest::UseSkill { .. })));
    }

    #[test]
    fn walks_to_a_distant_monster_without_attacking() {
        let mut s = Scene::new(Style::default());
        s.wolf(5, 10.0);
        let intent = s.decide_after(0);
        assert_eq!(intent.actions, vec![]);
        assert_eq!(intent.goal.unwrap().0.x, 10.0);
    }

    #[test]
    fn picks_up_only_its_own_loot_one_at_a_time() {
        let mut s = Scene::new(Style::default());
        s.loot(7, 1.0, false);
        s.loot(8, 1.5, true);
        s.loot(9, 1.8, true);
        assert_eq!(
            s.decide_after(0).actions,
            [GameRequest::PickUp { drop: EntityId(8) }]
        );
        assert_eq!(s.decide_after(50).actions, vec![]);
        // Refused for good: goes on with the other one.
        let refused = GameEvent::ActionRejected {
            action: ActionKind::PickUp,
            reason: ActionError::NotYours,
        };
        s.fighter.observe(&[refused], None, s.now);
        assert_eq!(
            s.decide_after(50).actions,
            [GameRequest::PickUp { drop: EntityId(9) }]
        );
        // Hoarding: waits next to the loot.
        s.fighter.style.hoard = true;
        s.fighter.picking = None;
        let intent = s.decide_after(50);
        assert_eq!(intent.actions, vec![]);
        assert_eq!(intent.goal.unwrap().0.x, 1.5);
    }

    #[test]
    fn respawns_when_dead_and_nothing_else() {
        let mut s = Scene::new(Style::default());
        s.wolf(5, 1.0);
        s.view.apply_msg(&ServerMsg::Game(GameEvent::Died {
            id: EntityId(1),
            killer: None,
        }));
        assert_eq!(
            s.decide_after(0),
            Intent {
                actions: vec![GameRequest::Respawn],
                ..Intent::default()
            }
        );
        assert_eq!(s.decide_after(50), Intent::default());
        assert_eq!(s.decide_after(1000).actions, [GameRequest::Respawn]);
    }

    #[test]
    fn wears_the_best_weapon_and_keeps_room_in_the_bag() {
        let mut s = Scene::new(Style::default());
        s.has("rusty_sword", ItemLocation::Equipped, 0);
        let better = s.has("iron_sword", ItemLocation::Bag, 0);
        assert_eq!(
            s.decide_after(0).item,
            Some(ItemRequest::Equip { item: better })
        );
        s.belongings.items.remove(&better);
        s.has("rusty_sword", ItemLocation::Bag, 0);
        assert_eq!(s.decide_after(600).item, None);
        for slot in 1..28 {
            s.has("wolf_pelt", ItemLocation::Bag, slot);
        }
        let Some(ItemRequest::Destroy { item }) = s.decide_after(600).item else {
            panic!("must make room")
        };
        assert_eq!(s.belongings.items[&item].template, "wolf_pelt");
    }

    #[test]
    fn gives_up_a_target_it_cannot_reach() {
        let mut s = Scene::new(Style::default());
        s.wolf(5, 10.0);
        s.decide_after(0);
        s.decide_after(4100);
        assert_eq!(s.fighter.times_stuck, 1);
        assert_ne!(s.decide_after(50).goal.unwrap().0.x, 10.0);
    }
}
