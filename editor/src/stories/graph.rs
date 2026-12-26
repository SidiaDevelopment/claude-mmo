//! What can be done to the boxes of a story and the lines between them, as
//! plain functions on the file: nothing here knows of windows.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use engine::egui::{Rect, Vec2};
use story::file::{
    Check, ChoiceOption, During, Kind, Node, Objective, Op, Out, SetOp, Stack, StoryFile,
};
use story::{NodeId, Outcome, VarId};

/// The canvas pulls boxes onto multiples of this.
pub const GRID: i32 = 20;

/// The groups of the menu, each with its colour on the canvas.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Group {
    Begins,
    Conversation,
    Deciding,
    Remembering,
    Items,
    Quest,
}

impl Group {
    pub fn label(self) -> &'static str {
        match self {
            Self::Begins => "Begins",
            Self::Conversation => "Conversation",
            Self::Deciding => "Deciding",
            Self::Remembering => "Remembering",
            Self::Items => "Items and gold",
            Self::Quest => "Quest",
        }
    }
}

/// A kind of box as the menu offers it.
pub struct Offer {
    /// As in the file.
    pub name: &'static str,
    pub label: &'static str,
    pub about: &'static str,
    pub group: Group,
}

/// All kinds, in the order of the menu.
pub const OFFERS: [Offer; 18] = [
    Offer {
        name: "talk",
        label: "Spoken to",
        about: "Begins when a player speaks to somebody.",
        group: Group::Begins,
    },
    Offer {
        name: "on_kill",
        label: "Monster killed",
        about: "Begins when the player kills such a monster during the quest.",
        group: Group::Begins,
    },
    Offer {
        name: "on_pickup",
        label: "Item received",
        about: "Begins when the player gets such an item during the quest.",
        group: Group::Begins,
    },
    Offer {
        name: "say",
        label: "Line",
        about: "Somebody says something. Goes on when the player continues.",
        group: Group::Conversation,
    },
    Offer {
        name: "choice",
        label: "Answers",
        about: "The player chooses what to say.",
        group: Group::Conversation,
    },
    Offer {
        name: "notify",
        label: "Message",
        about: "A message on the player's screen, also outside of a conversation.",
        group: Group::Conversation,
    },
    Offer {
        name: "branch",
        label: "Decide",
        about: "Goes one way if the attached condition says yes, and another if not.",
        group: Group::Deciding,
    },
    Offer {
        name: "random",
        label: "By chance",
        about: "Goes one of several ways, drawn by lot.",
        group: Group::Deciding,
    },
    Offer {
        name: "check",
        label: "Question",
        about: "Asks for one thing and says yes or no.",
        group: Group::Deciding,
    },
    Offer {
        name: "and",
        label: "All of",
        about: "Says yes if all that is attached to it does.",
        group: Group::Deciding,
    },
    Offer {
        name: "or",
        label: "Any of",
        about: "Says yes if anything that is attached to it does.",
        group: Group::Deciding,
    },
    Offer {
        name: "not",
        label: "Not",
        about: "Says yes if what is attached to it says no.",
        group: Group::Deciding,
    },
    Offer {
        name: "set",
        label: "Remember",
        about: "Changes a number that the story remembers for the player.",
        group: Group::Remembering,
    },
    Offer {
        name: "exchange",
        label: "Take and give",
        about: "Items, gold and experience change hands: all of it or nothing.",
        group: Group::Items,
    },
    Offer {
        name: "shop",
        label: "Open the shop",
        about: "Opens the shop of the one spoken to. The conversation ends.",
        group: Group::Items,
    },
    Offer {
        name: "start",
        label: "Start the quest",
        about: "The quest of this story begins for the player.",
        group: Group::Quest,
    },
    Offer {
        name: "stage",
        label: "Stage",
        about: "What the player has to do now, as the quest log shows it.",
        group: Group::Quest,
    },
    Offer {
        name: "finish",
        label: "End the quest",
        about: "The quest is done, or it has failed.",
        group: Group::Quest,
    },
];

