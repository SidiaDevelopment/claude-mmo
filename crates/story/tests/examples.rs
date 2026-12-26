//! The stories in data/stories, played by a pretended character.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use gamedata::GameData;
use proptest::prelude::*;
use story::{
    Effect, Happened, NodeId, Phase, Sandbox, Speaker, Stories, StoryId, Talked, Waits, Weather,
    Who,
};

fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data")
}

fn data() -> &'static GameData {
    static DATA: OnceLock<GameData> = OnceLock::new();
    DATA.get_or_init(|| GameData::load(folder()).unwrap())
}

fn stories() -> &'static Stories {
    &data().stories
}

fn person(key: &str) -> Who {
    Who::Person(data().people["town"].persons[key].id)
}

/// Where the player is, with everything that was said and shown.
struct Player {
    who: Sandbox,
    visited: BTreeSet<(StoryId, NodeId)>,
    /// The texts of the last action.
    heard: Vec<String>,
    topics: Vec<story::Topic>,
    last: Option<Who>,
}

impl Player {
    fn new() -> Self {
        let who = Sandbox {
            player: "Ann".into(),
            level: 3,
            ..Sandbox::default()
        };
        Self {
            who,
            visited: BTreeSet::new(),
            heard: Vec::new(),
            topics: Vec::new(),
            last: None,
        }
    }

    fn note(&mut self, talked: Talked) -> &mut Self {
        self.heard.clear();
        for turn in &talked.turns {
            let nodes = turn.visited.iter().map(|node| (turn.story, *node));
            self.visited.extend(nodes);
        }
        for effect in talked.effects() {
            match effect {
                Effect::Line { text, .. } | Effect::Notify(text) => self.heard.push(text.clone()),
                Effect::Options(options) => {
                    self.heard.extend(options.iter().map(|o| o.text.clone()));
                }
                Effect::OpenShop(npc) => self.heard.push(format!("shop {npc}")),
                Effect::Ended(Some(fault)) => panic!("{fault}"),
                _ => {}
            }
        }
        self.topics = talked.topics;
        self
    }

    fn talk(&mut self, who: Who) -> &mut Self {
        self.last = Some(who);
        let talked = self.who.talk(stories(), who);
        self.note(talked)
    }

    /// Speaks to somebody about a topic, whether or not there are others.
    fn ask(&mut self, who: &str, topic: &str) -> &mut Self {
        let who = person(who);
        self.talk(who);
        if let Some(topic) = self.topics.iter().find(|t| t.text == topic) {
            let talked = self.who.begin(stories(), topic.entry, who);
            self.note(talked);
        }
        self
    }

    fn on(&mut self) -> &mut Self {
        let talked = self.who.answer(stories(), Happened::Continued).unwrap();
        self.note(talked)
    }

    fn choose(&mut self, option: u8) -> &mut Self {
        let talked = self.who.answer(stories(), Happened::Chosen(option));
        self.note(talked.unwrap())
    }

    fn kill_wolves(&mut self, count: usize) -> &mut Self {
        for _ in 0..count {
            let talked = self.who.kill(stories(), data().monsters["wolf"].id);
            self.note(talked);
        }
        self
    }

    #[track_caller]
    fn hears(&mut self, part: &str) -> &mut Self {
        let found = self.heard.iter().any(|text| text.contains(part));
        assert!(found, "{part}: {:?}", self.heard);
        self
    }

    fn quest(&self, story: &str) -> (Phase, Option<u16>) {
        let id = stories().by_key(story).unwrap().id;
        let status = self.who.quests.status(stories(), id);
        (status.phase, status.stage.map(|s| s.0))
    }

    fn has(&self, item: &str) -> u32 {
        self.who.carried(data().items[item].id)
    }
}

/// The editor writes files like this: opening and saving one changes nothing.
#[test]
fn the_files_are_as_the_editor_writes_them() {
    let (_, files) = GameData::load_with_story_files(folder()).unwrap();
    assert_eq!(files.problems(), []);
    assert!(files.files.len() >= 4);
    for (file, key) in files.files.iter().zip(&files.keys) {
        let text = std::fs::read_to_string(folder().join(format!("stories/{key}.json"))).unwrap();
        assert_eq!(file.story.as_ref().unwrap().to_json(), text, "{key}");
    }
}

