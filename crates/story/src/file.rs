//! The format of `data/stories/<key>.json`, as the editor reads and writes it.
//! Everything a story refers to is a text key here.

use std::collections::BTreeSet;

use ids::{AssetId, StoryId};
use serde::de::DeserializeOwned;
use serde::de::Error as _;
use serde::ser::{SerializeMap, Serializer};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::canvas::Canvas;
use crate::{Held, NodeId, Outcome, Phase, Problem, Severity, SlotType, VarId, Weather};

/// A whole file. The fields are written in this order.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StoryFile {
    pub id: StoryId,
    /// The piece whose boxes these are, see [`crate::PieceFile::as_story`]. It is not in
    /// the file: none that is read has it.
    #[serde(skip)]
    pub piece: Option<AssetId>,
    /// The name of the file without `.json`.
    pub key: String,
    /// For people: also the title of the quest.
    pub name: String,
    /// None: the story is only talk.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quest: Option<QuestInfo>,
    pub vars: Vec<Var>,
    /// The highest variable id ever given; 0 before the first.
    pub last_var: VarId,
    /// The highest node id ever given.
    pub last_node: NodeId,
    /// In the order of the file, which has no meaning.
    pub nodes: Vec<Node>,
    /// How the editor shows it. Nothing else looks at that.
    #[serde(skip_serializing_if = "Canvas::is_empty")]
    pub canvas: Canvas,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuestInfo {
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub repeatable: bool,
    /// The storyline that it belongs to. "" is none.
    #[serde(default)]
    pub line: String,
    /// Its place in that line: the lowest comes first.
    #[serde(default)]
    pub order: u32,
    /// Keys of the quests that must be done before this one can begin.
    #[serde(default)]
    pub requires: Vec<String>,
    /// The level it is meant for, only to be shown. 0: not said.
    #[serde(default)]
    pub level: u32,
    /// Whoever begins it asks the party along.
    #[serde(default)]
    pub share: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Var {
    pub id: VarId,
    pub name: String,
}

/// Written as one object: `id`, `kind`, `at`, then the fields of the kind.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub id: NodeId,
    /// The place on the canvas of the editor.
    pub at: [i32; 2],
    pub kind: Kind,
}

