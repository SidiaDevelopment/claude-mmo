//! What a story can refer to, with the names that people know: from the game
//! data, and from the other stories.

use gamedata::GameData;
use story::file::{Kind, Objective, StoryFile};
use story::{NodeId, StoryTitle, Titles};

/// Something of the game that is chosen from a list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Thing {
    /// As it is in the file.
    pub key: String,
    pub label: String,
    pub about: String,
}

/// What conditions can ask about a story.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoryFacts {
    pub key: String,
    pub name: String,
    pub quest: bool,
    pub stages: Vec<(NodeId, String)>,
    /// The objectives of each stage that has some.
    pub goals: Vec<Vec<Objective>>,
}

#[derive(Clone, Debug, Default)]
pub struct Facts {
    /// Persons and NPCs: whoever can be spoken to.
    pub who: Vec<Thing>,
    pub monsters: Vec<Thing>,
    pub items: Vec<Thing>,
    pub spots: Vec<Thing>,
    pub stories: Vec<StoryFacts>,
    /// The same names, for the sentences that the crate makes.
    pub titles: Titles,
}

impl StoryFacts {
    pub fn of(story: &StoryFile) -> Self {
        let stages = story.nodes.iter().filter_map(|node| match &node.kind {
            Kind::Stage { text, .. } => Some((node.id, text.clone())),
            _ => None,
        });
        Self {
            key: story.key.clone(),
            name: story.name.clone(),
            quest: story.quest.is_some(),
            stages: stages.collect(),
            goals: goals_of(story),
        }
    }
}

impl Facts {
    /// Without the stories.
    pub fn of(data: &GameData) -> Self {
        let mut who = Vec::new();
        let mut spots = Vec::new();
        for npc in data.npcs.iter() {
            let about = if npc.sells.is_empty() {
                "NPC"
            } else {
                "NPC with a shop"
            };
            who.push(thing(&npc.key, &npc.name, about));
        }
        for people in data.people.iter() {
            for person in people.persons.iter() {
                who.push(thing(&person.key, &person.name, &person.role));
            }
            let map = data.maps.by_key(&people.key);
            let map = map.map_or(people.key.as_str(), |map| map.name.as_str());
            for spot in people.spots.iter() {
                spots.push(thing(&spot.key, &spoken(&spot.key), map));
            }
        }
        let monsters = data.monsters.iter();
        let items = data.items.iter();
        let mut facts = Self {
            who,
            monsters: monsters.map(|m| thing(&m.key, &m.name, "")).collect(),
            items: items.map(|i| thing(&i.key, &i.name, "")).collect(),
            spots,
            stories: Vec::new(),
            titles: Titles::default(),
        };
        let names = |things: &[Thing]| {
            let names = things.iter().map(|t| (t.key.clone(), t.label.clone()));
            names.collect()
        };
        facts.titles.who = names(&facts.who);
        facts.titles.monsters = names(&facts.monsters);
        facts.titles.items = names(&facts.items);
        facts.titles.spots = names(&facts.spots);
        for list in [
            &mut facts.who,
            &mut facts.monsters,
            &mut facts.items,
            &mut facts.spots,
        ] {
            list.sort_by(|a, b| (&a.label, &a.key).cmp(&(&b.label, &b.key)));
        }
        facts
    }

    pub fn set_stories(&mut self, stories: Vec<StoryFacts>) {
        let titles = stories.iter().map(|story| {
            let title = StoryTitle {
                name: story.name.clone(),
                stages: story.stages.iter().cloned().collect(),
            };
            (story.key.clone(), title)
        });
        self.titles.stories = titles.collect();
        self.stories = stories;
    }

    pub fn story(&self, key: &str) -> Option<&StoryFacts> {
        self.stories.iter().find(|story| story.key == key)
    }
}

pub fn goals_of(story: &StoryFile) -> Vec<Vec<Objective>> {
    let goals = story.nodes.iter().filter_map(|node| match &node.kind {
        Kind::Stage { objectives, .. } if !objectives.is_empty() => Some(objectives.clone()),
        _ => None,
    });
    goals.collect()
}

fn thing(key: &str, label: &str, about: &str) -> Thing {
    Thing {
        key: key.to_owned(),
        label: label.to_owned(),
        about: about.to_owned(),
    }
}

/// "gate_post" as "Gate post".
fn spoken(key: &str) -> String {
    let words = key.replace('_', " ");
    let mut letters = words.chars();
    let first = letters.next().map(|c| c.to_uppercase().to_string());
    first.unwrap_or_default() + letters.as_str()
}

/// The name of something; its key if the game does not know it.
pub fn label<'a>(things: &'a [Thing], key: &'a str) -> &'a str {
    let known = things.iter().find(|thing| thing.key == key);
    known.map_or(if key.is_empty() { "nobody chosen" } else { key }, |t| {
        &t.label
    })
}

/// Those that fit what was typed, in their order.
pub fn find<'a>(things: &'a [Thing], text: &str) -> Vec<&'a Thing> {
    let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
    let fits = |thing: &&Thing| {
        let all = format!("{} {} {}", thing.label, thing.key, thing.about).to_lowercase();
        words.iter().all(|word| all.contains(word))
    };
    things.iter().filter(fits).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stories::testing::facts;

    #[test]
    fn the_things_of_the_game_are_found_by_name_and_key() {
        let facts = facts();
        assert_eq!(label(&facts.who, "guard"), "Berta Pike");
        assert_eq!(label(&facts.items, "no_such_item"), "no_such_item");
        assert_eq!(find(&facts.who, "berta")[0].key, "guard");
        assert!(find(&facts.spots, "gate post")
            .iter()
            .any(|spot| spot.key == "gate_post" && spot.label == "Gate post"));
        assert_eq!(find(&facts.monsters, "").len(), facts.monsters.len());
        let hunt = facts.story("wolves_at_the_gate").unwrap();
        assert_eq!(hunt.stages.len(), 3);
    }
}
