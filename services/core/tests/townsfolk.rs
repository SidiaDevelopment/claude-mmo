//! The people of the real town through the eyes of a client, with a clock set by the
//! test: whole days, rain and storms.

mod common;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use collision::CollisionWorld;
use common::harness::*;
use common::{input, real_data_dir, Event};
use gamedata::{GameData, People, Person, Stay};
use protocol::{
    ActionError, ActivityId, EntityId, EntityKind, GameEvent, GameRequest, ServerMsg, ShopError,
    ShopRequest, TradeError, TradeEvent, TradeRequest, Vec3,
};
use uuid::Uuid;
use worldclock::weather::Schedule;

/// Real seconds of one hour of the day, with 60 minutes a day.
const HOUR: f64 = 150.0;
const DAY: f64 = 24.0 * HOUR;
/// Some midnight.
const START: f64 = 500_000.0 * DAY;
/// The longest way in the file is walked in less.
const LONGEST_WALK: f64 = 130.0;

fn town_data() -> GameData {
    let mut data = GameData::load(real_data_dir()).unwrap();
    data.maps.retain(|map| map.key == "town");
    data.maps.by_key_mut("town").unwrap().portal.clear();
    data
}

/// With the keys of the data instead of the ids, for reading the tests.
struct Seen {
    person: String,
    doing: String,
    position: Vec3,
    yaw: f32,
}

/// The town and one player who sees all of it.
struct Town {
    h: Harness,
    data: Arc<GameData>,
    collision: CollisionWorld,
    start: f64,
    ticks: u32,
    character: Uuid,
    me: EntityId,
    seen: HashMap<EntityId, Seen>,
    move_entries: usize,
}

fn flat(p: Vec3) -> [f32; 2] {
    [p.x, p.z]
}

fn distance(a: [f32; 2], b: [f32; 2]) -> f32 {
    (b[0] - a[0]).hypot(b[1] - a[1])
}

/// From a point to a line between two others.
fn off_line(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let along = [b[0] - a[0], b[1] - a[1]];
    let square = along[0] * along[0] + along[1] * along[1];
    let share = if square > 0.0 {
        (((p[0] - a[0]) * along[0] + (p[1] - a[1]) * along[1]) / square).clamp(0.0, 1.0)
    } else {
        0.0
    };
    distance(p, [a[0] + along[0] * share, a[1] + along[1] * share])
}

impl Town {
    fn at(start: f64) -> Self {
        let mut data = town_data();
        data.game.world.view_distance = 1000.0;
        Self::with(start, data)
    }

    fn with(start: f64, data: GameData) -> Self {
        let mut h = Harness::starting_at(start, &data);
        h.open_link(1, 1_000_000);
        let character = Uuid::new_v4();
        let [x, z] = data.maps["town"].spawn;
        h.db.insert(character, "town", Vec3::new(x, 0.0, z), 100);
        h.join(1, "a", character, 1);
        let mut town = Self {
            h,
            collision: CollisionWorld::new(&data.maps["town"]),
            data: Arc::new(data),
            start,
            ticks: 0,
            character,
            me: EntityId(0),
            seen: HashMap::new(),
            move_entries: 0,
        };
        town.tick();
        town
    }

    fn people(&self) -> &People {
        &self.data.people["town"]
    }

    fn time(&self) -> f64 {
        self.start + f64::from(self.ticks) * 0.05
    }

