use super::testing::*;
use super::*;
use effects::HitKind;
use inventory::Potion;
use protocol::{
    ActionError, ActionKind, EntityKind, EntityMove, GameEvent, ItemError, LogoutCancel,
    LogoutEvent, MoveAck, MoveUpdate, PersonId, QuestPhase, ShopError, TalkSpeaker, TradeEvent,
    TradeRequest,
};

fn attack(attacker: u32, target: u32, damage: u32, target_hp: u32) -> GameEvent {
    GameEvent::Attack {
        attacker: EntityId(attacker),
        target: EntityId(target),
        skill: None,
        damage,
        target_hp,
    }
}

fn moved(tick: u32, id: u32, x: f32) -> MoveUpdate {
    MoveUpdate {
        tick,
        ack: None,
        entities: vec![EntityMove {
            id: EntityId(id),
            position: protocol::Vec3::new(x, 0.0, 0.0),
            yaw: 0.0,
        }],
    }
}

#[test]
fn a_close_monster_is_drawn_in_front_of_the_player_not_inside() {
    let mut w = world();
    w.on_event(wolf(7, 1.0), 0.0);
    w.on_event(wolf(8, 5.0), 0.0);
    let at = |w: &World, id| w.drawn(&w.entities[&EntityId(id)], 0.0).0;
    assert!((at(&w, 7).x - MONSTER_SPACE).abs() < 1e-4);
    assert!((at(&w, 8).x - 5.0).abs() < 1e-4);
    let real = w.distance_to(&w.entities[&EntityId(7)]);
    assert!((real - 1.0).abs() < 1e-4, "only the picture changes");
    w.own_drawn = Vec3::X;
    assert!(at(&w, 7).is_finite(), "on the same spot");
}

#[test]
fn tick_order_survives_the_wrap() {
    assert!(is_newer(5, 4) && !is_newer(4, 5) && !is_newer(4, 4));
    assert!(is_newer(1, u32::MAX) && !is_newer(u32::MAX, 1));
}

#[test]
fn unknown_and_stale_movement_is_ignored() {
    let mut w = world();
    w.on_moves(&moved(10, 7, 3.0), 0.0);
    assert!(w.entities.is_empty());
    w.on_event(wolf(7, 3.0), 0.0);
    w.on_moves(&moved(12, 7, 3.4), 0.1);
    w.on_moves(&moved(11, 7, 3.2), 0.1);
    assert_eq!(w.entities[&EntityId(7)].newest_position().x, 3.4);
}

#[test]
fn killing_a_monster() {
    let mut w = world();
    w.on_event(wolf(7, 2.0), 0.0);
    w.start_attack(0.0);
    assert_eq!(w.target(), Some(EntityId(7)), "takes the nearest");
    assert_eq!(
        w.take_requests(),
        vec![GameRequest::StartAttack {
            target: EntityId(7)
        }]
    );
    w.on_event(attack(1, 7, 40, 0), 1.0);
    assert_eq!(w.effects.numbers[0].kind, HitKind::Dealt);
    w.on_event(
        GameEvent::Died {
            id: EntityId(7),
            killer: Some(YOU),
        },
        1.0,
    );
    assert!(w.target_died && !w.attacking());
    w.on_event(GameEvent::Despawn { id: EntityId(7) }, 1.0);
    assert!(w.target().is_none() && w.target_died);
    assert_eq!(w.effects.corpses.len(), 1);
    assert!(w.take_requests().is_empty());
}

#[test]
fn the_attack_follows_the_selection() {
    let mut w = world();
    w.on_event(wolf(7, 2.0), 0.0);
    w.on_event(wolf(8, 3.0), 0.0);
    w.start_attack(0.0);
    w.take_requests();
    w.select_next_monster(0.5);
    assert_eq!(
        w.take_requests(),
        vec![GameRequest::StartAttack {
            target: EntityId(8)
        }]
    );
    w.select(None);
    assert_eq!(w.take_requests(), vec![GameRequest::StopAttack]);
    assert!(!w.attacking());
}

