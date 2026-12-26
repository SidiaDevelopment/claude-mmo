//! The stories and pieces of a data folder: reading, checking, saving, and what is done
//! to whole stories.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gamedata::GameData;
use ids::PieceId;
use story::file::{parse, Kind, QuestInfo, StoryFile};
use story::{
    overview, parse_piece, Edit, In, KnownStory, Names, NodeId, Overview, PieceFile, Problem,
    Sought, StoryEdit, StoryId, Usage, World,
};

use super::canvas::Look;
use super::facts::{Facts, StoryFacts};
use super::history::History;

/// In front of the keys of pieces: their folder, and no story can have it.
const PIECES: &str = "pieces/";

/// What an entry with the piece of this key is called.
pub fn piece_key(key: &str) -> String {
    format!("{PIECES}{key}")
}

/// What the entry of a file is called.
pub fn key_in(file: &In) -> String {
    match file {
        In::Story(key) => key.clone(),
        In::Piece(key) => piece_key(key),
    }
}

/// A story in the list, or a piece.
pub struct Entry {
    /// The name of its file without `.json`; for a piece with its folder.
    pub key: String,
    /// None: its file could not be read completely, so it must not be written.
    pub history: Option<History>,
    /// What could not be read.
    unreadable: Vec<Problem>,
    /// What could be read of such a file: other stories may ask about it.
    partial: Option<StoryFile>,
    /// The number in a file that could not be read, if there is one.
    id: Option<StoryId>,
    /// The text of the file when it was last read or written. None: there is
    /// no file yet.
    disk: Option<String>,
    /// What is wrong with it now. See [`Library::check`].
    pub problems: Vec<Problem>,
    /// For what the problems were worked out: revision and generation.
    checked: Option<(u64, u64)>,
    /// How it is looked at.
    pub look: Look,
}

impl Entry {
    /// As it is in its file.
    fn read(key: &str, text: String) -> Self {
        if let Some(bare) = key.strip_prefix(PIECES) {
            return Self::read_piece(key, bare, text);
        }
        let parsed = parse(key, &text);
        let mut unreadable = parsed.problems;
        let mut story = parsed.story;
        if let Some(found) = story.as_ref().filter(|story| story.key != key) {
            unreadable.push(Problem {
                severity: story::Severity::Error,
                story: key.to_owned(),
                node: None,
                reason: format!(
                    "the file is called {key}.json, but the key in it is {:?}",
                    found.key
                ),
            });
        }
        let id = story.as_ref().map(|story| story.id);
        let id = id.or_else(|| number_in(&text));
        let partial = if unreadable.is_empty() {
            None
        } else {
            story.take()
        };
        Self {
            key: key.to_owned(),
            history: story.map(|story| History::new(story, true)),
            unreadable,
            partial,
            id,
            disk: Some(text),
            problems: Vec::new(),
            checked: None,
            look: Look::default(),
        }
    }

    fn read_piece(key: &str, bare: &str, text: String) -> Self {
        let parsed = parse_piece(bare, &text);
        let mut unreadable = parsed.problems;
        let mut piece = parsed.piece;
        if let Some(found) = piece.as_ref().filter(|piece| piece.key != bare) {
            unreadable.push(Problem {
                severity: story::Severity::Error,
                story: bare.to_owned(),
                node: None,
                reason: format!(
                    "the file is called {bare}.json, but the key in it is {:?}",
                    found.key
                ),
            });
        }
        let id = piece.as_ref().map(|piece| StoryId(piece.id.0));
        let id = id.or_else(|| number_in(&text));
        if !unreadable.is_empty() {
            piece = None;
        }
        Self {
            key: key.to_owned(),
            history: piece.map(|piece| History::of_piece(piece, true)),
            unreadable,
            partial: None,
            id,
            disk: Some(text),
            problems: Vec::new(),
            checked: None,
            look: Look::default(),
        }
    }

    fn made(key: String, history: History) -> Self {
        Self {
            key,
            history: Some(history),
            unreadable: Vec::new(),
            partial: None,
            id: None,
            disk: None,
            problems: Vec::new(),
            checked: None,
            look: Look::default(),
        }
    }

    pub fn story(&self) -> Option<&StoryFile> {
        self.history.as_ref().map(|history| &history.story)
    }

    pub fn is_piece(&self) -> bool {
        self.key.starts_with(PIECES)
    }

    /// Without the folder: as it is in the file.
    pub fn bare_key(&self) -> &str {
        self.key.strip_prefix(PIECES).unwrap_or(&self.key)
    }

    /// Its number. Stories and pieces are counted apart.
    pub fn id(&self) -> Option<StoryId> {
        let own = self.history.as_ref().and_then(|h| h.own.as_ref());
        let own = own.map(|piece| StoryId(piece.id.0));
        own.or_else(|| self.story().map(|story| story.id))
            .or(self.id)
    }

    /// For the list: the key if there is no name.
    pub fn name(&self) -> &str {
        let name = self.story().map_or("", |story| story.name.trim());
        if name.is_empty() {
            self.bare_key()
        } else {
            name
        }
    }