    /// One tick, checking what must always hold.
    fn tick(&mut self) -> Vec<Event> {
        self.h.tick();
        self.ticks += 1;
        let events = self.h.events(1);
        let first = self.ticks == 1;
        for event in &events {
            match event {
                Event::Message(_, ServerMsg::EnteredWorld(entered)) => self.me = entered.you,
                Event::Message(_, ServerMsg::Game(GameEvent::Spawn(spawn))) => {
                    let EntityKind::Townsperson { person, doing } = &spawn.kind else {
                        continue;
                    };
                    let person = self.people().persons.get(*person).unwrap().key.as_str();
                    let doing = self.doing(*doing);
                    let twice = self.seen.values().any(|s| s.person == person);
                    assert!(!twice, "{person} is there twice");
                    if !first {
                        let far = from_a_door(&self.data, person, spawn.position);
                        assert!(far < 0.2, "{person} appeared {far} m from a door");
                        assert_eq!(doing, "walk");
                    }
                    assert_ne!(doing, "inside", "{person} is seen");
                    let seen = Seen {
                        person: person.to_owned(),
                        doing,
                        position: spawn.position,
                        yaw: spawn.yaw,
                    };
                    self.seen.insert(spawn.id, seen);
                }
                Event::Message(_, ServerMsg::Game(GameEvent::Doing { id, doing })) => {
                    let doing = self.doing(*doing);
                    let seen = self.seen.get_mut(id).unwrap();
                    assert_ne!(doing, "inside", "{} is seen", seen.person);
                    seen.doing = doing;
                }
                Event::Message(_, ServerMsg::Game(GameEvent::Despawn { id })) => {
                    let gone = self.seen.remove(id).unwrap();
                    let far = from_a_door(&self.data, &gone.person, gone.position);
                    assert!(far < 0.2, "{} vanished {far} m from a door", gone.person);
                }
                Event::Move(_, update) => {
                    for entry in &update.entities {
                        self.moved(entry.id, entry.position, entry.yaw);
                    }
                }
                _ => {}
            }
        }
        events
    }

    fn moved(&mut self, id: EntityId, position: Vec3, yaw: f32) {
        let data = self.data.clone();
        let (people, config) = (&data.people["town"], &data.game.townsfolk);
        let ground = data.maps["town"].terrain.as_ref().unwrap();
        self.move_entries += 1;
        let Some(seen) = self.seen.get_mut(&id) else {
            return;
        };
        let person = people.persons.by_key(&seen.person).unwrap();
        let far = distance(flat(seen.position), flat(position));
        let most = config.speed(person.kind) * 0.05 + 1e-3;
        assert!(far <= most, "{} jumped {far} m", seen.person);
        let height = ground.heights().height_at(position.x, position.z);
        assert!((position.y - height).abs() < 1e-3);
        assert!(yaw.abs() <= std::f32::consts::PI + 1e-4);
        // Beside their way they are only where there is dry ground.
        let aside = off_ways(people, person, flat(position));
        assert!(
            aside < 0.9,
            "{} left the ways at {position:?}: {aside}",
            seen.person
        );
        if aside > 0.051 {
            let sea = ground.water_level().unwrap();
            let dry = position.y > sea && !people.is_in_water(flat(position));
            assert!(dry, "{} is in the water at {position:?}", seen.person);
            let free = self.collision.is_free(position, 0.29);
            assert!(free, "{} is in a wall at {position:?}", seen.person);
        }
        (seen.position, seen.yaw) = (position, yaw);
    }

    fn run_until(&mut self, time: f64) {
        while self.time() < time {
            self.tick();
            if self.ticks.is_multiple_of(20) {
                self.nobody_stands_in_another();
            }
        }
    }

    fn nobody_stands_in_another(&self) {
        let still: Vec<&Seen> = self.seen.values().filter(|s| s.doing != "walk").collect();
        for (i, a) in still.iter().enumerate() {
            for b in &still[..i] {
                let far = distance(flat(a.position), flat(b.position));
                assert!(far > 0.39, "{} and {}: {far} m", a.person, b.person);
            }
        }
    }

    fn see(&self, person: &str) -> Option<&Seen> {
        self.seen.values().find(|s| s.person == person)
    }

    fn id(&self, person: &str) -> EntityId {
        let found = self.seen.iter().find(|(_, s)| s.person == person);
        *found.expect("in view").0
    }

    /// The key of an activity.
    fn doing(&self, id: ActivityId) -> String {
        self.data.activities.get(id).unwrap().key.clone()
    }

    /// Whether a person is at a spot and does this there. Inside nobody is seen.
    fn is_at(&self, person: &str, spot: &str, doing: &str) -> bool {
        let spot = self.people().spots[spot].id;
        self.stays(person, Stay::Spot(spot), doing)
    }

