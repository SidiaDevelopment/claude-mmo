//! Makes a piece from some boxes of a story.

use std::collections::{BTreeMap, BTreeSet};

use ids::AssetId;

use crate::canvas::Canvas;
use crate::file::{Kind, Node, PieceExit, PieceSlot, Question, Slot, StoryFile};
use crate::rewire::Numbers;
use crate::text::{boxes, replace_boxes};
use crate::{Held, NodeId, PieceFile, PieceInput, SlotAt, SlotType, StoryEdit, Unfit, VarId};

/// See [`StoryFile::cut_out`].
#[derive(Debug, Clone, PartialEq)]
pub struct Cut {
    pub piece: PieceFile,
    /// What it does to the story: the boxes go, and one that uses the piece
    /// comes in their place.
    pub edit: StoryEdit,
}

/// Why no piece can be made, in words for whoever asked for it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Uncut {
    #[error("Only value boxes are chosen. A piece needs steps.")]
    NoSteps,
    #[error("Box {0} is not there.")]
    Missing(NodeId),
    #[error("Box {node} (`{kind}`) cannot be in a piece: entries, stages, and the beginning and the end of a quest stay in the story.")]
    Kind { node: NodeId, kind: &'static str },
    #[error("Box {0} has an answer that is gone once it was chosen. That is stored for the box, so it has to stay in the story.")]
    Once(NodeId),
    #[error("Box {0} asks for a stage of this story, and a piece does not know it.")]
    Stage(NodeId),
    #[error("Nothing leads into these boxes, and it is not clear where they begin.")]
    NoEntrance,
    #[error("Lines lead into these boxes at {} places ({}), and a piece has one entrance.", .0.len(), list(.0))]
    Entrances(Vec<NodeId>),
    #[error("Box {node}: {text}")]
    Broken { node: NodeId, text: String },
    #[error(transparent)]
    Unfit(#[from] Unfit),
}

fn list(nodes: &[NodeId]) -> String {
    let nodes: Vec<String> = nodes.iter().map(|node| format!("box {node}")).collect();
    nodes.join(", ")
}

impl StoryFile {
    /// Makes a piece from these boxes and one box that uses it.
    ///
    /// Lines that lead from outside into the boxes become its inputs or its
    /// entrance, those that lead out its exits, named after the first output
    /// that leads there. A value box that is used outside as well stays in the
    /// story and feeds an input. Variables become inputs.
    pub fn cut_out(
        &self,
        nodes: &[NodeId],
        id: AssetId,
        key: &str,
        name: &str,
    ) -> Result<Cut, Uncut> {
        let mut chosen: BTreeSet<NodeId> = nodes.iter().copied().collect();
        for id in &chosen {
            let node = self.node(*id).ok_or(Uncut::Missing(*id))?;
            may_be_cut(node)?;
        }
        self.leave_shared(&mut chosen);
        let inside: Vec<&Node> = self
            .nodes
            .iter()
            .filter(|n| chosen.contains(&n.id))
            .collect();
        if inside.iter().all(|node| node.kind.is_value()) {
            return Err(Uncut::NoSteps);
        }
        let entrance = self.entrance(&chosen, &inside)?;
        let new_box = Numbers::of(self).next()?;

        let corner = |axis: usize| inside.iter().map(|n| n.at[axis]).min().unwrap_or(0);
        let (left, top) = (corner(0), corner(1));
        // Room for the entrance and the inputs.
        let place = |at: [i32; 2]| {
            let [x, y] = at;
            [
                x.saturating_sub(left).saturating_add(ROOM),
                y.saturating_sub(top),
            ]
        };
        let mut maker = Maker {
            story: self,
            ids: BTreeMap::new(),
            last: 1,
            inputs: Vec::new(),
            slots: Vec::new(),
            by_box: BTreeMap::new(),
            by_var: BTreeMap::new(),
            made: Vec::new(),
        };
        for node in &inside {
            let id = maker.number()?;
            maker.ids.insert(node.id, id);
        }
        let mut exits: Vec<(String, NodeId, NodeId)> = Vec::new();
        let mut copies = Vec::new();
        for node in &inside {
            let mut kind = node.kind.clone();
            maker.inputs_of(node, &mut kind)?;
            let names = node.kind.outputs().into_iter().map(|(name, _)| name);
            for (name, to) in names.zip(kind.outputs_mut()) {
                let Some(target) = *to else {
                    continue;
                };
                *to = Some(match maker.ids.get(&target) {
                    Some(id) => *id,
                    None => match exits.iter().find(|(_, other, _)| *other == target) {
                        Some((_, _, out)) => *out,
                        None => {
                            let out = maker.number()?;
                            let taken = |name: &str| exits.iter().any(|(other, ..)| other == name);
                            exits.push((free_name(&name, taken), target, out));
                            out
                        }
                    },
                });
            }
            let id = maker.ids.get(&node.id).copied().unwrap_or_default();
            copies.push(Node {
                id,
                at: place(node.at),
                kind,
            });
        }

        let mut nodes = vec![Node {
            id: NodeId(1),
            at: [0, 0],
            kind: Kind::PieceIn {
                next: maker.ids.get(&entrance).copied(),
            },
        }];
        nodes.append(&mut maker.made);
        let right = copies.iter().map(|node| node.at[0]).max().unwrap_or(0);
        nodes.extend(copies);
        for (row, (name, _, out)) in (0..).zip(&exits) {
            nodes.push(Node {
                id: *out,
                at: [right.saturating_add(ROOM), row * ROW],
                kind: Kind::PieceOut { name: name.clone() },
            });
        }
        let piece = PieceFile {
            id,
            key: key.to_owned(),
            name: name.to_owned(),
            last_input: u16::try_from(maker.inputs.len()).map_err(|_| Unfit::Full)?,
            inputs: maker.inputs,
            last_node: NodeId(maker.last),
            nodes,
            canvas: self.canvas_of(&maker.ids),
        };

        let mut edit = StoryEdit {
            removed: chosen.iter().copied().collect(),
            ..StoryEdit::default()
        };
        for node in self.nodes.iter().filter(|n| !chosen.contains(&n.id)) {
            let mut changed = node.clone();
            for to in changed.kind.outputs_mut() {
                if to.is_some_and(|to| chosen.contains(&to)) {
                    *to = Some(new_box);
                }
            }
            if changed != *node {
                edit.changed.push(changed);
            }
        }
        let exits = exits.into_iter().map(|(exit, to, _)| PieceExit {
            exit,
            to: Some(if to == entrance { new_box } else { to }),
        });
        edit.added.push(Node {
            id: new_box,
            at: [left, top],
            kind: Kind::Piece {
                piece: Some(id),
                name: name.to_owned(),
                slots: maker.slots,
                exits: exits.collect(),
            },
        });
        Ok(Cut { piece, edit })
    }

    /// Takes value boxes out of the choice that something else uses as well.
    fn leave_shared(&self, chosen: &mut BTreeSet<NodeId>) {
        let summary = self.quest.as_ref().map(|quest| boxes(&quest.summary));
        let mut shared = summary.unwrap_or_default();
        loop {
            for node in self.nodes.iter().filter(|n| !chosen.contains(&n.id)) {
                shared.extend(node.kind.plugged());
                shared.extend(node.kind.shown());
            }
            let before = chosen.len();
            chosen.retain(|id| {
                let is_value = self.node(*id).is_some_and(|node| node.kind.is_value());
                !(is_value && shared.contains(id))
            });
            if chosen.len() == before {
                return;
            }
            shared.clear();
        }
    }

    /// The step where runs come into these boxes.
    fn entrance(&self, chosen: &BTreeSet<NodeId>, inside: &[&Node]) -> Result<NodeId, Uncut> {
        let outside = self.nodes.iter().filter(|n| !chosen.contains(&n.id));
        let from_outside = outside.flat_map(|node| node.kind.leads_to());
        let mut entrances: BTreeSet<NodeId> =
            from_outside.filter(|to| chosen.contains(to)).collect();
        if entrances.is_empty() {
            // Not joined yet: where no other of them leads to.
            let led: BTreeSet<NodeId> = inside.iter().flat_map(|n| n.kind.leads_to()).collect();
            let steps = inside.iter().filter(|node| !node.kind.is_value());
            entrances = steps.map(|n| n.id).filter(|id| !led.contains(id)).collect();
            if entrances.len() != 1 {
                return Err(Uncut::NoEntrance);
            }
        }
        match entrances.pop_first() {
            Some(only) if entrances.is_empty() => Ok(only),
            Some(first) => {
                let all = std::iter::once(first).chain(entrances);
                Err(Uncut::Entrances(all.collect()))
            }
            None => Err(Uncut::NoEntrance),
        }
    }

    /// The groups, with those of their boxes that are in the piece.
    fn canvas_of(&self, ids: &BTreeMap<NodeId, NodeId>) -> Canvas {
        let groups = self.canvas.groups.iter().filter_map(|group| {
            let nodes: Vec<NodeId> = group
                .nodes
                .iter()
                .filter_map(|n| ids.get(n).copied())
                .collect();
            // One around everything says nothing.
            (!nodes.is_empty() && nodes.len() < ids.len()).then(|| crate::Group {
                nodes,
                ..group.clone()
            })
        });
        Canvas {
            groups: groups.collect(),
            notes: Vec::new(),
        }
    }
}

/// Between the columns and the rows of new boxes.
const ROOM: i32 = 260;
const ROW: i32 = 100;

fn may_be_cut(node: &Node) -> Result<(), Uncut> {
    let id = node.id;
    match &node.kind {
        kind if kind.is_entry() => Err(Uncut::Kind {
            node: id,
            kind: kind.name(),
        }),
        kind @ (Kind::Start { .. }
        | Kind::Stage { .. }
        | Kind::Finish { .. }
        | Kind::PieceIn { .. }
        | Kind::PieceOut { .. }
        | Kind::PieceInput { .. }) => Err(Uncut::Kind {
            node: id,
            kind: kind.name(),
        }),
        Kind::Choice { options } if options.iter().any(|o| o.once) => Err(Uncut::Once(id)),
        Kind::Is {
            question: Question::Stage { story: None, .. },
        } => Err(Uncut::Stage(id)),
        _ => Ok(()),
    }
}

fn free_name(name: &str, taken: impl Fn(&str) -> bool) -> String {
    let mut free = name.to_owned();
    let mut count = 2;
    while taken(&free) {
        free = format!("{name} {count}");
        count += 1;
    }
    free
}

struct Maker<'a> {
    story: &'a StoryFile,
    /// From the numbers in the story to those in the piece.
    ids: BTreeMap<NodeId, NodeId>,
    last: u16,
    inputs: Vec<PieceInput>,
    /// What the story puts into them.
    slots: Vec<PieceSlot>,
    /// The `piece_input` for each value box outside.
    by_box: BTreeMap<NodeId, NodeId>,
    /// The same for the variables themselves, and the `var` that texts show.
    by_var: BTreeMap<(VarId, bool), NodeId>,
    /// New boxes.
    made: Vec<Node>,
}