    pub fn changed(&self) -> bool {
        self.history.as_ref().is_some_and(History::changed)
    }

    pub fn has_file(&self) -> bool {
        self.disk.is_some()
    }

    pub fn errors(&self) -> usize {
        self.problems.iter().filter(|p| p.is_error()).count()
    }

    /// Whether players may be in this stage: it is one in the file.
    pub fn is_saved_stage(&self, id: NodeId) -> bool {
        let saved = self.history.as_ref().and_then(History::saved);
        saved.is_some_and(|story| KnownStory::of(story).stages.contains(&id))
    }
}

/// The id in a text that is no story: enough not to give it to another one.
fn number_in(text: &str) -> Option<StoryId> {
    let (_, rest) = text.split_once("\"id\"")?;
    let rest = rest.trim_start().strip_prefix(':')?.trim_start();
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok().map(StoryId)
}

/// Why a story was not saved.
#[derive(Debug, PartialEq, Eq)]
pub enum NotSaved {
    /// Somebody else has written the file since it was read.
    ChangedOnDisk,
    Failed(String),
}

pub struct Library {
    pub folder: PathBuf,
    pub data: GameData,
    pub names: Names,
    pub facts: Facts,
    /// What there is without any story.
    pub world: World,
    pub entries: Vec<Entry>,
    /// Grows when something changes that other stories can ask about.
    pub generation: u64,
    /// How many steps there were that changed several stories together.
    groups: u64,
}

fn failed(what: &Path, error: impl std::fmt::Display) -> String {
    format!("{}: {error}", what.display())
}

impl Library {
    pub fn load(folder: &Path) -> Result<Self, String> {
        let (data, files) =
            GameData::load_with_story_files(folder).map_err(|error| error.to_string())?;
        let mut entries = Vec::new();
        let pieces = files.piece_keys.iter().map(|key| piece_key(key));
        for key in files.keys.iter().cloned().chain(pieces) {
            let path = folder.join("stories").join(format!("{key}.json"));
            let text = std::fs::read_to_string(&path).map_err(|e| failed(&path, e))?;
            entries.push(Entry::read(&key, text));
        }
        let mut library = Self {
            folder: folder.to_owned(),
            facts: Facts::of(&data),
            data,
            names: files.names,
            world: files.world,
            entries,
            generation: 0,
            groups: 0,
        };
        library.check();
        Ok(library)
    }

    /// Reads everything again. Stories that are not saved stay as they are,
    /// but for `drop`.
    pub fn reload(&mut self, drop: Option<usize>) -> Result<(), String> {
        let mut new = Self::load(&self.folder)?;
        for (index, old) in std::mem::take(&mut self.entries).into_iter().enumerate() {
            let place = new.entries.iter().position(|entry| entry.key == old.key);
            let keep = old.changed() && drop != Some(index);
            match place {
                Some(place) if keep || new.entries[place].disk == old.disk && !old.changed() => {
                    new.entries[place] = old;
                    new.entries[place].checked = None;
                }
                Some(place) => new.entries[place].look = old.look,
                None if keep => new.entries.push(old),
                None => {}
            }
        }
        new.sort();
        new.check();
        // Those that stay have steps with these numbers.
        new.groups = self.groups;
        *self = new;
        Ok(())
    }

    fn sort(&mut self) {
        self.entries.sort_by(|a, b| a.key.cmp(&b.key));
    }

    pub fn position(&self, key: &str) -> Option<usize> {
        self.entries.iter().position(|entry| entry.key == key)
    }

    pub fn path(&self, key: &str) -> PathBuf {
        self.folder.join("stories").join(format!("{key}.json"))
    }

    /// Finds the problems of every story that changed, or that asks about one
    /// that did. To be called after every change.
    pub fn check(&mut self) {
        let mut pieces = HashMap::new();
        for entry in self.entries.iter().filter(|entry| entry.is_piece()) {
            if let Some(piece) = entry.history.as_ref().and_then(History::piece) {
                // Those that are the same stay shared with what uses them.
                let same = self.names.pieces.get(&piece.key);
                let same = same.filter(|same| ***same == piece).cloned();
                let piece = same.unwrap_or_else(|| Arc::new(piece));
                pieces.insert(piece.key.clone(), piece);
            }
        }
        if pieces != self.names.pieces || pieces.len() != self.facts.pieces.len() {
            let mut list: Vec<_> = pieces.values().cloned().collect();
            list.sort_by(|a, b| (&a.name, &a.key).cmp(&(&b.name, &b.key)));
            self.names.pieces = pieces;
            self.facts.set_pieces(list);
            self.generation += 1;
        }
        let mut known = HashMap::new();
        let mut facts = Vec::new();
        for entry in self.entries.iter().filter(|entry| !entry.is_piece()) {
            let Some(story) = entry.story().or(entry.partial.as_ref()) else {
                continue;
            };
            known.insert(entry.key.clone(), KnownStory::of(story));
            facts.push(StoryFacts::of(story));
        }
        if known != self.names.stories || facts != self.facts.stories {
            self.names.stories = known;
            self.facts.set_stories(facts);
            self.generation += 1;
        }
        for entry in &mut self.entries {
            let revision = entry.history.as_ref().map_or(0, |h| h.revision);
            let now = Some((revision, self.generation));
            if entry.checked == now {
                continue;
            }
            entry.checked = now;
            entry.problems = match &entry.history {
                Some(history) => match history.piece() {
                    Some(piece) => story::check_piece(&piece, &self.names),
                    None => story::check(&history.story, &self.names),
                },
                None => entry.unreadable.clone(),
            };
            // Errors first; the order is otherwise that of the boxes.
            entry.problems.sort_by_key(|problem| !problem.is_error());
        }
    }