pub fn offer(kind: &Kind) -> &'static Offer {
    let name = kind.name();
    let offer = OFFERS.iter().find(|offer| offer.name == name);
    offer.unwrap_or(&OFFERS[0])
}

/// The offers that fit what was typed into the search, in their order.
pub fn search(text: &str) -> Vec<&'static Offer> {
    let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
    let fits = |offer: &&Offer| {
        let all = format!("{} {} {}", offer.label, offer.about, offer.group.label());
        let all = all.to_lowercase();
        words.iter().all(|word| all.contains(word))
    };
    let mut found: Vec<&Offer> = OFFERS.iter().filter(fits).collect();
    // What is called like that comes before what only mentions it.
    let named = |offer: &&Offer| {
        let label = offer.label.to_lowercase();
        words.iter().all(|word| label.contains(word))
    };
    if found.iter().any(named) && !words.is_empty() {
        found.sort_by_key(|offer| !named(offer));
    }
    found
}

/// What a new box starts with. The keys are the first ones there are, so that
/// a new box has as few mistakes as possible.
#[derive(Clone, Debug, Default)]
pub struct Defaults {
    pub who: String,
    pub monster: String,
    pub item: String,
}

/// None for a name that is no kind.
pub fn new_kind(name: &str, story: &StoryFile, defaults: &Defaults) -> Option<Kind> {
    // Whom the story is about already.
    let who = story.nodes.iter().find_map(|node| match &node.kind {
        Kind::Talk { who, .. } => Some(who.clone()),
        _ => None,
    });
    let when = None;
    Some(match name {
        "talk" => Kind::Talk {
            who: who.unwrap_or_else(|| defaults.who.clone()),
            topic: String::new(),
            during: During::Always,
            when,
            next: None,
        },
        "on_kill" => Kind::OnKill {
            monster: defaults.monster.clone(),
            during: During::Active,
            when,
            next: None,
        },
        "on_pickup" => Kind::OnPickup {
            item: defaults.item.clone(),
            during: During::Active,
            when,
            next: None,
        },
        "say" => Kind::Say {
            speaker: String::new(),
            text: String::new(),
            next: None,
        },
        "choice" => Kind::Choice {
            options: vec![new_option(), new_option()],
        },
        "branch" => Kind::Branch {
            when,
            yes: None,
            no: None,
        },
        "check" => Kind::Check {
            test: Check::Hour {
                op: Op::AtLeast,
                value: 8.into(),
            },
        },
        "and" => Kind::And { inputs: Vec::new() },
        "or" => Kind::Or { inputs: Vec::new() },
        "not" => Kind::Not { input: None },
        "random" => Kind::Random {
            outs: vec![new_out(), new_out()],
        },
        "set" => Kind::Set {
            var: story.vars.first().map_or(VarId(0), |var| var.id),
            op: SetOp::To,
            value: 1,
            next: None,
        },
        "exchange" => Kind::Exchange {
            take: Vec::new(),
            take_gold: 0,
            give: Vec::new(),
            give_gold: 0,
            give_xp: 0,
            ok: None,
            failed: None,
        },
        "shop" => Kind::Shop {},
        "start" => Kind::Start { next: None },
        "stage" => Kind::Stage {
            text: String::new(),
            objectives: Vec::new(),
            done: None,
        },
        "finish" => Kind::Finish {
            outcome: Outcome::Done,
        },
        "notify" => Kind::Notify {
            text: String::new(),
            next: None,
        },
        _ => return None,
    })
}

pub fn new_option() -> ChoiceOption {
    ChoiceOption {
        text: String::new(),
        when: None,
        to: None,
    }
}

pub fn new_out() -> Out {
    Out {
        weight: 1,
        to: None,
    }
}

// ------------------------------------------------------------- the pins ---

/// An output of a box.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Pin {
    Next,
    Option(usize),
    Yes,
    No,
    Out(usize),
    Ok,
    Failed,
    Done,
}