impl Maker<'_> {
    fn number(&mut self) -> Result<NodeId, Unfit> {
        self.last = self.last.checked_add(1).ok_or(Unfit::Full)?;
        Ok(NodeId(self.last))
    }

    fn add(&mut self, kind: Kind) -> Result<NodeId, Unfit> {
        let id = self.number()?;
        let row = i32::try_from(self.made.len())
            .unwrap_or(0)
            .saturating_add(1);
        let at = [0, row.saturating_mul(ROW)];
        self.made.push(Node { id, at, kind });
        Ok(id)
    }

    fn input(&mut self, name: &str, takes: SlotType, value: Held) -> Result<NodeId, Unfit> {
        let input = u16::try_from(self.inputs.len() + 1).map_err(|_| Unfit::Full)?;
        let name = free_name(name, |name| self.inputs.iter().any(|i| i.name == name));
        self.inputs.push(PieceInput {
            id: input,
            name,
            takes,
            default: Held::nothing(takes),
        });
        self.slots.push(PieceSlot {
            input,
            takes,
            value,
        });
        self.add(Kind::PieceInput {
            input,
            gives: takes,
        })
    }

    /// The box in the piece for a value box of the story.
    fn value(&mut self, id: NodeId) -> Result<NodeId, Uncut> {
        if let Some(known) = self.ids.get(&id).or_else(|| self.by_box.get(&id)) {
            return Ok(*known);
        }
        let node = self.story.node(id);
        let gives = node.and_then(|node| node.kind.gives());
        let (Some(node), Some(gives)) = (node, gives) else {
            return Err(Uncut::Missing(id));
        };
        let name = match &node.kind {
            Kind::Var {
                var: Slot::Written(var),
            } => self.var_name(*var),
            kind => kind.name().replace('_', " "),
        };
        let made = self.input(&name, gives, Held::Box(id))?;
        self.by_box.insert(id, made);
        Ok(made)
    }

    fn var_name(&self, id: VarId) -> String {
        let var = self.story.vars.iter().find(|var| var.id == id);
        var.map_or_else(|| "variable".into(), |var| var.name.clone())
    }

    /// The input for a variable itself.
    fn variable(&mut self, var: VarId) -> Result<NodeId, Unfit> {
        if let Some(known) = self.by_var.get(&(var, false)) {
            return Ok(*known);
        }
        let name = self.var_name(var);
        let made = self.input(&name, SlotType::Variable, Held::Var(var))?;
        self.by_var.insert((var, false), made);
        Ok(made)
    }

    /// Everything that a box takes from elsewhere.
    fn inputs_of(&mut self, node: &Node, kind: &mut Kind) -> Result<(), Uncut> {
        let mut new: Vec<(SlotAt, Held)> = Vec::new();
        for slot in kind.slots() {
            match slot.holds {
                Held::Box(id) => {
                    if slot.constant && !self.ids.contains_key(&id) {
                        let is_constant = |node: &Node| node.kind.is_constant();
                        if !self.story.node(id).is_some_and(is_constant) {
                            return Err(Unfit::NotConstant.into());
                        }
                    }
                    new.push((slot.at, Held::Box(self.value(id)?)));
                }
                Held::Var(var) if var != VarId(0) => {
                    new.push((slot.at, Held::Box(self.variable(var)?)));
                }
                _ => {}
            }
        }
        for (at, held) in new {
            if !kind.put(at, held) {
                let text = format!("{at} cannot be fed from an input");
                return Err(Uncut::Broken {
                    node: node.id,
                    text,
                });
            }
        }
        for text in kind.texts_mut() {
            // The old numbers first: a new one could be the same as an old.
            for id in boxes(text) {
                self.value(id)?;
            }
            *text = replace_boxes(text, |id| {
                let new = self.ids.get(&id).or_else(|| self.by_box.get(&id));
                new.map(|new| format!("{{box:{new}}}"))
            });
            let mut rest = std::mem::take(text);
            while let Some(start) = rest.find("{var:") {
                let (plain, from) = rest.split_at(start);
                text.push_str(plain);
                let shown = from.split_once('}');
                let shown = shown.and_then(|(var, after)| Some((var[5..].parse().ok()?, after)));
                let Some((var, after)) = shown else {
                    let text = "a text shows a variable that cannot be read".into();
                    return Err(Uncut::Broken {
                        node: node.id,
                        text,
                    });
                };
                let id = self.shown_var(VarId(var))?;
                text.push_str(&format!("{{box:{id}}}"));
                rest = after.to_owned();
            }
            text.push_str(&rest);
        }
        Ok(())
    }

    /// A box that gives the value of a variable, for texts.
    fn shown_var(&mut self, var: VarId) -> Result<NodeId, Unfit> {
        if let Some(known) = self.by_var.get(&(var, true)) {
            return Ok(*known);
        }
        let input = self.variable(var)?;
        let made = self.add(Kind::Var {
            var: Slot::From(input),
        })?;
        self.by_var.insert((var, true), made);
        Ok(made)
    }
}
