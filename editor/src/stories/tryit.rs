//! Playing a story in the editor: a pretended character in the sandbox of the
//! story crate, which does what the server would do.

use std::collections::HashMap;

use gamedata::GameData;
use story::file::{Kind, ObjectiveKind, StoryFile};
use story::{
    Effect, Entry as Begin, Happened, Names, NodeId, Phase, Quest, QuestBook, QuestStep, Sandbox,
    ShownOption, Speaker, Stories, StoryId, Talked, Topic, VarId, Waits, Who, WhyNot,
};

use super::canvas::{Lit, Says};
use super::facts::{label, Facts};
use super::graph::{self, Pin};
use super::library::Library;
use super::words;

/// Something in the record of a try-out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Said {
    Line {
        speaker: String,
        text: String,
    },
    /// What the player chose or did.
    Player(String),
    /// Something changed for the character.
    Effect(String),
    /// A message on the player's screen.
    Message(String),
    Problem(String),
}

/// What the player can do now in the conversation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Waiting {
    #[default]
    Nothing,
    Continue,
    Options(Vec<ShownOption>),
    Topics(Vec<Topic>),
}

pub struct Try {
    pub character: Sandbox,
    /// The key of whoever is spoken to.
    pub who: String,
    pub record: Vec<Said>,
    pub waiting: Waiting,
    pub lit: Lit,
    /// Also the other stories take part, as in the game.
    pub all_stories: bool,
    /// What the buttons do: which monster, item and spot.
    pub monster: String,
    pub item: String,
    pub spot: String,
    stories: Stories,
    /// The one on the canvas.
    open: StoryId,
    /// For what the stories were made ready.
    made_for: Option<(String, u64, u64, bool)>,
    /// Errors in the open story: it cannot be played.
    pub broken: bool,
}

impl Default for Try {
    fn default() -> Self {
        Self {
            character: beginner(),
            who: String::new(),
            record: Vec::new(),
            waiting: Waiting::Nothing,
            lit: Lit::default(),
            all_stories: true,
            monster: String::new(),
            item: String::new(),
            spot: String::new(),
            stories: Stories::default(),
            open: StoryId(0),
            made_for: None,
            broken: false,
        }
    }
}

fn beginner() -> Sandbox {
    Sandbox {
        player: "Ann".to_owned(),
        level: 3,
        gold: 50,
        ..Sandbox::default()
    }
}

/// The names of numbers, for the record.
pub struct Labels<'a> {
    pub data: &'a GameData,
    pub names: &'a Names,
    pub facts: &'a Facts,
    pub library: &'a Library,
}

impl<'a> Labels<'a> {
    pub fn of(library: &'a Library) -> Self {
        Self {
            data: &library.data,
            names: &library.names,
            facts: &library.facts,
            library,
        }
    }

    pub fn who(&self, who: Who) -> String {
        let npcs = self.names.npcs.iter();
        let key = match who {
            Who::Person(id) => {
                let mut persons = self.names.persons.iter();
                persons
                    .find(|(_, person)| **person == id)
                    .map(|(key, _)| key)
            }
            Who::Npc(id) => {
                let mut npcs = npcs;
                npcs.find(|(_, npc)| npc.id == id).map(|(key, _)| key)
            }
        };
        key.map_or_else(
            || "Somebody".to_owned(),
            |key| label(&self.facts.who, key).to_owned(),
        )
    }

    pub fn item(&self, id: ids::ItemId) -> String {
        let item = self.data.items.get(id);
        item.map_or_else(|| format!("item {id}"), |item| item.name.clone())
    }

    /// What a value box gives now, with the names that people know.
    fn says(&self, value: story::Value) -> Says {
        use story::Value;
        let text = match value {
            Value::Number(number) => number.to_string(),
            Value::Yes(yes) => (if yes { "yes" } else { "no" }).to_owned(),
            Value::Item(id) => self.item(id),
            Value::Monster(id) => {
                let mut monsters = self.names.monsters.iter();
                let key = monsters.find(|(_, monster)| **monster == id);
                key.map_or_else(
                    || format!("monster {id}"),
                    |(key, _)| label(&self.facts.monsters, key).to_owned(),
                )
            }
            Value::Person(who) => self.who(who),
            Value::Unknown => "not known here".to_owned(),
        };
        let yes = match value {
            Value::Yes(yes) => Some(yes),
            _ => None,
        };
        Says { text, yes }
    }

