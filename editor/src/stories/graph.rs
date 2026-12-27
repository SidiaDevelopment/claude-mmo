//! What can be done to the boxes of a story and the lines between them, as
//! plain functions on the file: nothing here knows of windows.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::facts::is_piece;
use engine::egui::{Rect, Vec2};
use story::file::{
    ChoiceOption, During, Kind, MathOp, Node, Objective, ObjectiveKind, Op, Out, Question, SetOp,
    Stack, StoryFile,
};
use story::{
    Held, NodeId, Outcome, Phase, Ready, SlotAt, SlotInfo, SlotType, Unfit, VarId, MAX_PARTS,
};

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
    /// Parts that stories share.
    Pieces,
    /// Several value boxes that are often needed together.
    Ready,
    /// The value boxes: no steps, they give something to the slots of others.
    Values,
    Sums,
    /// Those that say yes or no.
    Conditions,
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
            Self::Pieces => "Pieces",
            Self::Ready => "Ready made conditions",
            Self::Values => "Values",
            Self::Sums => "Sums and comparisons",
            Self::Conditions => "Conditions: yes or no",
        }
    }
}

/// A kind of box as the menu offers it.
pub struct Offer {
    /// As in the file; for several boxes a name of its own.
    pub name: &'static str,
    pub label: &'static str,
    pub about: &'static str,
    pub group: Group,
}

/// All that can be added, in the order of the menu.
pub const OFFERS: [Offer; 45] = [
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
        name: "on_enter",
        label: "Area entered",
        about: "Begins when the player comes into an area during the quest.",
        group: Group::Begins,
    },
    Offer {
        name: "on_use",
        label: "Object used",
        about: "Begins when the player uses an object during the quest.",
        group: Group::Begins,
    },
    Offer {
        name: "piece_in",
        label: "The piece begins",
        about: "Where a story comes into this piece. There is one.",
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
        name: "wait",
        label: "Wait",
        about: "Goes on after some seconds. Only outside of a conversation.",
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
        name: "set",
        label: "Remember",
        about: "Changes a variable: a number that the story remembers for the player.",
        group: Group::Remembering,
    },
    Offer {
        name: "change_regard",
        label: "Change regard",
        about: "Somebody thinks better or worse of the player from now on.",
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
    Offer {
        name: "piece",
        label: "A piece",
        about: "A part that several stories use, with its own boxes inside.",
        group: Group::Pieces,
    },
    Offer {
        name: "piece_out",
        label: "The piece ends",
        about: "A way out of this piece. A story goes on from there.",
        group: Group::Pieces,
    },
    Offer {
        name: "carries_at_least",
        label: "Carries at least ...",
        about: "Yes if the player has so many of an item with them.",
        group: Group::Ready,
    },
    Offer {
        name: "var_at_least",
        label: "Variable is at least ...",
        about: "Yes if the story remembers such a number, or a higher one.",
        group: Group::Ready,
    },
    Offer {
        name: "level_at_least",
        label: "Level is at least ...",
        about: "Yes from this level on.",
        group: Group::Ready,
    },
    Offer {
        name: "between_hours",
        label: "Between these hours",
        about: "Yes from one hour of the day in the game to another.",
        group: Group::Ready,
    },
    Offer {
        name: "number",
        label: "Number",
        about: "One number, for all slots it is attached to.",
        group: Group::Values,
    },
    Offer {
        name: "var",
        label: "Variable",
        about: "What the story remembers under this name.",
        group: Group::Values,
    },
    Offer {
        name: "carried",
        label: "Carried",
        about: "How many of an item the player has with them.",
        group: Group::Values,
    },
    Offer {
        name: "gold",
        label: "Gold",
        about: "How much gold the player has.",
        group: Group::Values,
    },
    Offer {
        name: "level",
        label: "Level",
        about: "The level of the player.",
        group: Group::Values,
    },
    Offer {
        name: "hour",
        label: "Hour",
        about: "The hour of the day in the game, 0 to 23.",
        group: Group::Values,
    },
    Offer {
        name: "regard",
        label: "Regard",
        about: "What somebody thinks of the player, from -100 to 100.",
        group: Group::Values,
    },
    Offer {
        name: "piece_input",
        label: "Input of the piece",
        about: "What the story gives to this piece.",
        group: Group::Values,
    },
    Offer {
        name: "objective",
        label: "Objective",
        about: "How far the player is with an objective of the stage.",
        group: Group::Values,
    },
    Offer {
        name: "roll",
        label: "Roll",
        about: "A number by chance, the same for the whole conversation.",
        group: Group::Values,
    },
    Offer {
        name: "item",
        label: "Item",
        about: "One sort of item, for all slots it is attached to.",
        group: Group::Values,
    },
    Offer {
        name: "monster",
        label: "Monster",
        about: "One sort of monster, for all slots it is attached to.",
        group: Group::Values,
    },
    Offer {
        name: "person",
        label: "Person",
        about: "Somebody of the town, for all slots it is attached to.",
        group: Group::Values,
    },
    Offer {
        name: "math",
        label: "Calculate",
        about: "Adds, subtracts or multiplies two numbers, or sets a limit.",
        group: Group::Sums,
    },
    Offer {
        name: "compare",
        label: "Compare",
        about: "Yes if two numbers are like this to each other.",
        group: Group::Sums,
    },
    Offer {
        name: "is",
        label: "Is it so",
        about: "Asks for a quest, its stage or the weather.",
        group: Group::Conditions,
    },
    Offer {
        name: "chance",
        label: "Chance",
        about: "Yes so many times out of 100.",
        group: Group::Conditions,
    },
    Offer {
        name: "and",
        label: "And",
        about: "Yes if all that is attached to it says yes.",
        group: Group::Conditions,
    },
    Offer {
        name: "or",
        label: "Or",
        about: "Yes if anything that is attached to it says yes.",
        group: Group::Conditions,
    },
    Offer {
        name: "not",
        label: "Not",
        about: "Yes if what is attached to it says no.",
        group: Group::Conditions,
    },
];

