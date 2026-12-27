//! Puts pieces in the places of the `piece` boxes that use them.
//!
//! The `piece` box itself stays, as the step through which a run comes in, and
//! so does every `piece_out`, as the step through which it leaves: both do
//! nothing. The other boxes of the piece get numbers above all those of the
//! story, which are never stored.

use std::collections::{BTreeMap, HashMap};

use ids::asset::missing;
use ids::AssetId;

use crate::file::{Kind, Node, PieceExit, PieceSlot, StoryFile};
use crate::piece::PieceFile;
use crate::{text, Held, Names, NodeId, SlotType};

/// How deep pieces can be in pieces.
pub const MAX_NESTING: usize = 4;

/// Where a box comes from that is not in the file of a story.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inside {
    /// The `piece` box in the story.
    pub at: NodeId,
    /// From the outermost piece on: its id, and the box in it. The last one
    /// is the box itself, those before it are `piece` boxes.
    pub path: Vec<(AssetId, NodeId)>,
}

/// `22/5`: the box 5 of the piece that box 22 uses.
impl std::fmt::Display for Inside {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.at.fmt(f)?;
        self.path
            .iter()
            .try_for_each(|(_, node)| write!(f, "/{node}"))
    }
}

/// A story with its pieces built in.
#[derive(Debug, Clone)]
pub struct BuiltIn {
    /// Each `piece` box has one exit, which leads into the piece, and every
    /// `piece_out` is such a box as well.
    pub story: StoryFile,
    /// Of all boxes that are not in the file.
    pub inside: BTreeMap<NodeId, Inside>,
}

impl BuiltIn {
    /// The box in the file of the story that this one is or belongs to.
    pub fn in_file(&self, node: NodeId) -> NodeId {
        self.inside.get(&node).map_or(node, |inside| inside.at)
    }
}

impl StoryFile {
    /// Whether it uses a piece at all.
    pub fn has_pieces(&self) -> bool {
        self.nodes
            .iter()
            .any(|n| matches!(n.kind, Kind::Piece { .. }))
    }

    /// The story as it is run, but still as boxes: for [`crate::outline`] and
    /// others that should also tell what the pieces do. A piece that does not
    /// exist or has mistakes is left out.
    pub fn built_in(&self, names: &Names) -> BuiltIn {
        let expanded = expand(self, names, NodeId(0));
        let mut story = expanded.story;
        for node in &mut story.nodes {
            if let Some(to) = expanded.passes.get(&node.id) {
                let (piece, name, exit) = match &node.kind {
                    Kind::Piece { piece, name, .. } => (*piece, name.clone(), "in".to_owned()),
                    Kind::PieceOut { name } => (None, String::new(), name.clone()),
                    _ => continue,
                };
                node.kind = Kind::Piece {
                    piece,
                    name,
                    slots: Vec::new(),
                    exits: vec![PieceExit { exit, to: *to }],
                };
            }
        }
        BuiltIn {
            story,
            inside: expanded.inside,
        }
    }
}

/// [`BuiltIn`] for the checks: the `piece` boxes are as they were.
pub(crate) struct Expanded {
    pub story: StoryFile,
    pub inside: BTreeMap<NodeId, Inside>,
    /// Where the `piece` and `piece_out` boxes lead that were built in.
    pub passes: BTreeMap<NodeId, Option<NodeId>>,
    /// What is wrong with the use of a piece, at the box in the file.
    pub problems: Vec<(NodeId, String)>,
}

/// `above`: no new box may get this number or one below.
pub(crate) fn expand(story: &StoryFile, names: &Names, above: NodeId) -> Expanded {
    let highest = story.nodes.iter().map(|node| node.id).max();
    let highest = highest.unwrap_or_default().max(story.last_node).max(above);
    let mut builder = Builder {
        names,
        next: highest.0.checked_add(1),
        sound: HashMap::new(),
        out: Expanded {
            story: story.clone(),
            inside: BTreeMap::new(),
            passes: BTreeMap::new(),
            problems: Vec::new(),
        },
    };
    for node in &story.nodes {
        if let Kind::Piece {
            piece,
            name,
            slots,
            exits,
        } = &node.kind
        {
            let use_ = Use {
                id: node.id,
                at: node.id,
                path: Vec::new(),
                place: node.at,
                slots,
                exits,
            };
            if let Err(reason) = builder.build_in((*piece, name), &use_) {
                builder.out.problems.push((node.id, reason));
            }
        }
    }
    let last = builder.out.story.nodes.iter().map(|node| node.id).max();
    builder.out.story.last_node = last.unwrap_or_default().max(highest);
    builder.out
}

struct Builder<'a> {
    names: &'a Names,
    /// None: there are no numbers left.
    next: Option<u16>,
    /// Whether a piece has no mistakes of its own.
    sound: HashMap<AssetId, bool>,
    out: Expanded,
}

/// One `piece` box, with the numbers that boxes have in the story.
struct Use<'a> {
    id: NodeId,
    /// The box in the file of the story.
    at: NodeId,
    path: Vec<(AssetId, NodeId)>,
    place: [i32; 2],
    slots: &'a [PieceSlot],
    exits: &'a [PieceExit],
}