#[test]
fn every_kind_and_condition_is_used() {
    let mut text = String::new();
    for entry in std::fs::read_dir(folder().join("stories")).unwrap() {
        text += &std::fs::read_to_string(entry.unwrap().path()).unwrap();
    }
    for kind in story::file::Kind::NAMES {
        assert!(text.contains(&format!("\"kind\": \"{kind}\"")), "{kind}");
    }
    for what in [
        "hour",
        "weather",
        "level",
        "gold",
        "item",
        "var",
        "quest",
        "stage",
        "stage_ready",
        "chance",
    ] {
        assert!(text.contains(&format!("\"what\": \"{what}\"")), "{what}");
    }
    for kind in ["kill", "collect", "talk", "reach"] {
        assert!(text.contains(&format!("\"kind\": \"{kind}\"")), "{kind}");
    }
}

#[test]
fn the_baker_greets_by_hour_and_weather() {
    let mut p = Player::new();
    let topic = "Something else.";
    p.ask("baker", topic).hears("A new face!");
    p.on().hears("Ann. Pleased to meet you.");
    p.on().hears("welcome to Stonebridge, Ann");
    p.on();
    assert_eq!(p.who.talk, None);
    // He remembers.
    p.who.hour = 7;
    p.ask("baker", topic).hears("up early");
    p.who.hour = 14;
    p.ask("baker", topic).hears("before noon");
    for weather in [Weather::Rain, Weather::HeavyRain] {
        p.who.weather = weather;
        p.ask("baker", topic).hears("Come under the roof");
    }
    p.who.weather = Weather::Storm;
    let talked = p.who.talk(stories(), person("baker"));
    let begun = p.who.begin(
        stories(),
        talked.topics.last().unwrap().entry,
        person("baker"),
    );
    let narrated = |e: &Effect| {
        matches!(
            e,
            Effect::Line {
                speaker: Speaker::Narrator,
                ..
            }
        )
    };
    assert!(begun.effects().any(narrated));
    p.on().hears("no weather for buying bread");
    p.who.weather = Weather::Mist;
    p.who.hour = 10;
    let mut greetings = BTreeSet::new();
    for _ in 0..50 {
        greetings.extend(p.ask("baker", topic).heard.clone());
    }
    assert_eq!(greetings.len(), 2, "{greetings:?}");
}

#[test]
fn flour_for_the_baker() {
    let story = "flour_for_the_baker";
    let mut p = Player::new();
    p.ask("baker", "Do you need a hand?")
        .hears("two sacks of flour");
    p.on().hears("What is in it for me?");
    p.choose(1).hears("Forty gold");
    p.on().choose(2);
    assert_eq!(p.quest(story), (Phase::None, None));
    // The miller knows of nothing yet.
    assert!(p.talk(person("miller")).heard.is_empty());

    p.ask("baker", "Do you need a hand?").on().choose(0);
    assert_eq!(p.quest(story), (Phase::Active, Some(6)));
    p.ask("baker", "About the flour...")
        .hears("other side of the stream");

    p.who.bag_full = true;
    p.talk(person("miller")).on().hears("Make some room");
    assert_eq!(p.quest(story), (Phase::Active, Some(6)));
    p.who.bag_full = false;
    p.talk(person("miller")).hears("About time").on();
    // The stage goes on by itself while the miller is still talking.
    p.hears("Mind your back").hears("Osric is waiting");
    assert_eq!(p.has("flour_sack"), 2);
    assert_eq!(p.quest(story), (Phase::Active, Some(8)));
    p.on();
    assert!(p.talk(person("miller")).heard.is_empty());

    // Lost: there are others.
    let flour = data().items["flour_sack"].id;
    p.who.drop_items(stories(), flour, 2);
    p.ask("baker", "I have your flour.")
        .hears("I see no two sacks");
    p.talk(person("miller")).on();
    p.who.bag_full = true;
    p.ask("baker", "I have your flour.").hears("dry ones").on();
    p.hears("too full for my potions");
    assert_eq!((p.has("flour_sack"), p.who.gold), (2, 0));
    p.who.bag_full = false;
    p.ask("baker", "I have your flour.").on();
    let after = (
        p.has("flour_sack"),
        p.has("health_potion"),
        p.who.gold,
        p.who.xp,
    );
    assert_eq!(after, (0, 3, 40, 80));
    assert_eq!(p.quest(story), (Phase::Done, None));

    // Once and never again.
    p.talk(person("baker"));
    let topics: Vec<_> = p.topics.iter().map(|t| t.text.as_str()).collect();
    assert_eq!(topics, ["How is the bread?", "Something else."]);
    p.ask("baker", "How is the bread?")
        .hears("Better than ever");
}