pub fn offer(kind: &Kind) -> &'static Offer {
    let name = kind.name();
    let offer = OFFERS.iter().find(|offer| offer.name == name);
    offer.unwrap_or(&OFFERS[0])
}

impl Offer {
    /// What the new box gives to a slot. None: it is a step, or an entry.
    pub fn gives(&self) -> Option<SlotType> {
        if self.group == Group::Ready {
            return Some(SlotType::YesNo);
        }
        if self.name == "piece_input" {
            // It is what its input is.
            return Some(SlotType::Number);
        }
        let known = Kind::VALUES.iter().find(|(name, _)| *name == self.name);
        known.map(|(_, gives)| *gives)
    }

    /// The boxes that are added together, with what stands in them at first.
    pub fn ready(&self, story: &StoryFile, defaults: &Defaults) -> Option<Ready> {
        Some(match self.name {
            "carries_at_least" => Ready::CarriesAtLeast {
                item: defaults.item.clone(),
                count: 1,
            },
            "var_at_least" => Ready::VarAtLeast {
                var: first_var(story),
                least: 1,
            },
            "level_at_least" => Ready::LevelAtLeast(2),
            "between_hours" => Ready::BetweenHours { from: 21, to: 5 },
            _ => return None,
        })
    }
}

fn first_var(story: &StoryFile) -> VarId {
    story.vars.first().map_or(VarId(0), |var| var.id)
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
    pub area: String,
    pub object: String,
    /// A box that uses the first piece there is.
    pub piece: Option<Kind>,
}