#[test]
fn a_refused_attack_ends_and_is_explained() {
    let mut w = world();
    w.on_event(wolf(7, 2.0), 0.0);
    w.start_attack(0.0);
    w.on_event(
        GameEvent::ActionRejected {
            action: ActionKind::StartAttack,
            reason: ActionError::InvalidTarget,
        },
        0.1,
    );
    assert!(!w.attacking());
    assert_eq!(w.log.recent(0.1, 5.0, 5).count(), 1);
}

#[test]
fn dying_and_coming_back() {
    let mut w = world();
    w.on_event(wolf(7, 2.0), 0.0);
    w.on_event(attack(7, 1, 6, 94), 0.0);
    assert_eq!(w.stats.hp, 94);
    let died = GameEvent::Died {
        id: YOU,
        killer: Some(EntityId(7)),
    };
    w.on_event(died, 1.0);
    assert!(w.dead && w.stats.hp == 0);
    assert!(w.step([1.0, 0.0]).is_empty(), "the dead do not move");
    w.start_attack(1.0);
    assert!(w.take_requests().is_empty());
    w.respawn();
    assert_eq!(w.take_requests(), vec![GameRequest::Respawn]);
    w.on_event(
        GameEvent::Respawned {
            id: YOU,
            position: protocol::Vec3::new(1.0, 0.0, 2.0),
            hp: 100,
        },
        2.0,
    );
    assert!(!w.dead && w.stats.hp == 100);
    assert_eq!(w.me.position(), Vec3::new(1.0, 0.0, 2.0));
    assert_eq!(w.step([0.0, 0.0]).len(), 1);
}

#[test]
fn loot_rules_are_explained_before_asking() {
    let mut w = world();
    w.pick_up_nearest(0.0);
    w.on_event(loot(5, 1.0, false), 0.0);
    w.on_event(loot(6, 20.0, true), 0.0);
    w.pick_up_nearest(0.0);
    w.pick_up(EntityId(5), 0.0);
    assert!(w.take_requests().is_empty());
    assert_eq!(w.log.recent(0.0, 5.0, 9).count(), 3);
    w.on_event(loot(9, 2.0, true), 0.0);
    w.pick_up_nearest(0.0);
    assert_eq!(
        w.take_requests(),
        vec![GameRequest::PickUp { drop: EntityId(9) }]
    );
}

#[test]
fn skill_use_and_its_cooldown() {
    let mut w = world();
    w.use_skill(0, 0.0);
    assert!(w.take_requests().is_empty(), "no target");
    assert!(w.refused.is_some());
    w.on_event(wolf(7, 2.0), 0.0);
    w.select(Some(EntityId(7)));
    w.use_skill(0, 1.0);
    w.use_skill(0, 1.1);
    assert_eq!(w.take_requests().len(), 1, "asked once");
    let key = w.skills.0[0].def.id;
    let used = GameEvent::SkillUsed {
        caster: YOU,
        skill: key,
        at: None,
    };
    w.on_event(used, 1.2);
    let skill = Some(key);
    w.on_event(
        GameEvent::Attack {
            attacker: YOU,
            target: EntityId(7),
            skill,
            damage: 12,
            target_hp: 28,
        },
        1.2,
    );
    w.use_skill(0, 2.0);
    assert!(w.take_requests().is_empty(), "on cooldown");
    assert_eq!(w.effects.numbers[0].kind, HitKind::DealtSkill);
}