    /// The same, or at home.
    fn stays(&self, person: &str, stay: Stay, doing: &str) -> bool {
        let seen = self.see(person);
        let Some(spot) = stay.spot().filter(|_| doing != "inside") else {
            return seen.is_none();
        };
        let spot = self.people().spots.get(spot).unwrap();
        seen.is_some_and(|s| {
            s.doing == doing
                && distance(flat(s.position), spot.step) < 3.5
                && (s.yaw - spot.yaw_degrees.to_radians()).abs() < 1e-3
        })
    }

    fn game(&mut self, request: GameRequest) -> Vec<GameEvent> {
        self.h.game(self.character, "a", request);
        self.h.run_jobs();
        game_events(&self.tick(), "a")
    }
}

/// How far somebody is from the own door or that of a building where they do "inside".
fn from_a_door(data: &GameData, person: &str, at: Vec3) -> f32 {
    let (people, inside) = (&data.people["town"], data.activities["inside"].id);
    let person = &people.persons[person];
    let day = person.day.iter().filter(|e| e.doing == inside);
    let spots = day.map(|e| e.spot).chain(person.rain);
    let spots = spots.filter_map(|stay| people.spots.get(stay.spot()?));
    let doors = spots.filter(|s| s.doing == inside).map(|s| s.step);
    let far = doors
        .chain(person.home)
        .map(|door| distance(flat(at), door));
    far.fold(f32::INFINITY, f32::min)
}

/// How far somebody is from every way of theirs, and from the lines between a step and
/// its places. 0 around a step where all places are taken.
fn off_ways(people: &People, person: &Person, at: [f32; 2]) -> f32 {
    let lines = person.routes.iter().flat_map(|r| r.line.windows(2));
    let way = lines.map(|w| off_line(at, w[0], w[1]));
    let ends = person.routes.iter().flat_map(|r| [r.from, r.to]);
    let spots = ends.filter_map(|stay| people.spots.get(stay.spot()?));
    let short = spots.map(|spot| {
        let places = spot.places.iter().map(|p| off_line(at, spot.step, *p));
        let nearest = places.fold(f32::INFINITY, f32::min);
        // All places taken.
        let around = spot.key == "table_square" || spot.key == "bakehouse_door";
        if around && distance(at, spot.step) < 2.7 {
            0.0
        } else {
            nearest
        }
    });
    way.chain(short).fold(f32::INFINITY, f32::min)
}

/// The first time from `from` on at which `wanted` holds, by the hour and the weather.
fn find(from: f64, wanted: impl Fn(&Schedule, f64) -> bool) -> f64 {
    let sky = Schedule::of("town");
    let mut times = (0..2_000_000).map(|i| from + f64::from(i) * 5.0);
    times.find(|t| wanted(&sky, *t)).expect("such a time")
}

fn hour(time: f64) -> f64 {
    worldclock::hour(time, 60)
}

fn dry(sky: &Schedule, from: f64, seconds: f64) -> bool {
    (0..=(seconds / 5.0) as u32).all(|i| !sky.is_raining(from + f64::from(i) * 5.0))
}

#[test]
fn at_the_start_everybody_is_where_the_hour_says() {
    let ten = find(START, |sky, t| {
        (10.2..10.3).contains(&hour(t)) && dry(sky, t, 60.0)
    });
    let mut town = Town::at(ten);
    let people = town.people().clone();
    assert_eq!(
        town.seen.len(),
        23,
        "the watchman sleeps, the children are in school"
    );
    for person in &people.persons {
        let entry = person.at(10.25).unwrap();
        assert!(
            town.stays(&person.key, entry.spot, &town.doing(entry.doing)),
            "{}",
            person.key
        );
    }
    let smith = town.see("smith").unwrap();
    assert_eq!(flat(smith.position), people.spots["anvil"].places[0]);
    assert_eq!(smith.doing, "hammer");
    // Whoever stays there is in no update.
    for _ in 0..100 {
        town.tick();
    }
    assert_eq!(town.move_entries, 0);
}

