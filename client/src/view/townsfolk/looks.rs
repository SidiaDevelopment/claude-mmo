//! Which model a person has, and which clip and tool show an activity:
//! `assets/models/townsfolk.toml`, which comes with the models. What stands in for a
//! model that does not exist is in `assets/townsfolk.toml`.

use std::collections::{HashMap, HashSet};
use std::hash::Hash;

use anyhow::Context as _;
use gamedata::GameData;
use protocol::{ActivityId, PersonId};
use serde::de::DeserializeOwned;
use serde::Deserialize;

use assets::Reader;

/// The clip of everybody who does nothing in particular.
pub const IDLE: &str = "idle";
const WALK: &str = "walk";
/// Both arms before the belly, walking.
pub const CARRY: &str = "carry";
const SIT: &str = "sit";
const SIT_DRINK: &str = "sit_drink";
/// Who is in neither file looks like this.
const STRANGER: &str = "models/player.glb";
/// Metres per second at which the feet of players and merchants do not slide.
const STAND_IN_PACE: f32 = 4.8;
/// Tools are made for adults.
const TOOL_OF_CHILD: f32 = 0.72;

/// Whether the clip is one for a seat.
pub fn is_seated(clip: &str) -> bool {
    [SIT, SIT_DRINK].contains(&clip)
}

/// The table of the models, by the keys of the data files. Fields that only their makers
/// need are not read.
#[derive(Debug, Clone, Default, Deserialize)]
struct Table {
    #[serde(default)]
    moves: HashMap<String, Cycle>,
    #[serde(default)]
    people: HashMap<String, Person>,
    #[serde(default)]
    activities: HashMap<String, Activity>,
    /// What a person carries where the activity leaves it to them, and on their ways.
    #[serde(default)]
    own_loads: HashMap<String, String>,
    /// By the same kinds as `moves`.
    #[serde(default)]
    hold: HashMap<String, Hold>,
}

/// Where a load is, from halfway between the hands, in the measures of the model.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hold {
    pub up: f32,
    /// Away from the belly.
    pub forward: f32,
    pub size: f32,
}

impl Default for Hold {
    fn default() -> Self {
        Self {
            up: 0.0,
            forward: 0.0,
            size: 1.0,
        }
    }
}

/// Two steps of the walk.
#[derive(Debug, Clone, Copy, Deserialize)]
struct Cycle {
    seconds: f32,
    metres: f32,
}

#[derive(Debug, Clone, Deserialize)]
struct Person {
    model: String,
    moves: String,
    scale: f32,
}

