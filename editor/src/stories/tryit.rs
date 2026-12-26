//! Playing a story in the editor: a pretended character in the sandbox of the
//! story crate, which does what the server would do.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::mpsc::{channel, Receiver, TryRecvError};

use gamedata::GameData;
use story::file::{Kind, ObjectiveKind, StoryFile};
use story::{
    way_to_start, Bounds, By, Effect, Entry as Begin, Happened, Names, NoWay, NodeId, Phase, Quest,
    QuestBook, QuestStep, Sandbox, ShownOption, Speaker, Stories, StoryId, Talked, Topic, VarId,
    Waits, Way, WayStep, Who, WhyNot,
};

use super::canvas::{Lit, Says};
use super::facts::{label, Facts};
use super::graph::{self, Pin};
use super::inspector::duration;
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

/// How everything was at one moment, to go back to it.
#[derive(Clone)]
pub struct Moment {
    pub name: String,
    character: Sandbox,
    record: Vec<Said>,
    waiting: Waiting,
    trails: HashMap<StoryId, Trail>,
}

/// Where the character came along in a story.
#[derive(Clone, Default)]
struct Trail {
    visited: HashSet<NodeId>,
    ways: HashSet<(NodeId, NodeId)>,
}

/// A way that is walked again, step by step.
pub struct Replay {
    pub title: String,
    pub steps: Vec<(String, WayStep)>,
    /// The next one.
    pub at: usize,
    start: Sandbox,
}

/// The way to the start of a quest is looked for.
struct Search {
    name: String,
    key: String,
    result: Receiver<Result<Way, NoWay>>,
}

/// So many moments are kept, and so many steps to take back.
const MOMENTS: usize = 40;

pub struct Try {
    pub character: Sandbox,
    /// Moments that were worth to be kept, the last one at the end.
    pub moments: Vec<Moment>,
    /// Before each of the last steps.
    back: Vec<Moment>,
    /// Somebody else in the party, who said yes to a quest.
    pub friend: Option<Sandbox>,
    pub replay: Option<Replay>,
    /// For pictures: how far down it is scrolled.
    pub scrolled: Option<f32>,
    search: Option<Search>,
    trails: HashMap<StoryId, Trail>,
    pub area: String,
    pub object: String,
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
    made_for: Option<u64>,
    /// Errors in the open story: it cannot be played.
    pub broken: bool,
}

