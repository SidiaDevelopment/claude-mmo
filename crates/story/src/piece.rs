//! The format of the files in `data/stories/pieces` and the folders in it: a part that
//! several stories use, with inputs for what is different each time. Stories name it by
//! its id; what it and its file are called is only for people.

use std::collections::BTreeSet;

use ids::asset::refresh_label;
use ids::AssetId;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::canvas::Canvas;
use crate::file::{to_json, Kind, Node, PieceExit, PieceSlot, Reader, StoryFile};
use crate::{Held, Names, NodeId, Problem, SlotType, StoryId, VarId};

/// A whole file. The fields are written in this order.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PieceFile {
    /// Random, and never another one.
    pub id: AssetId,
    /// For messages, in small letters. Several pieces may have the same.
    pub key: String,
    pub name: String,
    pub inputs: Vec<PieceInput>,
    /// The highest input id ever given; 0 before the first.
    pub last_input: u16,
    /// The highest node id ever given.
    pub last_node: NodeId,
    /// With one `piece_in`, and a `piece_out` for each way out.
    pub nodes: Vec<Node>,
    #[serde(skip_serializing_if = "Canvas::is_empty")]
    pub canvas: Canvas,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "PieceInputText")]
pub struct PieceInput {
    /// Permanent within the piece. 0 is none.
    pub id: u16,
    pub name: String,
    #[serde(rename = "type")]
    pub takes: SlotType,
    /// What it is without a story that says otherwise. Never a line.
    pub default: Held,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PieceInputText {
    id: u16,
    name: String,
    #[serde(rename = "type")]
    takes: SlotType,
    #[serde(default)]
    default: Value,
}

impl TryFrom<PieceInputText> for PieceInput {
    type Error = String;

    fn try_from(text: PieceInputText) -> Result<Self, String> {
        Ok(Self {
            id: text.id,
            name: text.name,
            takes: text.takes,
            default: Held::read(text.default, text.takes)?,
        })
    }
}

/// What [`parse_piece`] made of a text, as [`crate::file::Parsed`].
#[derive(Debug, Clone)]
pub struct ParsedPiece {
    pub piece: Option<PieceFile>,
    /// What could not be read.
    pub problems: Vec<Problem>,
    pub(crate) unreadable: BTreeSet<NodeId>,
}

/// Reads the file of a piece. See [`crate::file::parse`].
pub fn parse_piece(key: &str, text: &str) -> ParsedPiece {
    let mut reader = Reader::new(key);
    let fields = reader.object(text);
    let piece = fields.and_then(|fields| read(&mut reader, fields));
    ParsedPiece {
        piece,
        problems: reader.problems,
        unreadable: reader.unreadable,
    }
}

fn read(reader: &mut Reader, mut fields: Map<String, Value>) -> Option<PieceFile> {
    let id = reader.required(None, &mut fields, "id");
    let key = reader.required(None, &mut fields, "key");
    let name = reader.required(None, &mut fields, "name");
    let inputs = reader.optional(&mut fields, "inputs");
    let last_input = reader.required(None, &mut fields, "last_input");
    let last_node = reader.required(None, &mut fields, "last_node");
    let nodes = reader.nodes(&mut fields);
    let canvas = reader.optional(&mut fields, "canvas");
    reader.finish(&fields);
    Some(PieceFile {
        id: id?,
        key: key?,
        name: name?,
        inputs: inputs?.unwrap_or_default(),
        last_input: last_input?,
        last_node: last_node?,
        nodes,
        canvas: canvas?.unwrap_or_default(),
    })
}

impl StoryFile {
    /// The same for a story, see [`PieceFile::refresh_labels`].
    pub fn refresh_labels(&mut self, names: &Names) -> bool {
        refresh_labels(&mut self.nodes, names)
    }
}

fn refresh_labels(nodes: &mut [Node], names: &Names) -> bool {
    let mut changed = false;
    for node in nodes {
        if let Kind::Piece {
            piece: Some(id),
            name,
            ..
        } = &mut node.kind
        {
            let piece = names.pieces.get(id);
            changed |= refresh_label(name, piece.map(|piece| piece.name.as_str()));
        }
    }
    changed
}

impl PieceFile {
    /// The text of the file, always the same for the same piece.
    pub fn to_json(&self) -> String {
        to_json(self)
    }

    /// Brings the names of the pieces that its boxes use up to date: for whoever writes the
    /// file. Says whether one has changed.
    pub fn refresh_labels(&mut self, names: &Names) -> bool {
        refresh_labels(&mut self.nodes, names)
    }

    /// Its names of ways out, in the order of the nodes, each once.
    pub fn exits(&self) -> Vec<&str> {
        let mut exits = Vec::new();
        for node in &self.nodes {
            if let Kind::PieceOut { name } = &node.kind {
                if !exits.contains(&name.as_str()) {
                    exits.push(name.as_str());
                }
            }
        }
        exits
    }

    pub fn input(&self, id: u16) -> Option<&PieceInput> {
        self.inputs.iter().find(|input| input.id == id)
    }

    /// A new `piece` box that uses it, with the defaults in its slots.
    pub fn new_box(&self) -> Kind {
        self.renewed(&[], &[])
    }

    /// A `piece` box as it has to be after the piece was changed: with the
    /// inputs and exits that it has now, and in them what fits of the old.
    /// None if it is no box of this piece.
    pub fn renew(&self, kind: &Kind) -> Option<Kind> {
        match kind {
            Kind::Piece {
                piece,
                slots,
                exits,
                ..
            } if *piece == Some(self.id) => Some(self.renewed(slots, exits)),
            _ => None,
        }
    }

    fn renewed(&self, slots: &[PieceSlot], exits: &[PieceExit]) -> Kind {
        let inputs = self.inputs.iter().map(|input| {
            let old = slots.iter().find(|slot| slot.input == input.id);
            let old = old.filter(|slot| slot.takes == input.takes);
            PieceSlot {
                input: input.id,
                takes: input.takes,
                value: old.map_or(&input.default, |slot| &slot.value).clone(),
            }
        });
        let names = self.exits().into_iter().map(|name| {
            let old = exits.iter().find(|exit| exit.exit == name);
            PieceExit {
                exit: name.to_owned(),
                to: old.and_then(|exit| exit.to),
            }
        });
        Kind::Piece {
            piece: Some(self.id),
            name: self.name.clone(),
            slots: inputs.collect(),
            exits: names.collect(),
        }
    }

    /// The boxes as if they were a story: for everything that looks at or
    /// changes the boxes of one, such as [`crate::Words`] and
    /// [`StoryFile::can_plug`]. [`PieceFile::take_back`] is the way back.
    pub fn as_story(&self) -> StoryFile {
        StoryFile {
            id: StoryId(0),
            piece: Some(self.id),
            key: self.key.clone(),
            name: self.name.clone(),
            quest: None,
            vars: Vec::new(),
            last_var: VarId(0),
            last_node: self.last_node,
            nodes: self.nodes.clone(),
            canvas: self.canvas.clone(),
        }
    }

    /// Takes the boxes of [`PieceFile::as_story`] after they were changed.
    pub fn take_back(&mut self, story: StoryFile) {
        self.name = story.name;
        self.last_node = story.last_node;
        self.nodes = story.nodes;
        self.canvas = story.canvas;
    }
}