impl super::facts::Facts {
    pub fn defaults(&self) -> Defaults {
        let first =
            |list: &[super::facts::Thing]| list.first().map_or_else(String::new, |t| t.key.clone());
        Defaults {
            who: first(&self.who),
            monster: first(&self.monsters),
            item: first(&self.items),
            area: first(&self.areas),
            object: first(&self.objects),
            piece: self.pieces.first().map(|piece| piece.new_box()),
        }
    }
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
            who: who.unwrap_or_else(|| defaults.who.as_str().into()),
            topic: String::new(),
            during: During::Always,
            when,
            next: None,
        },
        "on_kill" => Kind::OnKill {
            monster: defaults.monster.as_str().into(),
            during: During::Active,
            when,
            next: None,
        },
        "on_pickup" => Kind::OnPickup {
            item: defaults.item.as_str().into(),
            during: During::Active,
            when,
            next: None,
        },
        "on_enter" => Kind::OnEnter {
            area: defaults.area.as_str().into(),
            during: During::Active,
            when,
            next: None,
        },
        "on_use" => Kind::OnUse {
            object: defaults.object.as_str().into(),
            during: During::Active,
            when,
            next: None,
        },
        "piece_in" => Kind::PieceIn { next: None },
        "piece_out" => Kind::PieceOut {
            name: "done".to_owned(),
        },
        "piece" => defaults.piece.clone().unwrap_or(Kind::Piece {
            piece: None,
            name: String::new(),
            slots: Vec::new(),
            exits: Vec::new(),
        }),
        "piece_input" => Kind::PieceInput {
            input: 0,
            gives: SlotType::Number,
        },
        "change_regard" => Kind::ChangeRegard {
            who: who.unwrap_or_else(|| defaults.who.as_str().into()),
            by: 5.into(),
            next: None,
        },
        "regard" => Kind::Regard {
            who: who.unwrap_or_else(|| defaults.who.as_str().into()),
        },
        "wait" => Kind::Wait {
            seconds: 5.into(),
            next: None,
        },
        "say" => Kind::Say {
            speaker: "".into(),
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
        "item" => Kind::Item {
            item: defaults.item.clone(),
        },
        "monster" => Kind::Monster {
            monster: defaults.monster.clone(),
        },
        "person" => Kind::Person {
            person: defaults.who.clone(),
        },
        "number" => Kind::Number { value: 1 },
        "var" => Kind::Var {
            var: first_var(story).into(),
        },
        "carried" => Kind::Carried {
            item: defaults.item.as_str().into(),
        },
        "gold" => Kind::Gold {},
        "level" => Kind::Level {},
        "hour" => Kind::Hour {},
        "objective" => Kind::Objective { n: 1 },
        "roll" => Kind::Roll {
            from: 1.into(),
            to: 6.into(),
        },
        "math" => Kind::Math {
            a: 1.into(),
            op: MathOp::Plus,
            b: 1.into(),
        },
        "compare" => Kind::Compare {
            a: 1.into(),
            op: Op::AtLeast,
            b: 1.into(),
        },
        "is" => Kind::Is {
            question: Question::Quest {
                story: None,
                value: Phase::Active,
            },
        },
        "chance" => Kind::Chance { percent: 50.into() },
        "and" => Kind::And { inputs: Vec::new() },
        "or" => Kind::Or { inputs: Vec::new() },
        "not" => Kind::Not { input: None },
        "random" => Kind::Random {
            outs: vec![new_out(), new_out()],
        },
        "set" => Kind::Set {
            var: first_var(story).into(),
            op: SetOp::To,
            value: 1.into(),
            next: None,
        },
        "exchange" => Kind::Exchange {
            take: Vec::new(),
            take_gold: 0.into(),
            give: Vec::new(),
            give_gold: 0.into(),
            give_xp: 0.into(),
            ok: None,
            failed: None,
        },
        "shop" => Kind::Shop {},
        "start" => Kind::Start { next: None },
        "stage" => Kind::Stage {
            text: String::new(),
            objectives: Vec::new(),
            done: None,
            time_limit: 0.into(),
            timeout: None,
            lost: None,
            busy: String::new(),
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
        once: false,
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
    /// The time of a stage ran out.
    Timeout,
    /// The one who came along is lost.
    Lost,
    /// A way out of a piece.
    Exit(usize),
}

/// The outputs of a box, from top to bottom, as the file has them.
pub fn pins(kind: &Kind) -> Vec<Pin> {
    let many = kind.outputs().len();
    match kind {
        Kind::Choice { .. } => (0..many).map(Pin::Option).collect(),
        Kind::Branch { .. } => vec![Pin::Yes, Pin::No],
        Kind::Random { .. } => (0..many).map(Pin::Out).collect(),
        Kind::Exchange { .. } => vec![Pin::Ok, Pin::Failed],
        Kind::Stage { .. } => vec![Pin::Done, Pin::Timeout, Pin::Lost],
        Kind::Piece { .. } => (0..many).map(Pin::Exit).collect(),
        _ => vec![Pin::Next; many],
    }
}

/// The outputs that are shown: those of a stage that has a time limit, or
/// somebody who comes along, and those that a line leaves.
pub fn shown_pins(kind: &Kind) -> Vec<Pin> {
    let mut pins = pins(kind);
    if let Kind::Stage {
        objectives,
        time_limit,
        timeout,
        lost,
        ..
    } = kind
    {
        let timed = time_limit.written() != Some(&0) || timeout.is_some();
        let escorts = |goal: &Objective| goal.kind == ObjectiveKind::Escort;
        let along = objectives.iter().any(escorts) || lost.is_some();
        pins.retain(|pin| match pin {
            Pin::Timeout => timed,
            Pin::Lost => along,
            _ => true,
        });
    }
    pins
}

/// Where the line of an output is kept. None if the box has no such output.
pub fn target_mut(kind: &mut Kind, pin: Pin) -> Option<&mut Option<NodeId>> {
    let place = pins(kind).iter().position(|known| *known == pin)?;
    kind.outputs_mut().into_iter().nth(place)
}

/// Where an output leads.
pub fn target(kind: &Kind, pin: Pin) -> Option<NodeId> {
    let place = pins(kind).iter().position(|known| *known == pin)?;
    kind.outputs().get(place)?.1
}

/// All lines that leave a box.
pub fn outputs(kind: &Kind) -> impl Iterator<Item = (Pin, NodeId)> + '_ {
    let outputs = pins(kind).into_iter().zip(kind.outputs());
    outputs.filter_map(|(pin, (_, to))| Some((pin, to?)))
}

/// Whether a flow line can lead to it: no run begins there, and it is a step.
pub fn has_input(kind: &Kind) -> bool {
    !kind.is_entry() && !kind.is_value()
}

// ------------------------------------------------ the slots, and what feeds them ---

/// Where a line that is being drawn begins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Flow(NodeId, Pin),
    /// At a slot: the box that feeds it is still looked for.
    Slot(NodeId, SlotAt),
    /// At a value box: the slot that it feeds is still looked for.
    Gives(NodeId),
}

/// A line that is there, by the one end that has only this line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Wire {
    Flow(NodeId, Pin),
    /// To this slot of this box.
    Value(NodeId, SlotAt),
}

/// The value box that feeds a slot.
pub fn fed(kind: &Kind, at: SlotAt) -> Option<NodeId> {
    match kind.slot(at)?.holds {
        Held::Box(id) => Some(id),
        _ => None,
    }
}

/// All lines that arrive at the slots of a box.
pub fn attached(kind: &Kind) -> impl Iterator<Item = (SlotAt, NodeId)> {
    let slots = kind.slots().into_iter();
    slots.filter_map(|slot| match slot.holds {
        Held::Box(id) => Some((slot.at, id)),
        _ => None,
    })
}

/// What is written into a box that is known when the story is loaded.
pub fn constant(kind: &Kind) -> Option<Held> {
    match kind {
        Kind::Number { value } => Some(Held::Number(*value)),
        Kind::Piece { .. } => None,
        kind => kind.key().map(|key| Held::Key(key.to_owned())),
    }
}