    pub fn story(&self, id: StoryId) -> Option<&'a StoryFile> {
        let mut stories = self
            .library
            .entries
            .iter()
            .filter_map(|entry| entry.story());
        stories.find(|story| story.id == id)
    }

    fn quest(&self, id: StoryId) -> String {
        let story = self.story(id);
        story.map_or_else(|| format!("story {id}"), |story| story.name.clone())
    }

    fn var(&self, story: StoryId, id: VarId) -> String {
        let story = self.story(story);
        let name = story.and_then(|story| super::vars::name(story, id));
        name.map_or_else(|| format!("variable {id}"), str::to_owned)
    }
}

/// What is different for the character, in words.
fn changes(before: &Sandbox, after: &Sandbox, labels: &Labels) -> Vec<String> {
    let mut words = Vec::new();
    let mut vars: Vec<_> = after.vars.iter().collect();
    vars.sort();
    for ((story, var), value) in vars {
        let old = before.vars.get(&(*story, *var)).copied().unwrap_or(0);
        if old != *value {
            let name = labels.var(*story, *var);
            words.push(format!("\"{name}\" is {value} now (was {old})"));
        }
    }
    let mut items: Vec<_> = before.items.keys().chain(after.items.keys()).collect();
    items.sort();
    items.dedup();
    for item in items {
        let (old, new) = (before.carried(*item), after.carried(*item));
        let name = labels.item(*item);
        match new.cmp(&old) {
            std::cmp::Ordering::Greater => words.push(format!("Received {} x {name}", new - old)),
            std::cmp::Ordering::Less => words.push(format!("Gave away {} x {name}", old - new)),
            std::cmp::Ordering::Equal => {}
        }
    }
    if after.gold > before.gold {
        words.push(format!("Received {} gold", after.gold - before.gold));
    } else if after.gold < before.gold {
        words.push(format!("Paid {} gold", before.gold - after.gold));
    }
    if after.xp > before.xp {
        words.push(format!("Received {} experience", after.xp - before.xp));
    }
    let none = Quest::default();
    for (id, quest) in after.quests.iter() {
        let old = before.quests.get(id).unwrap_or(&none);
        let name = labels.quest(id);
        if old.phase != quest.phase {
            words.push(match quest.phase {
                Phase::Active => format!("The quest \"{name}\" begins"),
                Phase::Done => format!("The quest \"{name}\" is done"),
                Phase::Failed => format!("The quest \"{name}\" has failed"),
                Phase::None => format!("The quest \"{name}\" is as if never started"),
            });
        }
        if old.stage != quest.stage {
            if let Some(stage) = quest.stage {
                words.push(format!("New stage of \"{name}\": box {stage}"));
            }
        } else if old.counts != quest.counts {
            let counts: Vec<String> = quest.counts.iter().map(u16::to_string).collect();
            words.push(format!("Counted for \"{name}\": {}", counts.join(", ")));
        }
    }
    words
}

impl Try {
    /// Makes the stories ready to be played as they are now. To be called
    /// before anything else in a frame.
    pub fn prepare(&mut self, library: &Library, index: usize) {
        self.make_ready(library, index);
        self.judge(&Labels::of(library));
    }

    /// What the conditions say about the character as it is now, and which
    /// entries are not offered.
    fn judge(&mut self, labels: &Labels) {
        self.lit.values.clear();
        self.lit.closed.clear();
        let Some(story) = self.stories.get(self.open) else {
            return;
        };
        let view = self.character.view(&self.stories);
        // Chance is not rolled again and again while somebody looks at it: it
        // says yes from 51 % on.
        let mut dice = |sides: u32| sides / 2;
        let values = story.values(&view, self.character.talk.as_ref(), &mut dice);
        let values = values.into_iter();
        self.lit.values = values.map(|(id, v)| (id, labels.says(v))).collect();
        for id in story.node_ids() {
            if let Some(why) = story.why_not(id, &view, &mut dice) {
                self.lit.closed.insert(id, why_not(why, labels));
            }
        }
    }

