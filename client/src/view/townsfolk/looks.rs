//! `assets/townsfolk.toml`: which model a person has, and which clip and tool show
//! an activity. The head of the file explains it.

use std::collections::HashMap;
use std::path::Path;

use anyhow::Context as _;
use serde::Deserialize;

/// The clip of everybody who does nothing in particular.
pub const IDLE: &str = "idle";
const WALK: &str = "walk";
const CARRY: &str = "carry";
const SIT: &str = "sit";
/// Who is not in the file looks like this.
const STRANGER: &str = "models/player.gltf";

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Looks {
    person: HashMap<String, Look>,
    activity: HashMap<String, Activity>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Look {
    model: String,
    scale: f32,
    stand_in: String,
    #[serde(default)]
    stand_in_scale: Option<f32>,
    #[serde(default)]
    walk: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Activity {
    clip: String,
    #[serde(default)]
    seated: Option<String>,
    #[serde(default)]
    tool: Option<String>,
}

/// The file somebody is drawn with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Chosen<'a> {
    pub model: &'a str,
    pub scale: f32,
    /// Not one of the villagers' own models.
    pub stand_in: bool,
}

impl Looks {
    pub fn load(assets: &Path) -> anyhow::Result<Self> {
        let path = assets.join("townsfolk.toml");
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("cannot read {}", path.display()))?;
        toml::from_str(&text).with_context(|| format!("cannot use {}", path.display()))
    }

    pub fn persons(&self) -> impl Iterator<Item = &str> {
        self.person.keys().map(String::as_str)
    }

    pub fn tools(&self) -> impl Iterator<Item = &str> {
        self.activity.values().filter_map(|a| a.tool.as_deref())
    }

    /// `exists`: whether there is such a file.
    pub fn model(&self, person: &str, exists: impl Fn(&str) -> bool) -> Chosen<'_> {
        let Some(look) = self.person.get(person) else {
            return Chosen {
                model: STRANGER,
                scale: 1.0,
                stand_in: true,
            };
        };
        if exists(&look.model) {
            Chosen {
                model: &look.model,
                scale: look.scale,
                stand_in: false,
            }
        } else {
            Chosen {
                model: &look.stand_in,
                scale: look.stand_in_scale.unwrap_or(look.scale),
                stand_in: true,
            }
        }
    }

    /// The clip to walk with, of those that the model `has`. `carries`: whether
    /// they have something with them on their ways.
    pub fn walk(&self, person: &str, carries: bool, has: impl Fn(&str) -> bool) -> &str {
        let own = self.person.get(person).and_then(|l| l.walk.as_deref());
        let wanted = own.unwrap_or(if carries { CARRY } else { WALK });
        first(&[wanted, WALK], has)
    }

    /// The clip that shows an activity, of those that the model `has`.
    pub fn doing(&self, doing: &str, seated: bool, has: impl Fn(&str) -> bool) -> &str {
        let activity = self.activity.get(doing);
        if seated {
            let own = activity.and_then(|a| a.seated.as_deref());
            first(&[own.unwrap_or(SIT), SIT], has)
        } else {
            first(&[activity.map_or(IDLE, |a| &a.clip)], has)
        }
    }

    /// What is in the hand while this clip shows the activity.
    pub fn tool(&self, doing: &str, clip: &str) -> Option<&str> {
        let activity = self.activity.get(doing)?;
        let shows = clip == activity.clip || activity.seated.as_deref() == Some(clip);
        activity.tool.as_deref().filter(|_| shows && clip != IDLE)
    }
}

fn first<'a>(wanted: &[&'a str], has: impl Fn(&str) -> bool) -> &'a str {
    wanted.iter().find(|clip| has(clip)).unwrap_or(&IDLE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::testing;

    const ACTIVITIES: &str = "bake carry chat chop_wood drink feed_animals fetch_water fish \
        gather guard hammer hang_fish hang_laundry inside lift_sacks light_lamp look_out \
        mend_net pitch_hay play pray read saw scrape_hide sell serve sit spin stand stir \
        sweep tar_boat tend_bees tend_fire tend_garden wash work_bellows";
    /// What the villagers' models have.
    const CLIPS: &str = "idle walk sit sit_drink talk carry work_stand work_low hammer saw \
        sweep drink pray look_out fish play";

    fn looks() -> Looks {
        Looks::load(&testing::assets()).unwrap()
    }

    fn villager(clip: &str) -> bool {
        CLIPS.split_whitespace().any(|c| c == clip)
    }

    fn player(clip: &str) -> bool {
        ["idle", "walk", "attack", "death"].contains(&clip)
    }

    #[test]
    fn everybody_has_a_look_that_exists() {
        let looks = looks();
        let there = |path: &str| testing::assets().join(path).is_file();
        for people in testing::data().people.values() {
            for person in &people.persons {
                assert!(looks.person.contains_key(&person.key), "{}", person.key);
            }
        }
        for person in looks.persons() {
            let own = looks.model(person, |_| true);
            assert!(!own.stand_in && (0.5..1.5).contains(&own.scale), "{person}");
            assert!(there(looks.model(person, |_| false).model), "{person}");
            assert!(there(looks.model(person, there).model), "{person}");
        }
        assert_eq!(looks.model("stranger", |_| true).model, STRANGER);
        let nobody = |_: &str| false;
        assert!(looks.model("pia", nobody).scale < 0.75, "a child");
        assert!(!looks.model("mouser", nobody).model.contains("player"));
    }

    #[test]
    fn every_activity_has_a_clip() {
        let looks = looks();
        for doing in ACTIVITIES.split_whitespace() {
            let activity = looks.activity.get(doing);
            let activity = activity.unwrap_or_else(|| panic!("{doing}"));
            assert!(villager(&activity.clip), "{doing}");
            assert!(activity.seated.as_deref().is_none_or(villager), "{doing}");
            assert_eq!(looks.doing(doing, false, player), IDLE, "{doing}");
            assert_eq!(looks.doing(doing, true, player), IDLE, "{doing}");
        }
        assert_eq!(looks.activity.len(), ACTIVITIES.split_whitespace().count());
        for (doing, ground, seated) in [
            ("hammer", "hammer", "sit"),
            ("drink", "drink", "sit_drink"),
            ("chat", "talk", "sit"),
            // Else they would sit in the air.
            ("sit", "idle", "sit"),
            ("juggle", "idle", "sit"),
        ] {
            assert_eq!(looks.doing(doing, false, villager), ground, "{doing}");
            assert_eq!(looks.doing(doing, true, villager), seated, "{doing}");
        }
        let sits_only = |clip: &str| clip == SIT;
        assert_eq!(looks.doing("drink", true, sits_only), "sit");
    }

    #[test]
    fn who_carries_something_walks_with_it() {
        let looks = looks();
        assert_eq!(looks.walk("porter", true, villager), "carry");
        assert_eq!(looks.walk("porter", true, player), "walk");
        assert_eq!(looks.walk("smith", false, villager), "walk");
        assert_eq!(looks.walk("watchman", true, villager), "walk");
        assert_eq!(looks.walk("smith", false, |_| false), "idle");
    }

    #[test]
    fn tools_are_held_only_while_they_are_used() {
        let looks = looks();
        let hammer = Some("models/tool_hammer.gltf");
        assert_eq!(looks.tool("hammer", "hammer"), hammer);
        assert_eq!(looks.tool("hammer", "walk"), None);
        assert_eq!(looks.tool("hammer", IDLE), None, "a model without the clip");
        assert!(looks.tool("drink", "sit_drink").is_some());
        assert_eq!(looks.tool("sell", "work_stand"), None);
    }
}