/// Defines [`Kind`] and what serde cannot derive for it: the list of fields of
/// each kind, and writing them in this order.
macro_rules! kinds {
    ($(
        $(#[$doc:meta])*
        $kind:ident = $name:literal { $($(#[$attribute:meta])* $field:ident: $type:ty,)* }
    )+) => {
        /// What a node does. Outputs that are None end the run.
        #[derive(Debug, Clone, PartialEq, Deserialize)]
        #[serde(tag = "kind")]
        pub enum Kind {$(
            $(#[$doc])*
            #[serde(rename = $name)]
            $kind { $($(#[$attribute])* $field: $type,)* },
        )+
            /// Yes or no: how a quest or the weather is. The fields of the
            /// question stand beside those of the node.
            #[serde(rename = "is")]
            Is {
                #[serde(flatten)]
                question: Question,
            },
        }

        impl Kind {
            /// The names of all kinds.
            pub const NAMES: &'static [&'static str] = &[$($name,)+ "is"];

            /// As in the file: "on_kill".
            pub fn name(&self) -> &'static str {
                match self {
                    $(Self::$kind { .. } => $name,)+
                    Self::Is { .. } => "is",
                }
            }

            fn fields(name: &str) -> Option<&'static [&'static str]> {
                match name {
                    $($name => Some(&[$(stringify!($field)),*]),)+
                    _ => None,
                }
            }

            fn write<M: SerializeMap>(&self, map: &mut M) -> Result<(), M::Error> {
                match self {
                    $(Self::$kind { $($field),* } => {
                        $(map.serialize_entry(stringify!($field), $field)?;)*
                    })+
                    // Written by `Serialize for Node`.
                    Self::Is { .. } => {}
                }
                Ok(())
            }
        }
    };
}

kinds! {
    /// Entry: a player speaks to `who`.
    Talk = "talk" {
        /// A person or an NPC.
        who: Key,
        #[serde(default)]
        topic: String,
        /// Which part of the quest it belongs to. Without it: always.
        #[serde(default)]
        during: During,
        /// The box that has to say yes. None: always, as everywhere.
        #[serde(default)]
        when: Option<NodeId>,
        #[serde(default)]
        next: Option<NodeId>,
    }
    /// Entry: a kill.
    OnKill = "on_kill" {
        monster: Key,
        /// Without it: while the quest is active.
        #[serde(default = "while_active")]
        during: During,
        #[serde(default)]
        when: Option<NodeId>,
        #[serde(default)]
        next: Option<NodeId>,
    }
    /// Entry: an item received.
    OnPickup = "on_pickup" {
        item: Key,
        /// Without it: while the quest is active.
        #[serde(default = "while_active")]
        during: During,
        #[serde(default)]
        when: Option<NodeId>,
        #[serde(default)]
        next: Option<NodeId>,
    }
    /// Entry: the character comes into an area.
    OnEnter = "on_enter" {
        area: Key,
        /// Without it: while the quest is active.
        #[serde(default = "while_active")]
        during: During,
        #[serde(default)]
        when: Option<NodeId>,
        #[serde(default)]
        next: Option<NodeId>,
    }
    /// Entry: the character uses an object.
    OnUse = "on_use" {
        object: Key,
        /// Without it: while the quest is active.
        #[serde(default = "while_active")]
        during: During,
        #[serde(default)]
        when: Option<NodeId>,
        #[serde(default)]
        next: Option<NodeId>,
    }
    /// One line; waits until the player continues.
    Say = "say" {
        /// "" (the one spoken to), `player`, `narrator`, or a person or NPC.
        #[serde(default)]
        speaker: Key,
        text: String,
        #[serde(default)]
        next: Option<NodeId>,
    }
    /// Answers to click.
    Choice = "choice" {
        options: Vec<ChoiceOption>,
    }
    /// One way or the other.
    Branch = "branch" {
        #[serde(default)]
        when: Option<NodeId>,
        #[serde(default)]
        yes: Option<NodeId>,
        #[serde(default)]
        no: Option<NodeId>,
    }
    /// One of several, rolled by the server.
    Random = "random" {
        outs: Vec<Out>,
    }
    /// Changes a variable.
    Set = "set" {
        var: Variable,
        op: SetOp,
        value: Number,
        #[serde(default)]
        next: Option<NodeId>,
    }
    /// Changes what somebody thinks of the player.
    ChangeRegard = "change_regard" {
        who: Key,
        by: Number,
        #[serde(default)]
        next: Option<NodeId>,
    }
    /// Lets some time pass, only in runs without a conversation.
    Wait = "wait" {
        /// Up to [`MAX_WAIT`].
        seconds: Number,
        #[serde(default)]
        next: Option<NodeId>,
    }
    /// Takes and gives, all or nothing.
    Exchange = "exchange" {
        #[serde(default)]
        take: Vec<Stack>,
        #[serde(default)]
        take_gold: Number,
        #[serde(default)]
        give: Vec<Stack>,
        #[serde(default)]
        give_gold: Number,
        #[serde(default)]
        give_xp: Number,
        #[serde(default)]
        ok: Option<NodeId>,
        #[serde(default)]
        failed: Option<NodeId>,
    }
    /// Opens the shop of the NPC spoken to and ends the conversation.
    Shop = "shop" {}
    /// The quest becomes active.
    Start = "start" {
        #[serde(default)]
        next: Option<NodeId>,
    }
    /// The quest enters this stage, and the run ends.
    Stage = "stage" {
        text: String,
        #[serde(default)]
        objectives: Vec<Objective>,
        /// Runs by itself as soon as all objectives are met.
        #[serde(default)]
        done: Option<NodeId>,
        /// So many seconds after the stage was entered `timeout` runs, if the
        /// quest is still in it. 0: never.
        #[serde(default)]
        time_limit: Number,
        #[serde(default)]
        timeout: Option<NodeId>,
        /// Runs when the one who is escorted was lost.
        #[serde(default)]
        lost: Option<NodeId>,
        /// What the player is told if the one to be escorted is with somebody
        /// else.
        #[serde(default)]
        busy: String,
    }
    /// The quest ends.
    Finish = "finish" {
        outcome: Outcome,
    }
    /// Everything that a piece does, see [`crate::PieceFile`].
    Piece = "piece" {
        /// Its id. None: nobody has chosen one yet.
        piece: Option<AssetId>,
        /// What it is called, for whoever reads the file. Nothing goes by it.
        #[serde(default)]
        name: String,
        /// What its inputs get. One that is missing gets its default.
        #[serde(default)]
        slots: Vec<PieceSlot>,
        /// Where runs go on that leave it. One that is missing ends the run.
        #[serde(default)]
        exits: Vec<PieceExit>,
    }
    /// Only in a piece: where runs come in.
    PieceIn = "piece_in" {
        #[serde(default)]
        next: Option<NodeId>,
    }
    /// Only in a piece: where they leave it. Several may have the same name.
    PieceOut = "piece_out" {
        name: String,
    }
    /// A message on the screen, without a conversation.
    Notify = "notify" {
        text: String,
        #[serde(default)]
        next: Option<NodeId>,
    }
    // Value boxes: no steps of a run, but asked for what they give.
    /// Gives an item: the same one to all that it feeds.
    Item = "item" {
        item: String,
    }
    /// Gives a monster.
    Monster = "monster" {
        monster: String,
    }
    /// Gives a person or an NPC.
    Person = "person" {
        person: String,
    }
    /// Gives a number that is written into it.
    Number = "number" {
        value: i64,
    }
    /// Gives the value of a variable.
    Var = "var" {
        var: Variable,
    }
    /// Gives what somebody thinks of the player: -100 to 100.
    Regard = "regard" {
        who: Key,
    }
    /// Only in a piece: gives what one of its inputs got.
    PieceInput = "piece_input" {
        /// [`crate::PieceInput::id`]
        input: u16,
        /// The type of that input.
        gives: SlotType,
    }
    /// Gives how many of an item the character carries.
    Carried = "carried" {
        item: Key,
    }
    /// Gives how much gold the character has.
    Gold = "gold" {}
    /// Gives the level of the character.
    Level = "level" {}
    /// Gives the hour that the clock shows, without the minutes: 0 to 23.
    Hour = "hour" {}
    /// Gives the count of one objective of the stage that the quest is in.
    Objective = "objective" {
        /// 1 is the first.
        n: u16,
    }
    /// Gives a number between these two, them included: rolled once in a run.
    Roll = "roll" {
        from: Number,
        to: Number,
    }
    /// Gives what comes of two numbers.
    Math = "math" {
        a: Number,
        op: MathOp,
        b: Number,
    }
    /// Yes or no: how two numbers are to each other.
    Compare = "compare" {
        a: Number,
        op: Op,
        b: Number,
    }
    /// Yes this often out of a hundred.
    Chance = "chance" {
        percent: Number,
    }
    /// Yes if all inputs say yes.
    And = "and" {
        #[serde(default)]
        inputs: Vec<NodeId>,
    }
    /// Yes if any input says yes.
    Or = "or" {
        #[serde(default)]
        inputs: Vec<NodeId>,
    }
    /// The opposite of its input.
    Not = "not" {
        #[serde(default)]
        input: Option<NodeId>,
    }
}

/// A field that names a thing or a number: a value that is written into it,
/// or a line from the value box that gives it. In the file the plain value, or
/// `{ "from": id }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Slot<T> {
    Written(T),
    From(NodeId),
}

/// A slot for a number. How large it may be depends on where it is.
pub type Number = Slot<i64>;
/// A slot for a thing: the key of an item, a monster, a person...
pub type Key = Slot<String>;
/// A slot for a variable of the story. Only an input of a piece can feed it.
pub type Variable = Slot<VarId>;

/// Most seconds of a `wait`.
pub const MAX_WAIT: i64 = 60;
/// Most seconds that a stage can last: a day.
pub const MAX_TIME_LIMIT: i64 = 86_400;

impl<T> Slot<T> {
    /// The box that feeds it.
    pub fn plugged(&self) -> Option<NodeId> {
        match self {
            Self::Written(_) => None,
            Self::From(id) => Some(*id),
        }
    }

    pub fn written(&self) -> Option<&T> {
        match self {
            Self::Written(value) => Some(value),
            Self::From(_) => None,
        }
    }
}

impl<T: Default + PartialEq> Slot<T> {
    /// Nothing was put into it yet.
    fn is_new(&self) -> bool {
        *self == Self::default()
    }
}

impl<T: Default> Default for Slot<T> {
    fn default() -> Self {
        Self::Written(T::default())
    }
}

impl From<i64> for Number {
    fn from(number: i64) -> Self {
        Self::Written(number)
    }
}

impl From<VarId> for Variable {
    fn from(var: VarId) -> Self {
        Self::Written(var)
    }
}

impl From<&str> for Key {
    fn from(key: &str) -> Self {
        Self::Written(key.to_owned())
    }
}

/// [`Slot::From`] as it is written.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Line {
    from: NodeId,
}

impl<T: Serialize> Serialize for Slot<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Written(value) => value.serialize(serializer),
            Self::From(from) => Line { from: *from }.serialize(serializer),
        }
    }
}