/// The secret one is asked for like any other, and others see where it goes.
#[test]
fn a_blast_shows_its_effect_at_the_place() {
    let mut w = world();
    let secret = w.skills.secret().unwrap();
    w.on_event(wolf(7, 2.0), 0.0);
    w.select(Some(EntityId(7)));
    w.use_skill(secret, 0.0);
    let skill = w.skills.0[secret].def.id;
    let target = Some(EntityId(7));
    assert_eq!(w.take_requests(), [GameRequest::UseSkill { skill, target }]);
    let at = Some(protocol::Vec3::new(3.0, 0.0, 4.0));
    let caster = YOU;
    w.on_event(GameEvent::SkillUsed { caster, skill, at }, 0.1);
    let spells = w.take_spells();
    assert_eq!(
        (spells.len(), spells[0].vfx.as_str()),
        (1, "explosion_atomic")
    );
    assert_eq!((spells[0].target.x, spells[0].target.z), (3.0, 4.0));
    w.use_skill(secret, 1.0);
    assert!(w.take_requests().is_empty(), "on cooldown");
    // The name in the data has to be one of the files.
    let file = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../assets/vfx/explosion_atomic.vfx"
    );
    assert!(std::path::Path::new(file).is_file());
}

#[test]
fn item_errors_name_the_request() {
    let mut w = world();
    let it = item("wolf_pelt", 0);
    w.item(ItemRequest::Equip { item: it.id });
    let requests = w.take_requests();
    let GameRequest::Item { req, .. } = requests[0] else {
        panic!("{requests:?}");
    };
    assert!(w.item_request_open());
    w.on_event(
        GameEvent::ItemResult {
            req,
            result: Err(ItemError::NotEquippable),
        },
        0.0,
    );
    assert!(!w.item_request_open());
    let line = w.log.recent(0.0, 5.0, 1).next().unwrap().text.clone();
    assert!(line.contains("equip the item"), "{line}");
}

#[test]
fn acks_reach_the_prediction() {
    let mut w = world();
    w.step([0.0, 1.0]);
    let ack = MoveAck {
        input_seq: 1,
        position: protocol::Vec3::new(2.0, 0.0, 2.0),
    };
    w.on_moves(
        &MoveUpdate {
            tick: 5,
            ack: Some(ack),
            entities: vec![],
        },
        0.0,
    );
    assert_eq!(w.me.position(), Vec3::new(2.0, 0.0, 2.0));
}

#[test]
fn skills_without_a_target_and_without_mana() {
    let mut w = world();
    let area = w.skills.with_hotkey(2).unwrap();
    w.use_skill(area, 0.0);
    let skill = w.skills.0[area].def.id;
    let target = None;
    assert_eq!(w.take_requests(), [GameRequest::UseSkill { skill, target }]);
    w.stats.mana = 3;
    w.use_skill(w.skills.with_hotkey(4).unwrap(), 0.0);
    assert!(w.take_requests().is_empty());
    assert!(w.refused.take().unwrap().contains("Not enough mana"));
}

#[test]
fn nobody_fights_in_town() {
    let mut w = world_on("town");
    w.on_event(player(7, 1.0, "Bob"), 0.0);
    w.select(Some(EntityId(7)));
    w.toggle_attack(0.0);
    w.use_skill(0, 0.0);
    w.use_skill(1, 0.0);
    assert!(w.take_requests().is_empty() && !w.attacking());
    assert!(w.refused.take().unwrap().contains("safe place"));
    w.use_skill(w.skills.with_hotkey(4).unwrap(), 0.0);
    assert_eq!(w.take_requests().len(), 1, "healing is allowed");
}

#[test]
fn another_map_is_a_new_start_with_the_same_character() {
    let mut old = world();
    old.on_event(wolf(7, 2.0), 0.0);
    old.start_attack(0.0);
    old.skills.used(old.data.skills["power_strike"].id, 0.0);
    old.trade.asked = Some(trade::Invite {
        from: EntityId(9),
        name: "Bob".into(),
        until: 99.0,
    });
    for _ in 0..5 {
        old.step([1.0, 0.0]);
    }
    let mut entered = entered("town");
    entered.next_input_seq = 6;
    entered.position = protocol::Vec3::new(3.0, 0.0, 4.0);
    let mut new = World::new(old.data.clone(), "Hero".into(), entered).unwrap();
    let lines = old.log.recent(0.0, 9.0, 9).count();
    new.follow(old, 1.0);
    assert!(new.entities.is_empty() && new.target().is_none() && !new.attacking());
    assert!(new.trade.asked.is_none());
    assert_eq!(new.log.recent(1.0, 9.0, 9).count(), lines);
    assert_eq!(new.banner.as_ref().unwrap().title, new.map.name);
    assert_eq!(new.me.position(), Vec3::new(3.0, 0.0, 4.0));
    let inputs = new.step([1.0, 0.0]);
    let numbers: Vec<_> = inputs.iter().map(|i| i.seq).collect();
    assert_eq!(numbers, [6], "goes on counting, and repeats nothing old");
    // Late news about the old map.
    new.on_moves(&moved(50, 7, 3.0), 1.1);
    assert!(new.entities.is_empty());
}