impl Builder<'_> {
    fn number(&mut self) -> Result<NodeId, String> {
        let id = self
            .next
            .ok_or("with all its pieces the story has too many boxes")?;
        self.next = id.checked_add(1);
        Ok(NodeId(id))
    }

    /// `piece`: its id, and what the box says it is called.
    fn build_in(&mut self, piece: (Option<AssetId>, &str), of: &Use) -> Result<(), String> {
        let names = self.names;
        let (Some(id), label) = piece else {
            return Err("no piece is chosen".into());
        };
        let Some(piece) = names.pieces.get(&id) else {
            return Err(missing("piece", id, label));
        };
        // Only its own mistakes: whether it goes round in a circle is among
        // them, so this ends.
        let is_sound = match self.sound.get(&id) {
            Some(is_sound) => *is_sound,
            None => {
                let is_sound = !crate::check_piece(piece, names)
                    .iter()
                    .any(|p| p.is_error());
                self.sound.insert(id, is_sound);
                is_sound
            }
        };
        if !is_sound {
            return Err(format!("the piece {:?} has mistakes of its own", piece.key));
        }
        self.copy(piece, of)
    }

    fn copy(&mut self, piece: &PieceFile, of: &Use) -> Result<(), String> {
        let held = |id: u16| -> Held {
            let given = of.slots.iter().find(|slot| slot.input == id);
            let default = || piece.input(id).map(|input| &input.default);
            let held = given.map(|slot| &slot.value).or_else(default);
            held.cloned().unwrap_or(Held::Empty)
        };
        // What stands in the place of each box of the piece.
        let mut ids: BTreeMap<NodeId, NodeId> = BTreeMap::new();
        let mut inputs: BTreeMap<NodeId, Held> = BTreeMap::new();
        for node in &piece.nodes {
            match &node.kind {
                Kind::PieceIn { .. } => {}
                Kind::PieceInput { input, gives } => {
                    let mut held = held(*input);
                    if held == Held::Empty && *gives == SlotType::YesNo {
                        // An input that nothing is attached to says yes.
                        let id = self.number()?;
                        let kind = Kind::And { inputs: Vec::new() };
                        self.add(piece, of, node, id, kind);
                        held = Held::Box(id);
                    }
                    inputs.insert(node.id, held);
                }
                _ => {
                    ids.insert(node.id, self.number()?);
                }
            }
        }
        let place = |id: NodeId| ids.get(&id).copied();
        for node in &piece.nodes {
            if let Kind::PieceIn { next } = &node.kind {
                self.out.passes.insert(of.id, next.and_then(place));
                continue;
            }
            let Some(id) = place(node.id) else {
                continue;
            };
            let mut kind = node.kind.clone();
            for slot in kind.slots().into_iter().rev() {
                if let Held::Box(from) = slot.holds {
                    let held = match inputs.get(&from) {
                        Some(held) => held.clone(),
                        None => place(from).into(),
                    };
                    kind.put(slot.at, held);
                }
            }
            for text in kind.texts_mut() {
                *text = text::replace_boxes(text, |from| match inputs.get(&from) {
                    Some(Held::Number(number)) => Some(number.to_string()),
                    Some(Held::Box(id)) => Some(format!("{{box:{id}}}")),
                    _ => place(from).map(|id| format!("{{box:{id}}}")),
                });
            }
            for output in kind.outputs_mut() {
                *output = output.and_then(place);
            }
            self.add(piece, of, node, id, kind.clone());
            match &kind {
                Kind::PieceOut { name } => {
                    let exit = of.exits.iter().find(|exit| exit.exit == *name);
                    self.out.passes.insert(id, exit.and_then(|exit| exit.to));
                }
                Kind::Piece {
                    piece: inner,
                    name,
                    slots,
                    exits,
                } => {
                    let mut path = of.path.clone();
                    path.push((piece.id, node.id));
                    let use_ = Use {
                        id,
                        at: of.at,
                        path,
                        place: of.place,
                        slots,
                        exits,
                    };
                    self.build_in((*inner, name), &use_)?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn add(&mut self, piece: &PieceFile, of: &Use, node: &Node, id: NodeId, kind: Kind) {
        let mut path = of.path.clone();
        path.push((piece.id, node.id));
        self.out.inside.insert(id, Inside { at: of.at, path });
        let at = of.place;
        self.out.story.nodes.push(Node { id, at, kind });
    }
}

/// How deep the pieces are that a piece uses, itself included, or the way by
/// which it leads back to itself, by their keys.
pub(crate) fn nesting(piece: &PieceFile, names: &Names) -> Result<usize, Vec<String>> {
    fn used(piece: &PieceFile) -> impl Iterator<Item = AssetId> + '_ {
        piece.nodes.iter().filter_map(|node| match &node.kind {
            Kind::Piece { piece, .. } => *piece,
            _ => None,
        })
    }
    fn deep<'a>(
        piece: &'a PieceFile,
        names: &'a Names,
        way: &mut Vec<&'a PieceFile>,
        known: &mut HashMap<AssetId, usize>,
    ) -> Result<usize, Vec<String>> {
        way.push(piece);
        let mut most = 0;
        for next in used(piece) {
            if let Some(start) = way.iter().position(|piece| piece.id == next) {
                // Another piece's circle is that piece's mistake, but then
                // this one cannot be built in either.
                let mut circle: Vec<String> = way[start..].iter().map(|p| p.key.clone()).collect();
                circle.push(way[start].key.clone());
                return Err(circle);
            }
            let depth = match (known.get(&next), names.pieces.get(&next)) {
                (Some(depth), _) => *depth,
                (None, Some(piece)) => deep(piece, names, way, known)?,
                // Reported as missing.
                (None, None) => 0,
            };
            most = most.max(depth);
        }
        way.pop();
        known.insert(piece.id, most + 1);
        Ok(most + 1)
    }
    deep(piece, names, &mut Vec::new(), &mut HashMap::new())
}
