//! Finding things in stories and pieces: by words, and by what uses them.

use std::collections::BTreeSet;

use ids::AssetId;

use crate::file::{Kind, Node, StoryFile};
use crate::{Held, NodeId, PieceFile, SlotAt, SlotType, Titles, VarId, Words};

/// Which file: a story by its key, a piece by its id.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum In {
    Story(String),
    Piece(AssetId),
}

/// Where in the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum HitAt {
    /// Its name or its key.
    Name,
    Summary,
    /// The name of its storyline.
    Line,
    Var(VarId),
    /// Of a piece.
    Input(u16),
    Node(NodeId),
    /// The ids of a group and of a note.
    Group(u32),
    Note(u32),
}

/// See [`search`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub file: In,
    pub at: HitAt,
    /// The whole text in which it was found.
    pub text: String,
}

/// Everything that has these words in it, in capitals or not: texts, names of
/// things and people, keys, kinds of boxes. For one story, pass only that.
///
/// In the order of the files and of the boxes in them. A box is there once,
/// with the first of its texts that has the words. An empty search finds
/// nothing.
pub fn search<'a>(
    stories: impl IntoIterator<Item = &'a StoryFile>,
    pieces: impl IntoIterator<Item = &'a PieceFile>,
    titles: &Titles,
    words: &str,
) -> Vec<Hit> {
    let words = words.trim().to_lowercase();
    if words.is_empty() {
        return Vec::new();
    }
    let mut finder = Finder {
        titles,
        words,
        hits: Vec::new(),
    };
    for story in stories {
        let file = In::Story(story.key.clone());
        finder.look(&file, HitAt::Name, [&story.name, &story.key]);
        if let Some(quest) = &story.quest {
            finder.look(&file, HitAt::Summary, [&quest.summary]);
            finder.look(&file, HitAt::Line, [&quest.line]);
        }
        for var in &story.vars {
            finder.look(&file, HitAt::Var(var.id), [&var.name]);
        }
        finder.boxes(&file, story);
    }
    for piece in pieces {
        let file = In::Piece(piece.id);
        finder.look(&file, HitAt::Name, [&piece.name, &piece.key]);
        for input in &piece.inputs {
            finder.look(&file, HitAt::Input(input.id), [&input.name]);
        }
        finder.boxes(&file, &piece.as_story());
    }
    finder.hits
}

struct Finder<'a> {
    titles: &'a Titles,
    /// In small letters.
    words: String,
    hits: Vec<Hit>,
}

impl Finder<'_> {
    fn look<T: AsRef<str>>(&mut self, file: &In, at: HitAt, texts: impl IntoIterator<Item = T>) {
        let mut texts = texts.into_iter();
        let found = texts.find(|text| text.as_ref().to_lowercase().contains(&self.words));
        if let Some(text) = found {
            self.hits.push(Hit {
                file: file.clone(),
                at,
                text: text.as_ref().to_owned(),
            });
        }
    }

    fn boxes(&mut self, file: &In, story: &StoryFile) {
        let words = Words::new(story, self.titles);
        for node in &story.nodes {
            self.look(file, HitAt::Node(node.id), texts(node, &words));
        }
        for group in &story.canvas.groups {
            self.look(file, HitAt::Group(group.id), [&group.name]);
        }
        for note in &story.canvas.notes {
            self.look(file, HitAt::Note(note.id), [&note.text]);
        }
    }
}

/// Everything about a box that somebody could look for, what is written in it
/// first.
fn texts(node: &Node, words: &Words) -> Vec<String> {
    let kind = &node.kind;
    let mut texts: Vec<String> = kind.texts().into_iter().map(str::to_owned).collect();
    // Shown boxes by what they are.
    let shown: Vec<String> = texts.iter().map(|text| words.text(text)).collect();
    texts.extend(shown);
    texts.extend(words.value_box(kind));
    texts.extend(words.piece_box(kind));
    let slots = kind.slots().into_iter();
    let filled = slots.filter(|slot| matches!(slot.holds, Held::Key(_) | Held::Var(_)));
    for slot in filled {
        texts.push(words.slot(&slot));
        if let Held::Key(key) = slot.holds {
            texts.push(key);
        }
    }
    texts.extend(kind.key().map(str::to_owned));
    if let Kind::Piece {
        piece: Some(id), ..
    } = kind
    {
        texts.push(id.to_string());
    }
    if let Kind::PieceOut { name } = kind {
        texts.push(name.clone());
    }
    texts.push(kind.name().to_owned());
    texts.push(kind.name().replace('_', " "));
    texts
}