    /// The stories that can be read, without the pieces.
    pub fn stories(&self) -> impl Iterator<Item = &StoryFile> {
        let stories = self.entries.iter().filter(|entry| !entry.is_piece());
        stories.filter_map(Entry::story)
    }

    /// The pieces as they were at the last check.
    pub fn pieces(&self) -> impl Iterator<Item = &PieceFile> {
        self.facts.pieces.iter().map(AsRef::as_ref)
    }

    pub fn where_used(&self, sought: &Sought) -> Vec<Usage> {
        story::where_used(self.stories(), self.pieces(), sought)
    }

    /// Changes several stories and pieces as one step. How many it were.
    pub fn change_all(&mut self, edits: BTreeMap<String, StoryEdit>) -> usize {
        self.groups += 1;
        let mut changed = 0;
        for (key, edit) in edits {
            let entry = self.entries.iter_mut().find(|entry| entry.key == key);
            if let Some(history) = entry.and_then(|entry| entry.history.as_mut()) {
                let before = history.revision;
                history.change(self.groups, |story| edit.apply(story));
                changed += usize::from(history.revision != before);
            }
        }
        changed
    }

    /// Brings all boxes that use a piece up to date, as one step. How many
    /// files were changed.
    pub fn renew_boxes(&mut self, piece: &PieceFile) -> usize {
        self.groups += 1;
        let mut changed = 0;
        for history in self.entries.iter_mut().filter_map(|e| e.history.as_mut()) {
            let old = |kind: &Kind| renewed(piece, kind).is_some_and(|new| new != *kind);
            if !history.story.nodes.iter().any(|node| old(&node.kind)) {
                continue;
            }
            history.change(self.groups, |story| {
                for node in &mut story.nodes {
                    if let Some(new) = renewed(piece, &node.kind) {
                        node.kind = new;
                    }
                }
            });
            changed += 1;
        }
        changed
    }

    pub fn overview(&self) -> Overview {
        let mut all = overview(self.stories(), &self.facts.titles);
        // What a piece gives is not in the overview, but in the table.
        let rows = story::rewards_table(self.stories(), &self.names, &self.facts.titles);
        let lines = all.lines.iter_mut().flat_map(|line| &mut line.quests);
        for card in lines.chain(&mut all.single) {
            let own = rows.iter().filter(|row| row.story == card.key);
            for (row, at) in own.filter_map(|row| Some((row, row.at.as_ref()?))) {
                if card.rewards.iter().any(|known| known.node == at.node) {
                    continue;
                }
                let mut goods: Vec<String> = Vec::new();
                for item in &row.items {
                    goods.push(format!("{} {}", item.count.text, item.name));
                }
                if row.gold.number != Some(0) {
                    goods.push(amount(&row.gold, "gold"));
                }
                if row.experience.number != Some(0) {
                    goods.push(amount(&row.experience, "experience"));
                }
                card.rewards.push(story::Reward {
                    node: at.node,
                    text: goods.join(", "),
                });
            }
        }
        all
    }

    /// Changes what several stories say about their quests, as one step. False
    /// if there is nothing to change.
    pub fn edit(&mut self, edits: Vec<Edit>) -> bool {
        self.groups += 1;
        let mut changed = false;
        for edit in edits {
            let entry = self.entries.iter_mut().find(|entry| entry.key == edit.key);
            if let Some(history) = entry.and_then(|entry| entry.history.as_mut()) {
                history.change(self.groups, |story| story.quest = Some(edit.quest));
                changed = true;
            }
        }
        changed
    }