/// The outputs of a box, from top to bottom.
pub fn pins(kind: &Kind) -> Vec<Pin> {
    match kind {
        Kind::Talk { .. }
        | Kind::OnKill { .. }
        | Kind::OnPickup { .. }
        | Kind::Say { .. }
        | Kind::Set { .. }
        | Kind::Start { .. }
        | Kind::Notify { .. } => vec![Pin::Next],
        Kind::Choice { options } => (0..options.len()).map(Pin::Option).collect(),
        Kind::Branch { .. } => vec![Pin::Yes, Pin::No],
        Kind::Random { outs } => (0..outs.len()).map(Pin::Out).collect(),
        Kind::Exchange { .. } => vec![Pin::Ok, Pin::Failed],
        Kind::Stage { .. } => vec![Pin::Done],
        Kind::Shop {}
        | Kind::Finish { .. }
        | Kind::Check { .. }
        | Kind::And { .. }
        | Kind::Or { .. }
        | Kind::Not { .. } => Vec::new(),
    }
}

/// Where the line of an output is kept. None if the box has no such output.
pub fn target_mut(kind: &mut Kind, pin: Pin) -> Option<&mut Option<NodeId>> {
    match (kind, pin) {
        (
            Kind::Talk { next, .. }
            | Kind::OnKill { next, .. }
            | Kind::OnPickup { next, .. }
            | Kind::Say { next, .. }
            | Kind::Set { next, .. }
            | Kind::Start { next }
            | Kind::Notify { next, .. },
            Pin::Next,
        ) => Some(next),
        (Kind::Choice { options }, Pin::Option(i)) => options.get_mut(i).map(|o| &mut o.to),
        (Kind::Branch { yes, .. }, Pin::Yes) => Some(yes),
        (Kind::Branch { no, .. }, Pin::No) => Some(no),
        (Kind::Random { outs }, Pin::Out(i)) => outs.get_mut(i).map(|o| &mut o.to),
        (Kind::Exchange { ok, .. }, Pin::Ok) => Some(ok),
        (Kind::Exchange { failed, .. }, Pin::Failed) => Some(failed),
        (Kind::Stage { done, .. }, Pin::Done) => Some(done),
        _ => None,
    }
}

/// Where an output leads.
pub fn target(kind: &Kind, pin: Pin) -> Option<NodeId> {
    match (kind, pin) {
        (
            Kind::Talk { next, .. }
            | Kind::OnKill { next, .. }
            | Kind::OnPickup { next, .. }
            | Kind::Say { next, .. }
            | Kind::Set { next, .. }
            | Kind::Start { next }
            | Kind::Notify { next, .. },
            Pin::Next,
        ) => *next,
        (Kind::Choice { options }, Pin::Option(i)) => options.get(i)?.to,
        (Kind::Branch { yes, .. }, Pin::Yes) => *yes,
        (Kind::Branch { no, .. }, Pin::No) => *no,
        (Kind::Random { outs }, Pin::Out(i)) => outs.get(i)?.to,
        (Kind::Exchange { ok, .. }, Pin::Ok) => *ok,
        (Kind::Exchange { failed, .. }, Pin::Failed) => *failed,
        (Kind::Stage { done, .. }, Pin::Done) => *done,
        _ => None,
    }
}

/// All lines that leave a box.
pub fn outputs(kind: &Kind) -> impl Iterator<Item = (Pin, NodeId)> + '_ {
    let pins = pins(kind).into_iter();
    pins.filter_map(|pin| Some((pin, target(kind, pin)?)))
}

/// Nothing can lead to it: a run begins there, or it is a logic box.
pub fn is_entry(kind: &Kind) -> bool {
    kind.is_entry() || kind.is_logic()
}

// ------------------------------------------------------------ the boxes ---

pub fn node(story: &StoryFile, id: NodeId) -> Option<&Node> {
    story.nodes.iter().find(|node| node.id == id)
}

pub fn node_mut(story: &mut StoryFile, id: NodeId) -> Option<&mut Node> {
    story.nodes.iter_mut().find(|node| node.id == id)
}