/// What [`where_used`] looks for, as the files name it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sought {
    /// Of any type but a number or yes and no. A spot is a [`SlotType::Place`].
    /// Another story is used by an `is` that asks for it, and by a quest that
    /// requires it.
    Thing(SlotType, String),
    /// A variable of the story with this key.
    Var(String, VarId),
    Piece(AssetId),
}

/// One place where something is used.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Usage {
    pub file: In,
    /// None: the quest itself requires it, or it is in the summary.
    pub node: Option<NodeId>,
    /// None: in a text, or in a box that is only there to give it.
    pub at: Option<SlotAt>,
    /// The input of a piece that has it as its default.
    pub input: Option<u16>,
}

/// Every place where something is used, in the order of the files.
pub fn where_used<'a>(
    stories: impl IntoIterator<Item = &'a StoryFile>,
    pieces: impl IntoIterator<Item = &'a PieceFile>,
    sought: &Sought,
) -> Vec<Usage> {
    let mut used = Vec::new();
    for story in stories {
        let file = In::Story(story.key.clone());
        let usage = Usage {
            file,
            node: None,
            at: None,
            input: None,
        };
        let is_whole = match (sought, &story.quest) {
            (Sought::Thing(SlotType::Story, key), Some(quest)) => quest.requires.contains(key),
            (Sought::Var(of, id), Some(quest)) if *of == story.key => shows(&quest.summary, *id),
            _ => false,
        };
        if is_whole {
            used.push(usage.clone());
        }
        let is_own = matches!(sought, Sought::Var(of, _) if *of == story.key);
        if is_own || !matches!(sought, Sought::Var(..)) {
            in_boxes(&mut used, &usage, &story.nodes, sought);
        }
    }
    for piece in pieces {
        let usage = Usage {
            file: In::Piece(piece.id),
            node: None,
            at: None,
            input: None,
        };
        if let Sought::Thing(takes, key) = sought {
            for input in &piece.inputs {
                if is_it(input.takes, &input.default, *takes, key) {
                    used.push(Usage {
                        input: Some(input.id),
                        ..usage.clone()
                    });
                }
            }
        }
        // A piece has no variables.
        if !matches!(sought, Sought::Var(..)) {
            in_boxes(&mut used, &usage, &piece.nodes, sought);
        }
    }
    used
}

fn in_boxes(used: &mut Vec<Usage>, usage: &Usage, nodes: &[Node], sought: &Sought) {
    for node in nodes {
        let mut here: BTreeSet<Option<SlotAt>> = BTreeSet::new();
        for slot in node.kind.slots() {
            let is_used = match sought {
                Sought::Thing(takes, key) => is_it(slot.takes, &slot.holds, *takes, key),
                Sought::Var(_, id) => slot.holds == Held::Var(*id),
                Sought::Piece(_) => false,
            };
            if is_used {
                here.insert(Some(slot.at));
            }
        }
        let is_box = match (sought, &node.kind) {
            (Sought::Thing(takes, key), kind) => {
                kind.gives() == Some(*takes) && kind.key() == Some(key.as_str())
            }
            (Sought::Var(_, id), kind) => kind.texts().iter().any(|text| shows(text, *id)),
            (Sought::Piece(id), Kind::Piece { piece, .. }) => *piece == Some(*id),
            (Sought::Piece(_), _) => false,
        };
        if is_box {
            here.insert(None);
        }
        used.extend(here.into_iter().map(|at| Usage {
            node: Some(node.id),
            at,
            ..usage.clone()
        }));
    }
}

/// Whether a slot of the type `takes` holds this thing.
fn is_it(takes: SlotType, holds: &Held, sought: SlotType, key: &str) -> bool {
    let place = |takes| matches!(takes, SlotType::Place | SlotType::Area);
    let same = takes == sought || (place(takes) && place(sought));
    same && matches!(holds, Held::Key(held) if held == key)
}

fn shows(text: &str, id: VarId) -> bool {
    text.contains(&format!("{{var:{id}}}"))
}