    /// Takes a step back, or makes it again: the last one of a story, or the
    /// last one that was made to the storylines. One that changed several
    /// stories does so in all of them, or not at all: `Err` says why.
    pub fn step(&mut self, index: Option<usize>, redo: bool) -> Result<(), String> {
        for entry in &mut self.entries {
            if let Some(history) = &mut entry.history {
                history.settle(false);
            }
        }
        let next = |entry: &Entry| entry.history.as_ref()?.next_group(redo);
        let group = match index {
            Some(index) => next(&self.entries[index]).unwrap_or(0),
            None => {
                let groups = self.entries.iter().filter_map(|entry| {
                    let history = entry.history.as_ref()?;
                    let all = 1..=self.groups;
                    let mut all: Vec<u64> = all.filter(|g| history.has_group(*g, redo)).collect();
                    if redo {
                        all.reverse();
                    }
                    all.pop()
                });
                let last = if redo { groups.min() } else { groups.max() };
                last.unwrap_or(0)
            }
        };
        if group == 0 {
            let history = index.and_then(|index| self.entries[index].history.as_mut());
            match history {
                Some(history) if redo => history.redo(),
                Some(history) => history.undo(),
                None => {}
            }
            return Ok(());
        }
        let has = |entry: &&Entry| {
            let history = entry.history.as_ref();
            history.is_some_and(|history| history.has_group(group, redo))
        };
        let mut together = self.entries.iter().filter(has);
        if let Some(entry) = together.find(|entry| next(entry) != Some(group)) {
            return Err(format!(
                "That step also changed \"{}\", which was changed again since then. Open it and \
                 take that back first.",
                entry.name()
            ));
        }
        for entry in &mut self.entries {
            let history = entry.history.as_mut();
            if let Some(history) = history.filter(|h| h.next_group(redo) == Some(group)) {
                if redo {
                    history.redo();
                } else {
                    history.undo();
                }
            }
        }
        Ok(())
    }

    /// Whether a step of the storylines can be taken back, or made again.
    pub fn can_step(&self, redo: bool) -> bool {
        let mut histories = self.entries.iter().filter_map(|e| e.history.as_ref());
        histories.any(|history| (1..=self.groups).any(|g| history.has_group(g, redo)))
    }

    /// Writes a story to its file. `anyway`: also over what somebody else has
    /// written there.
    pub fn save(&mut self, index: usize, anyway: bool) -> Result<PathBuf, NotSaved> {
        let path = self.path(&self.entries[index].key);
        let entry = &mut self.entries[index];
        let Some(history) = &mut entry.history else {
            return Err(NotSaved::Failed(
                "The file could not be read completely, so it is not written: what could not \
                 be read would be lost."
                    .to_owned(),
            ));
        };
        let there = match std::fs::read_to_string(&path) {
            Ok(text) => Some(text),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(NotSaved::Failed(failed(&path, error))),
        };
        if !anyway && there.is_some() && there != entry.disk {
            return Err(NotSaved::ChangedOnDisk);
        }
        let text = history.to_json();
        if let Some(folder) = path.parent() {
            // Fails again below, with a message.
            let _ = std::fs::create_dir_all(folder);
        }
        std::fs::write(&path, &text).map_err(|e| NotSaved::Failed(failed(&path, e)))?;
        history.mark_saved();
        entry.disk = Some(text);
        Ok(path)
    }

    /// The pieces that a story uses, also through other pieces, and that have
    /// no file yet.
    pub fn new_pieces_of(&self, index: usize) -> Vec<usize> {
        let mut found: Vec<usize> = Vec::new();
        let mut open = vec![index];
        let mut seen = HashSet::new();
        while let Some(index) = open.pop() {
            for node in self.entries[index]
                .story()
                .into_iter()
                .flat_map(|s| &s.nodes)
            {
                let Kind::Piece { piece, .. } = &node.kind else {
                    continue;
                };
                let used = self.position(&piece_key(piece));
                if let Some(used) = used.filter(|used| seen.insert(*used)) {
                    open.push(used);
                    if !self.entries[used].has_file() {
                        found.push(used);
                    }
                }
            }
        }
        // Those in others first.
        found.reverse();
        found
    }

    /// A number that no story has or had.
    fn next_id(&self) -> Result<StoryId, String> {
        let mut highest = 0;
        for entry in self.entries.iter().filter(|entry| !entry.is_piece()) {
            match entry.id() {
                Some(id) => highest = highest.max(id.0),
                None => {
                    return Err(format!(
                        "The number of the story \"{}\" cannot be read. Repair its file first, \
                         or a new story could get the same number.",
                        entry.key
                    ))
                }
            }
        }
        let retired = self.names.retired.iter().map(|id| id.0).max();
        let highest = highest.max(retired.unwrap_or(0));
        let next = highest.checked_add(1).map(StoryId);
        next.ok_or_else(|| "There are no more numbers for stories.".to_owned())
    }

    /// A key made of a name that no story has.
    pub fn free_key(&self, name: &str) -> String {
        self.free_key_in("", name)
    }

    fn free_key_in(&self, folder: &str, name: &str) -> String {
        let wish = format!("{folder}{}", key_of(name));
        let taken = |key: &String| self.position(key).is_some() || self.path(key).exists();
        let others = (2..).map(|n| format!("{wish}_{n}"));
        let mut keys = std::iter::once(wish.clone()).chain(others);
        keys.find(|key| !taken(key)).unwrap_or(wish)
    }

    /// Adds a story to the list. It has no file before it is saved.
    pub fn create(&mut self, name: &str, quest: bool) -> Result<usize, String> {
        let key = self.free_key(name);
        let mut story = blank(self.next_id()?, &key, name.trim())
            .ok_or_else(|| "A new story cannot be made.".to_owned())?;
        story.quest = quest.then(QuestInfo::default);
        Ok(self.insert(story))
    }

