//! The storylines: which quests belong together, in which order, and which
//! must be done before others. To look at, and to change.
//!
//! What changes something returns new [`QuestInfo`]s instead of touching the
//! stories, so that the caller can put them into its own history of changes.

use std::collections::{BTreeMap, BTreeSet};

use ids::StoryId;

use crate::compile::circle;
use crate::file::{Kind, QuestInfo, StoryFile};
use crate::{outline, Does, NodeId, Outcome, Titles, Words, MAX_PARTS};

/// See [`overview`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Overview {
    /// By name.
    pub lines: Vec<Questline>,
    /// Quests without a line, by id.
    pub single: Vec<QuestCard>,
    /// Stories that are only talk, by the name of the person. A story with
    /// several persons is there for each.
    pub talk: Vec<Talker>,
    /// Which quest must be done before which other, in all lines.
    pub arrows: Vec<Arrow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Questline {
    pub name: String,
    /// By `order`, then by id.
    pub quests: Vec<QuestCard>,
}

/// Keys of stories. `from` has to be done before `to` can begin.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Arrow {
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestCard {
    pub id: StoryId,
    pub key: String,
    pub name: String,
    pub order: u32,
    /// 0: not said.
    pub level: u32,
    pub repeatable: bool,
    /// Who offers it: key and name.
    pub givers: Vec<(String, String)>,
    /// Keys, as in the file.
    pub requires: Vec<String>,
    /// In the order in which they come.
    pub stages: Vec<StageShort>,
    /// What is given where the quest is done. Several are alternatives, or
    /// come one after the other.
    pub rewards: Vec<Reward>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageShort {
    pub node: NodeId,
    /// Its objectives, or what the quest log says if it has none.
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reward {
    /// The `exchange`.
    pub node: NodeId,
    /// "1 Iron Helm, gold: 60 + 20 x "helped", 200 experience"
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Talker {
    pub key: String,
    pub name: String,
    /// Key and name of each.
    pub stories: Vec<(String, String)>,
}

/// All stories as storylines.
pub fn overview<'a>(stories: impl IntoIterator<Item = &'a StoryFile>, titles: &Titles) -> Overview {
    let mut stories: Vec<&StoryFile> = stories.into_iter().collect();
    stories.sort_by_key(|story| story.id);
    let mut overview = Overview::default();
    let mut lines: BTreeMap<&str, Vec<QuestCard>> = BTreeMap::new();
    let mut talk: BTreeMap<(String, String), Vec<(String, String)>> = BTreeMap::new();
    for story in stories {
        let Some(quest) = &story.quest else {
            for who in talkers(story) {
                let known = (title(titles, &who), who);
                let stories = talk.entry(known).or_default();
                stories.push((story.key.clone(), story.name.clone()));
            }
            continue;
        };
        let arrows = quest.requires.iter().map(|from| Arrow {
            from: from.clone(),
            to: story.key.clone(),
        });
        overview.arrows.extend(arrows);
        let card = card(story, quest, titles);
        match quest.line.trim() {
            "" => overview.single.push(card),
            line => lines.entry(line).or_default().push(card),
        }
    }
    let lines = lines.into_iter().map(|(name, mut quests)| {
        quests.sort_by_key(|quest| (quest.order, quest.id));
        let name = name.to_owned();
        Questline { name, quests }
    });
    overview.lines = lines.collect();
    let talk = talk.into_iter();
    let talk = talk.map(|((name, key), stories)| Talker { key, name, stories });
    overview.talk = talk.collect();
    overview.arrows.sort();
    overview
}

fn title(titles: &Titles, who: &str) -> String {
    titles.who.get(who).map_or(who, String::as_str).to_owned()
}

fn talkers(story: &StoryFile) -> BTreeSet<String> {
    let who = story.nodes.iter().filter_map(|node| match &node.kind {
        Kind::Talk { who, .. } => story.key_in(who).map(str::to_owned),
        _ => None,
    });
    who.collect()
}

fn card(story: &StoryFile, quest: &QuestInfo, titles: &Titles) -> QuestCard {
    let outline = outline(story, titles);
    let mut givers = Vec::new();
    for who in outline.offers().filter_map(|part| part.who.as_ref()) {
        let giver = (who.clone(), title(titles, who));
        if !givers.contains(&giver) {
            givers.push(giver);
        }
    }
    let stages = outline.stages.iter().map(|stage| StageShort {
        node: stage.node,
        text: if stage.objectives.is_empty() {
            stage.text.clone()
        } else {
            stage.objectives.join(", ")
        },
    });
    QuestCard {
        id: story.id,
        key: story.key.clone(),
        name: story.name.clone(),
        order: quest.order,
        level: quest.level,
        repeatable: quest.repeatable,
        givers,
        requires: quest.requires.clone(),
        stages: stages.collect(),
        rewards: rewards(story, &outline, titles),
    }
}

/// What is given by exchanges from which the quest can be done without
/// anything else that is given, and without another stage.
pub(crate) fn rewards(story: &StoryFile, outline: &crate::Outline, titles: &Titles) -> Vec<Reward> {
    let words = Words::new(story, titles);
    let is_last = |exchange: NodeId| {
        let (mut open, mut seen) = (vec![exchange], BTreeSet::new());
        while let Some(id) = open.pop() {
            let Some(node) = words.node(id).filter(|_| seen.insert(id)) else {
                continue;
            };
            match &node.kind {
                Kind::Finish {
                    outcome: Outcome::Done,
                } => return true,
                Kind::Stage { .. } => {}
                // Not over `failed`: then nothing was given.
                Kind::Exchange { ok, .. } => open.extend(ok),
                kind => open.extend(kind.leads_to()),
            }
        }
        false
    };
    let parts = outline.before.iter().chain(&outline.any_time);
    let parts = parts.chain(outline.stages.iter().flat_map(|stage| &stage.parts));
    let done = outline.stages.iter().flat_map(|stage| &stage.done);
    let deeds = parts.flat_map(|part| &part.deeds).chain(done);
    let mut rewards: Vec<Reward> = Vec::new();
    for deed in deeds.filter(|deed| deed.does == Does::Give) {
        let is_new = rewards.iter().all(|reward| reward.node != deed.node);
        if is_new && is_last(deed.node) {
            let text = deed.text.trim_start_matches("Gives ").to_owned();
            let node = deed.node;
            rewards.push(Reward { node, text });
        }
    }
    rewards.sort_by_key(|reward| reward.node);
    rewards
}

// ------------------------------------------------------------- changing ---

/// The new `quest` of the story with this key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub key: String,
    pub quest: QuestInfo,
}

/// Why a change is not made, in words for whoever asked for it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refused {
    #[error("There is no quest \"{0}\".")]
    NoQuest(String),
    #[error("A quest cannot require itself.")]
    Itself,
    #[error("That would be a circle, and none of these quests could ever begin: {}.", .0.join(" requires "))]
    Circle(Vec<String>),
    #[error("A quest can require at most {MAX_PARTS} others.")]
    TooMany,
    #[error("A storyline needs a name.")]
    NoName,
    #[error("There is no storyline \"{0}\".")]
    NoLine(String),
    #[error("There is a storyline \"{0}\" already.")]
    LineExists(String),
}