#[derive(Debug, Clone, Deserialize)]
struct Activity {
    clip: String,
    seated: Option<String>,
    tool: Option<String>,
    /// In both arms.
    load: Option<String>,
    /// Whether whoever has a load of their own carries that instead.
    #[serde(default)]
    own: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Additions {
    /// The activity whose blows are heard.
    anvil: String,
    stand_in: HashMap<String, StandIn>,
    walk: HashMap<String, String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct StandIn {
    model: String,
    scale: f32,
}

/// Both tables, by number. What the data files do not know is left out.
#[derive(Debug, Clone)]
pub struct Looks {
    moves: HashMap<String, Cycle>,
    hold: HashMap<String, Hold>,
    people: HashMap<PersonId, Person>,
    activities: HashMap<ActivityId, Activity>,
    own_loads: HashMap<PersonId, String>,
    stand_in: HashMap<PersonId, StandIn>,
    walk: HashMap<PersonId, String>,
    /// What somebody carries whose activity shows nothing for it.
    usual_load: Option<Activity>,
    /// Being on the way.
    pub walking: ActivityId,
    /// Hammering on an anvil: a blow is heard.
    pub anvil: Option<ActivityId>,
}

/// What somebody is drawn with.
#[derive(Debug, Clone, PartialEq)]
pub struct Chosen {
    /// Below the assets.
    pub model: String,
    pub scale: f32,
    /// Metres per second at which the feet do not slide, as large as it is drawn.
    pub pace: f32,
    /// Size of what is in the hand, compared with the rest.
    pub tools: f32,
    pub hold: Hold,
}

fn file(name: &str) -> String {
    format!("models/{name}.glb")
}

fn by_id<Id: Eq + Hash, T>(
    by_key: HashMap<String, T>,
    id_of: impl Fn(&str) -> Option<Id>,
) -> HashMap<Id, T> {
    let known = |(key, looks): (String, T)| {
        let id = id_of(&key);
        if id.is_none() {
            tracing::warn!(
                key,
                "in a table of the townsfolk's looks, but not in the data"
            );
        }
        Some((id?, looks))
    };
    by_key.into_iter().filter_map(known).collect()
}

fn read<T: DeserializeOwned>(files: &Reader, path: &str) -> anyhow::Result<T> {
    let text = files.text(path)?;
    toml::from_str(&text).with_context(|| format!("cannot use {path}"))
}

impl Looks {
    pub fn load(files: &Reader, data: &GameData) -> anyhow::Result<Self> {
        let table = "models/townsfolk.toml";
        // Without the models there is nothing that it could say.
        let table = if files.exists(table) {
            read(files, table)?
        } else {
            Table::default()
        };
        Ok(Self::of(table, read(files, "townsfolk.toml")?, data))
    }

    fn of(table: Table, additions: Additions, data: &GameData) -> Self {
        let persons = data.people.iter().flat_map(|people| &people.persons);
        let persons: HashMap<&str, PersonId> = persons.map(|p| (p.key.as_str(), p.id)).collect();
        let person = |key: &str| persons.get(key).copied();
        let activity = |key: &str| data.activities.id_of(key);
        Self {
            usual_load: table.activities.get(CARRY).cloned(),
            moves: table.moves,
            hold: table.hold,
            people: by_id(table.people, person),
            activities: by_id(table.activities, activity),
            own_loads: by_id(table.own_loads, person),
            stand_in: by_id(additions.stand_in, person),
            walk: by_id(additions.walk, person),
            walking: data.game.townsfolk.walking,
            anvil: activity(&additions.anvil),
        }
    }

    #[cfg(test)]
    pub fn persons(&self) -> HashSet<PersonId> {
        let own = self.people.keys();
        own.chain(self.stand_in.keys()).copied().collect()
    }

    /// Their files, which need not exist.
    pub fn tools(&self) -> HashSet<String> {
        let tools = self.activities.values().filter_map(|a| a.tool.as_ref());
        tools.map(|name| file(name)).collect()
    }

    /// As [`tools`](Self::tools), of what is carried.
    pub fn loads(&self) -> HashSet<String> {
        let usual = self.activities.values().filter_map(|a| a.load.as_ref());
        let loads = usual.chain(self.own_loads.values());
        loads.map(|name| file(name)).collect()
    }

    /// Those of [`Self::tools`] and [`Self::loads`] that there are.
    pub fn things(&self, exists: impl Fn(&str) -> bool) -> HashSet<String> {
        let all = self.tools().into_iter().chain(self.loads());
        all.filter(|path| exists(path)).collect()
    }

    /// `exists`: whether there is such a file. Whoever is unknown looks like a player.
    pub fn model(&self, person: PersonId, exists: impl Fn(&str) -> bool) -> Chosen {
        let own = self.people.get(&person);
        if let Some((own, model)) = own
            .map(|p| (p, file(&p.model)))
            .filter(|(_, model)| exists(model))
        {
            let cycle = self.moves.get(&own.moves);
            let pace = cycle.filter(|c| c.seconds > 0.0 && c.metres > 0.0);
            return Chosen {
                model,
                scale: own.scale,
                pace: pace.map_or(1.3, |c| c.metres / c.seconds) * own.scale,
                tools: if own.moves == "child" {
                    TOOL_OF_CHILD
                } else {
                    1.0
                },
                hold: self.hold.get(&own.moves).copied().unwrap_or_default(),
            };
        }
        let other = self.stand_in.get(&person);
        let scale = other.map_or(1.0, |o| o.scale);
        Chosen {
            model: other.map_or(STRANGER, |o| &o.model).to_owned(),
            scale,
            pace: STAND_IN_PACE * scale,
            tools: 1.0,
            hold: Hold::default(),
        }
    }

    /// The clip to walk with, of those that the model `has`. `carries`: whether
    /// they have something with them on their ways.
    pub fn walk(&self, person: PersonId, carries: bool, has: impl Fn(&str) -> bool) -> &str {
        let own = self.walk.get(&person).map(String::as_str);
        let wanted = own.unwrap_or(if carries { CARRY } else { WALK });
        first(&[wanted, WALK], has)
    }

    /// The clip that shows an activity, of those that the model `has`.
    pub fn doing(&self, doing: ActivityId, seated: bool, has: impl Fn(&str) -> bool) -> &str {
        let activity = self.activities.get(&doing);
        if seated {
            let own = activity.and_then(|a| a.seated.as_deref());
            first(&[own.unwrap_or(SIT), SIT], has)
        } else {
            // Without a seat below it they would sit in the air.
            let own = activity.map(|a| a.clip.as_str()).filter(|c| *c != SIT);
            first(&[own.unwrap_or(IDLE)], has)
        }
    }

    /// The file of what is in the hand while this clip shows the activity.
    pub fn tool(&self, doing: ActivityId, clip: &str) -> Option<String> {
        let activity = self.activities.get(&doing)?;
        let shows = clip == activity.clip || activity.seated.as_deref() == Some(clip);
        let tool = activity.tool.as_deref().filter(|_| shows && clip != IDLE);
        tool.map(file)
    }

    /// The file of what is in both arms while this clip is played: always something if
    /// the clip is `carry`, and never with another one.
    pub fn carried(&self, person: PersonId, doing: ActivityId, clip: &str) -> Option<String> {
        if clip != CARRY {
            return None;
        }
        let here = self.activities.get(&doing).filter(|a| a.load.is_some());
        // On their way they have what they would carry.
        let activity = here.or(self.usual_load.as_ref())?;
        let own = self.own_loads.get(&person).filter(|_| activity.own);
        own.or(activity.load.as_ref()).map(|name| file(name))
    }
}

fn first<'a>(wanted: &[&'a str], has: impl Fn(&str) -> bool) -> &'a str {
    wanted.iter().find(|clip| has(clip)).unwrap_or(&IDLE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::testing::{self, shared};

    /// In the form of the file that comes with the models.
    const TABLE: &str = r#"
        [moves]
        man = { seconds = 1.05, metres = 1.365 }
        child = { seconds = 0.75, metres = 0.975 }
        mouser = { seconds = 0.45, metres = 0.360 }
        [people]
        smith = { model = "folk_smith", moves = "man", scale = 1.04 }
        pia = { model = "folk_pia", moves = "child", scale = 0.95 }
        mouser = { model = "mouser", moves = "mouser", scale = 1.00 }
        [activities]
        chat = { clip = "talk", seated = "sit" }
        drink = { clip = "drink", tool = "tool_cup", seated = "sit_drink" }
        hammer = { clip = "hammer", tool = "tool_hammer" }
        inside = { clip = "" }
        sell = { clip = "talk" }
        sit = { clip = "sit" }
        carry = { clip = "carry", load = "load_crate", own = true }
        fetch_water = { clip = "carry", load = "load_bucket" }
        [own_loads]
        smith = "load_coal"
        [hold]
        child = { up = 0.0, forward = -0.01, size = 0.76 }
    "#;
    const ACTIVITIES: &str = "bake carry chat chop_wood drink feed_animals fetch_water fish \
        gather guard hammer hang_fish hang_laundry inside lift_sacks light_lamp look_out \
        mend_net pitch_hay play pray read saw scrape_hide sell serve sit spin stand stir \
        sweep tar_boat tend_bees tend_fire tend_garden wash work_bellows";
    const CLIPS: &str = "idle walk sit sit_drink talk carry work_stand work_low hammer saw \
        sweep drink pray look_out fish play";

    fn looks() -> Looks {
        let additions = read(&testing::reader(), "townsfolk.toml").unwrap();
        Looks::of(toml::from_str(TABLE).unwrap(), additions, shared())
    }

    fn who(key: &str) -> PersonId {
        shared().people["town"].persons[key].id
    }

    fn act(key: &str) -> ActivityId {
        shared().activities[key].id
    }

    fn villager(clip: &str) -> bool {
        CLIPS.split_whitespace().any(|c| c == clip)
    }

    fn player(clip: &str) -> bool {
        ["idle", "walk", "attack", "death"].contains(&clip)
    }

    #[test]
    fn the_files_have_everybody() {
        let looks = Looks::load(&testing::reader(), shared()).unwrap();
        let there = |path: &str| testing::assets().join(path).is_file();
        for people in &shared().people {
            for person in &people.persons {
                let known = looks.stand_in.contains_key(&person.id);
                assert!(known, "{}", person.key);
            }
        }
        for person in looks.persons() {
            let stand_in = looks.model(person, |_| false);
            assert!(there(&stand_in.model), "{person:?}");
            assert!(there(&looks.model(person, there).model), "{person:?}");
        }
        // It comes with the models.
        if !looks.people.is_empty() {
            for doing in ACTIVITIES.split_whitespace() {
                let activity = looks.activities.get(&act(doing));
                let activity = activity.unwrap_or_else(|| panic!("{doing}"));
                assert!(villager(&activity.clip) || activity.clip.is_empty());
                assert!(activity.seated.as_deref().is_none_or(villager), "{doing}");
            }
        }
    }

    #[test]
    fn a_model_is_used_as_soon_as_it_is_there() {
        let looks = looks();
        let smith = looks.model(who("smith"), |_| true);
        assert_eq!(smith.model, "models/folk_smith.glb");
        assert!((smith.pace - 1.3 * 1.04).abs() < 1e-3, "{}", smith.pace);
        assert!((looks.model(who("mouser"), |_| true).pace - 0.8).abs() < 1e-3);
        assert!(looks.model(who("pia"), |_| true).tools < 1.0);
        let nothing = |_: &str| false;
        assert_eq!(looks.model(who("smith"), nothing).model, STRANGER);
        assert!(looks.model(who("pia"), nothing).scale < 0.75, "a child");
        assert!(!looks.model(who("mouser"), nothing).model.contains("player"));
        assert_eq!(looks.model(PersonId(0), |_| true).model, STRANGER);
    }

    #[test]
    fn activities_have_clips() {
        let looks = looks();
        for (doing, ground, seated) in [
            ("hammer", "hammer", "sit"),
            ("drink", "drink", "sit_drink"),
            ("chat", "talk", "sit"),
            ("sit", "idle", "sit"),
            ("inside", "idle", "sit"),
        ] {
            assert_eq!(looks.doing(act(doing), false, villager), ground, "{doing}");
            assert_eq!(looks.doing(act(doing), true, villager), seated, "{doing}");
            assert_eq!(looks.doing(act(doing), false, player), IDLE, "{doing}");
            assert_eq!(looks.doing(act(doing), true, player), IDLE, "{doing}");
        }
        let unknown = ActivityId(60_000);
        assert_eq!(looks.doing(unknown, false, villager), IDLE, "just stands");
        assert_eq!(looks.doing(unknown, true, villager), "sit");
        let sits_only = |clip: &str| clip == SIT;
        assert_eq!(looks.doing(act("drink"), true, sits_only), "sit");
    }

    #[test]
    fn who_carries_something_walks_with_it() {
        let looks = looks();
        assert_eq!(looks.walk(who("porter"), true, villager), "carry");
        assert_eq!(looks.walk(who("porter"), true, player), "walk");
        assert_eq!(looks.walk(who("smith"), false, villager), "walk");
        assert_eq!(looks.walk(who("watchman"), true, villager), "walk");
        assert_eq!(looks.walk(who("smith"), false, |_| false), "idle");
    }

    #[test]
    fn whoever_shows_the_arms_for_it_has_a_load() {
        let looks = Looks::load(&testing::reader(), shared()).unwrap();
        for load in looks.loads() {
            assert!(testing::assets().join(&load).is_file(), "{load}");
        }
        for people in &shared().people {
            let doings = people.spots.iter().map(|spot| spot.doing);
            let doings = doings.chain([act("walk"), ActivityId(60_000)]);
            let doings: Vec<ActivityId> = doings.collect();
            for person in &people.persons {
                for doing in &doings {
                    let load = |clip| looks.carried(person.id, *doing, clip);
                    assert!(load(CARRY).is_some(), "{} {doing}", person.key);
                    assert_eq!(load(WALK), None);
                }
            }
        }
    }

    #[test]
    fn loads_fit_the_activity_and_the_person() {
        let looks = looks();
        let load = |person, doing| looks.carried(who(person), act(doing), CARRY).unwrap();
        assert_eq!(load("smith", "carry"), "models/load_coal.glb");
        assert_eq!(load("smith", "walk"), "models/load_coal.glb");
        assert_eq!(load("smith", "fetch_water"), "models/load_bucket.glb");
        assert_eq!(load("weaver", "carry"), "models/load_crate.glb");
        assert_eq!(load("weaver", "walk"), "models/load_crate.glb");
        assert_eq!(looks.model(who("pia"), |_| true).hold.size, 0.76);
        assert_eq!(looks.model(who("smith"), |_| true).hold, Hold::default());
    }

    #[test]
    fn tools_are_held_only_while_they_are_used() {
        let looks = looks();
        let hammer = looks.tool(act("hammer"), "hammer");
        assert_eq!(hammer.as_deref(), Some("models/tool_hammer.glb"));
        assert_eq!(looks.tool(act("hammer"), "walk"), None);
        assert_eq!(
            looks.tool(act("hammer"), IDLE),
            None,
            "a model without the clip"
        );
        assert!(looks.tool(act("drink"), "sit_drink").is_some());
        assert_eq!(looks.tool(act("sell"), "talk"), None);
    }
}