    pub fn duplicate(&mut self, index: usize) -> Result<usize, String> {
        let entry = &self.entries[index];
        if let Some(mut piece) = entry.history.as_ref().and_then(History::piece) {
            piece.id = self.next_piece_id()?;
            piece.key = self.free_piece_key(&piece.key);
            piece.name = format!("{} (copy)", piece.name);
            return Ok(self.insert_piece(piece));
        }
        let Some(mut story) = entry.story().cloned() else {
            return Err("What cannot be read cannot be copied.".to_owned());
        };
        story.id = self.next_id()?;
        let key = self.free_key(&story.key);
        story.rename_story(&entry.key, &key);
        story.key = key;
        story.name = format!("{} (copy)", story.name);
        Ok(self.insert(story))
    }

    fn insert(&mut self, story: StoryFile) -> usize {
        let key = story.key.clone();
        let made = Entry::made(key.clone(), History::new(story, false));
        self.entries.push(made);
        self.sort();
        self.check();
        self.position(&key).unwrap_or(0)
    }

    /// A number that no piece has or had.
    fn next_piece_id(&self) -> Result<PieceId, String> {
        let pieces = self.entries.iter().filter(|entry| entry.is_piece());
        let ids: Option<Vec<u16>> = pieces.map(|entry| entry.id().map(|id| id.0)).collect();
        let ids = ids.ok_or(
            "The number of a piece cannot be read. Repair its file first, or a new piece could \
             get the same number.",
        )?;
        let retired = self.names.retired_pieces.iter().map(|id| id.0);
        let highest = ids.into_iter().chain(retired).max().unwrap_or(0);
        let next = highest.checked_add(1).map(PieceId);
        next.ok_or_else(|| "There are no more numbers for pieces.".to_owned())
    }

    /// A key for a piece made of a name, without the folder.
    pub fn free_piece_key(&self, name: &str) -> String {
        let key = self.free_key_in(PIECES, name);
        key.strip_prefix(PIECES).unwrap_or(&key).to_owned()
    }

    /// Adds an empty piece: its entrance and one way out.
    pub fn create_piece(&mut self, name: &str) -> Result<usize, String> {
        let key = self.free_piece_key(name);
        let piece = blank_piece(self.next_piece_id()?, &key, name.trim());
        let piece = piece.ok_or_else(|| "A new piece cannot be made.".to_owned())?;
        Ok(self.insert_piece(piece))
    }

    fn insert_piece(&mut self, piece: PieceFile) -> usize {
        let key = piece_key(&piece.key);
        let made = Entry::made(key.clone(), History::of_piece(piece, false));
        self.entries.push(made);
        self.sort();
        self.check();
        self.position(&key).unwrap_or(0)
    }

    /// Makes a piece of some boxes of a story, which uses it from then on.
    /// Returns the key of its entry.
    pub fn cut_out(
        &mut self,
        index: usize,
        nodes: &[NodeId],
        name: &str,
    ) -> Result<String, String> {
        let id = self.next_piece_id()?;
        let key = self.free_piece_key(name);
        let story = self.entries[index].story();
        let story = story.ok_or("This file cannot be read.")?;
        let cut = story.cut_out(nodes, id, &key, name.trim());
        let cut = cut.map_err(|refused| super::words::plain_words(&refused.to_string()))?;
        if let Some(history) = &mut self.entries[index].history {
            cut.edit.apply(&mut history.story);
            history.settle(false);
        }
        self.insert_piece(cut.piece);
        Ok(piece_key(&key))
    }

    /// The names of the other stories that ask about this one.
    pub fn asked_by(&self, index: usize) -> Vec<String> {
        let key = &self.entries[index].key;
        let others = self.entries.iter().filter(|entry| entry.key != *key);
        let asking = others.filter(|entry| entry.story().is_some_and(|story| asks(story, key)));
        asking.map(|entry| entry.name().to_owned()).collect()
    }

    /// Deletes a story and its file. Its number is noted as used.
    pub fn delete(&mut self, index: usize) -> Result<(), String> {
        let entry = &self.entries[index];
        let is_piece = entry.is_piece();
        if entry.has_file() {
            let Some(id) = entry.id() else {
                return Err(
                    "The number in this file cannot be read, so it cannot be noted as used. \
                     Repair or delete the file by hand."
                        .to_owned(),
                );
            };
            let list = self.folder.join("retired.toml");
            let before = std::fs::read_to_string(&list).map_err(|e| failed(&list, e))?;
            let kind = if is_piece { "piece" } else { "story" };
            let after = retire(&before, kind, id).map_err(|e| failed(&list, e))?;
            std::fs::write(&list, after).map_err(|e| failed(&list, e))?;
            let path = self.path(&entry.key);
            if let Err(error) = std::fs::remove_file(&path) {
                if error.kind() != std::io::ErrorKind::NotFound {
                    // A story with a number that is noted as used is refused.
                    let back = std::fs::write(&list, before);
                    let more = back.err().map(|e| format!("; {}", failed(&list, e)));
                    return Err(failed(&path, error) + &more.unwrap_or_default());
                }
            }
            if is_piece {
                self.names.retired_pieces.insert(PieceId(id.0));
            } else {
                self.names.retired.insert(id);
            }
        }
        self.entries.remove(index);
        self.generation += 1;
        self.check();
        Ok(())
    }