/// A value box and all that feeds it, over any number of others.
pub fn behind(story: &StoryFile, id: NodeId) -> BTreeSet<NodeId> {
    let (mut found, mut open) = (BTreeSet::new(), vec![id]);
    while let Some(id) = open.pop() {
        let Some(node) = node(story, id).filter(|node| node.kind.is_value()) else {
            continue;
        };
        if found.insert(id) {
            open.extend(node.kind.plugged());
        }
    }
    found
}

/// Leads a line from a value box to a slot, instead of what was there. At an
/// "and" or "or" it is always one more.
pub fn attach(
    story: &mut StoryFile,
    (to, at): (NodeId, SlotAt),
    from: NodeId,
) -> Result<(), Refused> {
    let kind = &node(story, to).ok_or(Refused::Missing)?.kind;
    let mut at = at;
    if let Kind::And { inputs } | Kind::Or { inputs } = kind {
        if inputs.contains(&from) {
            return Err(Refused::Already);
        }
        if inputs.len() >= MAX_PARTS {
            return Err(Refused::Full);
        }
        at = SlotAt::Input(inputs.len());
    }
    story.can_plug(to, at, from).map_err(Refused::Unfit)?;
    let to = node_mut(story, to).ok_or(Refused::Missing)?;
    let done = to.kind.put(at, Held::Box(from));
    done.then_some(()).ok_or(Refused::Missing)
}

/// Whether there is a condition at the pin that another one would push away.
/// An "and" or "or" has room for more.
pub fn is_taken(story: &StoryFile, (id, at): (NodeId, SlotAt)) -> bool {
    node(story, id).is_some_and(|node| {
        !matches!(node.kind, Kind::And { .. } | Kind::Or { .. })
            && node
                .kind
                .slot(at)
                .is_some_and(|slot| slot.takes == SlotType::YesNo && slot.holds != Held::Empty)
    })
}

/// What becomes of the condition that a pin has already, when another one is
/// attached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Join {
    And,
    Or,
    Replace,
}

/// Attaches a second condition to a pin that has one: both joined by a new
/// box, or by the one that is there if it is of that sort and of no use to
/// another pin. Returns the joining box, if there is one.
pub fn join(
    story: &mut StoryFile,
    pin: (NodeId, SlotAt),
    logic: NodeId,
    how: Join,
) -> Result<Option<NodeId>, Refused> {
    let old = node(story, pin.0).and_then(|node| fed(&node.kind, pin.1));
    let Some(old) = old.filter(|_| how != Join::Replace) else {
        return attach(story, pin, logic).map(|()| None);
    };
    if old == logic {
        return Err(Refused::Already);
    }
    story
        .can_plug(pin.0, pin.1, logic)
        .map_err(Refused::Unfit)?;
    let before = node(story, old).ok_or(Refused::Missing)?;
    let same = match how {
        Join::And => matches!(before.kind, Kind::And { .. }),
        _ => matches!(before.kind, Kind::Or { .. }),
    };
    if same && story.fed_from(old).len() == 1 {
        return attach(story, (old, SlotAt::Input(usize::MAX)), logic).map(|()| Some(old));
    }
    let at = before.at;
    let inputs = vec![old, logic];
    let kind = match how {
        Join::And => Kind::And { inputs },
        _ => Kind::Or { inputs },
    };
    // It takes the place of the old one, which moves up with all behind it
    // that nothing else needs.
    let up = GRID * 5;
    for id in behind(story, old) {
        let only_here = id == old || story.fed_from(id).len() == 1;
        if let Some(node) = node_mut(story, id).filter(|_| only_here) {
            node.at[1] = node.at[1].saturating_sub(up);
        }
    }
    let new = next_node(story).ok_or(Refused::Full)?;
    story.nodes.push(Node { id: new, at, kind });
    let node = node_mut(story, pin.0).ok_or(Refused::Missing)?;
    node.kind.put(pin.1, Held::Box(new));
    Ok(Some(new))
}

/// In which part of the quest an entry is offered.
pub fn during(kind: &Kind) -> Option<During> {
    match kind {
        Kind::Talk { during, .. }
        | Kind::OnKill { during, .. }
        | Kind::OnPickup { during, .. }
        | Kind::OnEnter { during, .. }
        | Kind::OnUse { during, .. } => Some(*during),
        _ => None,
    }
}

pub fn during_mut(kind: &mut Kind) -> Option<&mut During> {
    match kind {
        Kind::Talk { during, .. }
        | Kind::OnKill { during, .. }
        | Kind::OnPickup { during, .. }
        | Kind::OnEnter { during, .. }
        | Kind::OnUse { during, .. } => Some(during),
        _ => None,
    }
}

/// What a new box has to be, so that the line that was drawn to it can be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wanted {
    Anything,
    /// Something that can come next.
    Step,
    /// Something that gives this. `constant`: it has to be known when the
    /// story is loaded.
    Gives {
        type_: SlotType,
        constant: bool,
    },
    /// Something with a slot for this.
    Takes {
        type_: SlotType,
        constant: bool,
    },
}