/// What can be written into a slot.
trait Written: DeserializeOwned {
    const WHAT: &'static str;
}

impl Written for i64 {
    const WHAT: &'static str = "a whole number";
}

impl Written for String {
    const WHAT: &'static str = "a text";
}

impl Written for VarId {
    const WHAT: &'static str = "the number of a variable";
}

impl<'de, T: Written> Deserialize<'de> for Slot<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        let said = value.to_string();
        let slot = if value.is_object() {
            serde_json::from_value::<Line>(value).map(|line| Self::From(line.from))
        } else {
            serde_json::from_value(value).map(Self::Written)
        };
        slot.map_err(|_| {
            let what = T::WHAT;
            D::Error::custom(format!("{said} must be {what} or {{ \"from\": id }}"))
        })
    }
}

/// In which part of its quest an entry is offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(from = "DuringText", into = "DuringText")]
pub enum During {
    /// At any time. The only one for a story without a quest.
    #[default]
    Always,
    /// The quest can begin: it is not active, all that it requires is done,
    /// and it is not done itself unless it is repeatable. One that has failed
    /// can begin again.
    Before,
    /// The quest is active, in any stage.
    Active,
    /// The quest is in this stage. `ready`: and all its objectives are met.
    Stage {
        stage: NodeId,
        ready: bool,
    },
    /// It ended like that.
    Done,
    Failed,
}