    /// Gives a story another key, in its file name and in the conditions of
    /// all others. This is done on the disk at once.
    ///
    /// `bare`: without the folder of a piece.
    pub fn change_key(&mut self, index: usize, bare: &str) -> Result<usize, String> {
        let old = self.entries[index].key.clone();
        let is_piece = self.entries[index].is_piece();
        let key = if is_piece {
            piece_key(bare)
        } else {
            bare.to_owned()
        };
        let key = key.as_str();
        if key == old {
            return Ok(index);
        }
        if bare != key_of(bare) {
            return Err("A key has only small letters, digits and _.".to_owned());
        }
        if self.position(key).is_some() || self.path(key).exists() {
            return Err(format!("There is one with the key \"{bare}\" already."));
        }
        let asking = |entry: &Entry| {
            let story = entry.story();
            story.is_some_and(|story| asks(story, &old))
        };
        let affected: Vec<usize> = (0..self.entries.len())
            .filter(|i| *i == index || asking(&self.entries[*i]))
            .collect();
        if self.entries[index].history.is_none() {
            return Err("What cannot be read cannot get another key.".to_owned());
        }
        if affected.iter().any(|i| self.entries[*i].changed()) {
            return Err(
                "Save this story and those that ask about it first: the key is changed in the \
                 files at once."
                    .to_owned(),
            );
        }
        for i in affected {
            let Some(mut story) = self.entries[i].story().cloned() else {
                continue;
            };
            if is_piece {
                rename_piece(&mut story, &old, bare);
            } else {
                story.rename_story(&old, key);
            }
            let entry = &mut self.entries[i];
            if i == index {
                bare.clone_into(&mut story.key);
                key.clone_into(&mut entry.key);
                entry.disk = None;
            }
            // The steps back lead to the old key.
            let revision = entry.history.as_ref().map_or(0, |h| h.revision);
            let own = entry.history.as_ref().and_then(|h| h.own.clone());
            let mut history = match own {
                Some(mut piece) => {
                    piece.key.clone_from(&story.key);
                    piece.take_back(story);
                    History::of_piece(piece, true)
                }
                None => History::new(story, true),
            };
            history.revision = revision + 1;
            entry.history = Some(history);
            self.save(i, false).map_err(|error| match error {
                NotSaved::ChangedOnDisk => format!(
                    "The file of \"{}\" was changed by somebody else. Reload it.",
                    self.entries[i].key
                ),
                NotSaved::Failed(reason) => reason,
            })?;
        }
        let path = self.path(&old);
        std::fs::remove_file(&path).map_err(|e| failed(&path, e))?;
        self.sort();
        self.check();
        Ok(self.position(key).unwrap_or(0))
    }

    /// The keys of all stories that are not saved.
    pub fn unsaved(&self) -> Vec<String> {
        let changed = self.entries.iter().filter(|entry| entry.changed());
        changed.map(|entry| entry.name().to_owned()).collect()
    }
}

/// Whether a story or a piece has something to do with the entry of this key.
fn asks(story: &StoryFile, key: &str) -> bool {
    match key.strip_prefix(PIECES) {
        Some(key) => {
            let mut nodes = story.nodes.iter();
            nodes.any(|node| matches!(&node.kind, Kind::Piece { piece, .. } if piece == key))
        }
        None => story.other_stories().contains(key),
    }
}

fn rename_piece(story: &mut StoryFile, from: &str, to: &str) {
    let from = from.strip_prefix(PIECES).unwrap_or(from);
    for node in &mut story.nodes {
        if let Kind::Piece { piece, .. } = &mut node.kind {
            if piece == from {
                to.clone_into(piece);
            }
        }
    }
}

/// A box as it has to be for the piece as it is now. A way out that is gone
/// while just one is new has got another name: its line stays.
pub fn renewed(piece: &PieceFile, kind: &Kind) -> Option<Kind> {
    let mut kind = kind.clone();
    if let Kind::Piece {
        piece: key, exits, ..
    } = &mut kind
    {
        let now = piece.exits();
        let has = |name: &str| exits.iter().any(|exit| exit.exit == name);
        let new: Vec<&str> = now.iter().copied().filter(|name| !has(name)).collect();
        let gone = |name: &str| !now.contains(&name);
        let many = exits.iter().filter(|exit| gone(&exit.exit)).count();
        if let ([new], 1, true) = (new.as_slice(), many, *key == piece.key) {
            for exit in exits.iter_mut().filter(|exit| gone(&exit.exit)) {
                (*new).clone_into(&mut exit.exit);
            }
        }
    }
    piece.renew(&kind)
}