    fn make_ready(&mut self, library: &Library, index: usize) {
        let entry = &library.entries[index];
        let Some(history) = &entry.history else {
            self.broken = true;
            return;
        };
        let made_for = Some((
            entry.key.clone(),
            history.revision,
            library.generation,
            self.all_stories,
        ));
        if self.made_for == made_for {
            return;
        }
        let same_story = self.open == history.story.id;
        let first = self.made_for.is_none();
        self.made_for = made_for;
        self.open = history.story.id;
        let stories = library.entries.iter().enumerate();
        let stories = stories.filter(|(i, _)| self.all_stories || *i == index);
        let stories = stories.filter_map(|(_, entry)| entry.story());
        let ready = stories.filter_map(|story| story::compile(story, &library.names).ok());
        self.stories = ready.map(|(story, _)| story).collect();
        self.broken = self.stories.get(self.open).is_none();
        if !same_story || first {
            self.choose_defaults(&history.story, &library.facts);
            self.record.clear();
            self.lit = Lit::default();
            self.character.leave();
            self.waiting = Waiting::Nothing;
        } else if self.waiting != Waiting::Nothing {
            self.character.leave();
            self.waiting = Waiting::Nothing;
            self.lit.current = None;
            self.record.push(Said::Player(
                "(The story was changed, so the conversation ended.)".to_owned(),
            ));
        }
    }

    /// Whom and what the story is about.
    fn choose_defaults(&mut self, story: &StoryFile, facts: &Facts) {
        let kinds = || story.nodes.iter().map(|node| &node.kind);
        let goal = |wanted: ObjectiveKind| {
            let goals = kinds().filter_map(|kind| match kind {
                Kind::Stage { objectives, .. } => Some(objectives),
                _ => None,
            });
            let mut goals = goals.flatten().filter(move |goal| goal.kind == wanted);
            goals
                .next()
                .and_then(|goal| story.key_in(&goal.target).map(str::to_owned))
        };
        let first = |list: &[super::facts::Thing]| list.first().map(|thing| thing.key.clone());
        let who = kinds().find_map(|kind| match kind {
            Kind::Talk { who, .. } => story.key_in(who).map(str::to_owned),
            _ => None,
        });
        let monster = kinds().find_map(|kind| match kind {
            Kind::OnKill { monster, .. } => story.key_in(monster).map(str::to_owned),
            _ => None,
        });
        let item = kinds().find_map(|kind| match kind {
            Kind::OnPickup { item, .. } => story.key_in(item).map(str::to_owned),
            _ => None,
        });
        let or = |found: Option<String>, list| found.or_else(|| first(list)).unwrap_or_default();
        self.who = or(who, &facts.who);
        self.monster = or(goal(ObjectiveKind::Kill).or(monster), &facts.monsters);
        self.item = or(goal(ObjectiveKind::Collect).or(item), &facts.items);
        self.spot = or(goal(ObjectiveKind::Reach), &facts.spots);
    }

    /// A new character that has done nothing yet.
    pub fn reset(&mut self) {
        self.character = beginner();
        self.record.clear();
        self.waiting = Waiting::Nothing;
        self.lit = Lit::default();
    }