pub fn wanted(story: &StoryFile, from: Option<End>) -> Wanted {
    let slot = |id, at| node(story, id).and_then(|node| node.kind.slot(at));
    match from {
        None => Wanted::Anything,
        Some(End::Flow(..)) => Wanted::Step,
        Some(End::Slot(id, at)) => slot(id, at).map_or(Wanted::Anything, |slot| Wanted::Gives {
            type_: slot.takes,
            constant: slot.constant,
        }),
        Some(End::Gives(id)) => {
            let kind = node(story, id).map(|node| &node.kind);
            let gives = kind.and_then(|kind| Some((kind.gives()?, kind.is_constant())));
            gives.map_or(Wanted::Anything, |(type_, constant)| Wanted::Takes {
                type_,
                constant,
            })
        }
    }
}

/// Whether such a box can be at the other end of a line.
pub fn fits(offer: &Offer, wanted: Wanted, story: &StoryFile) -> bool {
    let only_here = match offer.name {
        // The menu has a row of its own for every piece and every input.
        "piece" | "piece_input" => false,
        "piece_in" | "piece_out" => is_piece(story),
        "talk" | "on_kill" | "on_pickup" | "on_enter" | "on_use" | "start" | "stage" | "finish" => {
            !is_piece(story)
        }
        _ => true,
    };
    if !only_here {
        return false;
    }
    match wanted {
        Wanted::Anything => true,
        Wanted::Step => offer.gives().is_none() && offer.group != Group::Begins,
        Wanted::Gives { type_, constant } => {
            offer.gives() == Some(type_) && (!constant || Kind::CONSTANTS.contains(&offer.name))
        }
        Wanted::Takes { type_, constant } => {
            let kind = new_kind(offer.name, story, &Defaults::default());
            kind.is_some_and(|mut kind| {
                make_room(&mut kind, type_, constant, &Defaults::default());
                slot_for(&kind, type_, constant).is_some()
            })
        }
    }
}

/// Gives a new box the entry that something is dragged to it for: an item for
/// "Take and give" is one that it gives.
fn make_room(kind: &mut Kind, type_: SlotType, constant: bool, defaults: &Defaults) {
    match kind {
        Kind::Exchange { give, .. } if type_ == SlotType::Item => {
            give.push(new_stack(&defaults.item));
        }
        Kind::Stage { objectives, .. } if constant => {
            let kind = match type_ {
                SlotType::Item => ObjectiveKind::Collect,
                SlotType::Monster => ObjectiveKind::Kill,
                SlotType::Person => ObjectiveKind::Talk,
                SlotType::Place => ObjectiveKind::Reach,
                SlotType::Object => ObjectiveKind::Use,
                _ => return,
            };
            objectives.push(new_objective(kind, ""));
        }
        _ => {}
    }
}

/// The slot of a new box that a value is meant for.
fn slot_for(kind: &Kind, type_: SlotType, constant: bool) -> Option<SlotAt> {
    let slots = kind.slots().into_iter();
    let fits = |slot: &SlotInfo| slot.takes == type_ && (constant || !slot.constant);
    let mut slots: Vec<SlotAt> = slots.filter(fits).map(|slot| slot.at).collect();
    // What is given is more often worked out than what is taken.
    slots.sort_by_key(|at| *at == SlotAt::TakeGold);
    slots.first().copied()
}

// ------------------------------------------------------------ the boxes ---

/// What a box is called in lists: "Line 12". A stage has the number that is on
/// it, which is its place in the quest.
pub fn box_name(story: &StoryFile, id: NodeId) -> String {
    let Some(node) = node(story, id) else {
        return format!("Box {id}");
    };
    let label = offer(&node.kind).label;
    if matches!(node.kind, Kind::Stage { .. }) {
        let stages = story::outline(story, &story::Titles::default()).stages;
        if let Some(place) = stages.iter().position(|stage| stage.node == id) {
            return format!("{label} {} (box {id})", place + 1);
        }
    }
    format!("{label} {id}")
}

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

/// Adds a box, and connects it with `from` if given. At a condition pin that
/// has something already, an "and", "or" or "not" takes that in. Another
/// condition stays alone: what is to become of the two has to be asked.
pub fn add(story: &mut StoryFile, kind: Kind, at: [i32; 2], from: Option<End>) -> Option<NodeId> {
    let mut kind = kind;
    let mut slot = None;
    if let Wanted::Takes { type_, constant } = wanted(story, from) {
        make_room(&mut kind, type_, constant, &Defaults::default());
        slot = slot_for(&kind, type_, constant);
    }
    let id = next_node(story)?;
    story.nodes.push(Node { id, at, kind });
    // What does not fit stays alone.
    let _ = match (from, slot) {
        (Some(End::Flow(from, pin)), _) => connect(story, (from, pin), id),
        (Some(End::Slot(to, at)), _) => plug_new(story, (to, at), id),
        (Some(End::Gives(value)), Some(slot)) => attach(story, (id, slot), value),
        _ => Ok(()),
    };
    Some(id)
}

/// Attaches a new value box to the slot that a line was drawn from.
pub fn plug_new(
    story: &mut StoryFile,
    (to, at): (NodeId, SlotAt),
    new: NodeId,
) -> Result<(), Refused> {
    if !is_taken(story, (to, at)) {
        return attach(story, (to, at), new);
    }
    let joins = node(story, new).is_some_and(|node| {
        matches!(
            node.kind,
            Kind::And { .. } | Kind::Or { .. } | Kind::Not { .. }
        ) && node.kind.plugged().is_empty()
    });
    if !joins {
        return Ok(());
    }
    if let Some(old) = node(story, to).and_then(|node| fed(&node.kind, at)) {
        attach(story, (new, SlotAt::Input(0)), old)?;
    }
    attach(story, (to, at), new)
}