/// Small letters, digits and _, as the checks want it.
pub fn key_of(name: &str) -> String {
    let letters = name.chars().map(|c| match c.to_ascii_lowercase() {
        c if c.is_ascii_lowercase() || c.is_ascii_digit() => c,
        _ => ' ',
    });
    let words: String = letters.collect();
    let key = words.split_whitespace().collect::<Vec<_>>().join("_");
    if key.is_empty() {
        "story".to_owned()
    } else {
        key
    }
}

/// A story without boxes.
pub fn blank(id: StoryId, key: &str, name: &str) -> Option<StoryFile> {
    let text = serde_json::json!({
        "id": id.0, "key": key, "name": name, "vars": [], "last_var": 0, "last_node": 0,
        "nodes": [],
    });
    let parsed = parse(key, &text.to_string());
    parsed.story.filter(|_| parsed.problems.is_empty())
}

/// A piece in which nothing happens between its entrance and its way out.
fn blank_piece(id: PieceId, key: &str, name: &str) -> Option<PieceFile> {
    let text = serde_json::json!({
        "id": id.0, "key": key, "name": name, "inputs": [], "last_input": 0, "last_node": 2,
        "nodes": [
            { "id": 1, "at": [0, 0], "kind": "piece_in", "next": 2 },
            { "id": 2, "at": [320, 0], "kind": "piece_out", "name": "done" },
        ],
    });
    let parsed = parse_piece(key, &text.to_string());
    parsed.piece.filter(|_| parsed.problems.is_empty())
}

/// Adds the number of a story to the text of `retired.toml`, and changes
/// nothing else in it.
fn retire(text: &str, kind: &str, id: StoryId) -> Result<String, String> {
    let mut document: toml_edit::DocumentMut = text.parse().map_err(|e| format!("{e}"))?;
    let list = document
        .entry(kind)
        .or_insert(toml_edit::value(toml_edit::Array::new()));
    let list = list
        .as_array_mut()
        .ok_or("the list of numbers is no list")?;
    let known: HashSet<i64> = list.iter().filter_map(|n| n.as_integer()).collect();
    if !known.contains(&i64::from(id.0)) {
        list.push(i64::from(id.0));
    }
    Ok(document.to_string())
}