impl Default for Try {
    fn default() -> Self {
        Self {
            character: beginner(),
            moments: Vec::new(),
            back: Vec::new(),
            friend: None,
            replay: None,
            scrolled: None,
            search: None,
            trails: HashMap::new(),
            area: String::new(),
            object: String::new(),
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
        let mut stories = self.library.stories();
        stories.find(|story| story.id == id)
    }

    /// What the player reads about a stage.
    fn stage(&self, id: StoryId, stage: NodeId, most: usize) -> String {
        let story = self.story(id);
        match story
            .and_then(|story| graph::node(story, stage))
            .map(|node| &node.kind)
        {
            Some(Kind::Stage { text, .. }) if !text.trim().is_empty() => words::short(text, most),
            _ => format!("box {stage}"),
        }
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
                let text = labels.stage(id, stage, 90);
                words.push(format!("New stage of \"{name}\": {text}"));
            }
        } else if old.counts != quest.counts {
            let counts: Vec<String> = quest.counts.iter().map(u16::to_string).collect();
            words.push(format!("Counted for \"{name}\": {}", counts.join(", ")));
        }
    }
    let mut regards: Vec<_> = after.regards.iter().collect();
    regards.sort();
    for (who, now) in regards {
        let old = before.regards.get(who).copied().unwrap_or(0);
        if old != *now {
            let better = if *now > old { "better" } else { "worse" };
            let who = labels.who(*who);
            words.push(format!(
                "{who} thinks {better} of the player: {now} now (was {old})"
            ));
        }
    }
    let follows = |of: &Sandbox, who| of.escorts.iter().any(|escort| escort.who == who);
    for escort in &after.escorts {
        if !follows(before, escort.who) {
            let who = labels.who(Who::Person(escort.who));
            words.push(format!("{who} follows the player now"));
        }
    }
    for escort in &before.escorts {
        if !follows(after, escort.who) {
            let who = labels.who(Who::Person(escort.who));
            words.push(format!("{who} does not follow any more"));
        }
    }
    for entry in after.shared.iter().skip(before.shared.len()) {
        let name = labels.quest(entry.story);
        words.push(format!("The party is asked to join \"{name}\""));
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
        self.light();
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

    /// Where the character was in the open story.
    fn light(&mut self) {
        let trail = self.trails.get(&self.open).cloned().unwrap_or_default();
        (self.lit.visited, self.lit.ways) = (trail.visited, trail.ways);
        let run = self.character.talk.as_ref();
        let run = run.filter(|run| run.story == self.open);
        self.lit.current = run.map(|run| self.in_file(run.story, run.node));
    }

    fn make_ready(&mut self, library: &Library, index: usize) {
        let entry = &library.entries[index];
        let Some(history) = &entry.history else {
            self.broken = true;
            return;
        };
        let mut hasher = DefaultHasher::new();
        (library.generation, self.all_stories).hash(&mut hasher);
        for (i, entry) in library.entries.iter().enumerate() {
            if self.all_stories || i == index {
                let revision = entry.history.as_ref().map(|h| h.revision);
                (&entry.key, revision).hash(&mut hasher);
            }
        }
        let made_for = Some(hasher.finish());
        let same_story = self.open == history.story.id;
        if self.made_for == made_for && same_story {
            return;
        }
        let first = self.made_for.is_none();
        self.open = history.story.id;
        if self.made_for != made_for {
            self.made_for = made_for;
            let stories = library.entries.iter().enumerate();
            let stories = stories.filter(|(i, _)| self.all_stories || *i == index);
            let stories = stories.filter(|(_, entry)| !entry.is_piece());
            let stories = stories.filter_map(|(_, entry)| entry.story());
            let ready = stories.filter_map(|story| story::compile(story, &library.names).ok());
            self.stories = ready.map(|(story, _)| story).collect();
            let alone = !self.all_stories && !same_story;
            if first || alone {
                self.record.clear();
                self.trails.clear();
                self.character.leave();
                self.waiting = Waiting::Nothing;
            } else if self.waiting != Waiting::Nothing {
                self.character.leave();
                self.waiting = Waiting::Nothing;
                self.record.push(Said::Player(
                    "(The story was changed, so the conversation ended.)".to_owned(),
                ));
            }
        }
        self.broken = self.stories.get(self.open).is_none();
        if first || !same_story && self.waiting == Waiting::Nothing {
            self.choose_defaults(&history.story, &library.facts);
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
        let place = goal(ObjectiveKind::Reach);
        let is_spot = |key: &String| facts.spots.iter().any(|spot| spot.key == *key);
        self.spot = or(place.clone().filter(is_spot), &facts.spots);
        let area = kinds().find_map(|kind| match kind {
            Kind::OnEnter { area, .. } => story.key_in(area).map(str::to_owned),
            _ => None,
        });
        let object = kinds().find_map(|kind| match kind {
            Kind::OnUse { object, .. } => story.key_in(object).map(str::to_owned),
            _ => None,
        });
        self.area = or(place.filter(|key| !is_spot(key)).or(area), &facts.areas);
        self.object = or(goal(ObjectiveKind::Use).or(object), &facts.objects);
    }

    /// The box in the file: one inside of a piece is where that is used.
    fn in_file(&self, story: StoryId, node: NodeId) -> NodeId {
        let story = self.stories.get(story);
        let inside = story.and_then(|story| story.inside(node));
        inside.map_or(node, |inside| inside.at)
    }

    fn moment(&self, name: String) -> Moment {
        Moment {
            name,
            character: self.character.clone(),
            record: self.record.clone(),
            waiting: self.waiting.clone(),
            trails: self.trails.clone(),
        }
    }

    /// Keeps how everything is now, under a name.
    pub fn keep(&mut self, name: String) {
        if self.moments.len() >= MOMENTS {
            self.moments.remove(0);
        }
        self.moments.push(self.moment(name));
    }

    fn restore(&mut self, moment: Moment) {
        self.character = moment.character;
        self.record = moment.record;
        self.waiting = moment.waiting;
        self.trails = moment.trails;
    }

    /// Back to one of the moments. They all stay.
    pub fn go_back(&mut self, index: usize) {
        if let Some(moment) = self.moments.get(index).cloned() {
            self.back.push(self.moment(String::new()));
            self.restore(moment);
            self.replay = None;
        }
    }

    pub fn can_step_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn step_back(&mut self) {
        if let Some(moment) = self.back.pop() {
            self.restore(moment);
            if let Some(replay) = &mut self.replay {
                replay.at = replay.at.saturating_sub(1);
            }
        }
    }

    /// A new character that has done nothing yet.
    pub fn reset(&mut self) {
        self.character = beginner();
        self.record.clear();
        self.waiting = Waiting::Nothing;
        self.lit = Lit::default();
        self.trails.clear();
        self.moments.clear();
        self.back.clear();
        self.friend = None;
        self.replay = None;
    }

    /// Runs an action of the character and records what came of it.
    fn act(
        &mut self,
        what: String,
        labels: &Labels,
        action: impl FnOnce(&mut Sandbox, &Stories) -> Talked,
    ) {
        if self.back.len() >= MOMENTS {
            self.back.remove(0);
        }
        self.back.push(self.moment(String::new()));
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
        for text in &talked.busy {
            self.record.push(Said::Message(text.clone()));
        }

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
                Effect::Wait { seconds } => {
                    let seconds = duration(i64::from(*seconds));
                    self.record
                        .push(Said::Effect(format!("It goes on in {seconds}")));
                }
                Effect::Ended(Some(fault)) => {
                    let story = labels.quest(fault.story);
                    self.record.push(Said::Problem(format!(
                        "Stopped in \"{story}\", box {}: {}",
                        self.in_file(fault.story, fault.node),
                        fault.reason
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
        self.light();
        // Worth to come back to: where a quest begins or ends, and its stages.
        let mut kept = None;
        for (id, quest) in self.character.quests.iter() {
            let old = before.quests.get(id);
            if old.map(|old| (old.phase, old.stage)) != Some((quest.phase, quest.stage)) {
                let name = labels.quest(id);
                let stage = quest.stage.map(|stage| labels.stage(id, stage, 60));
                kept = Some(match (quest.phase, stage) {
                    (Phase::Active, Some(stage)) => format!("{name}: {stage}"),
                    (Phase::Active, None) => format!("{name} has begun"),
                    (Phase::Done, _) => format!("{name} is done"),
                    (Phase::Failed, _) => format!("{name} has failed"),
                    (Phase::None, _) => format!("{name} is not begun"),
                });
            }
        }
        if let Some(name) = kept {
            self.keep(name);
        }
    }

    fn record_ways(&mut self, talked: &Talked, waited: Option<(StoryId, NodeId)>) {
        // Where each run came from: the first one maybe from where it waited.
        let mut last = waited;
        for turn in &talked.turns {
            let from = last.filter(|(story, _)| *story == turn.story);
            let mut from = from.map(|(story, node)| self.in_file(story, node));
            for node in &turn.visited {
                let node = self.in_file(turn.story, *node);
                let trail = self.trails.entry(turn.story).or_default();
                if let Some(from) = from.filter(|from| *from != node) {
                    trail.ways.insert((from, node));
                }
                trail.visited.insert(node);
                from = Some(node);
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
        self.record.push(Said::Player("(walks away)".to_owned()));
    }

    /// Whose story the conversation or the last step is in, if that is not the
    /// one on the canvas.
    pub fn elsewhere(&self, labels: &Labels) -> Option<String> {
        let run = self.character.talk.as_ref()?;
        let story = labels.story(run.story)?;
        (run.story != self.open).then(|| story.key.clone())
    }

    pub fn enter(&mut self, labels: &Labels) {
        if let Some(id) = labels.names.areas.get(&self.area).copied() {
            let name = label(&labels.facts.areas, &self.area);
            self.act(format!("Enters: {name}"), labels, |character, stories| {
                character.enter(stories, id)
            });
        }
    }

    pub fn use_object(&mut self, labels: &Labels) {
        if let Some(id) = labels.names.objects.get(&self.object).copied() {
            let name = label(&labels.facts.objects, &self.object);
            self.act(format!("Uses: {name}"), labels, |character, stories| {
                character.use_object(stories, id)
            });
        }
    }

    pub fn pass(&mut self, seconds: u64, labels: &Labels) {
        let time = duration(i64::try_from(seconds).unwrap_or(i64::MAX));
        self.act(format!("({time} pass)"), labels, |character, stories| {
            character.pass_time(stories, seconds)
        });
    }

    /// Seconds until something happens by itself.
    pub fn next_in(&self) -> Option<u64> {
        let runs = self.character.later.iter().map(|(at, _)| *at);
        let next = runs.chain(self.character.quests.next_deadline()).min()?;
        Some(next.saturating_sub(self.character.now))
    }

    /// Whoever follows comes to where they were to be brought, or is lost.
    pub fn follower(&mut self, who: ids::PersonId, arrives: bool, labels: &Labels) {
        let name = labels.who(Who::Person(who));
        if arrives {
            let words = format!("{name} is where they were to be brought");
            self.act(words, labels, |character, stories| {
                character.arrive(stories, who)
            });
        } else {
            self.act(format!("Loses {name}"), labels, |character, stories| {
                character.lose(stories, who)
            });
        }
    }

    pub fn log_out(&mut self, labels: &Labels) {
        let words = "(leaves the game, and comes back)".to_owned();
        self.act(words, labels, Sandbox::log_out);
    }

    /// Somebody else in the party says yes to a quest that this character has
    /// begun.
    pub fn friend_joins(&mut self, entry: Begin, labels: &Labels) {
        let name = labels.quest(entry.story);
        let mut friend = self.friend.take().unwrap_or_else(|| Sandbox {
            player: "Ben".to_owned(),
            ..beginner()
        });
        // They have done what comes before it, too.
        let story = self.stories.get(entry.story);
        let requires = story.and_then(|story| story.quest.as_ref());
        let requires: Vec<StoryId> = requires.map_or_else(Vec::new, |q| q.requires.clone());
        let done = requires.iter().map(|id| {
            let phase = Phase::Done;
            (
                *id,
                Quest {
                    phase,
                    ..Quest::default()
                },
            )
        });
        let others = friend.quests.iter().map(|(id, quest)| (id, quest.clone()));
        friend.quests = others
            .chain(done)
            .collect::<HashMap<_, _>>()
            .into_iter()
            .collect();
        let before = friend.clone();
        let who = friend.player.clone();
        self.record
            .push(Said::Player(format!("{who} says yes to \"{name}\"")));
        match friend.join(&self.stories, entry) {
            Some(_) => {
                let changes = changes(&before, &friend, labels).into_iter();
                let changes = changes.map(|change| Said::Effect(format!("{who}: {change}")));
                self.record.extend(changes);
            }
            None => self
                .record
                .push(Said::Effect(format!("{who} cannot begin it now"))),
        }
        self.friend = Some(friend);
    }

    /// Goes on as the other one in the party.
    pub fn change_places(&mut self) {
        if let Some(friend) = &mut self.friend {
            self.character.leave();
            self.waiting = Waiting::Nothing;
            std::mem::swap(friend, &mut self.character);
            let name = &self.character.player;
            self.record
                .push(Said::Player(format!("(It goes on with {name}.)")));
        }
    }

    /// Somebody in the party begins the open quest, and this character says
    /// yes.
    pub fn join(&mut self, labels: &Labels) {
        let story = labels.story(self.open);
        let mut nodes = story.into_iter().flat_map(|story| &story.nodes);
        let start = nodes.find(|node| matches!(node.kind, Kind::Start { .. }));
        let Some(start) = start.map(|node| node.id) else {
            return;
        };
        let entry = Begin::new(self.open, start).by(By::Joined);
        let name = labels.quest(self.open);
        let mut possible = true;
        self.act(
            format!("Says yes to \"{name}\", which somebody in the party has begun"),
            labels,
            |character, stories| {
                let joined = character.join(stories, entry);
                possible = joined.is_some();
                joined.unwrap_or_default()
            },
        );
        if !possible {
            let words = "It cannot be begun by this character now".to_owned();
            self.record.push(Said::Effect(words));
        }
    }

    // ------------------------------------------------------- whole ways ---

    /// Looks for a way of a new character to where a quest can begin, beside
    /// everything else. Then it is walked.
    pub fn jump_to_start(&mut self, key: &str, labels: &Labels) {
        let entry = labels.library.position(key);
        let story = entry.and_then(|entry| labels.library.entries[entry].story());
        let Some(story) = story else {
            return;
        };
        let ready = labels.library.stories();
        let ready = ready.filter_map(|story| story::compile(story, labels.names).ok());
        let stories: Stories = ready.map(|(story, _)| story).collect();
        let (world, id) = (labels.library.world.clone(), story.id);
        let (sender, result) = channel();
        std::thread::spawn(move || {
            // Nobody waits for it any more: that is no problem.
            let _ = sender.send(way_to_start(&stories, &world, id, Bounds::default()));
        });
        self.search = Some(Search {
            name: story.name.clone(),
            key: key.to_owned(),
            result,
        });
    }

    /// The quest whose start is looked for.
    pub fn searches(&self) -> Option<&str> {
        self.search.as_ref().map(|search| search.name.as_str())
    }

    /// Waits for the way, for pictures and tests.
    fn found(&mut self, wait: bool) -> Option<(Search, Result<Way, NoWay>)> {
        let search = self.search.as_ref()?;
        let result = if wait {
            search.result.recv().map_err(|_| TryRecvError::Disconnected)
        } else {
            search.result.try_recv()
        };
        let result = match result {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err(NoWay::NoQuest),
        };
        Some((self.search.take()?, result))
    }

    /// Walks the way that was looked for, as soon as it is found. Returns the
    /// key of the story that it leads to.
    pub fn arrive(&mut self, labels: &Labels, wait: bool) -> Option<String> {
        let (search, result) = self.found(wait)?;
        match result {
            Ok(way) => {
                self.reset();
                self.all_stories = true;
                self.stories = {
                    let ready = labels.library.stories();
                    let ready = ready.filter_map(|s| story::compile(s, labels.names).ok());
                    ready.map(|(story, _)| story).collect()
                };
                self.made_for = None;
                self.character = Sandbox::default();
                self.character.player = "Ann".to_owned();
                // The way pretends to have all gold that could be needed: only
                // what the quests gave and took is kept.
                let mut gold = i128::from(beginner().gold);
                for step in &way {
                    let before = step.setting.gold.unwrap_or(self.character.gold);
                    self.step(step, labels);
                    gold += i128::from(self.character.gold) - i128::from(before);
                }
                self.character.gold = u64::try_from(gold).unwrap_or(0);
                self.character.leave();
                self.waiting = Waiting::Nothing;
                let name = &search.name;
                self.record.push(Said::Effect(if way.is_empty() {
                    format!("\"{name}\" can begin with a new character")
                } else {
                    format!("Now \"{name}\" can begin")
                }));
                self.keep(format!("Before {name}"));
                // Otherwise all of it is cleared as if it were a new story.
                self.made_for = Some(0);
                Some(search.key)
            }
            Err(why) => {
                self.record.push(Said::Problem(why.to_string()));
                None
            }
        }
    }

    fn step(&mut self, step: &WayStep, labels: &Labels) {
        // How things are to be for this step: nothing that it brings.
        let setting = &step.setting;
        self.character.gold = setting.gold.unwrap_or(self.character.gold);
        self.character
            .regards
            .extend(setting.regards.iter().copied());
        let words = step.words(&self.stories, labels.names, &labels.facts.titles);
        self.act(words::capital(&words), labels, |character, stories| {
            character.step(stories, step)
        });
    }

    /// Shows a way step by step. Only the open story takes part, as when it
    /// was found.
    pub fn follow(
        &mut self,
        title: String,
        start: Sandbox,
        way: Way,
        library: &Library,
        at: usize,
    ) {
        self.reset();
        self.all_stories = false;
        self.prepare(library, at);
        let titles = &library.facts.titles;
        let steps = way.into_iter().map(|step| {
            let words = step.words(&self.stories, &library.names, titles);
            (words::capital(&words), step)
        });
        self.replay = Some(Replay {
            title,
            steps: steps.collect(),
            at: 0,
            start: start.clone(),
        });
        self.character = start;
    }

    /// Goes on until this step of the way.
    pub fn follow_to(&mut self, step: usize, labels: &Labels) {
        let Some(mut replay) = self.replay.take() else {
            return;
        };
        if step < replay.at {
            let start = replay.start.clone();
            self.reset();
            self.character = start;
            replay.at = 0;
        }
        while replay.at < step.min(replay.steps.len()) {
            self.step(&replay.steps[replay.at].1, labels);
            replay.at += 1;
        }
        self.replay = Some(replay);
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
    /// `item:flour_sack`, `go:gate_post`, `enter:meadow`, `use:notice_board`,
    /// `pass:30` for so many seconds, `arrive`, `lose`, `party` for a quest that
    /// is shared, `regard:20` for whoever was spoken to last, `hour:22`,
    /// `done:flour_for_the_baker`, `stage:10` for the open story, and `start:`
    /// with a quest for the way to where that can begin.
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
                ("enter", _) => {
                    set(&mut self.area);
                    self.enter(labels);
                }
                ("use", _) => {
                    set(&mut self.object);
                    self.use_object(labels);
                }
                ("pass", _) if with.parse::<u64>().is_ok() => {
                    self.pass(with.parse().unwrap_or(0), labels);
                }
                ("arrive" | "lose", _) => {
                    if let Some(escort) = self.character.escorts.first().copied() {
                        self.follower(escort.who, what == "arrive", labels);
                    }
                }
                ("party", _) => {
                    if let Some(entry) = self.character.shared.last().copied() {
                        self.friend_joins(entry, labels);
                    }
                }
                ("regard", _) if with.parse::<i32>().is_ok() => {
                    if let Ok(who) = labels.names.who(&self.who) {
                        let regard = with.parse().unwrap_or(0);
                        self.character.regards.insert(who, regard);
                    }
                }
                ("start", _) if labels.names.stories.contains_key(with) => {
                    self.jump_to_start(with, labels);
                    self.arrive(labels, true);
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
    fn the_whole_storyline_is_played_with_one_character() {
        let folder = Folder::new("play-line");
        let library = folder.library();
        let labels = Labels::of(&library);
        let mut play = started(&library, "flour_for_the_baker");
        let phase = |play: &Try, key: &str| {
            let quest = play.character.quests.get(library.names.stories[key].id);
            quest.map_or(Phase::None, |quest| quest.phase)
        };
        play.jump_to_start("the_men_behind_the_wolves", &labels);
        assert_eq!(play.searches(), Some("The men behind the wolves"));
        let to = play.arrive(&labels, true).unwrap();
        assert_eq!(to, "the_men_behind_the_wolves");
        let index = library.position(&to).unwrap();
        play.prepare(&library, index);
        assert_eq!(phase(&play, "wolves_at_the_gate"), Phase::Done);
        assert_eq!(phase(&play, &to), Phase::None);
        assert!(play.moments.len() > 3 && !play.record.is_empty());
        // Another story on the canvas: the character and what it did stay.
        let record = play.record.len();
        play.prepare(&library, library.position("wolves_at_the_gate").unwrap());
        assert_eq!(play.record.len(), record);
        assert!(
            play.lit.visited.contains(&NodeId(25)),
            "its end was reached"
        );
        // Back to the first moment, and one step back to here.
        play.go_back(0);
        assert_eq!(phase(&play, "wolves_at_the_gate"), Phase::None);
        play.step_back();
        assert_eq!(phase(&play, "wolves_at_the_gate"), Phase::Done);
        assert_eq!(play.record.len(), record);
    }

    #[test]
    fn time_runs_out_and_whoever_follows_arrives_or_is_lost() {
        let folder = Folder::new("play-time");
        let library = folder.library();
        let labels = Labels::of(&library);
        let mut play = started(&library, "the_men_behind_the_wolves");
        let men = library.names.stories["the_men_behind_the_wolves"].id;
        play.play("stage:61", &labels).unwrap();
        assert_eq!(play.next_in(), Some(90));
        play.play("pass:89", &labels).unwrap();
        assert_eq!(play.next_in(), Some(1));
        let stage = |play: &Try| play.character.quests.get(men).and_then(|quest| quest.stage);
        assert_eq!(stage(&play), Some(NodeId(61)));
        play.play("pass:1", &labels).unwrap();
        assert_ne!(stage(&play), Some(NodeId(61)), "the time is over");
        play.play("stage:67", &labels).unwrap();
        play.play("pass:1", &labels).unwrap();
        let who = {
            let story = labels.story(men).unwrap();
            let Some(Kind::Stage { objectives, .. }) =
                graph::node(story, NodeId(67)).map(|n| &n.kind)
            else {
                panic!("the stage");
            };
            story.key_in(&objectives[0].target).unwrap().to_owned()
        };
        play.play(&format!("talk:{who}"), &labels).unwrap();
        assert_eq!(play.character.escorts.len(), 1);
        play.play("lose", &labels).unwrap();
        assert!(play.character.escorts.is_empty());
        assert!(effects(&play).iter().any(|e| e.contains("does not follow")));
        play.step_back();
        play.play("arrive", &labels).unwrap();
        assert_ne!(stage(&play), Some(NodeId(67)), "the stage is done");
    }

    #[test]
    fn a_party_member_joins_a_shared_quest() {
        let folder = Folder::new("play-party");
        let mut library = folder.library();
        let index = library.position("flour_for_the_baker").unwrap();
        let history = library.entries[index].history.as_mut().unwrap();
        history.story.quest.as_mut().unwrap().share = true;
        history.settle(false);
        library.check();
        let labels = Labels::of(&library);
        let mut play = started(&library, "flour_for_the_baker");
        play.all_stories = false;
        play.prepare(&library, index);
        play.play("talk,next,1,party", &labels).unwrap();
        let friend = play.friend.as_ref().expect("a party member");
        assert_eq!(friend.quests.iter().count(), 1);
        assert!(effects(&play)
            .iter()
            .any(|e| e.starts_with("Ben: The quest")));
        play.change_places();
        assert_eq!(play.character.player, "Ben");
        // The other way round: a new character is asked.
        play.reset();
        play.join(&labels);
        assert_eq!(play.character.quests.iter().count(), 1);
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
