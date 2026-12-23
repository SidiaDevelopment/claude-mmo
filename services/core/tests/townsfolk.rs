//! The people of the real town through the eyes of a client, with a clock set by the
//! test: whole days, rain and storms.

mod common;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::harness::*;
use common::{input, real_data_dir, Event};
use gamedata::{GameData, People, Person, HOME};
use protocol::{
    ActionError, EntityId, EntityKind, GameEvent, GameRequest, ServerMsg, ShopError, ShopRequest,
    TradeError, TradeEvent, TradeRequest, Vec3,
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
    data.maps.retain(|key, _| key == "town");
    data.maps.get_mut("town").unwrap().portal.clear();
    data
}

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
                    let twice = self.seen.values().any(|s| s.person == *person);
                    assert!(!twice, "{person} is there twice");
                    if !first {
                        let far = from_a_door(self.people(), person, spawn.position);
                        assert!(far < 0.2, "{person} appeared {far} m from a door");
                        assert_eq!(doing, "walk");
                    }
                    assert_ne!(doing, "inside", "{person} is seen");
                    let seen = Seen {
                        person: person.clone(),
                        doing: doing.clone(),
                        position: spawn.position,
                        yaw: spawn.yaw,
                    };
                    self.seen.insert(spawn.id, seen);
                }
                Event::Message(_, ServerMsg::Game(GameEvent::Doing { id, doing })) => {
                    let seen = self.seen.get_mut(id).unwrap();
                    assert_ne!(doing, "inside", "{} is seen", seen.person);
                    seen.doing = doing.clone();
                }
                Event::Message(_, ServerMsg::Game(GameEvent::Despawn { id })) => {
                    let gone = self.seen.remove(id).unwrap();
                    let far = from_a_door(self.people(), &gone.person, gone.position);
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
        let person = people.person(&seen.person).unwrap();
        let far = distance(flat(seen.position), flat(position));
        let most = config.speed(person.kind) * 0.05 + 1e-3;
        assert!(far <= most, "{} jumped {far} m", seen.person);
        let height = ground.heights().height_at(position.x, position.z);
        assert!((position.y - height).abs() < 1e-3);
        assert!(yaw.abs() <= std::f32::consts::PI + 1e-4);
        assert!(
            on_ways(people, person, flat(position)),
            "{} left the ways at {position:?}",
            seen.person
        );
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

    /// Whether a person is at a spot (or at home) and does this there. Inside nobody is seen.
    fn is_at(&self, person: &str, spot: &str, doing: &str) -> bool {
        let seen = self.see(person);
        if spot == HOME || doing == "inside" {
            return seen.is_none();
        }
        let spot = &self.people().spots[spot];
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
fn from_a_door(people: &People, person: &str, at: Vec3) -> f32 {
    let person = people.person(person).unwrap();
    let day = person.day.iter().filter(|e| e.doing == "inside");
    let spots = day.map(|e| &e.spot).chain(&person.rain);
    let spots = spots.filter_map(|key| people.spots.get(key));
    let doors = spots.filter(|s| s.doing == "inside").map(|s| s.step);
    let far = doors
        .chain(person.home)
        .map(|door| distance(flat(at), door));
    far.fold(f32::INFINITY, f32::min)
}

/// On a way of theirs, between a step and a place, or around a step.
fn on_ways(people: &People, person: &Person, at: [f32; 2]) -> bool {
    let mut lines = person.routes.iter().flat_map(|r| r.line.windows(2));
    if lines.any(|w| off_line(at, w[0], w[1]) < 0.01) {
        return true;
    }
    let ends = person.routes.iter().flat_map(|r| [&r.from, &r.to]);
    let mut spots = ends.filter_map(|key| people.spots.get(key));
    spots.any(|spot| {
        let places = &spot.places;
        let short = places.iter().any(|p| off_line(at, spot.step, *p) < 0.01);
        // All places taken.
        short || distance(at, spot.step) < 2.7
    })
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
            town.is_at(&person.key, &entry.spot, &entry.doing),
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
    let mut since: HashMap<&str, (String, f64)> = HashMap::new();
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
            let night = person.storm_at_night.as_ref().filter(|_| storm);
            let shelter = night.or(person.rain.as_ref().filter(|_| sky.is_raining(now)));
            let dry = entry.spot == HOME || people.spots[&entry.spot].roof;
            let (spot, doing) = match shelter {
                Some(s) if !dry => {
                    sheltered += 1;
                    let usual = people.spots.get(s).map_or("", |s| s.doing.as_str());
                    (s.as_str(), usual)
                }
                _ => (entry.spot.as_str(), entry.doing.as_str()),
            };
            let known = since
                .entry(person.key.as_str())
                .or_insert_with(|| (spot.into(), now));
            if known.0 != spot {
                *known = (spot.into(), now);
            }
            if now - known.1 > LONGEST_WALK {
                checked += 1;
                let seen = town.see(&person.key).map(|s| (&s.doing, s.position));
                let there = town.is_at(&person.key, spot, doing);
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
        let entry = people.person(who).unwrap().at(hour).unwrap();
        assert!(
            town.is_at(who, &entry.spot, &entry.doing),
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
    let mut seconds: HashMap<String, u32> = HashMap::new();
    let day = town.people().person("watchman").unwrap().day.clone();
    while hour(town.time()) < 21.0 {
        town.run_until(town.time() + 1.0);
        for entry in day.iter().filter(|e| e.doing == "light_lamp") {
            if town.is_at("watchman", &entry.spot, "light_lamp") {
                *seconds.entry(entry.spot.clone()).or_default() += 1;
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
                    if matches!(&s.kind, EntityKind::Townsperson { person, .. } if person == "smith")
                    {
                        id = Some(s.id);
                        told.push(format!("{:?}", s.kind));
                    }
                }
                Event::Message(_, ServerMsg::Game(GameEvent::Doing { id: who, doing })) => {
                    if Some(who) == id {
                        told.push(doing);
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
    let spawn = r#"Townsperson { person: "smith", doing: "walk" }"#;
    assert_eq!(told, [spawn, "moves", "fetch_water", "moves"]);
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
    data.maps.get_mut("town").unwrap().safe = false;
    data.game.world.view_distance = 1000.0;
    let mut town = Town::with(ten, data);
    let people = town.people().clone();
    let bolt = town
        .data
        .skills
        .values()
        .find(|s| s.range > 0.0 && s.key.contains("bolt"));
    let bolt = bolt.expect("a skill with a target").key.clone();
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
            item: "bread".into(),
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
        data.maps.get_mut("town").unwrap().spawn = stall;
        data.maps.get_mut("town").unwrap().spawn_radius = 0.0;
        if !with_people {
            data.people.clear();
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
            data.people.clear();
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