    /// Runs an action of the character and records what came of it.
    fn act(
        &mut self,
        what: String,
        labels: &Labels,
        action: impl FnOnce(&mut Sandbox, &Stories) -> Talked,
    ) {
        self.record.push(Said::Player(what));
        let before = self.character.clone();
        let waited = before.talk.as_ref().map(|run| (run.story, run.node));
        let talked = action(&mut self.character, &self.stories);
        self.record_ways(&talked, waited);
        for refused in refused(&talked, labels) {
            self.record.push(Said::Effect(refused));
        }
        let changes = changes(&before, &self.character, labels);
        self.record.extend(changes.into_iter().map(Said::Effect));

        let mut options = Vec::new();
        for effect in talked.effects() {
            match effect {
                Effect::Line { speaker, text } => {
                    let speaker = match speaker {
                        Speaker::Player => self.character.player.clone(),
                        Speaker::Narrator => "The narrator".to_owned(),
                        Speaker::Who(who) => labels.who(*who),
                    };
                    let text = text.clone();
                    self.record.push(Said::Line { speaker, text });
                }
                Effect::Options(shown) => options.clone_from(shown),
                Effect::Notify(text) => self.record.push(Said::Message(text.clone())),
                Effect::OpenShop(npc) => {
                    let who = labels.who(Who::Npc(*npc));
                    self.record
                        .push(Said::Effect(format!("The shop of {who} opens")));
                }
                Effect::Ended(Some(fault)) => {
                    let story = labels.quest(fault.story);
                    self.record.push(Said::Problem(format!(
                        "Stopped in \"{story}\", box {}: {}",
                        fault.node, fault.reason
                    )));
                }
                // What they did is in the changes.
                _ => {}
            }
        }
        self.waiting = match self.character.talk.as_ref().map(|run| &run.waits) {
            Some(Waits::Continue) => Waiting::Continue,
            Some(Waits::Choice(shown)) => {
                // Those of this conversation: a silent run has none.
                options.retain(|option| shown.contains(&option.index));
                match &self.waiting {
                    Waiting::Options(before) if options.is_empty() => {
                        Waiting::Options(before.clone())
                    }
                    _ => Waiting::Options(options),
                }
            }
            _ if !talked.topics.is_empty() => Waiting::Topics(talked.topics),
            _ => Waiting::Nothing,
        };
        let run = self.character.talk.as_ref();
        let run = run.filter(|run| run.story == self.open);
        self.lit.current = run.map(|run| run.node);
    }

    fn record_ways(&mut self, talked: &Talked, waited: Option<(StoryId, NodeId)>) {
        // Where each run came from: the first one maybe from where it waited.
        let mut last = waited;
        for turn in &talked.turns {
            if turn.story != self.open {
                last = None;
                continue;
            }
            let mut from = last
                .filter(|(story, _)| *story == turn.story)
                .map(|(_, node)| node);
            for node in &turn.visited {
                if let Some(from) = from {
                    self.lit.ways.insert((from, *node));
                }
                self.lit.visited.insert(*node);
                from = Some(*node);
            }
            last = turn.run.as_ref().map(|run| (run.story, run.node));
        }
    }

    pub fn talk(&mut self, labels: &Labels) {
        let Ok(who) = labels.names.who(&self.who) else {
            return;
        };
        let name = label(&labels.facts.who, &self.who).to_owned();
        self.act(format!("Speaks to {name}"), labels, |character, stories| {
            character.talk(stories, who)
        });
        if self.waiting == Waiting::Nothing && self.character.talk.is_none() {
            let nothing = matches!(self.record.last(), Some(Said::Player(_)));
            if nothing {
                self.record
                    .push(Said::Effect(format!("{name} has nothing to say")));
            }
        }
    }

    pub fn begin(&mut self, entry: Begin, text: String, labels: &Labels) {
        let Ok(who) = labels.names.who(&self.who) else {
            return;
        };
        self.act(text, labels, |character, stories| {
            character.begin(stories, entry, who)
        });
    }

    /// The player reads on.
    pub fn go_on(&mut self, labels: &Labels) {
        self.act("(continues)".to_owned(), labels, |character, stories| {
            let answer = character.answer(stories, Happened::Continued);
            answer.unwrap_or_default()
        });
    }

    /// The place of an answer or topic in what is shown.
    pub fn choose(&mut self, place: usize, labels: &Labels) {
        match self.waiting.clone() {
            Waiting::Options(options) => {
                if let Some(option) = options.into_iter().nth(place) {
                    let chosen = Happened::Chosen(option.index);
                    self.act(option.text, labels, |character, stories| {
                        character.answer(stories, chosen).unwrap_or_default()
                    });
                }
            }
            Waiting::Topics(topics) => {
                if let Some(topic) = topics.into_iter().nth(place) {
                    self.begin(topic.entry, topic.text, labels);
                }
            }
            Waiting::Nothing | Waiting::Continue => {}
        }
    }