/// A day with whatever weather there is: every second, whoever has had the time to
/// get there is where the hour and the sky say. `Town::tick` checks the ways.
#[test]
fn a_whole_day_goes_by_the_clock_and_the_weather() {
    let start = find(START, |sky, t| {
        let rains = |from: f64, to: f64| {
            (0..100).any(|i| sky.is_raining(t + (from + (to - from) * f64::from(i) / 100.0) * HOUR))
        };
        hour(t) < 0.1 && rains(8.0, 17.0) && rains(0.0, 5.0) && !sky.is_raining(t)
    });
    let sky = Schedule::of("town");
    let mut town = Town::at(start);
    let people = town.people().clone();
    let mut since: HashMap<&str, (Stay, f64)> = HashMap::new();
    let (mut checked, mut sheltered) = (0, 0);
    let began = Instant::now();
    while town.time() < start + DAY {
        town.run_until(town.time() + 1.0);
        let (now, hour) = (town.time(), hour(town.time()));
        for person in &people.persons {
            if person.round_at(hour).is_some() {
                since.remove(person.key.as_str());
                continue;
            }
            let entry = person.at(hour).unwrap();
            let storm = worldclock::is_night(hour) && sky.is_thunderstorm(now);
            let night = person.storm_at_night.filter(|_| storm);
            let shelter = night.or(person.rain.filter(|_| sky.is_raining(now)));
            let spot = |stay: Stay| people.spots.get(stay.spot()?);
            let dry = spot(entry.spot).is_none_or(|spot| spot.roof);
            let (spot, doing) = match shelter {
                Some(s) if !dry => {
                    sheltered += 1;
                    let usual = spot(s).map_or(String::new(), |s| town.doing(s.doing));
                    (s, usual)
                }
                _ => (entry.spot, town.doing(entry.doing)),
            };
            let known = since.entry(person.key.as_str()).or_insert((spot, now));
            if known.0 != spot {
                *known = (spot, now);
            }
            if now - known.1 > LONGEST_WALK {
                checked += 1;
                let seen = town.see(&person.key).map(|s| (&s.doing, s.position));
                let there = town.stays(&person.key, spot, &doing);
                let spot = people.stay_label(spot);
                assert!(
                    there,
                    "{} at {hour:.2} not {doing} at {spot}: {seen:?}",
                    person.key
                );
            }
        }
    }
    println!(
        "{checked} checks, {sheltered} in shelter, {:?}",
        began.elapsed()
    );
    assert!(checked > 25_000 && sheltered > 1000);
}

#[test]
fn rain_sends_people_to_their_shelters_and_back() {
    // Rain begins around noon, when both children play outside.
    let rain = find(START, |sky, t| {
        (12.5..13.3).contains(&hour(t)) && sky.is_raining(t) && dry(sky, t - 90.0, 80.0)
    });
    let mut town = Town::at(rain - 60.0);
    assert!(town.is_at("nils", "maypole", "play"));
    let nils = town.id("nils");
    town.run_until(rain + 80.0);
    for child in ["nils", "pia"] {
        assert!(town.is_at(child, "hall_play", "play"), "{child}");
    }
    assert_eq!(town.id("nils"), nils, "the same entity all the time");
    assert!(town.is_at("mouser", "mouser_rain", "sit"));
    assert!(town.see("farmwife").is_none(), "at home in the rain");
    // The rain ends, and they go where the hour says by then.
    let end = find(rain, |sky, t| dry(sky, t, LONGEST_WALK + 5.0));
    town.run_until(end + LONGEST_WALK);
    let hour = hour(town.time());
    let people = town.people().clone();
    for who in ["nils", "pia", "farmwife"] {
        let entry = people.persons[who].at(hour).unwrap();
        assert!(
            town.stays(who, entry.spot, &town.doing(entry.doing)),
            "{who} at {hour}"
        );
    }
}