#[test]
fn a_portal_blocks_skills_and_potions_for_their_full_time() {
    let old = world();
    let mut new = World::new(old.data.clone(), "Hero".into(), entered("town")).unwrap();
    new.follow(old, 10.0);
    for skill in &new.skills.0 {
        let total = f64::from(skill.def.cooldown_ms) / 1000.0;
        assert!((skill.remaining(10.0) - total).abs() < 1e-6);
        assert_eq!(skill.remaining(10.0 + total), 0.0);
    }
    let total = f64::from(new.data.game.economy.potion_cooldown_ms) / 1000.0;
    assert!((new.potion_ready - 10.0 - total).abs() < 1e-6);
}

#[test]
fn leaving_takes_time_and_can_be_stopped() {
    let mut w = world();
    let say = |w: &mut World, event, now| w.on_event(GameEvent::Logout(event), now);
    assert!(!w.stay(), "nothing to stop");
    w.leave(Destination::Login);
    assert_eq!(w.take_requests(), [GameRequest::Logout]);
    let to = Destination::Login;
    let asked = Leaving { to, until: None };
    assert_eq!(w.leaving, Some(asked), "blocked at once");
    w.leave(Destination::Login);
    assert!(w.take_requests().is_empty(), "asked already");
    say(&mut w, LogoutEvent::Started { seconds: 10 }, 5.0);
    let until = Some(15.0);
    assert_eq!(w.leaving, Some(Leaving { to, until }));
    w.leave(Destination::Login);
    assert!(w.take_requests().is_empty(), "it runs already");
    assert!(w.stay());
    assert_eq!(w.take_requests(), [GameRequest::CancelLogout]);
    assert!(w.leaving.is_some(), "until the server has stopped it");
    let cancelled = |reason| LogoutEvent::Cancelled { reason };
    for quiet in [LogoutCancel::Requested, LogoutCancel::MapChange] {
        say(&mut w, LogoutEvent::Started { seconds: 10 }, 6.0);
        say(&mut w, cancelled(quiet), 7.0);
        assert!(w.leaving.is_none() && w.refused.is_none());
    }
    say(&mut w, LogoutEvent::Started { seconds: 10 }, 6.0);
    say(&mut w, cancelled(LogoutCancel::Combat), 7.0);
    assert!(w.leaving.is_none() && w.refused.take().unwrap().contains("interrupted"));
    say(&mut w, LogoutEvent::InCombat { seconds_left: 4 }, 8.0);
    assert!(w.leaving.is_none() && w.refused.take().unwrap().contains("(4 s)"));
    w.leave(Destination::Login);
    assert!(w.stay() && w.leaving.is_none(), "there may be no answer");
    assert_eq!(
        w.take_requests(),
        [GameRequest::Logout, GameRequest::CancelLogout]
    );
}

#[test]
fn a_logout_asked_for_in_a_portal_keeps_its_destination() {
    let mut before = world();
    before.leave(Destination::Desktop);
    let mut w = world_on("town");
    w.follow(before, 1.0);
    assert!(w.leaving.is_none(), "free on the new map");
    let started = LogoutEvent::Started { seconds: 5 };
    w.on_event(GameEvent::Logout(started), 1.0);
    assert_eq!(w.leaving.unwrap().to, Destination::Desktop);
}