/// The next number for a box. Numbers are never given twice, as the database
/// keeps those of stages. None: there are no more.
fn next_node(story: &mut StoryFile) -> Option<NodeId> {
    let highest = story.nodes.iter().map(|node| node.id).max();
    let last = highest.unwrap_or_default().max(story.last_node);
    let next = NodeId(last.0.checked_add(1)?);
    story.last_node = next;
    Some(next)
}

pub fn on_grid(at: [i32; 2]) -> [i32; 2] {
    at.map(|part| (part + GRID / 2).div_euclid(GRID) * GRID)
}

/// Adds a box, and leads `from` to it if given.
pub fn add(
    story: &mut StoryFile,
    kind: Kind,
    at: [i32; 2],
    from: Option<(NodeId, Pin)>,
) -> Option<NodeId> {
    let id = next_node(story)?;
    story.nodes.push(Node { id, at, kind });
    if let Some(from) = from {
        // An entry stays alone.
        let _ = connect(story, from, id);
    }
    Some(id)
}

/// Why a line cannot be drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Nothing can lead to where a run begins.
    Entry,
    Missing,
}

/// Leads an output to a box, instead of where it led before.
pub fn connect(
    story: &mut StoryFile,
    (from, pin): (NodeId, Pin),
    to: NodeId,
) -> Result<(), Refused> {
    let kind = &node(story, to).ok_or(Refused::Missing)?.kind;
    if is_entry(kind) {
        return Err(Refused::Entry);
    }
    let from = node_mut(story, from).ok_or(Refused::Missing)?;
    *target_mut(&mut from.kind, pin).ok_or(Refused::Missing)? = Some(to);
    Ok(())
}

pub fn disconnect(story: &mut StoryFile, from: NodeId, pin: Pin) {
    if let Some(node) = node_mut(story, from) {
        if let Some(target) = target_mut(&mut node.kind, pin) {
            *target = None;
        }
    }
}

/// Takes away all lines to and from a box.
pub fn isolate(story: &mut StoryFile, id: NodeId) {
    if let Some(node) = node_mut(story, id) {
        for pin in pins(&node.kind) {
            if let Some(target) = target_mut(&mut node.kind, pin) {
                *target = None;
            }
        }
        node.kind.change_asked(|_| None);
    }
    unlink(story, &BTreeSet::from([id]));
}

/// Nothing leads to these any more.
fn unlink(story: &mut StoryFile, gone: &BTreeSet<NodeId>) {
    for node in &mut story.nodes {
        for pin in pins(&node.kind) {
            if let Some(target) = target_mut(&mut node.kind, pin) {
                *target = target.filter(|to| !gone.contains(to));
            }
        }
        node.kind
            .change_asked(|id| (!gone.contains(&id)).then_some(id));
    }
}

/// Deletes boxes and the lines to them. Their numbers stay used.
pub fn delete(story: &mut StoryFile, gone: &BTreeSet<NodeId>) {
    let highest = story.nodes.iter().map(|node| node.id).max();
    story.last_node = story.last_node.max(highest.unwrap_or_default());
    story.nodes.retain(|node| !gone.contains(&node.id));
    unlink(story, gone);
}

/// Copied boxes, with the names of the variables that they use: in another
/// story the same number is another variable.
#[derive(Clone, Debug, Default)]
pub struct Clip {
    nodes: Vec<Node>,
    vars: BTreeMap<VarId, String>,
    /// The key of the story they are from.
    story: String,
}

impl Clip {
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Around all of it, if every box is of this size.
    pub fn bounds(&self, size: Vec2) -> Option<Rect> {
        let rects = self.nodes.iter().map(|node| {
            let corner = super::boxes::corner(node.at);
            Rect::from_min_size(corner, size)
        });
        rects.reduce(Rect::union)
    }
}

pub fn copy(story: &StoryFile, chosen: &BTreeSet<NodeId>) -> Clip {
    let nodes = story.nodes.iter().filter(|node| chosen.contains(&node.id));
    Clip {
        nodes: nodes.cloned().collect(),
        vars: story
            .vars
            .iter()
            .map(|var| (var.id, var.name.clone()))
            .collect(),
        story: story.key.clone(),
    }
}