/// The box that what is written in a slot would become. None: nothing is
/// written there that could be one.
pub fn boxed(story: &StoryFile, id: NodeId, at: SlotAt) -> Option<Kind> {
    let edit = story.turn_into_box(&[(id, at)], [0, 0]).ok()?;
    edit.added.into_iter().next().map(|node| node.kind)
}

/// Makes a box of what is written in a slot, which feeds that slot; `all`: also
/// all others in which the same is written. Returns the box.
pub fn turn(
    story: &mut StoryFile,
    slot: (NodeId, SlotAt),
    all: bool,
    place: [i32; 2],
) -> Result<NodeId, Refused> {
    let slots = if all {
        story.same_written(slot.0, slot.1)
    } else {
        vec![slot]
    };
    let edit = story.turn_into_box(&slots, place).map_err(Refused::Unfit)?;
    let id = edit.result().ok_or(Refused::Missing)?;
    edit.apply(story);
    Ok(id)
}

/// The reverse: what a box holds is written into the slots that it feeds, or
/// only into this one. The box goes when nothing needs it any more.
pub fn write_in(
    story: &mut StoryFile,
    id: NodeId,
    only: Option<(NodeId, SlotAt)>,
) -> Result<(), Refused> {
    let edit = story.write_into_slots(id, only).map_err(Refused::Unfit)?;
    edit.apply(story);
    Ok(())
}

/// Adds boxes that are often needed together, joined, and attached to `from`.
/// Returns the one that says yes or no.
pub fn add_ready(
    story: &mut StoryFile,
    ready: &Ready,
    at: [i32; 2],
    from: Option<End>,
) -> Option<NodeId> {
    let edit = story.add_ready(ready, at).ok()?;
    let id = edit.result()?;
    edit.apply(story);
    if let Some(End::Slot(to, slot)) = from {
        let _ = plug_new(story, (to, slot), id);
    }
    Some(id)
}

/// Why a line cannot be drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Nothing can lead to where a run begins.
    Entry,
    /// A value box is no step.
    Value,
    /// The box does not fit the slot.
    Unfit(Unfit),
    Already,
    Full,
    Missing,
}

impl Refused {
    /// For the person who tried. Empty if there is nothing to say.
    pub fn words(self) -> String {
        match self {
            Self::Entry => "Nothing can lead to a box where something begins.",
            Self::Value => {
                "That box is no step: it gives something. Lead its own line to a slot of its colour."
            }
            Self::Unfit(unfit) => return unfit.to_string(),
            Self::Already => "That is attached there already.",
            Self::Full => "There is no room for more.",
            Self::Missing => "",
        }
        .to_owned()
    }
}

/// Leads an output to a box, instead of where it led before.
pub fn connect(
    story: &mut StoryFile,
    (from, pin): (NodeId, Pin),
    to: NodeId,
) -> Result<(), Refused> {
    let kind = &node(story, to).ok_or(Refused::Missing)?.kind;
    if kind.is_value() {
        return Err(Refused::Value);
    }
    if kind.is_entry() {
        return Err(Refused::Entry);
    }
    let from = node_mut(story, from).ok_or(Refused::Missing)?;
    *target_mut(&mut from.kind, pin).ok_or(Refused::Missing)? = Some(to);
    Ok(())
}

/// Whether the line is there.
pub fn has_wire(story: &StoryFile, wire: Wire) -> bool {
    match wire {
        Wire::Flow(id, pin) => node(story, id).is_some_and(|n| target(&n.kind, pin).is_some()),
        Wire::Value(id, at) => node(story, id).is_some_and(|n| fed(&n.kind, at).is_some()),
    }
}

/// Takes a line away. What was chosen in the box at its other end stays
/// written in the slot.
pub fn disconnect(story: &mut StoryFile, wire: Wire) {
    match wire {
        Wire::Flow(from, pin) => {
            let node = node_mut(story, from);
            if let Some(target) = node.and_then(|node| target_mut(&mut node.kind, pin)) {
                *target = None;
            }
        }
        Wire::Value(to, at) => {
            let from = node(story, to).and_then(|node| fed(&node.kind, at));
            let from = from.and_then(|from| node(story, from));
            let held = from.and_then(|from| constant(&from.kind));
            if let Some(node) = node_mut(story, to) {
                if !held.is_some_and(|held| node.kind.put(at, held)) {
                    node.kind.put(at, Held::Empty);
                }
            }
        }
    }
}

/// Takes away all lines to and from a box.
pub fn isolate(story: &mut StoryFile, id: NodeId) {
    for (to, at) in story.fed_from(id).into_iter().rev() {
        // From the last on: an input that goes moves those after it.
        disconnect(story, Wire::Value(to, at));
    }
    if let Some(node) = node_mut(story, id) {
        for pin in pins(&node.kind) {
            if let Some(target) = target_mut(&mut node.kind, pin) {
                *target = None;
            }
        }
    }
    let slots = node(story, id).map(|node| attached(&node.kind).collect::<Vec<_>>());
    for (at, _) in slots.into_iter().flatten().rev() {
        disconnect(story, Wire::Value(id, at));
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
            .change_used(|id| (!gone.contains(&id)).then_some(id));
    }
}

