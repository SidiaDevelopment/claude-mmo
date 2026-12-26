//! Playing stories in every possible way, beside everything else, and what
//! came of it: where a quest gets stuck, and what nobody ever reaches.

use std::collections::{BTreeMap, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::mpsc::{channel, Receiver, TryRecvError};

use story::{walk, Bounds, NodeId, Sandbox, Stories, Walked, Way};

use super::graph;
use super::library::{Entry, Library};
use super::words::capital;

/// Something that was found, in words.
pub struct Row {
    /// The box in the file of the story.
    pub node: Option<NodeId>,
    /// "Line 12", and where in a piece.
    pub place: String,
    pub text: String,
    /// The steps that lead there.
    pub way: Option<Way>,
}

pub struct Result {
    /// How the story was then, see [`mark`].
    of: u64,
    pub start: Sandbox,
    pub rows: Vec<Row>,
    /// It gave up before it had tried everything.
    pub stopped: bool,
    /// Different states of the character that it came to.
    pub states: usize,
    /// None: the story has errors, so it cannot be played.
    pub played: bool,
}

struct Job {
    key: String,
    of: u64,
    result: Receiver<Option<Walked>>,
}

/// One story after the other.
#[derive(Default)]
pub struct Walks {
    job: Option<Job>,
    open: VecDeque<String>,
    pub results: BTreeMap<String, Result>,
}

/// What a result depends on: the story, its pieces, and what others ask for.
fn mark(library: &Library, entry: &Entry) -> u64 {
    let mut hasher = DefaultHasher::new();
    let revision = entry.history.as_ref().map(|history| history.revision);
    (&entry.key, revision, library.generation).hash(&mut hasher);
    hasher.finish()
}

impl Walks {
    /// Asks for these stories to be played through.
    pub fn ask(&mut self, keys: impl IntoIterator<Item = String>) {
        for key in keys {
            self.results.remove(&key);
            if !self.open.contains(&key) {
                self.open.push_back(key);
            }
        }
    }

    /// The story that is played now, and how many wait.
    pub fn busy(&self) -> Option<(&str, usize)> {
        let job = self.job.as_ref()?;
        Some((&job.key, self.open.len()))
    }

    /// Takes what is ready, and begins with the next one. True while there is
    /// something to do. `wait`: until this one is ready.
    pub fn go_on(&mut self, library: &Library, wait: bool) -> bool {
        if let Some(job) = &self.job {
            let result = if wait {
                job.result.recv().map_err(|_| TryRecvError::Disconnected)
            } else {
                job.result.try_recv()
            };
            let walked = match result {
                Ok(walked) => walked,
                Err(TryRecvError::Empty) => return true,
                Err(TryRecvError::Disconnected) => None,
            };
            if let Some(job) = self.job.take() {
                let result = told(library, &job, walked);
                self.results.insert(job.key, result);
            }
        }
        while let Some(key) = self.open.pop_front() {
            let entry = library.position(&key).map(|index| &library.entries[index]);
            let Some((entry, story)) = entry.and_then(|entry| Some((entry, entry.story()?))) else {
                continue;
            };
            let ready = library.stories();
            let ready = ready.filter_map(|story| story::compile(story, &library.names).ok());
            let stories: Stories = ready.map(|(story, _)| story).collect();
            let (id, world) = (story.id, library.world.clone());
            let (sender, result) = channel();
            std::thread::spawn(move || {
                let walked = walk(&stories, &world, id, Bounds::default());
                // Nobody waits for it any more: that is no problem.
                let _ = sender.send(walked);
            });
            self.job = Some(Job {
                of: mark(library, entry),
                key,
                result,
            });
            return true;
        }
        false
    }

    /// The result for a story, and whether the story is still the same.
    pub fn of(&self, library: &Library, entry: &Entry) -> Option<(&Result, bool)> {
        let result = self.results.get(&entry.key)?;
        Some((result, result.of == mark(library, entry)))
    }
}

fn told(library: &Library, job: &Job, walked: Option<Walked>) -> Result {
    let Some(walked) = walked else {
        return Result {
            of: job.of,
            start: Sandbox::default(),
            rows: Vec::new(),
            stopped: false,
            states: 0,
            played: false,
        };
    };
    let entry = library.position(&job.key);
    let story = entry.and_then(|index| library.entries[index].story());
    let rows = walked.findings.into_iter().map(|finding| {
        let node = finding.node;
        let boxed = node.and_then(|id| graph::node(story?, id));
        let mut place = match (node, boxed) {
            (Some(id), Some(node)) => format!("{} {id}", graph::offer(&node.kind).label),
            (Some(id), None) => format!("Box {id}"),
            (None, _) => "The story".to_owned(),
        };
        if let Some((key, id)) = finding.inside.as_ref().and_then(|i| i.path.last()) {
            let piece = library.facts.piece(key);
            let name = piece.map_or(key.as_str(), |piece| piece.name.as_str());
            place += &format!(", in it box {id} of \"{name}\"");
        }
        Row {
            node,
            place,
            text: capital(&finding.words(&library.names, &library.facts.titles)),
            way: finding.way.filter(|way| !way.is_empty()),
        }
    });
    Result {
        of: job.of,
        rows: rows.collect(),
        start: walked.start,
        stopped: walked.stopped,
        states: walked.states,
        played: true,
    }
}

#[cfg(test)]
mod tests {
    use story::file::Kind;

    use super::*;
    use crate::stories::testing::Folder;
    use crate::stories::tryit::{Labels, Try};

    #[test]
    fn a_quest_that_gets_stuck_is_found_and_the_way_is_walked() {
        let folder = Folder::new("walks");
        let mut library = folder.library();
        let key = "flour_for_the_baker".to_owned();
        let index = library.position(&key).unwrap();
        let mut walks = Walks::default();
        walks.ask([key.clone(), key.clone()]);
        while walks.go_on(&library, true) {}
        let (result, same) = walks.of(&library, &library.entries[index]).unwrap();
        assert!(same && result.played && !result.stopped);
        assert!(result.rows.is_empty(), "{:?}", result.rows[0].text);
        // Nothing leads from the miller to the end any more.
        let history = library.entries[index].history.as_mut().unwrap();
        for node in &mut history.story.nodes {
            if let Kind::Piece { exits, .. } = &mut node.kind {
                exits[0].to = None;
            }
        }
        history.settle(false);
        library.check();
        let (_, same) = walks.of(&library, &library.entries[index]).unwrap();
        assert!(!same, "it is said that the story has changed");
        walks.ask([key]);
        while walks.go_on(&library, true) {}
        let (result, _) = walks.of(&library, &library.entries[index]).unwrap();
        let stuck = result.rows.iter().find(|row| row.way.is_some()).unwrap();
        assert!(stuck.text.contains("cannot end"), "{}", stuck.text);
        let way = stuck.way.clone().unwrap();
        let mut play = Try::default();
        play.follow(
            stuck.text.clone(),
            result.start.clone(),
            way,
            &library,
            index,
        );
        let labels = Labels::of(&library);
        let many = play.replay.as_ref().unwrap().steps.len();
        play.follow_to(many, &labels);
        let quest = play.character.quests.iter().next().unwrap().1;
        assert_eq!(quest.phase, story::Phase::Active);
        assert!(quest.stage.is_some());
        // And back again.
        play.follow_to(0, &labels);
        assert!(play.character.quests.iter().next().is_none());
    }
}