/// Puts copies into a story: with new numbers, with the lines among them, and
/// without those to other boxes. `by`: how far from the originals. Returns
/// the new boxes; none if there are not enough numbers left.
pub fn paste(story: &mut StoryFile, clip: &Clip, by: [i32; 2]) -> BTreeSet<NodeId> {
    let last = story.last_node;
    let mut numbers = HashMap::new();
    for node in &clip.nodes {
        let Some(id) = next_node(story) else {
            story.last_node = last;
            return BTreeSet::new();
        };
        numbers.insert(node.id, id);
    }
    let elsewhere = clip.story != story.key;
    let mut vars = BTreeMap::new();
    if elsewhere {
        for id in clip.nodes.iter().flat_map(|node| used_vars(&node.kind)) {
            let Some(name) = clip.vars.get(&id) else {
                continue;
            };
            let known = story.vars.iter().find(|var| var.name == *name);
            let known = known.map(|var| var.id);
            if let Some(var) = known.or_else(|| super::vars::add(story, name)) {
                vars.insert(id, var);
            }
        }
    }
    for node in &clip.nodes {
        let mut node = node.clone();
        node.id = numbers[&node.id];
        node.at = [
            node.at[0].saturating_add(by[0]),
            node.at[1].saturating_add(by[1]),
        ];
        for pin in pins(&node.kind) {
            if let Some(target) = target_mut(&mut node.kind, pin) {
                *target = target.and_then(|to| numbers.get(&to).copied());
            }
        }
        node.kind.change_asked(|id| numbers.get(&id).copied());
        // A stage that was copied as well is meant to be the copy.
        match &mut node.kind {
            Kind::Check {
                test:
                    Check::Stage {
                        story: None,
                        value: stage,
                        ..
                    },
            }
            | Kind::Talk {
                during: During::Stage { stage, .. },
                ..
            }
            | Kind::OnKill {
                during: During::Stage { stage, .. },
                ..
            }
            | Kind::OnPickup {
                during: During::Stage { stage, .. },
                ..
            } => *stage = numbers.get(stage).copied().unwrap_or(*stage),
            _ => {}
        }
        if elsewhere {
            change_vars(&mut node.kind, &vars);
        }
        story.nodes.push(node);
    }
    numbers.into_values().collect()
}

// ------------------------------------------------- inside of the boxes ---

fn texts_mut(kind: &mut Kind) -> Vec<&mut String> {
    match kind {
        Kind::Talk { topic, .. } => vec![topic],
        Kind::Say { text, .. } | Kind::Stage { text, .. } | Kind::Notify { text, .. } => {
            vec![text]
        }
        Kind::Choice { options } => options.iter_mut().map(|o| &mut o.text).collect(),
        _ => Vec::new(),
    }
}

/// The texts of a box that a player can read.
pub fn texts(kind: &Kind) -> Vec<&str> {
    match kind {
        Kind::Talk { topic, .. } => vec![topic],
        Kind::Say { text, .. } | Kind::Stage { text, .. } | Kind::Notify { text, .. } => {
            vec![text]
        }
        Kind::Choice { options } => options.iter().map(|o| o.text.as_str()).collect(),
        _ => Vec::new(),
    }
}

/// How a text refers to a variable.
pub fn var_mark(id: VarId) -> String {
    format!("{{var:{id}}}")
}

/// Every variable the box uses, also in its texts.
pub fn used_vars(kind: &Kind) -> BTreeSet<VarId> {
    let mut used = BTreeSet::new();
    if let Kind::Set { var, .. } = kind {
        used.insert(*var);
    }
    if let Kind::Check { test } = kind {
        used.extend(test.vars());
    }
    for text in texts(kind) {
        used.extend(vars_in(text));
    }
    used
}

pub fn vars_in(text: &str) -> Vec<VarId> {
    let marks = text.split("{var:").skip(1);
    let numbers = marks.filter_map(|rest| rest.split_once('}')?.0.parse().ok());
    numbers.map(VarId).collect()
}

