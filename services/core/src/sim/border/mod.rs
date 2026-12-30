//! One map run by several cores, each an area of it (docs/notes/areas.md).
//!
//! A core simulates what it owns. Of what others own close to it, it has *copies* ([`copies`]):
//! players see them like anything else, monsters go for them, and what is done to one is sent
//! to its owner ([`fights`]). A player who walks into another area is kept while it is close to
//! the border, and farther in while it fights ([`travel::Pursued`]); then it plays on here until the
//! database says that it belongs to the other core ([`crossing`]); then that gets everything
//! that is known about it ([`travel`]) and goes on with the next tick.
//!
//! Every core sends every other one [`Packet`] per tick, if only to say that it lives. All count
//! the same ticks, so a tick number means the same everywhere.

pub(super) mod copies;
pub(super) mod crossing;
mod fights;
pub(super) mod travel;

use std::collections::{HashMap, VecDeque};

use gamedata::areas::{AreaGrid, KEEP, KEEP_FIGHTING};
use protocol::{
    ActionError, ActivityId, EntityId, EntityKind, GameEvent, GameRequest, ItemId, MonsterId,
    MoveInput, PersonId, SkillId, Vec3, TICK_HZ,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::offers::Offer;
use super::talk::{Listener, Told};
use super::townsfolk::abroad::PersonState;
use super::view::{Audience, Broadcast};
use travel::Traveller;

/// What a core knows of its neighbours reaches so far beyond the view of the player that is
/// farthest outside: that one walks on while it is being handed over, and what comes into view has
/// to be here before it does.
const MARGIN: f32 = 10.0;
/// What has a copy keeps it until it is so much farther away.
const LET_GO: f32 = 3.0;
/// A core that is silent for so long is taken for dead and its copies vanish.
const SILENCE: u32 = 2 * TICK_HZ;
/// How long events are kept for players who arrive.
const RECENT: u32 = 10;

/// What does not change about an entity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) enum Shape {
    Player { character: Uuid, name: String },
    Monster(MonsterId),
    Loot { item: ItemId, owner: Uuid },
    Fixed(EntityKind),
    Person(PersonId),
}

/// What does, except for where it is.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(super) enum Vital {
    Player {
        hp: u32,
        max_hp: u32,
        weapon: Option<ItemId>,
        level: u8,
        /// On the way to another map: nothing can happen to it.
        frozen: bool,
    },
    Monster {
        hp: u32,
        returning: bool,
        /// Whom it is after.
        prey: Option<EntityId>,
    },
    Person {
        doing: ActivityId,
        /// They were kept for so long that they do not listen to anybody.
        hurried: bool,
    },
    Still,
}

#[derive(Debug, Serialize, Deserialize)]
struct Entered {
    id: EntityId,
    /// How often it was handed over. Of two that claim to own it, the later one does.
    hop: u32,
    at: Spot,
    shape: Shape,
    vital: Vital,
}

/// A place to the centimetre and a direction to a third of a degree. Enough to look at, and a
/// third of the bytes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Spot {
    x: u32,
    z: u32,
    yaw: u16,
}

#[derive(Debug, Serialize, Deserialize)]
struct Moved {
    /// More than the one before in the list.
    id: u32,
    at: Spot,
}

/// What one core tells another in one tick.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Packet {
    /// Another one after a restart.
    boot: u32,
    /// Counts the packets to this receiver, to notice that some were lost.
    seq: u32,
    tick: u32,
    /// All copies are in `entered`; what the receiver had from this core is outdated.
    fresh: bool,
    /// The sender needs such a packet.
    again: bool,
    /// Now owned by this area, after so many hops.
    passed: Vec<(EntityId, u8, u32)>,
    gone: Vec<EntityId>,
    entered: Vec<Entered>,
    moved: Vec<Moved>,
    changed: Vec<(EntityId, Vital)>,
    events: Vec<(Audience, GameEvent)>,
    messages: Vec<Message>,
}