/// "40 gold", "gold: 40 + 10 x "helped"".
fn amount(cell: &story::Cell, of: &str) -> String {
    if cell.is_computed() {
        format!("{of}: {}", cell.text)
    } else {
        format!("{} {of}", cell.text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stories::testing::{Folder, EXAMPLES};

    fn text(library: &Library, key: &str) -> String {
        std::fs::read_to_string(library.path(key)).unwrap()
    }

    #[test]
    fn the_examples_are_saved_as_they_were() {
        let folder = Folder::new("same");
        let mut library = folder.library();
        assert_eq!(library.entries.len(), EXAMPLES.len() + 1, "and a piece");
        for index in 0..library.entries.len() {
            let entry = &library.entries[index];
            assert!(!entry.changed());
            assert_eq!(entry.errors(), 0);
            let key = entry.key.clone();
            let before = text(&library, &key);
            library.save(index, false).unwrap();
            assert_eq!(text(&library, &key), before, "{key}");
        }
    }

    #[test]
    fn a_new_story_gets_a_number_that_was_never_used() {
        let folder = Folder::new("numbers");
        let mut library = folder.library();
        let new = library.create("The lost cat!", true).unwrap();
        let entry = &library.entries[new];
        assert_eq!(
            (entry.key.as_str(), entry.id()),
            ("the_lost_cat", Some(StoryId(7)))
        );
        assert!(entry.changed() && !entry.has_file());
        // Not saved: it can go without a trace.
        library.delete(new).unwrap();
        let list = folder.path.join("retired.toml");
        let before = std::fs::read_to_string(&list).unwrap();
        let new = library.create("The lost cat!", true).unwrap();
        assert_eq!(library.entries[new].id(), Some(StoryId(7)));
        library.save(new, false).unwrap();
        library.delete(new).unwrap();
        assert!(!library.path("the_lost_cat").exists());
        let after = std::fs::read_to_string(&list).unwrap();
        assert_eq!(after, before.replace("story = []", "story = [7]"));
        let new = library.create("The lost cat!", true).unwrap();
        assert_eq!(library.entries[new].id(), Some(StoryId(8)));
        let copy = library
            .duplicate(library.position("merchant_shop").unwrap())
            .unwrap();
        assert_eq!(library.entries[copy].id(), Some(StoryId(9)));
        assert_eq!(library.entries[copy].key, "merchant_shop_2");
        assert_eq!(library.entries[copy].errors(), 0);
        // And the game data loads with the noted number.
        assert!(Library::load(&folder.path).is_ok());
    }

    #[test]
    fn a_file_that_cannot_be_read_is_never_written() {
        let folder = Folder::new("unreadable");
        let path = folder.path.join("stories/merchant_shop.json");
        let whole = std::fs::read_to_string(&path).unwrap();
        for broken in [
            whole.replace("\"say\"", "\"sing\""),
            whole[..whole.len() / 2].to_owned(),
        ] {
            std::fs::write(&path, &broken).unwrap();
            let mut library = folder.library();
            let index = library.position("merchant_shop").unwrap();
            assert!(library.entries[index].errors() > 0);
            assert!(matches!(
                library.save(index, true),
                Err(NotSaved::Failed(_))
            ));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), broken);
            // Its number is known all the same.
            let new = library.create("Another", false).unwrap();
            assert_eq!(library.entries[new].id(), Some(StoryId(7)));
        }
    }

    #[test]
    fn what_somebody_else_wrote_is_not_overwritten_unasked() {
        let folder = Folder::new("elsewhere");
        let mut library = folder.library();
        let index = library.position("merchant_shop").unwrap();
        let path = library.path("merchant_shop");
        let theirs = text(&library, "merchant_shop").replace("Good day", "Good night");
        std::fs::write(&path, &theirs).unwrap();
        let history = library.entries[index].history.as_mut().unwrap();
        history.story.name = "Mine".into();
        history.settle(false);
        assert_eq!(library.save(index, false), Err(NotSaved::ChangedOnDisk));
        library.reload(None).unwrap();
        assert_eq!(library.entries[index].name(), "Mine", "not saved: it stays");
        assert_eq!(library.save(index, false), Err(NotSaved::ChangedOnDisk));
        library.reload(Some(index)).unwrap();
        assert!(!library.entries[index].changed());
        library.save(index, false).unwrap();
        assert_eq!(text(&library, "merchant_shop"), theirs);
    }

    #[test]
    fn another_key_is_changed_everywhere() {
        let folder = Folder::new("key");
        let mut library = folder.library();
        let hunt = library.position("wolves_at_the_gate").unwrap();
        assert_eq!(library.asked_by(hunt).len(), 2);
        assert!(library.change_key(hunt, "merchant_shop").is_err());
        assert!(library.change_key(hunt, "Not good").is_err());
        let hunt = library.change_key(hunt, "hunt").unwrap();
        assert_eq!(library.entries[hunt].key, "hunt");
        assert!(!library.path("wolves_at_the_gate").exists());
        for key in ["merchant_shop", "the_scarred_pelt"] {
            assert!(text(&library, key).contains("\"hunt\""), "{key}");
        }
        assert!(library.unsaved().is_empty());
        let again = folder.library();
        assert_eq!(again.entries.iter().map(Entry::errors).sum::<usize>(), 0);
    }

    #[test]
    fn a_change_is_checked_in_every_story_that_asks_about_it() {
        let folder = Folder::new("asks");
        let mut library = folder.library();
        let hunt = library.position("wolves_at_the_gate").unwrap();
        let shop = library.position("merchant_shop").unwrap();
        let history = library.entries[hunt].history.as_mut().unwrap();
        history.story.quest = None;
        history.settle(false);
        library.check();
        assert!(library.entries[shop].errors() > 0);
        library.entries[hunt].history.as_mut().unwrap().undo();
        library.check();
        assert_eq!(library.entries[shop].errors(), 0);
    }

    #[test]
    fn a_change_to_several_stories_is_one_step() {
        let folder = Folder::new("together");
        let mut library = folder.library();
        let first = library.position("flour_for_the_baker").unwrap();
        let last = library.position("the_men_behind_the_wolves").unwrap();
        let given = &library.overview().lines[0].quests[0].rewards;
        assert_eq!(given[0].text, "3 Health Potion, 40 gold, 80 experience");
        let order = |library: &Library| -> Vec<String> {
            let line = library.overview().lines.remove(0);
            line.quests.into_iter().map(|quest| quest.key).collect()
        };
        let before = order(&library);
        let line = "Trouble at the gate";
        let edits = story::put_in_line(library.stories(), &before[3], line, 0).unwrap();
        assert_eq!(edits.len(), 4);
        assert!(library.edit(edits));
        let after = order(&library);
        assert_eq!(after[0], "the_men_behind_the_wolves");
        assert!(library.can_step(false) && !library.can_step(true));
        // From one of the stories: all go back.
        library.step(Some(first), false).unwrap();
        assert_eq!(order(&library), before);
        assert!(library.unsaved().is_empty());
        library.step(None, true).unwrap();
        assert_eq!(order(&library), after);
        // One of them was changed since then: none goes back.
        let history = library.entries[last].history.as_mut().unwrap();
        history.story.name = "Another".into();
        assert!(library.step(None, false).unwrap_err().contains("Another"));
        assert_eq!(order(&library), after);
        library.step(Some(last), false).unwrap();
        library.step(None, false).unwrap();
        assert!(library.unsaved().is_empty());
    }

    #[test]
    fn keys_are_made_of_names() {
        assert_eq!(key_of("  Wolves, at the Gate! "), "wolves_at_the_gate");
        assert_eq!(key_of("???"), "story");
    }
}
