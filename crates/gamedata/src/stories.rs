//! The stories in `stories/<key>.json` and the pieces that they use, in
//! `stories/pieces` and the folders in it, where a file can have any name. Their
//! format, checks and rules are in the crate `story`; this only finds the files
//! and the things they name.

use std::collections::HashSet;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ids::asset::{file_in, files, Claimed};
use ids::StoryId;
use story::file::{parse, Parsed};
use story::{
    parse_piece, KnownNpc, KnownStory, Names, ParsedPiece, PieceTitle, Problem, Stories,
    StoryTitle, Titles, World,
};

use crate::{DataError, GameData, Registry, Thing};

/// All story files as they are, and what they can refer to.
#[derive(Debug, Clone)]
pub struct StoryFiles {
    /// By file name.
    pub files: Vec<Parsed>,
    /// Without `.json`, for each of `files`.
    pub keys: Vec<String>,
    /// By file name.
    pub pieces: Vec<ParsedPiece>,
    /// The files within `pieces`, without `.json`, for each of `pieces`:
    /// "pay_for_it", "trade/pay".
    pub piece_files: Vec<String>,
    pub names: Names,
    /// How the same things are called in plain English.
    pub titles: Titles,
    /// What there is without any story, for [`story::walk`].
    pub world: World,
}

/// `flour.json: node 3: there is no item "flower"`
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoryProblem {
    /// Within the folder `stories`: "flour.json", "pieces/pay.json".
    pub file: String,
    pub problem: Problem,
}

impl fmt::Display for StoryProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: ", self.file)?;
        if let Some(node) = self.problem.node {
            write!(f, "node {node}: ")?;
        }
        f.write_str(&self.problem.reason)
    }
}

pub(crate) fn lines(problems: &[StoryProblem]) -> String {
    let lines: Vec<String> = problems.iter().map(|p| format!("  {p}")).collect();
    lines.join("\n")
}

fn failed(path: &Path, source: std::io::Error) -> DataError {
    DataError::Io {
        path: path.to_owned(),
        source,
    }
}

/// Every piece in the folder and the folders in it, with its file without
/// `.json`.
fn pieces(dir: &Path) -> Result<Vec<(String, ParsedPiece)>, DataError> {
    let paths = files(dir, "json").map_err(|e| failed(dir, e))?;
    let pieces = paths.into_iter().map(|path| {
        let text = std::fs::read_to_string(&path).map_err(|e| failed(&path, e))?;
        let file = file_in(dir, &path.with_extension(""));
        let parsed = parse_piece(&file, &text);
        Ok((file, parsed))
    });
    pieces.collect()
}

/// Key and text of every `.json` in a folder, by name. Without the folder there
/// are none.
fn texts(dir: &Path) -> Result<Vec<(String, String)>, DataError> {
    let mut paths: Vec<PathBuf> = Vec::new();
    if dir.is_dir() {
        for entry in std::fs::read_dir(dir).map_err(|e| failed(dir, e))? {
            paths.push(entry.map_err(|e| failed(dir, e))?.path());
        }
    }
    paths.retain(|p| p.extension().is_some_and(|x| x == "json"));
    paths.sort();
    let texts = paths.into_iter().map(|path| {
        let text = std::fs::read_to_string(&path).map_err(|e| failed(&path, e))?;
        let key = path.file_stem().unwrap_or_default().to_string_lossy();
        Ok((key.into_owned(), text))
    });
    texts.collect()
}

fn wrong(file: &str, reason: String) -> Problem {
    Problem {
        severity: story::Severity::Error,
        story: file.to_owned(),
        node: None,
        reason,
    }
}

/// Loot of the monsters that are on a map, and what shops sell.
fn world(data: &GameData) -> World {
    let spawners = data.maps.iter().flat_map(|map| &map.spawner);
    let monsters: HashSet<_> = spawners.map(|spawner| spawner.monster).collect();
    let loot = monsters.iter().filter_map(|id| data.monsters.get(*id));
    let loot = loot.flat_map(|monster| monster.loot.iter().map(|loot| loot.item));
    let placed = data.maps.iter().flat_map(|map| &map.npc);
    let shops = placed.filter_map(|placed| data.npcs.get(placed.npc));
    let items = loot.chain(shops.flat_map(|npc| npc.sells.iter().copied()));
    World {
        items: items.collect(),
        monsters,
    }
}

fn keys<T: Thing>(things: &Registry<T>) -> impl Iterator<Item = (String, T::Id)> + '_ {
    things.iter().map(|t| (t.key().to_owned(), t.id()))
}