/// From the guard to the report, with this many kills at night.
fn hunted(night: usize) -> Player {
    let story = "wolves_at_the_gate";
    let mut p = Player::new();
    p.talk(person("guard")).hears("The wolves in the Meadow");
    p.on().choose(0);
    assert_eq!(p.quest(story), (Phase::Active, Some(8)));
    // Before the watchman was asked no kill counts.
    p.kill_wolves(1);
    p.talk(person("watchman"));
    p.hears("Hunt the wolves").hears("Between nine and five");
    p.on().hears("Then that is when I will go.").on();
    assert_eq!(p.quest(story), (Phase::Active, Some(10)));
    p.who.hour = 23;
    p.kill_wolves(night / 2);
    p.who.hour = 4;
    p.kill_wolves(night - night / 2);
    p.who.hour = 12;
    p.kill_wolves(8 - night).hears("The pack is broken.");
    assert_eq!(p.quest(story), (Phase::Active, Some(12)));
    p.ask("guard", "The hunt is over.").hears("at the gate");
    let post = data().people["town"].spots["gate_post"].id;
    let reached = p.who.reach(stories(), post);
    p.note(reached).hears("Report to Berta");
    p
}

#[test]
fn wolves_hunted_at_night() {
    // The third by night is the last one of all: it counts before the stage
    // is over.
    for night in [3, 8] {
        let mut p = hunted(night);
        p.who.bag_full = true;
        p.ask("guard", "The wolves are dead.");
        p.hears(&format!("{night} of them in the dark?")).on();
        p.hears("cannot carry any more");
        p.who.bag_full = false;
        p.ask("guard", "The wolves are dead.").on();
        assert_eq!((p.has("iron_helm"), p.who.gold, p.who.xp), (1, 120, 200));
        assert_eq!(p.quest("wolves_at_the_gate").0, Phase::Done);
        assert!(p.talk(person("guard")).heard.is_empty());
    }
}

#[test]
fn wolves_hunted_by_day() {
    let mut p = hunted(2);
    p.ask("guard", "The wolves are dead.")
        .hears("Good work, Ann.");
    p.on();
    assert_eq!((p.has("iron_helm"), p.who.gold, p.who.xp), (0, 60, 150));
    assert_eq!(p.quest("wolves_at_the_gate").0, Phase::Done);
}

#[test]
fn a_hunt_that_is_given_up_can_begin_again() {
    let mut p = hunted(5);
    p.ask("guard", "I am giving up the hunt.").choose(1);
    assert_eq!(p.quest("wolves_at_the_gate").0, Phase::Active);
    p.ask("guard", "I am giving up the hunt.").choose(0);
    assert_eq!(p.quest("wolves_at_the_gate").0, Phase::Failed);
    p.who.level = 1;
    p.talk(person("guard"))
        .hears("hardly held a sword")
        .on()
        .on();
    p.choose(0);
    assert_eq!(p.quest("wolves_at_the_gate"), (Phase::Active, Some(8)));
    // The kills of the first time are forgotten.
    let story = stories().by_key("wolves_at_the_gate").unwrap().id;
    assert_eq!(p.who.vars[&(story, story::VarId(1))], 0);
}

#[test]
fn the_merchant_still_has_her_shop() {
    let merchant = Who::Npc(data().npcs["merchant"].id);
    let mut p = Player::new();
    p.talk(merchant).hears("Looking costs nothing");
    p.on().hears("shop 1");
    p.who.gold = 100;
    p.talk(merchant)
        .hears("Good day, Ann!")
        .on()
        .hears("shop 1");
    p.who.hour = 21;
    p.talk(merchant).hears("still here").on().hears("shop 1");
    p.ask("guard", "").on().choose(0);
    p.talk(merchant)
        .hears("after the wolves")
        .on()
        .hears("shop 1");
    assert_eq!(p.who.talk, None);
}