#[test]
fn whoever_leaves_stops_walking_and_fighting() {
    let mut w = world();
    w.on_event(wolf(7, 1.0), 0.0);
    w.select(Some(EntityId(7)));
    w.start_attack(0.0);
    w.take_requests();
    let wanted = |w: &mut World| w.step([1.0, 0.0]).last().unwrap().dir;
    assert_eq!(wanted(&mut w), [1.0, 0.0]);
    w.leave(Destination::Login);
    assert!(!w.attacking());
    assert_eq!(
        w.take_requests(),
        [GameRequest::StopAttack, GameRequest::Logout]
    );
    assert_eq!(wanted(&mut w), [0.0, 0.0], "and the server is told");
    let refused = LogoutEvent::InCombat { seconds_left: 4 };
    w.on_event(GameEvent::Logout(refused), 1.0);
    assert_eq!(wanted(&mut w), [1.0, 0.0], "free again");
}

#[test]
fn buying_and_selling() {
    let mut w = world_on("town");
    w.on_event(merchant(5, 2.0), 0.0);
    w.buy(item_id("health_potion"), 1, 0.0);
    assert!(w.take_requests().is_empty(), "no shop is open");
    w.interact(0.0);
    let target = EntityId(5);
    assert_eq!(w.take_requests(), [GameRequest::Talk { target }]);
    assert!(w.shop.is_none(), "only the server opens it");
    let shop = Some(target);
    w.on_event(GameEvent::TalkEnded { shop }, 0.0);
    assert!(w.shop.is_some());
    w.buy(item_id("health_potion"), 1, 0.0);
    assert!(w.refused.take().unwrap().contains("more gold"));
    w.stats.gold = 1000;
    w.buy(item_id("health_potion"), 5, 0.0);
    let requests = w.take_requests();
    let [GameRequest::Shop { req, .. }] = requests[..] else {
        panic!("{requests:?}");
    };
    assert_eq!(w.stats.gold, 1000, "only the server takes gold");
    let result = Err(ShopError::BagFull);
    w.on_event(GameEvent::ShopResult { req, result }, 0.0);
    let why = w.refused.take().unwrap();
    assert!(
        why.contains("Health Potion") && why.contains("full"),
        "{why}"
    );
    assert!(!w.item_request_open());
    // Out of reach: the window closes.
    w.me.teleport(Vec3::new(20.0, 0.0, 0.0));
    w.expire(0.1);
    assert!(w.shop.is_none());
}

fn say(text: &str) -> GameEvent {
    GameEvent::TalkLine {
        speaker: TalkSpeaker::Entity(EntityId(5)),
        text: text.into(),
    }
}

#[test]
fn talking_to_somebody() {
    let mut w = world_on("town");
    let person = |key: &str| shared().people["town"].persons.id_of(key).unwrap();
    let doing = shared().activities["sell"].id;
    let stands = |id, x, key| {
        let person = person(key);
        spawn(id, x, EntityKind::Townsperson { person, doing })
    };
    // Nearer, but without a story.
    w.on_event(stands(4, 1.0, "smith"), 0.0);
    w.on_event(stands(5, 2.0, "baker"), 0.0);
    let target = EntityId(5);
    w.interact(0.0);
    assert_eq!(w.take_requests(), [GameRequest::Talk { target }]);
    w.interact(0.0);
    assert!(w.take_requests().is_empty(), "not before the answer");
    w.interact(3.0);
    let again = w.take_requests();
    assert_eq!(again, [GameRequest::Talk { target }], "none came");
    w.on_event(say("Yes?"), 0.0);
    w.interact(0.0);
    assert_eq!(w.take_requests(), [GameRequest::TalkContinue]);
    let options = vec!["A".into(), "B".into()];
    w.on_event(GameEvent::TalkOptions { options }, 0.0);
    w.interact(0.0);
    assert!(!w.choose(2));
    assert!(w.take_requests().is_empty(), "something has to be chosen");
    assert!(w.choose(1));
    assert!(!w.choose(1), "once");
    let talk = w.talk.as_ref().unwrap();
    assert!(
        talk.is_open() && !talk.can_choose(),
        "shown until the answer"
    );
    assert_eq!(w.take_requests(), [GameRequest::TalkChoose { option: 1 }]);

    // Leaves and begins again before the end of the first one is known.
    assert!(w.leave_talk());
    w.on_event(say("Too late."), 0.0);
    assert!(w.talk.is_none());
    w.interact(0.0);
    w.on_event(GameEvent::TalkEnded { shop: None }, 0.0);
    w.on_event(say("You again."), 0.0);
    assert_eq!(w.talk.as_ref().unwrap().with, target);
    w.on_event(GameEvent::TalkEnded { shop: None }, 0.0);
    assert!(w.talk.is_none());

    // Nobody answers: it does not stay open for ever.
    w.interact(10.0);
    w.expire(11.0);
    assert!(w.talk.as_ref().is_some_and(|talk| !talk.is_open()));
    w.expire(13.0);
    assert!(w.talk.is_none());
}