/// The children go into the school at 8 and come out of it at 12.
#[test]
fn whoever_goes_inside_leaves_the_world_and_comes_back() {
    let eight = find(START, |sky, t| {
        (7.9..7.95).contains(&hour(t)) && dry(sky, t, 5.0 * HOUR)
    });
    let mut town = Town::at(eight);
    let step = town.people().spots["school"].step;
    assert!(town.see("nils").is_none(), "at home");
    town.run_until(eight + 25.0);
    let before = town.id("nils");
    town.run_until(eight + 60.0);
    for child in ["nils", "pia"] {
        assert!(town.see(child).is_none(), "{child} is in the school");
    }
    let noon = eight + (12.0 - hour(eight)) * HOUR;
    town.run_until(noon - 1.0);
    assert!(town.see("nils").is_none());
    while town.see("nils").is_none() {
        town.tick();
        assert!(town.time() < noon + 3.0);
    }
    let nils = town.see("nils").unwrap();
    assert!(distance(flat(nils.position), step) < 0.2);
    assert_ne!(town.id("nils"), before, "a new entity");
    town.run_until(noon + 30.0);
    assert!(town.is_at("nils", "maypole", "play"));
    assert!(town.is_at("pia", "maypole_2", "play"));
}

#[test]
fn the_watchman_stops_at_every_lamp() {
    let evening = find(START, |sky, t| {
        (17.4..17.45).contains(&hour(t)) && dry(sky, t, 4.0 * HOUR)
    });
    let mut town = Town::at(evening);
    let mut seconds: HashMap<Stay, u32> = HashMap::new();
    let lamp = town.data.activities["light_lamp"].id;
    let day = town.people().persons["watchman"].day.clone();
    while hour(town.time()) < 21.0 {
        town.run_until(town.time() + 1.0);
        for entry in day.iter().filter(|e| e.doing == lamp) {
            if town.stays("watchman", entry.spot, "light_lamp") {
                *seconds.entry(entry.spot).or_default() += 1;
            }
        }
    }
    println!("{seconds:?}");
    assert_eq!(seconds.len(), 6);
    assert!(seconds.values().all(|s| *s >= 20), "{seconds:?}");
}

#[test]
fn a_storm_at_night_sends_everybody_home() {
    let storm = find(START, |sky, t| {
        (19.2..19.8).contains(&hour(t))
            && sky.is_thunderstorm(t + 130.0)
            && sky.is_thunderstorm(t)
            && !sky.is_thunderstorm(t - 6.0)
    });
    let mut town = Town::at(storm - 10.0);
    assert!(town.see("captain").is_some());
    town.run_until(storm + 130.0);
    let mut left: Vec<&str> = town.seen.values().map(|s| s.person.as_str()).collect();
    left.sort();
    assert_eq!(left, ["mouser", "watchman"]);
}

/// What a client is told when somebody comes out, goes and arrives.
#[test]
fn messages_come_in_order() {
    let six = find(START, |sky, t| {
        (5.95..5.99).contains(&hour(t)) && dry(sky, t, 120.0)
    });
    let mut town = Town::at(six);
    assert!(town.see("smith").is_none());
    let mut told = Vec::new();
    let mut id = None;
    while town.time() < six + 40.0 {
        for event in town.tick() {
            match event {
                Event::Message(_, ServerMsg::Game(GameEvent::Spawn(s))) => {
                    if let EntityKind::Townsperson { person, doing } = s.kind {
                        if person == town.people().persons["smith"].id {
                            id = Some(s.id);
                            told.push(format!("spawn, {}", town.doing(doing)));
                        }
                    }
                }
                Event::Message(_, ServerMsg::Game(GameEvent::Doing { id: who, doing })) => {
                    if Some(who) == id {
                        told.push(town.doing(doing));
                    }
                }
                Event::Move(_, update) => {
                    let moves = update.entities.iter().any(|e| Some(e.id) == id);
                    if moves && told.last().is_some_and(|t| t != "moves") {
                        told.push("moves".into());
                    }
                }
                _ => {}
            }
        }
    }
    // The last place and direction are repeated for some ticks.
    assert_eq!(told, ["spawn, walk", "moves", "fetch_water", "moves"]);
}

#[test]
fn they_are_seen_within_the_view_distance() {
    let ten = find(START, |sky, t| {
        (10.2..10.3).contains(&hour(t)) && dry(sky, t, 60.0)
    });
    let mut data = town_data();
    data.game.world.view_distance = 40.0;
    let mut town = Town::with(ten, data);
    let me = Vec3::new(
        town.data.maps["town"].spawn[0],
        0.0,
        town.data.maps["town"].spawn[1],
    );
    town.tick();
    let all = Town::at(ten);
    for person in all.seen.values() {
        let far = distance(flat(person.position), flat(me));
        // The player appears up to some metres from the spawn's centre.
        if far < 30.0 || far > 50.0 {
            assert_eq!(
                town.see(&person.person).is_some(),
                far < 40.0,
                "{}",
                person.person
            );
        }
    }
    assert!(!town.seen.is_empty() && town.seen.len() < all.seen.len());
}