    pub fn leave(&mut self) {
        self.character.leave();
        self.waiting = Waiting::Nothing;
        self.lit.current = None;
        self.record.push(Said::Player("(walks away)".to_owned()));
    }

    pub fn kill(&mut self, labels: &Labels) {
        if let Some(id) = labels.names.monsters.get(&self.monster).copied() {
            let name = label(&labels.facts.monsters, &self.monster);
            self.act(format!("Kills: {name}"), labels, |character, stories| {
                character.kill(stories, id)
            });
        }
    }

    pub fn pick_up(&mut self, labels: &Labels) {
        if let Some(id) = labels.names.items.get(&self.item).copied() {
            let name = label(&labels.facts.items, &self.item);
            self.act(format!("Picks up: {name}"), labels, |character, stories| {
                character.pick_up(stories, id, 1)
            });
        }
    }

    pub fn reach(&mut self, labels: &Labels) {
        if let Some(id) = labels.names.spots.get(&self.spot).copied() {
            let name = label(&labels.facts.spots, &self.spot);
            self.act(format!("Goes to: {name}"), labels, |character, stories| {
                character.reach(stories, id)
            });
        }
    }

    /// Pretends that a quest is in this state.
    pub fn set_quest(&mut self, story: StoryId, phase: Phase, stage: Option<NodeId>) {
        let mut quests: HashMap<StoryId, Quest> = self
            .character
            .quests
            .iter()
            .map(|(id, quest)| (id, quest.clone()))
            .collect();
        quests.remove(&story);
        if phase != Phase::None {
            let quest = Quest {
                phase,
                ..Quest::default()
            };
            quests.insert(story, quest);
        }
        self.character.quests = QuestBook::from_iter(quests);
        if let (Phase::Active, Some(stage)) = (phase, stage) {
            let items = self.character.items.clone();
            let carried = |item| items.get(&item).copied().unwrap_or(0);
            let step = QuestStep::Stage(stage);
            let quests = &mut self.character.quests;
            if let Ok(ready) =
                quests.change(&self.stories, story, step, self.character.now, carried)
            {
                // It begins with the next thing the character does.
                self.character.waiting.extend(ready);
            }
        }
    }

    /// Pretends that the character has so many of an item.
    pub fn carry(&mut self, item: ids::ItemId, count: u32) {
        self.character.items.insert(item, count);
        // Nothing is lost, but quests count what is carried now.
        self.character.drop_items(&self.stories, item, 0);
    }

    /// Does what a list of words says, for pictures: `talk`, `talk:guard`,
    /// `next`, a number for the answer in that place from 1 on, `kill:wolf`,
    /// `item:flour_sack`, `go:gate_post`, `hour:22`, `done:flour_for_the_baker`,
    /// and `stage:10` for the open story.
    pub fn play(&mut self, steps: &str, labels: &Labels) -> Result<(), String> {
        for step in steps.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let (what, with) = step.split_once(':').unwrap_or((step, ""));
            let set = |field: &mut String| {
                if !with.is_empty() {
                    with.clone_into(field);
                }
            };
            match (what, what.parse::<usize>()) {
                ("talk", _) => {
                    set(&mut self.who);
                    self.talk(labels);
                }
                ("next", _) => self.go_on(labels),
                ("kill", _) => {
                    set(&mut self.monster);
                    self.kill(labels);
                }
                ("item", _) => {
                    set(&mut self.item);
                    self.pick_up(labels);
                }
                ("go", _) => {
                    set(&mut self.spot);
                    self.reach(labels);
                }
                ("hour", _) if with.parse::<u8>().is_ok_and(|hour| hour < 24) => {
                    self.character.hour = with.parse().unwrap_or(0);
                }
                ("done", _) if labels.names.stories.contains_key(with) => {
                    self.set_quest(labels.names.stories[with].id, Phase::Done, None);
                }
                ("stage", _) if with.parse::<u16>().is_ok() => {
                    let stage = with.parse().ok().map(NodeId);
                    self.set_quest(self.open, Phase::Active, stage);
                }
                (_, Ok(place)) if place > 0 => self.choose(place - 1, labels),
                _ => return Err(format!("\"{step}\" is nothing that can be played")),
            }
        }
        Ok(())
    }
}