/// What a core asks of another, or lets it have.
#[derive(Debug, Serialize, Deserialize)]
pub(super) enum Message {
    /// A player hits a monster of the receiver.
    Strike {
        attacker: EntityId,
        character: Uuid,
        monster: EntityId,
        skill: Option<SkillId>,
        damage: u32,
    },
    /// A monster hits a player of the receiver.
    Bite {
        monster: EntityId,
        attack: u32,
        player: EntityId,
    },
    /// For a share in a kill.
    Reward {
        character: Uuid,
        monster: MonsterId,
        xp: u32,
        gold: u32,
    },
    /// A player of the sender wants to pick up a drop of the receiver, who has the keeper give
    /// it.
    PickUp {
        drop: EntityId,
        player: EntityId,
        character: Uuid,
    },
    Picked {
        drop: EntityId,
    },
    NotPicked {
        drop: EntityId,
        player: EntityId,
        character: Uuid,
        reason: ActionError,
    },
    /// The receiver owns this character now, in the database already.
    Handover(Box<Traveller>),
    /// A player speaks to somebody of the receiver, who listens. With whom, and when the player
    /// last said something; None: not any more.
    Speaks {
        player: EntityId,
        talk: Option<(EntityId, u32)>,
    },
    /// A quest of a player needs somebody of the receiver to follow it.
    WantPerson {
        player: EntityId,
        person: PersonId,
    },
    PersonBusy {
        player: EntityId,
        person: PersonId,
    },
    /// The sender does not have them any more.
    Person(Box<PersonState>),
    /// Somebody who lives on the receiver is on the sender.
    PersonHere {
        person: PersonId,
    },
    /// And the answer if they cannot be: the receiver has them itself.
    PersonGone {
        person: PersonId,
    },
    /// Somebody has begun a quest that a member of its party can join.
    Offer {
        character: Uuid,
        offer: Offer,
        from: String,
    },
    /// From a client whose gateway did not know yet.
    Client {
        character: Uuid,
        session: String,
        said: Said,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) enum Said {
    Moves(Vec<MoveInput>),
    Game(GameRequest),
    /// It wants to be told who owns what.
    DebugCores(bool),
    Gone,
}

/// An entity that another core owns.
#[derive(Debug)]
pub(super) struct Ghost {
    pub area: u8,
    pub hop: u32,
    pub position: Vec3,
    pub yaw: f32,
    pub shape: Shape,
    pub vital: Vital,
    /// It was said to have another owner now, who has to confirm that until this tick.
    confirm_by: Option<u32>,
}

impl Ghost {
    /// The character of a player that can act and be hurt, dead or not.
    pub fn character(&self) -> Option<Uuid> {
        match (&self.shape, self.vital) {
            (Shape::Player { character, .. }, Vital::Player { frozen: false, .. }) => {
                Some(*character)
            }
            _ => None,
        }
    }

    pub fn person(&self) -> Option<PersonId> {
        match self.shape {
            Shape::Person(person) => Some(person),
            _ => None,
        }
    }

    /// See [`Vital::Person`].
    pub fn is_hurried(&self) -> bool {
        matches!(self.vital, Vital::Person { hurried: true, .. })
    }

    pub fn fixture(&self) -> Option<(&EntityKind, Vec3)> {
        match &self.shape {
            Shape::Fixed(kind) => Some((kind, self.position)),
            _ => None,
        }
    }

    /// Whether it is a player that monsters can go for.
    pub fn is_prey(&self) -> bool {
        matches!(self.vital, Vital::Player { hp, frozen: false, .. } if hp > 0)
    }
}

/// What this core knows of another.
#[derive(Default)]
struct Neighbour {
    boot: Option<u32>,
    seq: u32,
    /// Its tick in its last packet, and ours when that came.
    tick: u32,
    heard_at: u32,
    alive: bool,
    /// Something was lost: all copies are to be sent again.
    wants_all: bool,
    asked_at: Option<u32>,