#[test]
fn requests_that_name_a_townsperson_are_refused() {
    let ten = find(START, |sky, t| {
        (10.2..10.3).contains(&hour(t)) && dry(sky, t, 60.0)
    });
    let mut data = town_data();
    // In a safe town no attack gets as far as looking at its target.
    data.maps.by_key_mut("town").unwrap().safe = false;
    data.game.world.view_distance = 1000.0;
    let mut town = Town::with(ten, data);
    let people = town.people().clone();
    let bolt = town
        .data
        .skills
        .iter()
        .find(|s| s.range > 0.0 && s.key.contains("bolt"));
    let bolt = bolt.expect("a skill with a target").id;
    let baker = town.id("baker");
    let rejected = |events: &[GameEvent]| {
        events.iter().find_map(|e| match e {
            GameEvent::ActionRejected { reason, .. } => Some(*reason),
            _ => None,
        })
    };
    let skill = Some(baker);
    for request in [
        GameRequest::StartAttack { target: baker },
        GameRequest::UseSkill {
            skill: bolt,
            target: skill,
        },
        GameRequest::PickUp { drop: baker },
    ] {
        let events = town.game(request.clone());
        assert_eq!(
            rejected(&events),
            Some(ActionError::InvalidTarget),
            "{request:?}"
        );
    }
    let (npc, quantity) = (baker, 1);
    for (req, op) in [
        ShopRequest::Buy {
            npc,
            item: common::item("health_potion"),
            quantity,
        },
        ShopRequest::Sell {
            npc,
            item: Uuid::new_v4(),
            quantity,
        },
    ]
    .into_iter()
    .enumerate()
    {
        let events = town.game(GameRequest::Shop {
            req: req as u32,
            op,
        });
        let refused = events.iter().any(|e| {
            matches!(
                e,
                GameEvent::ShopResult {
                    result: Err(ShopError::InvalidNpc),
                    ..
                }
            )
        });
        assert!(refused, "{events:?}");
    }
    let events = town.game(GameRequest::Trade(TradeRequest::Invite { target: baker }));
    let refused = events.iter().any(|e| {
        matches!(
            e,
            GameEvent::Trade(TradeEvent::Rejected {
                reason: TradeError::InvalidTarget
            })
        )
    });
    assert!(refused, "{events:?}");
    assert!(town.is_at("baker", "sell_bread", "sell"));
    assert_eq!(people.persons.len(), 26);
}

#[test]
fn they_block_nobody() {
    let ten = find(START, |sky, t| {
        (10.2..10.3).contains(&hour(t)) && dry(sky, t, 60.0)
    });
    // The same steps with and without them lead to the same place.
    let walk = |with_people: bool| {
        let mut data = town_data();
        let stall = data.people["town"].spots["sell_vegetables"].step;
        data.maps.by_key_mut("town").unwrap().spawn = stall;
        data.maps.by_key_mut("town").unwrap().spawn_radius = 0.0;
        if !with_people {
            data.people = Default::default();
        }
        let mut town = Town::with(ten, data);
        let mut last = Vec3::default();
        for seq in 1..=20 {
            let dir = if seq <= 10 { [0.2, 0.1] } else { [-0.2, -0.1] };
            town.h
                .send_inputs(town.character, "a", vec![input(seq, dir)]);
            for update in updates(&town.tick(), "a") {
                last = update.ack.unwrap().position;
            }
        }
        last
    };
    assert_eq!(walk(true), walk(false));
}