/// Deletes boxes and the lines to them. Their numbers stay used. What was
/// chosen in a box that fed others stays written in their slots.
pub fn delete(story: &mut StoryFile, gone: &BTreeSet<NodeId>) {
    let highest = story.nodes.iter().map(|node| node.id).max();
    story.last_node = story.last_node.max(highest.unwrap_or_default());
    for id in gone {
        if node(story, *id).is_some_and(|node| node.kind.is_constant()) {
            if let Ok(edit) = story.write_into_slots(*id, None) {
                edit.apply(story);
            }
        }
    }
    story.nodes.retain(|node| !gone.contains(&node.id));
    story
        .canvas
        .forget(&gone.iter().copied().collect::<Vec<_>>());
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
    let mut nodes: Vec<Node> = nodes.cloned().collect();
    // What feeds a slot and does not come along is written there, if it can be.
    for copied in &mut nodes {
        for (at, from) in attached(&copied.kind).collect::<Vec<_>>() {
            let from = node(story, from).filter(|from| !chosen.contains(&from.id));
            if let Some(held) = from.and_then(|from| constant(&from.kind)) {
                copied.kind.put(at, held);
            }
        }
    }
    Clip {
        nodes,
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
        node.kind.change_used(|id| numbers.get(&id).copied());
        // A stage that was copied as well is meant to be the copy.
        if let Kind::Is {
            question: Question::Stage { story: None, value },
        } = &mut node.kind
        {
            *value = numbers.get(value).copied().unwrap_or(*value);
        }
        if let Some(During::Stage { stage, .. }) = during_mut(&mut node.kind) {
            *stage = numbers.get(stage).copied().unwrap_or(*stage);
        }
        if elsewhere {
            change_vars(&mut node.kind, &vars);
        }
        story.nodes.push(node);
    }
    numbers.into_values().collect()
}

// ------------------------------------------------- inside of the boxes ---

/// How a text shows the number of a value box.
pub fn box_mark(id: NodeId) -> String {
    format!("{{box:{id}}}")
}

/// How a text refers to a variable.
pub fn var_mark(id: VarId) -> String {
    format!("{{var:{id}}}")
}