    sent_seq: u32,
    /// It does not have the copies in `sent` and gets all with the next packet.
    lost: bool,
    sent: HashMap<EntityId, Sent>,
    events: Vec<(Audience, GameEvent)>,
    messages: Vec<Message>,
}

struct Sent {
    at: Spot,
    vital: Vital,
    /// The tick in which it was last looked at.
    looked: u32,
}

struct Wanted {
    player: EntityId,
    until: u32,
}

/// The part of a map that this core runs.
pub(super) struct Area {
    pub grid: AreaGrid,
    pub index: u8,
    boot: u32,
    reach: f32,
    neighbours: Vec<Neighbour>,
    /// What was told lately, with the area and its tick that it is from.
    recent: VecDeque<(u32, Broadcast)>,
    /// Handed over in this tick: to whom, and its hops.
    passed: HashMap<EntityId, (u8, u32)>,
    /// Drops of others that a player has asked for.
    wanted: HashMap<EntityId, Wanted>,
    /// What other cores were told about players of ours who speak to somebody of theirs.
    pub spoken_to: HashMap<EntityId, Told>,
    /// Players of other cores who speak to somebody of ours.
    pub listeners: HashMap<EntityId, Listener>,
}

impl Area {
    pub fn new(grid: AreaGrid, index: u8, view_distance: f32) -> Self {
        let neighbours = (0..grid.count()).map(|_| Neighbour {
            lost: true,
            ..Neighbour::default()
        });
        Self {
            grid,
            index,
            boot: fastrand::u32(..),
            reach: KEEP_FIGHTING + view_distance + MARGIN,
            neighbours: neighbours.collect(),
            recent: VecDeque::new(),
            passed: HashMap::new(),
            wanted: HashMap::new(),
            spoken_to: HashMap::new(),
            listeners: HashMap::new(),
        }
    }

    /// The rectangle that is of interest to this core: its own and what is near.
    pub fn window(&self) -> ([f32; 2], [f32; 2]) {
        let (min, max) = self.grid.rect(self.index);
        (min.map(|v| v - self.reach), max.map(|v| v + self.reach))
    }

    pub fn is_home(&self, [x, z]: [f32; 2]) -> bool {
        self.grid.index_at(x, z) == self.index
    }

    /// The area that a player at this place can be handed to: the one it is in, once it has
    /// left the overlap zone.
    pub fn strayed_to(&self, at: Vec3) -> Option<u8> {
        (self.distance_to(self.index, at) > KEEP).then(|| self.grid.index_at(at.x, at.z))
    }

    /// Whether a player is so far outside that it cannot be kept, whatever it does.
    pub fn is_too_far(&self, at: Vec3) -> bool {
        self.distance_to(self.index, at) > KEEP_FIGHTING
    }

    fn distance_to(&self, area: u8, at: Vec3) -> f32 {
        self.grid.distance_to(area, at.x, at.z)
    }

    pub fn is_alive(&self, area: u8) -> bool {
        let other = self.neighbours.get(usize::from(area));
        area != self.index && other.is_some_and(|n| n.alive)
    }

    /// Goes out with the packet of this tick.
    pub fn post(&mut self, to: u8, message: Message) {
        if let Some(other) = self.neighbours.get_mut(usize::from(to)) {
            other.messages.push(message);
        }
    }

    fn spot(&self, at: Vec3, yaw: f32) -> Spot {
        // The casts saturate.
        let cm = |v: f32, min: f32| ((v - min) * 100.0).round() as u32;
        let turn = yaw.rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU;
        Spot {
            x: cm(at.x, self.grid.min[0]),
            z: cm(at.z, self.grid.min[1]),
            yaw: (turn * 1024.0).round() as u16 % 1024,
        }
    }

    fn place(&self, spot: Spot) -> ([f32; 2], f32) {
        let m = |v: u32, min: f32, max: f32| (v as f32 / 100.0 + min).min(max);
        let turn = f32::from(spot.yaw % 1024) / 1024.0;
        // From -pi to pi, as everywhere.
        let turn = if turn > 0.5 { turn - 1.0 } else { turn };
        (
            [
                m(spot.x, self.grid.min[0], self.grid.max[0]),
                m(spot.z, self.grid.min[1], self.grid.max[1]),
            ],
            turn * std::f32::consts::TAU,
        )
    }
}