/// The noise of a computer is larger than what they cost, so the limits are wide; the
/// numbers are for reading.
#[test]
fn the_tick_hardly_notices_them() {
    // Many are on their way after six.
    let six = find(START, |sky, t| {
        (6.0..6.02).contains(&hour(t)) && dry(sky, t, 60.0)
    });
    let measure = |with_people: bool| {
        let mut data = town_data();
        if !with_people {
            data.people = Default::default();
        }
        let [x, z] = data.maps["town"].spawn;
        let mut h = Harness::starting_at(six, &data);
        h.open_link(1, 1_000_000);
        for i in 0..100 {
            let character = Uuid::new_v4();
            h.db.insert(character, "town", Vec3::new(x, 0.0, z), 100);
            h.join(1, &format!("p{i}"), character, 1);
        }
        let mut times = Vec::new();
        for _ in 0..600 {
            let start = Instant::now();
            h.tick();
            times.push(start.elapsed());
            while h.links.get_mut(&1).unwrap().0.try_recv().is_ok() {}
        }
        times.sort();
        (times[300], times[594])
    };
    let (without, with) = (measure(false), measure(true));
    println!("100 players, tick median and p99: {without:?} without townsfolk, {with:?} with");
    assert!(with.0 < without.0 + Duration::from_millis(5));
}

/// Closer than this, two people walk through each other.
const BODY_WIDTH: f32 = 0.45;

/// Two people who are, or were, closer than that.
struct Meeting {
    who: [String; 2],
    since: f64,
    least: f32,
    at: [f32; 2],
    /// Else one of them stands there.
    both_walk: bool,
}

/// Somebody on the way to a place of their day.
struct Journey {
    from: f64,
    spot: Stay,
    doing: String,
    /// Seconds that it takes with nobody in the way.
    alone: f64,
}

/// What a client sees of the days: who came too near to whom, who had to wait, and how
/// much later than without the others everybody arrived.
#[derive(Default)]
struct Watch {
    close: HashMap<[String; 2], Meeting>,
    meetings: Vec<Meeting>,
    /// Where they were, and since when they have not moved.
    still: HashMap<String, ([f32; 2], f64)>,
    /// Seconds, who and where.
    waits: Vec<(f64, String, [f32; 2])>,
    journeys: HashMap<String, Journey>,
    /// Seconds too late, who and for what.
    delays: Vec<(f64, String, String)>,
}

impl Watch {
    fn look(&mut self, town: &Town) {
        let time = town.time();
        let mut seen: Vec<&Seen> = town.seen.values().collect();
        seen.sort_by(|a, b| a.person.cmp(&b.person));
        let mut now = HashMap::new();
        for (i, b) in seen.iter().enumerate() {
            for a in &seen[..i] {
                let walking = [a, b].iter().filter(|s| s.doing == "walk").count();
                let far = distance(flat(a.position), flat(b.position));
                if walking == 0 || far >= BODY_WIDTH {
                    continue;
                }
                let who = [a.person.clone(), b.person.clone()];
                let old = self.close.remove(&who);
                let mut meeting = old.unwrap_or_else(|| Meeting {
                    who: who.clone(),
                    since: time,
                    least: f32::INFINITY,
                    at: flat(a.position),
                    both_walk: false,
                });
                meeting.least = meeting.least.min(far);
                meeting.both_walk |= walking == 2;
                now.insert(who, meeting);
            }
        }
        let over = std::mem::replace(&mut self.close, now);
        self.meetings.extend(over.into_values());

        self.still
            .retain(|who, _| seen.iter().any(|s| s.person == *who));
        for one in seen {
            let at = flat(one.position);
            let (last, since) = self.still.entry(one.person.clone()).or_insert((at, time));
            if one.doing != "walk" || distance(*last, at) > 0.01 {
                if one.doing == "walk" && time - *since > 0.3 {
                    self.waits.push((time - *since, one.person.clone(), *last));
                }
                (*last, *since) = (at, time);
            }
        }
    }