#[test]
fn quests_are_remembered() {
    let mut w = world_on("town");
    let story = shared().stories.by_key("wolves_at_the_gate").unwrap().id;
    let quest = |phase, stage, counts| GameEvent::Quest {
        story,
        phase,
        stage,
        counts,
        values: vec![],
        time_left: None,
    };
    w.expire(1.0);
    w.on_event(quest(QuestPhase::Active, Some(10), vec![3]), 1.0);
    let lines = |w: &World| {
        let lines = w.log.recent(1.0, 5.0, 9);
        lines.map(|l| l.text.clone()).collect::<Vec<_>>()
    };
    let all = lines(&w);
    assert_eq!(all[0], "New quest: Wolves at the gate");
    assert!(
        all[1].starts_with("Wolves at the gate: Kill eight"),
        "{all:?}"
    );
    assert_eq!(w.quests[&story].counts, [3]);
    w.on_event(quest(QuestPhase::Done, None, vec![]), 1.0);
    assert_eq!(w.quests[&story].phase, QuestPhase::Done);
}

#[test]
fn potions_have_a_cooldown() {
    let mut w = world();
    w.use_potion(Potion::Health, 0.0);
    assert!(w.refused.take().unwrap().contains("already full"));
    w.stats.hp = 20;
    w.use_potion(Potion::Health, 0.0);
    assert!(w.refused.take().unwrap().contains("no health potion"));
    let potion = stack("health_potion", 0, 3);
    let item = potion.id;
    let gained = GameEvent::InventoryChanged {
        upserts: vec![potion],
        removed: vec![],
    };
    w.on_event(gained, 0.0);
    w.use_potion(Potion::Health, 0.0);
    let requests = w.take_requests();
    let [GameRequest::Item { req, .. }] = requests[..] else {
        panic!("{requests:?}");
    };
    assert_eq!(
        requests[0],
        GameRequest::Item {
            req,
            op: ItemRequest::Use { item }
        }
    );
    w.on_event(
        GameEvent::ItemResult {
            req,
            result: Ok(()),
        },
        1.0,
    );
    w.use_potion(Potion::Health, 2.0);
    assert!(w.take_requests().is_empty());
    assert!(w.potion_wait(1.0).1 > 0.99 && w.potion_wait(100.0).0 == 0.0);
}

#[test]
fn asking_for_a_trade() {
    let mut w = world_on("town");
    w.on_event(player(7, 30.0, "Bob"), 0.0);
    let target = EntityId(7);
    w.trade_invite(target, 0.0);
    assert!(w.refused.take().unwrap().contains("Walk closer"));
    w.on_event(player(7, 2.0, "Bob"), 0.0);
    w.trade_invite(target, 0.0);
    assert_eq!(
        w.take_requests(),
        [GameRequest::Trade(TradeRequest::Invite { target })]
    );
    // Both asked: that is a yes.
    let invited = TradeEvent::Invited {
        from: target,
        name: "Bob".into(),
    };
    w.on_event(GameEvent::Trade(invited), 0.1);
    w.trade_invite(target, 0.2);
    let accept = TradeRequest::Accept { from: target };
    assert_eq!(w.take_requests(), [GameRequest::Trade(accept)]);
}