/// Every variable the box uses, also in its texts.
pub fn used_vars(kind: &Kind) -> BTreeSet<VarId> {
    let mut used: BTreeSet<VarId> = kind.vars().into_iter().collect();
    for text in kind.texts() {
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
    for slot in kind.slots() {
        if let Held::Var(id) = slot.holds {
            kind.put(slot.at, Held::Var(new(id)));
        }
    }
    for text in kind.texts_mut() {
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
            // A piece can be used by both.
            Kind::PieceIn { .. } => true,
            Kind::Stage { .. } => silent,
            kind => silent && kind.is_entry(),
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

pub fn new_objective(kind: ObjectiveKind, target: &str) -> Objective {
    Objective {
        kind,
        target: target.into(),
        to: "".into(),
        count: 1.into(),
    }
}

pub fn new_stack(item: &str) -> Stack {
    Stack {
        item: item.into(),
        count: 1.into(),
    }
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
            assert_eq!(offer(&kind).gives(), kind.gives());
            for pin in pins(&kind) {
                assert_eq!(target(&kind, pin), None);
                assert!(target_mut(&mut kind.clone(), pin).is_some());
            }
        }
        let ready = OFFERS.iter().filter(|offer| offer.group == Group::Ready);
        assert_eq!(OFFERS.len(), Kind::NAMES.len() + ready.clone().count());
        for offer in ready {
            let boxes = offer.ready(&story, &Defaults::default()).unwrap();
            let mut story = story.clone();
            let id = add_ready(&mut story, &boxes, [0, 0], None).unwrap();
            assert_eq!(
                node(&story, id).unwrap().kind.gives(),
                Some(SlotType::YesNo)
            );
            assert!(story.nodes.len() > 1);
        }
        assert!(new_kind("dance", &story, &Defaults::default()).is_none());
    }

    #[test]
    fn typing_finds_kinds() {
        assert_eq!(search("").len(), OFFERS.len());
        assert_eq!(search("LINE")[0].name, "say");
        assert_eq!(search("gold")[0].name, "gold");
        assert!(search("no such thing").is_empty());
    }

    #[test]
    fn numbers_of_deleted_boxes_are_not_used_again() {
        let mut story = empty();
        let kind = || Kind::Start { next: None };
        let first = add(&mut story, kind(), [0, 0], None).unwrap();
        let second = add(
            &mut story,
            kind(),
            [0, 0],
            Some(End::Flow(first, Pin::Next)),
        )
        .unwrap();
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

    fn check() -> Kind {
        new_kind("is", &empty(), &Defaults::default()).unwrap()
    }

    #[test]
    fn conditions_are_attached_to_pins_and_to_each_other() {
        let mut story = example("wolves_at_the_gate");
        let talk = (NodeId(1), SlotAt::When);
        assert!(!is_taken(&story, talk));
        let new = add(&mut story, check(), [0, 0], Some(End::Slot(talk.0, talk.1))).unwrap();
        let at = |story: &StoryFile, (id, slot)| fed(&node(story, id).unwrap().kind, slot);
        assert_eq!(at(&story, talk), Some(new));
        // Not to a step, and a step not to a pin.
        assert_eq!(
            attach(&mut story, talk, NodeId(4)),
            Err(Refused::Unfit(Unfit::GivesNothing))
        );
        let flow = (NodeId(4), Pin::Next);
        assert_eq!(connect(&mut story, flow, new), Err(Refused::Value));
        // The free pin of 41 (and: 42, 43) moves on.
        let and = NodeId(41);
        assert_eq!(node(&story, and).unwrap().kind.slots().len(), 3);
        attach(&mut story, (and, SlotAt::Input(2)), new).unwrap();
        assert_eq!(node(&story, and).unwrap().kind.slots().len(), 4);
        let again = attach(&mut story, (and, SlotAt::Input(3)), new);
        assert_eq!(again, Err(Refused::Already));
        assert_eq!(story.fed_from(new), [talk, (and, SlotAt::Input(2))]);
        // No circles.
        let not = Kind::Not { input: Some(and) };
        let not = add(&mut story, not, [0, 0], None).unwrap();
        let circle = attach(&mut story, (and, SlotAt::Input(3)), not);
        assert_eq!(circle, Err(Refused::Unfit(Unfit::Circle)));
        // Those that 42 and 43 compare, and the item, are behind them.
        assert_eq!(behind(&story, not).len(), 8);
        // Deleted: nothing refers to it any more.
        delete(&mut story, &BTreeSet::from([new]));
        assert_eq!(at(&story, talk), None);
        assert_eq!(node(&story, and).unwrap().kind.slots().len(), 3);
        disconnect(&mut story, Wire::Value(and, SlotAt::Input(0)));
        assert_eq!(at(&story, (and, SlotAt::Input(0))), Some(NodeId(43)));
    }

    #[test]
    fn a_second_condition_is_joined_with_the_first() {
        let mut story = example("wolves_at_the_gate");
        // 2 asks the check 36.
        let pin = (NodeId(2), SlotAt::When);
        let kind = |story: &StoryFile, id| node(story, id).unwrap().kind.clone();
        let second = add(&mut story, check(), [0, 0], Some(End::Slot(pin.0, pin.1))).unwrap();
        assert_eq!(
            fed(&kind(&story, pin.0), pin.1),
            Some(NodeId(36)),
            "it is taken"
        );
        assert_eq!(
            join(&mut story, pin, NodeId(36), Join::And),
            Err(Refused::Already)
        );
        let and = join(&mut story, pin, second, Join::And).unwrap().unwrap();
        let both = Kind::And {
            inputs: vec![NodeId(36), second],
        };
        assert_eq!(kind(&story, and), both);
        assert_eq!(fed(&kind(&story, pin.0), pin.1), Some(and));
        // A third one goes into the same "and".
        let third = add(&mut story, check(), [0, 0], None).unwrap();
        assert_eq!(join(&mut story, pin, third, Join::And), Ok(Some(and)));
        assert_eq!(kind(&story, and).slots().len(), 4);
        // An "or" goes around it.
        let fourth = add(&mut story, check(), [0, 0], None).unwrap();
        let or = join(&mut story, pin, fourth, Join::Or).unwrap().unwrap();
        assert_eq!(
            kind(&story, or),
            Kind::Or {
                inputs: vec![and, fourth]
            }
        );
        assert_eq!(join(&mut story, pin, fourth, Join::Replace), Ok(None));
        assert_eq!(fed(&kind(&story, pin.0), pin.1), Some(fourth));
    }

    #[test]
    fn copies_keep_the_lines_among_them() {
        let mut story = example("wolves_at_the_gate");
        // Two stages, what is between them, and who belongs to one of them.
        let many = story.nodes.len();
        let clip = copy(&story, &set(&[8, 9, 10, 14]));
        let new = paste(&mut story, &clip, [0, 200]);
        assert_eq!(new, set(&[71, 72, 73, 74]));
        assert_eq!(story.last_node, NodeId(74));
        let kind = |id| &node(&story, NodeId(id)).unwrap().kind;
        assert_eq!(target(kind(71), Pin::Done), Some(NodeId(72)));
        assert_eq!(target(kind(73), Pin::Done), None, "11 was not copied");
        let Kind::Talk { during, .. } = kind(74) else {
            panic!("a copy is of the same kind");
        };
        let stage = NodeId(73);
        let ready = false;
        assert_eq!(*during, During::Stage { stage, ready });
        let [x, y] = node(&story, NodeId(8)).unwrap().at;
        assert_eq!(node(&story, NodeId(71)).unwrap().at, [x, y + 200]);
        assert_eq!(ids(&story).len(), many + 4);
    }

    #[test]
    fn copies_in_another_story_take_their_variables_along() {
        let wolves = example("wolves_at_the_gate");
        let mut other = empty();
        super::super::vars::add(&mut other, "something else").unwrap();
        // 23: a text with {var:1}. 18: sets it. 56: gives it.
        let clip = copy(&wolves, &set(&[18, 23, 56]));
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