    /// Notes when the day has somebody at another place and when they are there. Only those
    /// who were at the last one: whoever is on the way anyway has no time to compare with.
    fn arrivals(&mut self, town: &Town, was: f64) {
        let (time, people) = (town.time(), town.people());
        let sky = Schedule::of("town");
        for person in &people.persons {
            let (old, new) = (
                person.at(hour(was)).unwrap(),
                person.at(hour(time)).unwrap(),
            );
            let rain = person.rain.is_some() && (sky.is_raining(time) || sky.is_raining(was));
            if rain || person.round_at(hour(time)).is_some() {
                self.journeys.remove(&person.key);
                continue;
            }
            if old.spot != new.spot && town.stays(&person.key, old.spot, &town.doing(old.doing)) {
                let speed = town.data.game.townsfolk.speed(person.kind);
                let aside = |stay: Stay| {
                    let spot = stay.spot().and_then(|spot| people.spots.get(spot));
                    spot.map_or(0.0, |s| {
                        let places = s.places.iter().map(|p| distance(*p, s.step));
                        places.fold(0.0, f32::max)
                    })
                };
                let way = person.distances_to(new.spot)[&old.spot];
                let metres = way + aside(old.spot) + aside(new.spot);
                let journey = Journey {
                    from: time,
                    spot: new.spot,
                    doing: town.doing(new.doing),
                    // They look at the clock once a second.
                    alone: f64::from(metres / speed) + 1.0,
                };
                self.journeys.insert(person.key.clone(), journey);
            }
            let Some(journey) = self.journeys.get(&person.key) else {
                continue;
            };
            if town.stays(&person.key, journey.spot, &journey.doing) {
                let late = time - journey.from - journey.alone;
                self.delays.push((
                    late,
                    person.key.clone(),
                    people.stay_label(journey.spot).into_owned(),
                ));
                self.journeys.remove(&person.key);
            }
        }
    }
}

/// Days of all kinds of weather. On the last two somebody has to squeeze past another who
/// is already there.
const DAYS: [u32; 6] = [0, 5, 7, 10, 12, 54];

#[test]
fn nobody_walks_through_another_and_nobody_is_late_for_it() {
    // For looking at more of them.
    let days = std::env::var("MMO_DAYS").map(|d| (0..d.parse().unwrap()).collect());
    for day in days.unwrap_or(DAYS.to_vec()) {
        let start = START + f64::from(day) * DAY;
        let mut town = Town::at(start);
        let mut watch = Watch::default();
        while town.time() < start + DAY {
            let was = town.time();
            town.tick();
            watch.look(&town);
            watch.arrivals(&town, was);
        }
        // Never two who walk; those who stand are passed as near as it takes.
        let wrong = |m: &&Meeting| m.both_walk || m.least < 0.24;
        let wrong = watch.meetings.iter().filter(wrong).map(|m| {
            let (who, least, at) = (m.who.join(" and "), m.least, m.at);
            format!("{who}: {least:.2} m at {at:.1?}, {:.0} s", m.since - start)
        });
        let wrong: Vec<String> = wrong.collect();
        assert!(wrong.is_empty(), "day {day}: {wrong:?}");
        let wait = watch.waits.iter().map(|w| w.0).fold(0.0, f64::max);
        let late = watch.delays.iter().map(|d| d.0).fold(0.0, f64::max);
        println!(
            "day {day}: {} times close to somebody who stands, {} waits of up to {wait:.1} s, \
             {} journeys, up to {late:.1} s late",
            watch.meetings.len(),
            watch.waits.len(),
            watch.delays.len(),
        );
        assert!(wait < 10.0, "day {day}: {:?}", watch.waits);
        assert!(late < 10.0, "day {day}: {:?}", watch.delays);
        assert!(watch.journeys.is_empty(), "day {day}: not all arrived");
    }
}

/// The same clock and the same files: everybody is at the same place in every tick.
#[test]
fn the_same_hours_are_the_same_every_time() {
    let noon = START + 12.0 * HOUR - 10.0;
    let walk = || {
        let mut town = Town::at(noon);
        let mut all = Vec::new();
        for _ in 0..(HOUR * 20.0) as u32 {
            town.tick();
            let seen = town.seen.values();
            let mut now: Vec<(String, [f32; 2])> =
                seen.map(|s| (s.person.clone(), flat(s.position))).collect();
            now.sort_by(|a, b| a.0.cmp(&b.0));
            all.push(now);
        }
        all
    };
    let first = walk();
    assert!(first[0] != first[first.len() - 1]);
    assert!(first == walk());
}