/// What stories can name but other stories, and what it is called.
fn named(data: &GameData, retired: HashSet<StoryId>) -> (Names, Titles) {
    let npcs = data.npcs.iter().map(|npc| {
        let shop = !npc.sells.is_empty();
        (npc.key.clone(), KnownNpc { id: npc.id, shop })
    });
    let names = Names {
        persons: data.people.iter().flat_map(|p| keys(&p.persons)).collect(),
        npcs: npcs.collect(),
        monsters: keys(&data.monsters).collect(),
        items: keys(&data.items).collect(),
        spots: data.people.iter().flat_map(|p| keys(&p.spots)).collect(),
        areas: data
            .maps
            .iter()
            .flat_map(|m| m.area.iter().map(|a| (a.key.clone(), a.id)))
            .collect(),
        objects: data
            .maps
            .iter()
            .flat_map(|m| m.object.iter().map(|o| (o.key.clone(), o.id)))
            .collect(),
        pieces: Default::default(),
        stories: Default::default(),
        retired,
    };
    let persons = data.people.iter().flat_map(|p| p.persons.iter());
    let persons = persons.map(|person| (person.key.clone(), person.name.clone()));
    let npcs = data.npcs.iter();
    let npcs = npcs.map(|npc| (npc.key.clone(), npc.name.clone()));
    let monsters = data.monsters.iter();
    let items = data.items.iter();
    let spots = data.people.iter().flat_map(|p| p.spots.iter());
    let areas = data.maps.iter().flat_map(|m| &m.area);
    let objects = data.maps.iter().flat_map(|m| &m.object);
    let titles = Titles {
        who: persons.chain(npcs).collect(),
        monsters: monsters.map(|m| (m.key.clone(), m.name.clone())).collect(),
        items: items.map(|i| (i.key.clone(), i.name.clone())).collect(),
        spots: spots.map(|s| (s.key.clone(), s.name.clone())).collect(),
        areas: areas.map(|a| (a.key.clone(), a.name.clone())).collect(),
        objects: objects.map(|o| (o.key.clone(), o.name.clone())).collect(),
        pieces: Default::default(),
        stories: Default::default(),
    };
    (names, titles)
}

impl StoryFiles {
    /// `claimed`: the ids that other assets have.
    pub(crate) fn read(
        dir: &Path,
        data: &GameData,
        retired: HashSet<StoryId>,
        mut claimed: Claimed,
    ) -> Result<Self, DataError> {
        let dir = dir.join("stories");

        let (mut names, mut titles) = named(data, retired);
        let (mut parsed_pieces, mut piece_files) = (Vec::new(), Vec::new());
        for (file, mut parsed) in pieces(&dir.join("pieces"))? {
            if let Some(piece) = &parsed.piece {
                match claimed.claim(piece.id, &format!("pieces/{file}.json")) {
                    Ok(()) => {
                        titles.pieces.insert(piece.id, PieceTitle::of(piece));
                        names.pieces.insert(piece.id, Arc::new(piece.clone()));
                    }
                    Err(reason) => parsed.problems.push(wrong(&file, reason)),
                }
            }
            parsed_pieces.push(parsed);
            piece_files.push(file);
        }
        let (mut files, mut keys) = (Vec::new(), Vec::new());
        for (key, text) in texts(&dir)? {
            let mut parsed = parse(&key, &text);
            if let Some(story) = &parsed.story {
                if story.key != key {
                    let reason = format!("this must be in a file named {}.json", story.key);
                    parsed.problems.push(wrong(&key, reason));
                }
                // By the file, which nothing else can have.
                names.stories.insert(key.clone(), KnownStory::of(story));
                titles.stories.insert(key.clone(), StoryTitle::of(story));
            }
            files.push(parsed);
            keys.push(key);
        }
        Ok(Self {
            files,
            keys,
            pieces: parsed_pieces,
            piece_files,
            names,
            titles,
            world: world(data),
        })
    }

    /// Goes by other game data from now on: for an editor of maps that has changed what
    /// stories name.
    pub fn go_by(&mut self, data: &GameData) {
        let retired = std::mem::take(&mut self.names.retired);
        let (mut names, mut titles) = named(data, retired);
        names.stories = std::mem::take(&mut self.names.stories);
        names.pieces = std::mem::take(&mut self.names.pieces);
        titles.stories = std::mem::take(&mut self.titles.stories);
        titles.pieces = std::mem::take(&mut self.titles.pieces);
        (self.names, self.titles) = (names, titles);
        self.world = world(data);
    }

    /// Everything that is wrong with any piece or story, errors and warnings.
    pub fn problems(&self) -> Vec<StoryProblem> {
        let pieces = self.pieces.iter().zip(&self.piece_files);
        let pieces = pieces.flat_map(|(piece, file)| {
            let problems = piece.check(&self.names).into_iter();
            problems.map(move |problem| StoryProblem {
                file: format!("pieces/{file}.json"),
                problem,
            })
        });
        let files = self.files.iter().zip(&self.keys);
        let problems = files.flat_map(|(file, key)| {
            let problems = file.check(&self.names).into_iter();
            problems.map(move |problem| StoryProblem {
                file: format!("{key}.json"),
                problem,
            })
        });
        pieces.chain(problems).collect()
    }

    /// Err: all errors. Warnings are logged.
    pub fn compile(&self) -> Result<Stories, DataError> {
        let problems = self.problems();
        let (errors, warnings): (Vec<_>, Vec<_>) =
            problems.into_iter().partition(|p| p.problem.is_error());
        for warning in warnings {
            tracing::warn!("story {warning}");
        }
        if !errors.is_empty() {
            return Err(DataError::Stories(errors));
        }
        let files = self.files.iter().filter_map(|file| file.story.as_ref());
        // Err cannot be: the same checks have just found nothing.
        let stories = files.filter_map(|file| story::compile(file, &self.names).ok());
        Ok(stories.map(|(story, _)| story).collect())
    }
}