/// One thing a player can do, or that happens around them.
fn act(p: &mut Player, action: u32) {
    let number = action / 16;
    let one_of = |count: usize| number as usize % count.max(1);
    let people = ["baker", "miller", "guard", "watchman"];
    match (
        action % 16,
        p.who.talk.as_ref().map(|run| run.waits.clone()),
    ) {
        (0..=8, Some(Waits::Continue)) => {
            p.on();
        }
        (0..=8, Some(Waits::Choice(shown))) => {
            p.choose(shown[one_of(shown.len())]);
        }
        (0..=5, _) if !p.topics.is_empty() => {
            let entry = p.topics[one_of(p.topics.len())].entry;
            let talked = p.who.begin(stories(), entry, p.last.unwrap());
            p.note(talked);
        }
        (0..=5, _) => {
            p.talk(person(people[one_of(people.len())]));
        }
        (6, _) => {
            p.talk(Who::Npc(data().npcs["merchant"].id));
        }
        (7..=9, _) => {
            p.kill_wolves(1 + one_of(4));
        }
        (10, _) => {
            let pelt = data().items["wolf_pelt"].id;
            let talked = p.who.pick_up(stories(), pelt, 1);
            p.note(talked);
        }
        (11, _) => {
            let post = data().people["town"].spots["gate_post"].id;
            let talked = p.who.reach(stories(), post);
            p.note(talked);
        }
        (12, _) => p.who.hour = one_of(24) as u8,
        (13, _) => {
            let all = [
                Weather::Clear,
                Weather::Rain,
                Weather::HeavyRain,
                Weather::Storm,
            ];
            p.who.weather = all[one_of(all.len())];
        }
        (14, _) => {
            p.who.bag_full = !p.who.bag_full;
            p.who.level = 1 + one_of(3) as u32;
        }
        _ => {
            let flour = data().items["flour_sack"].id;
            let talked = p.who.drop_items(stories(), flour, 1);
            p.note(talked);
        }
    }
}

/// Everything that has to be true after any action.
fn is_sound(p: &Player) {
    if let Some(run) = &p.who.talk {
        assert!(matches!(run.waits, Waits::Continue | Waits::Choice(_)));
    }
    // Each reward at most once: there is no other source of these.
    assert!(p.has("iron_helm") <= 1 && p.has("health_potion") <= 3);
    let flour = u64::from(p.quest("flour_for_the_baker").0 == Phase::Done) * 40;
    let wolves = p.who.gold - flour;
    match p.quest("wolves_at_the_gate").0 {
        Phase::Done => assert!(wolves == 60 || wolves == 120),
        _ => assert_eq!(wolves, 0),
    }
}

proptest! {
    /// No way through the stories ends in a fault (`note` panics at one) or
    /// anywhere but at the end or where the player has to act.
    #[test]
    fn random_walks(seed: u64, actions in prop::collection::vec(any::<u32>(), 1..300)) {
        let mut p = Player::new();
        p.who.seed = seed;
        for action in actions {
            act(&mut p, action);
            is_sound(&p);
        }
    }
}

/// Long enough to have been everywhere: no node is there for nothing.
#[test]
fn walks_reach_every_node() {
    let all: BTreeSet<(StoryId, NodeId)> = stories()
        .iter()
        .flat_map(|story| story.node_ids().map(|node| (story.id, node)))
        .collect();
    let mut visited = BTreeSet::new();
    let mut random = 1u32;
    for seed in 0..200 {
        let mut p = Player::new();
        p.who.seed = seed;
        for _ in 0..500 {
            // Numerical Recipes' generator; its high bits are the good ones.
            random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            act(&mut p, random >> 8);
            is_sound(&p);
        }
        visited.extend(p.visited);
    }
    let never: Vec<_> = all.difference(&visited).collect();
    assert!(never.is_empty(), "{never:?}");
}