#[test]
fn levels_and_gold_come_from_the_server() {
    let mut w = world();
    w.on_event(GameEvent::GoldLooted { amount: 7 }, 0.0);
    assert_eq!(w.stats.gold, 0, "the total comes with Stats");
    w.on_event(GameEvent::LevelUp { id: YOU, level: 2 }, 0.0);
    assert_eq!(w.stats.level, 2);
    assert_eq!(w.banner.as_ref().unwrap().title, "Level 2");
}

#[test]
fn the_time_of_the_server_is_world_time() {
    let mut entered = entered("town");
    entered.world_time_at_tick_zero = 1.8e9;
    let mut w = World::new(Arc::new(data()), "Hero".into(), entered).unwrap();
    assert_eq!(w.server_time(5.0), 1.8e9, "no tick is known yet");
    w.on_moves(&moved(2000, 7, 0.0), 5.0);
    let since = w.server_time(5.0) - 1.8e9;
    assert!((99.8..=100.0).contains(&since), "{since}");
    assert!((w.server_time(5.001) - w.server_time(5.0) - 0.001).abs() < 1e-6);
}

#[test]
fn world_time_does_not_jump_when_a_map_is_entered() {
    let enter = |tick_zero| {
        let mut entered = entered("town");
        entered.world_time_at_tick_zero = tick_zero;
        World::new(Arc::new(data()), "Hero".into(), entered).unwrap()
    };
    // The core has been running for two hours: tick 144,000.
    let real = 1.8e9 + 7200.0;
    let mut w = enter(1.8e9);
    w.estimate_time(real + 0.3, 5.0);
    let before = w.server_time(5.02);
    assert!((before - real).abs() < 0.5, "{before}");
    w.on_moves(&moved(144_000, 7, 0.0), 5.05);
    assert!((w.server_time(5.05) - before).abs() < 0.5);

    // Another core, which was started later.
    let mut next = enter(real - 60.0);
    let known = w.server_time(6.0);
    next.follow(w, 6.0);
    assert!((next.server_time(6.0) - known).abs() < 1e-3);

    let mut w = enter(1.8e9);
    w.estimate_time(1.7e9, 5.0);
    assert_eq!(w.server_time(5.0), 1.8e9, "a clock that is wrong for sure");
    let mut pretended = enter(0.0);
    pretended.estimate_time(real, 5.0);
    assert_eq!(pretended.server_time(5.0), 0.0);
}

#[test]
fn townsfolk_have_names_and_nothing_can_be_done_with_them() {
    let mut w = world_on("town");
    let (persons, activities) = (&shared().people["town"].persons, &shared().activities);
    let kind = |person| EntityKind::Townsperson {
        person,
        doing: activities["walk"].id,
    };
    w.on_event(spawn(5, 2.0, kind(persons["smith"].id)), 0.0);
    w.on_event(spawn(6, 3.0, kind(PersonId(60_000))), 0.0);
    let smith = &w.entities[&EntityId(5)];
    assert_eq!(smith.name, "Bram Holt");
    assert!(!smith.is_targetable() && !smith.is_shop());
    assert_eq!(w.entities[&EntityId(6)].name, "Stranger");
    let doing = GameEvent::Doing {
        id: EntityId(5),
        doing: activities["hammer"].id,
    };
    w.on_event(doing, 1.0);
    let entities::Kind::Townsperson { doing, .. } = &w.entities[&EntityId(5)].kind else {
        panic!("still a townsperson");
    };
    assert_eq!(*doing, activities["hammer"].id);
}