type Quests<'a> = BTreeMap<&'a str, (StoryId, &'a QuestInfo)>;

fn quests<'a>(stories: impl IntoIterator<Item = &'a StoryFile>) -> Quests<'a> {
    let quests = stories.into_iter().filter_map(|story| {
        let quest = story.quest.as_ref()?;
        Some((story.key.as_str(), (story.id, quest)))
    });
    quests.collect()
}

fn quest<'a>(quests: &Quests<'a>, key: &str) -> Result<&'a QuestInfo, Refused> {
    let quest = quests.get(key).map(|(_, quest)| *quest);
    quest.ok_or_else(|| Refused::NoQuest(key.to_owned()))
}

/// Only what is not so already.
fn edit(edits: &mut Vec<Edit>, key: &str, before: &QuestInfo, quest: QuestInfo) {
    if *before != quest {
        let key = key.to_owned();
        edits.push(Edit { key, quest });
    }
}

/// Puts a quest at a place in a storyline, 0 being the first, and numbers that
/// line from 1 on. An empty name takes it out of its line. What the quests
/// require stays as it is.
pub fn put_in_line<'a>(
    stories: impl IntoIterator<Item = &'a StoryFile>,
    key: &str,
    line: &str,
    place: usize,
) -> Result<Vec<Edit>, Refused> {
    let quests = quests(stories);
    let moved = quest(&quests, key)?;
    let line = line.trim();
    let mut edits = Vec::new();
    if line.is_empty() {
        let quest = QuestInfo {
            line: String::new(),
            order: 0,
            ..moved.clone()
        };
        edit(&mut edits, key, moved, quest);
        return Ok(edits);
    }
    let others = quests.iter();
    let others = others.filter(|(other, (_, quest))| **other != key && quest.line.trim() == line);
    let mut order: Vec<_> = others
        .map(|(other, (id, quest))| (quest.order, *id, *other))
        .collect();
    order.sort_unstable();
    let mut order: Vec<&str> = order.into_iter().map(|(_, _, other)| other).collect();
    order.insert(place.min(order.len()), key);
    for (order, key) in (1..).zip(order) {
        let before = quest(&quests, key)?;
        let quest = QuestInfo {
            line: line.to_owned(),
            order,
            ..before.clone()
        };
        edit(&mut edits, key, before, quest);
    }
    Ok(edits)
}