fn change_vars(kind: &mut Kind, to: &BTreeMap<VarId, VarId>) {
    let new = |id: VarId| to.get(&id).copied().unwrap_or(id);
    if let Kind::Set { var, .. } = kind {
        *var = new(*var);
    }
    if let Kind::Check { test } = kind {
        for var in test.vars_mut() {
            *var = new(*var);
        }
    }
    for text in texts_mut(kind) {
        let mut changed = String::new();
        let mut parts = text.split("{var:");
        changed.push_str(parts.next().unwrap_or_default());
        for part in parts {
            let id = part.split_once('}').and_then(|(id, _)| id.parse().ok());
            match id {
                Some(id) => {
                    changed.push_str(&var_mark(new(VarId(id))));
                    changed.push_str(part.split_once('}').map_or("", |(_, rest)| rest));
                }
                None => {
                    changed.push_str("{var:");
                    changed.push_str(part);
                }
            }
        }
        *text = changed;
    }
}

/// How runs come through a box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Flow {
    pub conversation: bool,
    /// Without a conversation: after a kill, a pickup or a stage.
    pub silent: bool,
}

pub fn flows(story: &StoryFile) -> HashMap<NodeId, Flow> {
    let kinds: HashMap<NodeId, &Kind> = story.nodes.iter().map(|n| (n.id, &n.kind)).collect();
    let mut flows: HashMap<NodeId, Flow> = HashMap::new();
    for silent in [false, true] {
        let begins = |kind: &Kind| match kind {
            Kind::Talk { .. } => !silent,
            Kind::OnKill { .. } | Kind::OnPickup { .. } | Kind::Stage { .. } => silent,
            _ => false,
        };
        let roots = story.nodes.iter().filter(|node| begins(&node.kind));
        let mut open: Vec<NodeId> = roots
            .flat_map(|node| outputs(&node.kind).map(|(_, to)| to))
            .collect();
        while let Some(id) = open.pop() {
            let Some(kind) = kinds.get(&id) else {
                continue;
            };
            let flow = flows.entry(id).or_default();
            let seen = if silent {
                &mut flow.silent
            } else {
                &mut flow.conversation
            };
            if std::mem::replace(seen, true) || matches!(kind, Kind::Stage { .. }) {
                continue;
            }
            open.extend(outputs(kind).map(|(_, to)| to));
        }
    }
    flows
}

pub fn new_objective(kind: story::file::ObjectiveKind, target: String) -> Objective {
    Objective {
        kind,
        target,
        count: 1,
    }
}

