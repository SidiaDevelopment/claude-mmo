//! The stories in data/stories, played by a pretended character.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use gamedata::{GameData, StoryFiles};
use proptest::prelude::*;
use story::{
    walk, way_to_start, Bounds, Effect, Happened, Names, NodeId, Outcome, Phase, QuestStep,
    Sandbox, Speaker, Stories, StoryId, Talked, Waits, Weather, Who,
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

fn files() -> &'static StoryFiles {
    static FILES: OnceLock<StoryFiles> = OnceLock::new();
    FILES.get_or_init(|| GameData::load_with_story_files(folder()).unwrap().1)
}

fn names() -> &'static Names {
    &files().names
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
                Effect::Ended(Some(fault)) | Effect::Report(fault) => panic!("{fault}"),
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

    fn give(&mut self, item: &str, count: u32) -> &mut Self {
        let talked = self.who.pick_up(stories(), data().items[item].id, count);
        self.note(talked)
    }

    fn kill(&mut self, monster: &str, count: usize) -> &mut Self {
        for _ in 0..count {
            let talked = self.who.kill(stories(), data().monsters[monster].id);
            self.note(talked);
        }
        self
    }

    fn kill_wolves(&mut self, count: usize) -> &mut Self {
        self.kill("wolf", count)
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

    fn regard(&self, who: &str) -> i32 {
        self.who.regards.get(&person(who)).copied().unwrap_or(0)
    }

    fn enter(&mut self, area: &str) -> &mut Self {
        let area = names().areas[area];
        let talked = self.who.enter(stories(), area);
        self.note(talked)
    }

    fn use_object(&mut self, object: &str) -> &mut Self {
        let object = names().objects[object];
        let talked = self.who.use_object(stories(), object);
        self.note(talked)
    }

    fn pass(&mut self, seconds: u64) -> &mut Self {
        let talked = self.who.pass_time(stories(), seconds);
        self.note(talked)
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
    assert!(files.files.len() >= 6);
    for (piece, file) in files.pieces.iter().zip(&files.piece_files) {
        let path = folder().join(format!("stories/pieces/{file}.json"));
        let text = std::fs::read_to_string(path).unwrap();
        assert_eq!(piece.piece.as_ref().unwrap().to_json(), text, "{file}");
    }
    for (file, key) in files.files.iter().zip(&files.keys) {
        let text = std::fs::read_to_string(folder().join(format!("stories/{key}.json"))).unwrap();
        assert_eq!(file.story.as_ref().unwrap().to_json(), text, "{key}");
    }
}

#[test]
fn every_kind_and_condition_is_used() {
    let mut text = String::new();
    for part in ["stories", "stories/pieces"] {
        for entry in std::fs::read_dir(folder().join(part)).unwrap() {
            let path = entry.unwrap().path();
            if path.is_file() {
                text += &std::fs::read_to_string(path).unwrap();
            }
        }
    }
    for used in [
        "\"share\": true",
        "\"once\": true",
        "\"groups\"",
        "\"notes\"",
        "\"timeout\": 6",
    ] {
        assert!(text.contains(used), "{used}");
    }
    for kind in story::file::Kind::NAMES {
        assert!(text.contains(&format!("\"kind\": \"{kind}\"")), "{kind}");
    }
    for what in story::file::Question::NAMES {
        assert!(text.contains(&format!("\"what\": \"{what}\"")), "{what}");
    }
    for kind in ["kill", "collect", "talk", "reach", "use", "escort"] {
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
    p.hears("too full for what I have");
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

/// A character that has done this quest, and nothing else of it.
fn after(quests: &[&str]) -> Player {
    let mut p = Player::new();
    for key in quests {
        let id = stories().by_key(key).unwrap().id;
        for step in [QuestStep::Start, QuestStep::Finish(Outcome::Done)] {
            p.who.quests.change(stories(), id, step, 0, |_| 0).unwrap();
        }
    }
    p
}

const FLOUR: &str = "flour_for_the_baker";
const WOLVES: &str = "wolves_at_the_gate";
const PELT: &str = "the_scarred_pelt";
const MEN: &str = "the_men_behind_the_wolves";

/// From the guard to the report, with this many kills at night.
fn hunted(night: usize) -> Player {
    let story = WOLVES;
    let mut p = after(&[FLOUR]);
    p.use_object("notice_board").hears("Ask Berta Pike");
    p.who.level = 1;
    p.talk(person("guard")).hears("hardly held a sword");
    p.who.level = 3;
    p.talk(person("guard")).hears("The wolves in the Meadow");
    p.on().choose(0);
    assert!(p.use_object("notice_board").heard.is_empty());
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
        // Seen by night, but no pelt: he can bring one or take less.
        p.ask("guard", "The wolves are dead.")
            .hears("I see no pelt");
        p.on().choose(0);
        assert_eq!(p.quest(WOLVES), (Phase::Active, Some(12)));
        p.give("wolf_pelt", 1);
        p.who.bag_full = true;
        p.ask("guard", "The wolves are dead.");
        p.hears(&format!("{night} of them in the dark?")).on();
        p.hears("cannot carry any more");
        p.who.bag_full = false;
        p.ask("guard", "The wolves are dead.");
        // 20 more for each by night, but not for all eight.
        let gold = if night == 3 { 120 } else { 160 };
        p.hears(&format!("That makes {gold} gold"));
        p.on();
        assert_eq!((p.has("iron_helm"), p.who.gold, p.who.xp), (1, gold, 200));
        assert_eq!(p.regard("guard"), 20);
        assert_eq!(p.quest("wolves_at_the_gate").0, Phase::Done);
        // The next one follows, and this one never again.
        p.talk(person("guard")).hears("You have seen it too, Ann?");
    }
}

#[test]
fn wolves_hunted_by_day() {
    let mut p = hunted(3);
    p.ask("guard", "The wolves are dead.").on();
    p.choose(1);
    assert_eq!((p.has("iron_helm"), p.who.gold, p.who.xp), (0, 60, 150));

    let mut p = hunted(2);
    p.give("wolf_pelt", 5);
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
    // She remembers.
    p.ask("guard", "Is there any work for me?")
        .hears("You again, Ann?")
        .on()
        .on();
    p.choose(0);
    assert_eq!(p.quest("wolves_at_the_gate"), (Phase::Active, Some(8)));
    // The kills of the first time are forgotten.
    let story = stories().by_key("wolves_at_the_gate").unwrap().id;
    assert_eq!(p.who.vars[&(story, story::VarId(1))], 0);
}

/// Nobody speaks of a quest before what it requires is done.
#[test]
fn one_quest_after_the_other() {
    let mut p = Player::new();
    p.talk(person("guard")).hears("ask Osric Crumb").on();
    assert!(p.talk(person("captain")).heard.is_empty());
    p.ask("baker", "Do you need a hand?").on().choose(0);
    p.talk(person("guard")).hears("ask Osric Crumb");
    let offers = [
        (&[FLOUR][..], "guard", "The wolves in the Meadow"),
        (&[FLOUR, WOLVES], "guard", "You have seen it too"),
        (&[FLOUR, WOLVES, PELT], "captain", "Two waves and a hook"),
    ];
    for (done, who, says) in offers {
        after(done).talk(person(who)).hears(says);
        let before = &done[..done.len() - 1];
        let heard = after(before).talk(person(who)).heard.clone();
        assert!(!heard.iter().any(|text| text.contains(says)), "{heard:?}");
    }
}

/// To the trap in the bag. `paid`: for the woodcutter's foot.
fn trap_found(ask_why: bool, paid: bool) -> Player {
    let mut p = after(&[FLOUR, WOLVES]);
    p.who.gold = 10;
    p.talk(person("guard")).on().on().choose(0);
    assert_eq!(p.quest(PELT), (Phase::Active, Some(7)));
    p.talk(person("tanner")).hears("Then bring me one");
    p.give("wolf_pelt", 1);
    p.talk(person("tanner")).hears("Iron teeth").on();
    if ask_why {
        p.choose(0).hears("nobody looks at the road").on();
    } else {
        p.choose(1);
    }
    p.hears("Ask Hake Birch");
    // What is said is what is paid.
    let says = p.heard.concat();
    p.on();
    let paid_for_it = p.who.gold - 10;
    assert!((6..=9).contains(&paid_for_it), "{paid_for_it}");
    assert!(
        says.contains(&format!(" {paid_for_it} gold for it")),
        "{says}"
    );
    assert_eq!(p.quest(PELT), (Phase::Active, Some(15)));
    assert_eq!(p.has("wolf_pelt"), 0);
    p.talk(person("woodcutter")).hears("stepped into one").on();
    if paid {
        p.choose(1).hears("purse too fine").on();
    } else {
        p.choose(0);
    }
    p.hears("There is a mark on the iron").on();
    assert_eq!(p.quest(PELT), (Phase::Active, Some(26)));
    assert_eq!(p.has("broken_trap"), 1);
    p
}

#[test]
fn the_scarred_pelt() {
    // (asked why, paid, has a purse) and whether it is worth more.
    for (why, paid, purse, more) in [
        (false, false, false, false),
        (true, false, false, false),
        (true, true, false, true),
        (false, false, true, true),
    ] {
        let mut p = trap_found(why, paid);
        if purse {
            p.give("stolen_coin_purse", 1);
        }
        let gold = p.who.gold;
        let says = if more {
            "So there are men"
        } else {
            "Iron, and a mark"
        };
        p.talk(person("guard")).hears(says).on();
        assert_eq!(p.quest(PELT).0, Phase::Done);
        assert_eq!(p.who.gold - gold, if more { 90 } else { 50 });
        assert_eq!(p.has("broken_trap"), 0);
        p.talk(person("guard"))
            .hears("Captain Aldous knows them all");
    }
    let mut p = trap_found(false, false);
    let trap = data().items["broken_trap"].id;
    p.who.drop_items(stories(), trap, 1);
    assert!(!p
        .talk(person("guard"))
        .heard
        .iter()
        .any(|t| t.contains("mark")));
    p.talk(person("woodcutter"))
        .hears("there was a second one")
        .on();
    // To somebody who paid for his foot he is kinder.
    let mut paid = trap_found(false, true);
    paid.who.drop_items(stories(), trap, 1);
    paid.talk(person("woodcutter")).hears("thinks of my foot");
    assert_eq!(p.has("broken_trap"), 1);
    assert!(p.talk(person("woodcutter")).heard.is_empty());
}

#[test]
fn the_men_behind_the_wolves() {
    for greyfang in [false, true] {
        let mut p = after(&[FLOUR, WOLVES, PELT]);
        p.talk(person("captain")).on().on().choose(1);
        p.hears("Five of them fewer").on().choose(0);
        assert_eq!(p.quest(MEN), (Phase::Active, Some(59)));
        p.talk(person("captain"))
            .hears("They camp to the right of the road");
        p.enter("crew_camp").hears("runs to the signal fire");
        assert_eq!(p.quest(MEN), (Phase::Active, Some(61)));
        if greyfang {
            p.pass(89).use_object("signal_fire");
            p.hears("Nobody will be warned");
        } else {
            p.pass(90).hears("The fire burns");
            assert!(p.use_object("signal_fire").heard.is_empty());
        }
        assert_eq!(p.regard("captain"), if greyfang { 10 } else { 0 });
        assert_eq!(p.quest(MEN), (Phase::Active, Some(8)));
        p.talk(person("captain"))
            .hears("They camp to the right of the road");
        p.enter("greyfangs_den").hears("a broken chain");
        assert!(p.pass(3).heard.is_empty());
        p.pass(1).hears("A howl");
        p.kill("bandit", 3);
        p.talk(person("captain")).hears("running already");
        if greyfang {
            p.kill("alpha_wolf", 1).hears("iron collar");
            assert!(p.kill("alpha_wolf", 1).heard.is_empty());
            assert!(p.enter("greyfangs_den").heard.is_empty());
        }
        p.give("stolen_coin_purse", 2);
        p.kill("bandit", 2).hears("The crew is beaten");
        assert_eq!(p.quest(MEN), (Phase::Active, Some(10)));
        let purse = data().items["stolen_coin_purse"].id;
        p.who.drop_items(stories(), purse, 1);
        p.talk(person("clerk")).hears("Two were reported stolen");
        p.give("stolen_coin_purse", 1);
        p.who.busy = !greyfang;
        p.talk(person("clerk")).hears("one with the seal").on();
        p.hears("Come with me, Ann.").on();
        assert_eq!(p.quest(MEN), (Phase::Active, Some(67)));
        let clerk = data().people["town"].persons["clerk"].id;
        if greyfang {
            let lost = p.who.lose(stories(), clerk);
            p.note(lost).hears("You have lost Emmerich Quill");
            assert_eq!(p.quest(MEN), (Phase::Active, Some(70)));
            p.talk(person("clerk")).hears("walks with you again");
        } else {
            // With somebody else; he can be asked again.
            assert_eq!(p.who.escorts, []);
            p.who.busy = false;
            p.talk(person("clerk"));
        }
        assert_eq!(p.who.escorts.len(), 1);
        let there = p.who.arrive(stories(), clerk);
        p.note(there).hears("safe at the quay");
        assert_eq!(p.quest(MEN), (Phase::Active, Some(21)));
        assert_eq!((p.has("stolen_coin_purse"), p.who.xp), (0, 60));
        let (says, ring, gold) = if greyfang {
            ("And Greyfang too?", 1, 200)
        } else {
            ("the big grey wolf is still out there", 0, 150)
        };
        p.talk(person("captain")).hears(says).on();
        assert_eq!((p.has("iron_sword"), p.has("ruby_ring")), (1, ring));
        assert_eq!((p.quest(MEN).0, p.who.gold), (Phase::Done, gold));
        p.talk(person("captain")).hears("As a harbour at noon");
        p.ask("guard", "How is it at the gate?")
            .hears("I have slept two nights");
        p.who.regards.insert(person("guard"), 20);
        p.ask("guard", "How is it at the gate?")
            .hears("mine is open");
    }
}

/// Whoever is near when somebody in the party begins the hunt for the crew
/// can join, if the captain would have asked them as well.
#[test]
fn the_party_can_join() {
    let mut p = after(&[FLOUR, WOLVES, PELT]);
    p.talk(person("captain")).on().on().choose(0);
    let [offer] = p.who.shared[..] else {
        panic!("{:?}", p.who.shared);
    };
    let mut friend = after(&[FLOUR, WOLVES, PELT]);
    assert!(friend.who.join(stories(), offer).is_some());
    assert_eq!(friend.quest(MEN), (Phase::Active, Some(59)));
    assert!(after(&[FLOUR, WOLVES]).who.join(stories(), offer).is_none());
}

/// Every way that there is, and nothing found.
#[test]
fn the_walk_finds_nothing_wrong() {
    for story in stories().iter() {
        let world = &files().world;
        let walked = walk(stories(), world, story.id, Bounds::default()).unwrap();
        let findings = walked.findings.iter();
        let findings: Vec<_> = findings
            .map(|f| f.words(names(), &files().titles))
            .collect();
        assert!(
            findings.is_empty() && !walked.stopped,
            "{}: {findings:?}",
            story.key
        );
        assert!(walked.states < 2_000, "{}: {}", story.key, walked.states);
        assert_eq!(
            walked.done.is_some(),
            story.quest.is_some(),
            "{}",
            story.key
        );
    }
    let men = stories().by_key(MEN).unwrap().id;
    let way = way_to_start(stories(), &files().world, men, Bounds::default()).unwrap();
    let mut p = Player::new();
    p.who = Sandbox::default();
    for step in &way {
        let talked = p.who.step(stories(), step);
        p.note(talked);
    }
    for quest in [FLOUR, WOLVES, PELT] {
        assert_eq!(p.quest(quest).0, Phase::Done, "{quest}");
    }
    p.talk(person("captain")).hears("Two waves and a hook");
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
    p.who = after(&[FLOUR]).who;
    p.ask("guard", "").on().choose(0);
    p.talk(merchant)
        .hears("after the wolves")
        .on()
        .hears("shop 1");
    assert_eq!(p.who.talk, None);
}

/// One thing a player can do, or that happens around them.
fn act(p: &mut Player, action: u32) {
    let number = action / 18;
    let one_of = |count: usize| number as usize % count.max(1);
    let people = [
        "baker",
        "miller",
        "guard",
        "watchman",
        "tanner",
        "woodcutter",
        "captain",
        "clerk",
    ];
    match (
        action % 18,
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
            let monster = match one_of(12) {
                0..=4 => "wolf",
                5..=10 => "bandit",
                _ => "alpha_wolf",
            };
            p.kill(monster, 1 + number as usize / 12 % 4);
        }
        (10, _) => {
            p.give(["wolf_pelt", "stolen_coin_purse"][one_of(2)], 1);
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
        (15, _) => match one_of(8) {
            0 => {
                p.enter("crew_camp");
            }
            1 => {
                p.enter("greyfangs_den");
            }
            2 => {
                p.use_object("signal_fire");
            }
            3 => {
                p.use_object("notice_board");
            }
            4 => {
                p.pass([3, 100][number as usize / 8 % 2]);
            }
            5 => p.who.busy = !p.who.busy,
            6 => {
                let clerk = data().people["town"].persons["clerk"].id;
                let talked = p.who.lose(stories(), clerk);
                p.note(talked);
            }
            _ => {
                let talked = p.who.log_out(stories());
                p.note(talked);
            }
        },
        (16, _) => {
            let clerk = data().people["town"].persons["clerk"].id;
            let talked = p.who.arrive(stories(), clerk);
            p.note(talked);
        }
        _ => {
            let items = [
                "flour_sack",
                "wolf_pelt",
                "broken_trap",
                "stolen_coin_purse",
            ];
            let item = data().items[items[one_of(4)]].id;
            let talked = p.who.drop_items(stories(), item, u32::MAX);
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
    assert!(p.has("iron_helm") <= 1 && p.has("iron_sword") <= 1 && p.has("ruby_ring") <= 1);
    assert!(p.has("health_potion") <= 5 && p.has("broken_trap") <= 1);
    let done = |story: &str| p.quest(story).0 == Phase::Done;
    let paid = |story: &str, least: u64, most: u64| {
        if done(story) {
            (least, most)
        } else {
            (0, 0)
        }
    };
    // What the last two pay and cost on the way: 6 to 9 for the pelt, 10 for the
    // foot of the woodcutter.
    let begun = p.quest(PELT).0 != Phase::None;
    let way = if begun { (-10, 9) } else { (0, 0) };
    let all = [
        paid(FLOUR, 40, 40),
        paid(WOLVES, 60, 160),
        paid(PELT, 50, 90),
        paid(MEN, 150, 250),
    ];
    let least = all.iter().map(|(least, _)| *least as i64).sum::<i64>() + way.0;
    let most = all.iter().map(|(_, most)| *most as i64).sum::<i64>() + way.1;
    let gold = p.who.gold as i64;
    assert!((least..=most).contains(&gold), "{least} {gold} {most}");
    // Never one before the other.
    let order = [FLOUR, WOLVES, PELT, MEN];
    for pair in order.windows(2) {
        assert!(p.quest(pair[1]).0 == Phase::None || done(pair[0]));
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
    let (_, files) = GameData::load_with_story_files(folder()).unwrap();
    let all: BTreeSet<(StoryId, NodeId)> = stories()
        .iter()
        .flat_map(|story| story.node_ids().map(|node| (story.id, node)))
        .filter(|(story, node)| {
            // Value boxes are asked, not visited.
            let is = files.files.iter().filter_map(|file| file.story.as_ref());
            let mut is = is.filter(|file| file.id == *story);
            let node = is.next().and_then(|file| file.node(*node));
            node.is_some_and(|node| !node.kind.is_value())
        })
        .collect();
    let mut visited = BTreeSet::new();
    let mut random = 1u32;
    for seed in 0..200 {
        let mut p = Player::new();
        p.who.seed = seed;
        for _ in 0..4000 {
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
