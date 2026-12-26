//! The stories in `stories/<key>.json`. Their format, checks and rules are in
//! the crate `story`; this only finds the files and the things they name.

use std::collections::HashSet;
use std::fmt;
use std::path::Path;

use ids::{Id, StoryId};
use story::file::{parse, Parsed};
use story::{KnownNpc, KnownStory, Names, Problem, Stories, StoryTitle, Titles};

use crate::numbers::File;
use crate::{DataError, GameData, Registry, Thing};

/// All story files as they are, and what they can refer to.
#[derive(Debug, Clone)]
pub struct StoryFiles {
    /// By file name.
    pub files: Vec<Parsed>,
    /// Without `.json`, for each of `files`.
    pub keys: Vec<String>,
    pub names: Names,
    /// How the same things are called in plain English.
    pub titles: Titles,
}

/// `flour.json: node 3: there is no item "flower"`
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoryProblem {
    /// Without its folder.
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

pub(crate) fn retired(file: &mut File) -> Result<HashSet<StoryId>, DataError> {
    let numbers = file.take::<Vec<i64>>(StoryId::KIND)?.unwrap_or_default();
    let ids = numbers.into_iter().map(StoryId::from_number);
    ids.collect::<Result<_, _>>()
        .map_err(|e| DataError::Invalid(format!("{}: story: {e}", file.name)))
}

fn keys<T: Thing>(things: &Registry<T>) -> impl Iterator<Item = (String, T::Id)> + '_ {
    things.iter().map(|t| (t.key().to_owned(), t.id()))
}

impl StoryFiles {
    /// Without the folder `stories` there are none.
    pub(crate) fn read(
        dir: &Path,
        data: &GameData,
        retired: HashSet<StoryId>,
    ) -> Result<Self, DataError> {
        let dir = dir.join("stories");
        let failed = |path: &Path, source| DataError::Io {
            path: path.to_owned(),
            source,
        };
        let mut paths = Vec::new();
        if dir.is_dir() {
            for entry in std::fs::read_dir(&dir).map_err(|e| failed(&dir, e))? {
                paths.push(entry.map_err(|e| failed(&dir, e))?.path());
            }
        }
        paths.retain(|p| p.extension().is_some_and(|x| x == "json"));
        paths.sort();

        let npcs = data.npcs.iter().map(|npc| {
            let shop = !npc.sells.is_empty();
            (npc.key.clone(), KnownNpc { id: npc.id, shop })
        });
        let mut names = Names {
            persons: data.people.iter().flat_map(|p| keys(&p.persons)).collect(),
            npcs: npcs.collect(),
            monsters: keys(&data.monsters).collect(),
            items: keys(&data.items).collect(),
            spots: data.people.iter().flat_map(|p| keys(&p.spots)).collect(),
            stories: Default::default(),
            retired,
        };
        let persons = data.people.iter().flat_map(|p| p.persons.iter());
        let persons = persons.map(|person| (person.key.clone(), person.name.clone()));
        let npcs = data.npcs.iter();
        let npcs = npcs.map(|npc| (npc.key.clone(), npc.name.clone()));
        let monsters = data.monsters.iter();
        let items = data.items.iter();
        // Spots have no names, but keys like "gate_post".
        let spots = names.spots.keys();
        let mut titles = Titles {
            who: persons.chain(npcs).collect(),
            monsters: monsters.map(|m| (m.key.clone(), m.name.clone())).collect(),
            items: items.map(|i| (i.key.clone(), i.name.clone())).collect(),
            spots: spots
                .map(|key| (key.clone(), key.replace('_', " ")))
                .collect(),
            stories: Default::default(),
        };
        let (mut files, mut file_keys) = (Vec::new(), Vec::new());
        for path in paths {
            let text = std::fs::read_to_string(&path).map_err(|e| failed(&path, e))?;
            let key = path.file_stem().unwrap_or_default().to_string_lossy();
            let mut parsed = parse(&key, &text);
            if let Some(story) = &parsed.story {
                if story.key != key {
                    parsed.problems.push(Problem {
                        severity: story::Severity::Error,
                        story: key.clone().into_owned(),
                        node: None,
                        reason: format!("a story must be in a file named {}.json", story.key),
                    });
                }
                // By the file, which nothing else can have.
                names
                    .stories
                    .insert(key.clone().into_owned(), KnownStory::of(story));
                titles
                    .stories
                    .insert(key.clone().into_owned(), StoryTitle::of(story));
            }
            files.push(parsed);
            file_keys.push(key.into_owned());
        }
        Ok(Self {
            files,
            keys: file_keys,
            names,
            titles,
        })
    }

    /// Everything that is wrong with any story, errors and warnings.
    pub fn problems(&self) -> Vec<StoryProblem> {
        let files = self.files.iter().zip(&self.keys);
        let problems = files.flat_map(|(file, key)| {
            let problems = file.check(&self.names).into_iter();
            problems.map(move |problem| StoryProblem {
                file: format!("{key}.json"),
                problem,
            })
        });
        problems.collect()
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