pub fn new_stack(item: String) -> Stack {
    Stack { item, count: 1 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stories::testing::{empty, example};

    fn ids(story: &StoryFile) -> Vec<u16> {
        story.nodes.iter().map(|n| n.id.0).collect()
    }

    fn set(ids: &[u16]) -> BTreeSet<NodeId> {
        ids.iter().copied().map(NodeId).collect()
    }

    #[test]
    fn every_kind_is_offered_and_can_be_made() {
        let story = empty();
        for name in Kind::NAMES {
            let kind = new_kind(name, &story, &Defaults::default()).expect(name);
            assert_eq!(kind.name(), *name);
            assert_eq!(offer(&kind).name, *name);
            for pin in pins(&kind) {
                assert_eq!(target(&kind, pin), None);
                assert!(target_mut(&mut kind.clone(), pin).is_some());
            }
        }
        assert_eq!(OFFERS.len(), Kind::NAMES.len());
        assert!(new_kind("dance", &story, &Defaults::default()).is_none());
    }

    #[test]
    fn typing_finds_kinds() {
        assert_eq!(search("").len(), OFFERS.len());
        assert_eq!(search("LINE")[0].name, "say");
        assert_eq!(search("gold")[0].name, "exchange");
        assert!(search("no such thing").is_empty());
    }

    #[test]
    fn numbers_of_deleted_boxes_are_not_used_again() {
        let mut story = empty();
        let kind = || Kind::Start { next: None };
        let first = add(&mut story, kind(), [0, 0], None).unwrap();
        let second = add(&mut story, kind(), [0, 0], Some((first, Pin::Next))).unwrap();
        assert_eq!((first.0, second.0), (1, 2));
        assert_eq!(
            target(&node(&story, first).unwrap().kind, Pin::Next),
            Some(second)
        );
        delete(&mut story, &BTreeSet::from([second]));
        assert_eq!(
            target(&node(&story, first).unwrap().kind, Pin::Next),
            None,
            "the line goes with the box"
        );
        let third = add(&mut story, kind(), [0, 0], None).unwrap();
        assert_eq!((third.0, story.last_node.0), (3, 3));
        story.last_node = NodeId(u16::MAX);
        assert_eq!(add(&mut story, kind(), [0, 0], None), None);
    }

    #[test]
    fn nothing_leads_to_an_entry() {
        let mut story = example("wolves_at_the_gate");
        let from = (NodeId(13), Pin::Next);
        assert_eq!(connect(&mut story, from, NodeId(1)), Err(Refused::Entry));
        assert_eq!(connect(&mut story, from, NodeId(99)), Err(Refused::Missing));
        assert_eq!(connect(&mut story, from, NodeId(20)), Ok(()));
        assert_eq!(
            connect(&mut story, (NodeId(13), Pin::Failed), NodeId(20)),
            Err(Refused::Missing)
        );
        isolate(&mut story, NodeId(20));
        assert_eq!(
            target(&node(&story, NodeId(13)).unwrap().kind, Pin::Next),
            None
        );
    }

    #[test]
    fn copies_keep_the_lines_among_them() {
        let mut story = example("wolves_at_the_gate");
        // Two stages, what is between them, and who belongs to one of them.
        let many = story.nodes.len();
        let clip = copy(&story, &set(&[8, 9, 10, 14]));
        let new = paste(&mut story, &clip, [0, 200]);
        assert_eq!(new, set(&[52, 53, 54, 55]));
        assert_eq!(story.last_node, NodeId(55));
        let kind = |id| &node(&story, NodeId(id)).unwrap().kind;
        assert_eq!(target(kind(52), Pin::Done), Some(NodeId(53)));
        assert_eq!(target(kind(54), Pin::Done), None, "11 was not copied");
        let Kind::Talk { during, .. } = kind(55) else {
            panic!("a copy is of the same kind");
        };
        let stage = NodeId(54);
        let ready = false;
        assert_eq!(*during, During::Stage { stage, ready });
        let [x, y] = node(&story, NodeId(8)).unwrap().at;
        assert_eq!(node(&story, NodeId(52)).unwrap().at, [x, y + 200]);
        assert_eq!(ids(&story).len(), many + 4);
    }

    #[test]
    fn copies_in_another_story_take_their_variables_along() {
        let wolves = example("wolves_at_the_gate");
        let mut other = empty();
        super::super::vars::add(&mut other, "something else").unwrap();
        // 23: a text with {var:1}. 18: sets it. 42: asks for it.
        let clip = copy(&wolves, &set(&[18, 23, 42]));
        paste(&mut other, &clip, [0, 0]);
        assert_eq!(other.vars.len(), 2);
        assert_eq!(other.vars[1].name, "killed by night");
        for node in &other.nodes {
            assert_eq!(used_vars(&node.kind), BTreeSet::from([VarId(2)]));
        }
        paste(&mut other, &clip, [0, 0]);
        assert_eq!(other.vars.len(), 2, "it is known now");
    }

    #[test]
    fn conversations_and_silent_runs_are_told_apart() {
        let story = example("wolves_at_the_gate");
        let flows = flows(&story);
        let flow = |id| {
            let flow = flows.get(&NodeId(id)).copied().unwrap_or_default();
            (flow.conversation, flow.silent)
        };
        assert_eq!(flow(4), (true, false));
        assert_eq!(flow(8), (true, false), "the stage is entered while talking");
        assert_eq!(flow(9), (false, true), "but left without");
        assert_eq!(flow(18), (false, true));
        assert_eq!(flow(1), (false, false), "nothing leads to an entry");
    }

    #[test]
    fn grid() {
        assert_eq!(on_grid([9, 10]), [0, 20]);
        assert_eq!(on_grid([-9, -31]), [0, -40]);
    }
}