/// Exchanges that did not go through: the run left them by that output.
fn refused(talked: &Talked, labels: &Labels) -> Vec<String> {
    let mut words = Vec::new();
    for (i, turn) in talked.turns.iter().enumerate() {
        let Some(run) = turn.run.as_ref().filter(|r| r.waits == Waits::Exchange) else {
            continue;
        };
        let (Some(next), Some(story)) = (talked.turns.get(i + 1), labels.story(turn.story)) else {
            continue;
        };
        let Some(node) = graph::node(story, run.node) else {
            continue;
        };
        let (ok, failed) = (
            graph::target(&node.kind, Pin::Ok),
            graph::target(&node.kind, Pin::Failed),
        );
        if ok != failed && next.visited.first().copied() == failed {
            words.push(format!(
                "Box {}: taking and giving was not possible",
                run.node
            ));
        }
    }
    words
}

fn why_not(why: WhyNot, labels: &Labels) -> String {
    match why {
        WhyNot::Active => "it belongs before the quest, which is active already".to_owned(),
        WhyNot::Over => "the quest is done, and cannot be done again".to_owned(),
        WhyNot::Requires(id) => format!("\"{}\" has to be done first", labels.quest(id)),
        WhyNot::NotActive => "the quest is not active".to_owned(),
        WhyNot::OtherStage => "the quest is in another stage".to_owned(),
        WhyNot::NotReady => "not all objectives of the stage are met".to_owned(),
        WhyNot::NotDone => "the quest is not done".to_owned(),
        WhyNot::NotFailed => "the quest has not failed".to_owned(),
        WhyNot::Condition => "its condition says no".to_owned(),
    }
}