/// [`During`] as it is written: a word, or an object with the stage.
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(
    untagged,
    deny_unknown_fields,
    expecting = "`during` must be \"always\", \"before\", \"active\", \"done\", \"failed\", \
                 { \"stage\": id } or { \"stage\": id, \"ready\": true }"
)]
enum DuringText {
    Word(DuringWord),
    Stage {
        stage: NodeId,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        ready: bool,
    },
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum DuringWord {
    Always,
    Before,
    Active,
    Done,
    Failed,
}

impl From<DuringText> for During {
    fn from(text: DuringText) -> Self {
        match text {
            DuringText::Word(DuringWord::Always) => Self::Always,
            DuringText::Word(DuringWord::Before) => Self::Before,
            DuringText::Word(DuringWord::Active) => Self::Active,
            DuringText::Word(DuringWord::Done) => Self::Done,
            DuringText::Word(DuringWord::Failed) => Self::Failed,
            DuringText::Stage { stage, ready } => Self::Stage { stage, ready },
        }
    }
}

impl From<During> for DuringText {
    fn from(during: During) -> Self {
        Self::Word(match during {
            During::Always => DuringWord::Always,
            During::Before => DuringWord::Before,
            During::Active => DuringWord::Active,
            During::Done => DuringWord::Done,
            During::Failed => DuringWord::Failed,
            During::Stage { stage, ready } => return Self::Stage { stage, ready },
        })
    }
}

fn while_active() -> During {
    During::Active
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChoiceOption {
    pub text: String,
    #[serde(default)]
    pub when: Option<NodeId>,
    #[serde(default)]
    pub to: Option<NodeId>,
    /// Once the player has chosen it, it is never offered again.
    #[serde(default)]
    pub once: bool,
}

/// What an input of a piece gets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "PieceSlotText")]
pub struct PieceSlot {
    /// [`crate::PieceInput::id`]
    pub input: u16,
    /// The type of that input, so that a box can be read and drawn without its
    /// piece. The checks compare it.
    pub takes: SlotType,
    pub value: Held,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PieceSlotText {
    input: u16,
    takes: SlotType,
    #[serde(default)]
    value: Value,
}

impl TryFrom<PieceSlotText> for PieceSlot {
    type Error = String;

    fn try_from(text: PieceSlotText) -> Result<Self, String> {
        Ok(Self {
            input: text.input,
            takes: text.takes,
            value: Held::read(text.value, text.takes)?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PieceExit {
    /// The name of a `piece_out`.
    pub exit: String,
    #[serde(default)]
    pub to: Option<NodeId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Out {
    pub weight: u16,
    #[serde(default)]
    pub to: Option<NodeId>,
}

/// Some of an item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stack {
    pub item: Key,
    #[serde(default = "one")]
    pub count: Number,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Objective {
    pub kind: ObjectiveKind,
    /// The key of a monster, an item, a person or NPC, a spot or area, or an
    /// object. Of an escort: the person.
    pub target: Key,
    /// Where an escort leads to: a spot or an area.
    #[serde(default, skip_serializing_if = "Slot::is_new")]
    pub to: Key,
    #[serde(default = "one")]
    pub count: Number,
}

fn one() -> Number {
    Slot::Written(1)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObjectiveKind {
    Kill,
    Collect,
    Talk,
    /// Be at a spot or in an area.
    Reach,
    Use,
    /// Bring a person somewhere.
    Escort,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SetOp {
    #[serde(rename = "=")]
    To,
    #[serde(rename = "+")]
    Add,
    #[serde(rename = "-")]
    Subtract,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MathOp {
    #[serde(rename = "+")]
    Plus,
    #[serde(rename = "-")]
    Minus,
    #[serde(rename = "*")]
    Times,
    /// The lower of the two.
    #[serde(rename = "min")]
    Lower,
    /// The higher of the two.
    #[serde(rename = "max")]
    Higher,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Op {
    #[serde(rename = "=")]
    Equal,
    #[serde(rename = "!=")]
    NotEqual,
    #[serde(rename = "<")]
    Below,
    #[serde(rename = "<=")]
    AtMost,
    #[serde(rename = ">")]
    Above,
    #[serde(rename = ">=")]
    AtLeast,
}

/// Defines [`Question`] and the list of fields of each.
macro_rules! questions {
    ($(
        $(#[$doc:meta])*
        $what:ident = $name:literal { $($(#[$attribute:meta])* $field:ident: $type:ty,)* }
    )+) => {
        /// What an `is` asks. `story` is the key of another story; None is the
        /// one that the box is in.
        #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(tag = "what")]
        pub enum Question {$(
            $(#[$doc])*
            #[serde(rename = $name)]
            $what { $($(#[$attribute])* $field: $type,)* },
        )+}

        impl Question {
            /// Everything that can be asked, as in the file.
            pub const NAMES: &'static [&'static str] = &[$($name),+];

            /// As in the file: "stage_ready".
            pub fn name(&self) -> &'static str {
                match self {
                    $(Self::$what { .. } => $name,)+
                }
            }

            fn fields(name: &str) -> Option<&'static [&'static str]> {
                match name {
                    $($name => Some(&["what", $(stringify!($field)),*]),)+
                    _ => None,
                }
            }
        }
    };
}

questions! {
    /// How far the character is with a quest.
    Quest = "quest" {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        story: Option<String>,
        value: Phase,
    }
    Stage = "stage" {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        story: Option<String>,
        value: NodeId,
    }
    /// Whether all objectives of the stage that it is in are met.
    StageReady = "stage_ready" {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        story: Option<String>,
        value: bool,
    }
    Weather = "weather" { value: Weather, }
}

/// An `is` as it is written: its fields after those of every node.
#[derive(Serialize)]
struct IsNode<'a> {
    id: NodeId,
    kind: &'static str,
    at: [i32; 2],
    #[serde(flatten)]
    question: &'a Question,
}

impl Serialize for Node {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if let Kind::Is { question } = &self.kind {
            let (id, kind, at) = (self.id, self.kind.name(), self.at);
            let node = IsNode {
                id,
                kind,
                at,
                question,
            };
            return node.serialize(serializer);
        }
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("id", &self.id)?;
        map.serialize_entry("kind", self.kind.name())?;
        map.serialize_entry("at", &self.at)?;
        self.kind.write(&mut map)?;
        map.end()
    }
}

impl StoryFile {
    /// The text of the file: 2 spaces, a line feed at the end, always the same
    /// for the same story.
    pub fn to_json(&self) -> String {
        to_json(self)
    }
}

pub(crate) fn to_json(file: &impl Serialize) -> String {
    // Fails only for maps with keys that are not text; there are none.
    let mut text = serde_json::to_string_pretty(file).expect("a story can always be written");
    text.push('\n');
    text
}

/// What [`parse`] made of a text.
#[derive(Debug, Clone)]
pub struct Parsed {
    /// None if the text is no JSON or something outside of `nodes` cannot be
    /// read. Nodes that cannot be read are missing.
    pub story: Option<StoryFile>,
    /// What could not be read. Only if this is empty is `story` all that was
    /// in the text, so that it may be written back.
    pub problems: Vec<Problem>,
    /// Ids of nodes that are there but could not be read.
    pub(crate) unreadable: BTreeSet<NodeId>,
}

/// Reads a story file. `key` is the name of the file without `.json`, for the
/// problems. Of the fields inside one node that have a wrong value only the
/// first is reported; everything else that is wrong is reported at once.
pub fn parse(key: &str, text: &str) -> Parsed {
    let mut reader = Reader::new(key);
    let fields = reader.object(text);
    let story = fields.and_then(|fields| reader.story(fields));
    Parsed {
        story,
        problems: reader.problems,
        unreadable: reader.unreadable,
    }
}

pub(crate) struct Reader<'a> {
    key: &'a str,
    pub problems: Vec<Problem>,
    pub unreadable: BTreeSet<NodeId>,
}

impl<'a> Reader<'a> {
    pub fn new(key: &'a str) -> Self {
        Self {
            key,
            problems: Vec::new(),
            unreadable: BTreeSet::new(),
        }
    }

    pub fn object(&mut self, text: &str) -> Option<Map<String, Value>> {
        let reason = match serde_json::from_str(text) {
            Ok(Value::Object(fields)) => return Some(fields),
            Ok(_) => "a story file has to be one JSON object { ... }".into(),
            Err(error) => format!("this is not valid JSON: {error}"),
        };
        self.problem(None, reason);
        None
    }

    fn problem(&mut self, node: Option<NodeId>, reason: String) {
        self.problems.push(Problem {
            severity: Severity::Error,
            story: self.key.to_owned(),
            node,
            reason,
        });
    }

    fn story(&mut self, mut fields: Map<String, Value>) -> Option<StoryFile> {
        let id = self.required(None, &mut fields, "id");
        let key = self.required(None, &mut fields, "key");
        let name = self.required(None, &mut fields, "name");
        let quest = self.optional(&mut fields, "quest");
        let vars = self.optional(&mut fields, "vars");
        let last_var = self.required(None, &mut fields, "last_var");
        let last_node = self.required(None, &mut fields, "last_node");
        let nodes = self.nodes(&mut fields);
        let canvas = self.optional(&mut fields, "canvas");
        self.finish(&fields);
        Some(StoryFile {
            id: id?,
            piece: None,
            key: key?,
            name: name?,
            quest: quest?,
            vars: vars?.unwrap_or_default(),
            last_var: last_var?,
            last_node: last_node?,
            nodes,
            canvas: canvas?.unwrap_or_default(),
        })
    }

    pub fn nodes(&mut self, fields: &mut Map<String, Value>) -> Vec<Node> {
        let nodes: Option<Vec<Value>> = self.required(None, fields, "nodes");
        let nodes = nodes.unwrap_or_default().into_iter().enumerate();
        nodes.filter_map(|(i, node)| self.node(i, node)).collect()
    }

    /// Reports what nobody has taken out.
    pub fn finish(&mut self, fields: &Map<String, Value>) {
        for field in fields.keys() {
            self.problem(None, format!("unknown field `{field}`"));
        }
    }

    fn node(&mut self, position: usize, node: Value) -> Option<Node> {
        let place = format!("the {}. entry of `nodes`", position + 1);
        let Value::Object(mut fields) = node else {
            self.problem(None, format!("{place} is not an object {{ ... }}"));
            return None;
        };
        let id: Option<NodeId> = match fields.remove("id").map(serde_json::from_value) {
            Some(Ok(id)) => Some(id),
            Some(Err(error)) => {
                self.problem(None, format!("{place}: `id`: {error}"));
                None
            }
            None => {
                self.problem(None, format!("{place} has no `id`"));
                None
            }
        };
        let at = self.required(id, &mut fields, "at");
        let kind = self.kind(id, fields);
        match (id, at, kind) {
            (Some(id), Some(at), Some(kind)) => Some(Node { id, at, kind }),
            _ => {
                self.unreadable.extend(id);
                None
            }
        }
    }

    fn kind(&mut self, node: Option<NodeId>, mut fields: Map<String, Value>) -> Option<Kind> {
        let name = match fields.get("kind") {
            Some(Value::String(name)) => name.clone(),
            _ => {
                self.problem(node, "has no `kind`".into());
                return None;
            }
        };
        let known = if name == "is" {
            self.question_fields(node, &fields)?
        } else if let Some(known) = Kind::fields(&name) {
            known
        } else {
            let kinds = Kind::NAMES.join(", ");
            self.problem(
                node,
                format!("unknown kind `{name}`; the kinds are {kinds}"),
            );
            return None;
        };
        let is_known = |field: &str| field == "kind" || known.contains(&field);
        let unknown: Vec<String> = fields.keys().filter(|f| !is_known(f)).cloned().collect();
        for field in &unknown {
            fields.remove(field);
            self.problem(node, format!("a `{name}` has no field `{field}`"));
        }
        match serde_json::from_value(Value::Object(fields)) {
            Ok(kind) => unknown.is_empty().then_some(kind),
            Err(error) => {
                self.problem(node, error.to_string());
                None
            }
        }
    }

    /// Which fields an `is` can have depends on what it asks.
    fn question_fields(
        &mut self,
        node: Option<NodeId>,
        fields: &Map<String, Value>,
    ) -> Option<&'static [&'static str]> {
        let Some(Value::String(what)) = fields.get("what") else {
            self.problem(node, "an `is` has no `what`".into());
            return None;
        };
        let known = Question::fields(what);
        if known.is_none() {
            let all = Question::NAMES.join(", ");
            let reason = format!("an `is` cannot ask for `{what}`; it can for {all}");
            self.problem(node, reason);
        }
        known
    }

    pub fn required<T: DeserializeOwned>(
        &mut self,
        node: Option<NodeId>,
        fields: &mut Map<String, Value>,
        field: &str,
    ) -> Option<T> {
        let Some(value) = fields.remove(field) else {
            self.problem(node, format!("has no `{field}`"));
            return None;
        };
        self.value(node, field, value)
    }

    /// The outer None: it is there, but cannot be read.
    pub fn optional<T: DeserializeOwned>(
        &mut self,
        fields: &mut Map<String, Value>,
        field: &str,
    ) -> Option<Option<T>> {
        match fields.remove(field) {
            None => Some(None),
            Some(value) => self.value(None, field, value),
        }
    }

    fn value<T: DeserializeOwned>(
        &mut self,
        node: Option<NodeId>,
        field: &str,
        value: Value,
    ) -> Option<T> {
        match serde_json::from_value(value) {
            Ok(value) => Some(value),
            Err(error) => {
                self.problem(node, format!("`{field}`: {error}"));
                None
            }
        }
    }
}