pub fn rename_line<'a>(
    stories: impl IntoIterator<Item = &'a StoryFile>,
    old: &str,
    new: &str,
) -> Result<Vec<Edit>, Refused> {
    let quests = quests(stories);
    let (old, new) = (old.trim(), new.trim());
    if old.is_empty() || new.is_empty() {
        return Err(Refused::NoName);
    }
    let has = |line: &str| quests.values().any(|(_, quest)| quest.line.trim() == line);
    if !has(old) {
        return Err(Refused::NoLine(old.to_owned()));
    }
    if old != new && has(new) {
        return Err(Refused::LineExists(new.to_owned()));
    }
    let mut edits = Vec::new();
    for (key, (_, before)) in &quests {
        if before.line.trim() == old {
            let quest = QuestInfo {
                line: new.to_owned(),
                ..(*before).clone()
            };
            edit(&mut edits, key, before, quest);
        }
    }
    Ok(edits)
}

/// Lets a quest begin only after another is done. No edit if it is so already.
pub fn require<'a>(
    stories: impl IntoIterator<Item = &'a StoryFile>,
    key: &str,
    required: &str,
) -> Result<Vec<Edit>, Refused> {
    let quests = quests(stories);
    let before = quest(&quests, key)?;
    quest(&quests, required)?;
    if key == required {
        return Err(Refused::Itself);
    }
    if before.requires.iter().any(|other| other == required) {
        return Ok(Vec::new());
    }
    if before.requires.len() >= MAX_PARTS {
        return Err(Refused::TooMany);
    }
    let mut after = before.clone();
    after.requires.push(required.to_owned());
    // Only over the new one: an older mistake elsewhere is not its fault.
    let new = [required.to_owned()];
    let of = |key: &str| quests.get(key).map(|(_, quest)| quest.requires.as_slice());
    if let Some(way) = circle(key, &new, of) {
        return Err(Refused::Circle(way));
    }
    let key = key.to_owned();
    Ok(vec![Edit { key, quest: after }])
}

/// Also for one that does not exist any more.
pub fn remove_requirement<'a>(
    stories: impl IntoIterator<Item = &'a StoryFile>,
    key: &str,
    required: &str,
) -> Result<Vec<Edit>, Refused> {
    let quests = quests(stories);
    let before = quest(&quests, key)?;
    let mut after = before.clone();
    after.requires.retain(|other| other != required);
    let mut edits = Vec::new();
    edit(&mut edits, key, before, after);
    Ok(edits)
}