/// How a quest stands, for the panel.
pub fn standing(quest: &Quest) -> &'static str {
    words::phase(quest.phase)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stories::testing::Folder;

    fn effects(play: &Try) -> Vec<&str> {
        let effects = play.record.iter().filter_map(|said| match said {
            Said::Effect(text) => Some(text.as_str()),
            _ => None,
        });
        effects.collect()
    }

    fn started(library: &Library, key: &str) -> Try {
        let mut play = Try::default();
        play.prepare(library, library.position(key).unwrap());
        assert!(!play.broken);
        play
    }

    #[test]
    fn the_flour_quest_is_played_from_beginning_to_end() {
        let folder = Folder::new("play-flour");
        let library = folder.library();
        let labels = Labels::of(&library);
        let mut play = started(&library, "flour_for_the_baker");
        play.all_stories = false;
        play.prepare(&library, library.position("flour_for_the_baker").unwrap());
        assert_eq!(play.who, "baker");
        play.play("talk,next", &labels).unwrap();
        assert_eq!(play.lit.current, Some(NodeId(3)));
        assert!(matches!(&play.waiting, Waiting::Options(all) if all.len() == 3));
        assert!(play.lit.ways.contains(&(NodeId(2), NodeId(3))));
        // Asks what is in it, and is back at the answers.
        play.play("2,next,1", &labels).unwrap();
        assert_eq!(play.waiting, Waiting::Nothing);
        assert!(effects(&play).contains(&"The quest \"Flour for the baker\" begins"));
        play.play("talk:miller,next,next,talk:baker,next", &labels)
            .unwrap();
        let effects = effects(&play);
        assert!(effects.contains(&"Received 2 x Sack of Flour"));
        assert!(effects.contains(&"Gave away 2 x Sack of Flour"));
        assert!(effects.contains(&"Received 80 experience"));
        assert!(effects.contains(&"The quest \"Flour for the baker\" is done"));
        assert!(
            play.lit.visited.contains(&NodeId(20)),
            "the end of the quest"
        );
        play.reset();
        assert!(play.record.is_empty() && play.character.quests.iter().next().is_none());
    }

    #[test]
    fn a_full_bag_is_told() {
        let folder = Folder::new("play-full");
        let library = folder.library();
        let labels = Labels::of(&library);
        let mut play = started(&library, "flour_for_the_baker");
        let flour = library.names.stories["flour_for_the_baker"].id;
        play.set_quest(flour, Phase::Active, Some(NodeId(6)));
        play.character.bag_full = true;
        play.play("talk:miller,next", &labels).unwrap();
        assert_eq!(
            effects(&play),
            ["Box 11: taking and giving was not possible"]
        );
        assert!(play.lit.visited.contains(&NodeId(13)));
    }

    #[test]
    fn a_hunt_goes_on_by_kills_and_places() {
        let folder = Folder::new("play-hunt");
        let library = folder.library();
        let labels = Labels::of(&library);
        let mut play = started(&library, "wolves_at_the_gate");
        assert_eq!(play.monster, "wolf");
        assert_eq!(play.spot, "gate_post");
        let hunt = library.names.stories["wolves_at_the_gate"].id;
        play.character.hour = 23;
        play.set_quest(hunt, Phase::Active, Some(NodeId(10)));
        play.play("kill,kill,kill,kill,kill,kill,kill,kill", &labels)
            .unwrap();
        assert!(play
            .record
            .contains(&Said::Message("The pack is broken.".into())));
        assert!(effects(&play).contains(&"\"killed by night\" is 8 now (was 7)"));
        play.play("go", &labels).unwrap();
        assert!(play.record.contains(&Said::Message(
            "You are at the gate. Report to Berta.".into()
        )));
        assert!(play.play("dance", &labels).is_err());
    }

    #[test]
    fn conditions_and_entries_are_judged_for_the_character() {
        let folder = Folder::new("play-judge");
        let library = folder.library();
        let labels = Labels::of(&library);
        let index = library.position("wolves_at_the_gate").unwrap();
        let mut play = started(&library, "wolves_at_the_gate");
        let closed = |play: &Try, id| play.lit.closed.get(&NodeId(id)).cloned();
        // The quest before it is not done.
        let why = closed(&play, 1).unwrap();
        assert_eq!(why, "\"Flour for the baker\" has to be done first");
        play.play("done:flour_for_the_baker", &labels).unwrap();
        play.prepare(&library, index);
        assert_eq!(closed(&play, 1), None);
        assert_eq!(closed(&play, 21).unwrap(), "the quest is not active");
        // 41 = killed by night at least 3, and a pelt.
        play.play("hour:23,stage:10,kill:wolf,kill,kill", &labels)
            .unwrap();
        play.prepare(&library, index);
        let says =
            |play: &Try| [41, 42, 43].map(|id| play.lit.values[&NodeId(id)].yes == Some(true));
        assert_eq!(says(&play), [false, true, false]);
        // Numbers as numbers, and things by their names.
        let text = |play: &Try, id| play.lit.values[&NodeId(id)].text.clone();
        assert_eq!(text(&play, 56), "3");
        assert_eq!(text(&play, 60), "120");
        assert_eq!(text(&play, 53), "Wolf");
        play.play("item:wolf_pelt", &labels).unwrap();
        play.prepare(&library, index);
        assert_eq!(says(&play), [true, true, true]);
        assert_eq!(closed(&play, 21).unwrap(), "the quest is in another stage");
        assert!(closed(&play, 1).unwrap().contains("active already"));
    }

    #[test]
    fn a_change_of_the_story_ends_the_conversation() {
        let folder = Folder::new("play-change");
        let mut library = folder.library();
        let index = library.position("wolves_at_the_gate").unwrap();
        let mut play = started(&library, "wolves_at_the_gate");
        play.play("talk", &Labels::of(&library)).unwrap();
        assert_eq!(play.waiting, Waiting::Continue);
        let history = library.entries[index].history.as_mut().unwrap();
        history.story.nodes[0].at = [40, 40];
        history.settle(false);
        library.check();
        play.prepare(&library, index);
        assert_eq!(play.waiting, Waiting::Nothing);
        // With an error it cannot be played.
        let history = library.entries[index].history.as_mut().unwrap();
        history.story.quest = None;
        history.settle(false);
        library.check();
        play.prepare(&library, index);
        assert!(play.broken);
    }
}
