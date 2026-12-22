use serde::{Deserialize, Serialize};
use uuid::Uuid;

// ---------------------------------------------------------------------------
// Basic types
// ---------------------------------------------------------------------------

/// World-space position in metres. Y is up; the ground plane is XZ.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vec3 {
    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }
    pub fn is_finite(&self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }
}

/// Identifies an entity (player, monster or loot drop) inside one map on one
/// core. Not stable across map changes or core restarts: after `EnteredWorld`
/// the client forgets all previous entity ids.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct EntityId(pub u32);

// ---------------------------------------------------------------------------
// Gameplay stream, client -> server
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ClientMsg {
    /// Must be the first message on the stream. Answered with `HelloOk` or
    /// `HelloRejected` (after which the server closes the connection).
    Hello { protocol_version: u16, ticket: String },
    /// Answered with `Characters`.
    ListCharacters,
    /// Answered with `CharacterCreated` or `WorldRequestFailed`.
    CreateCharacter { name: String },
    /// Answered with `EnteredWorld` or `WorldRequestFailed`.
    EnterWorld { character_id: Uuid },
    /// Back to character selection. Answered with `LeftWorld`.
    LeaveWorld,
    /// Only valid while in the world; silently ignored otherwise.
    Game(GameRequest),
    /// Answered with `Pong` carrying the same nonce.
    Ping { nonce: u32 },
}

/// Intentions of a player who is in the world. Never results.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum GameRequest {
    /// Start auto-attacking. Continues until `StopAttack`, the target dies or
    /// despawns, or the player dies.
    StartAttack { target: EntityId },
    StopAttack,
    /// `skill` is a key from data/skills.toml.
    UseSkill { skill: String, target: EntityId },
    /// Pick up a loot drop entity.
    PickUp { drop: EntityId },
    /// `req` is chosen by the client and echoed in `GameEvent::ItemResult`.
    Item { req: u32, op: ItemRequest },
    /// Only valid while dead.
    Respawn,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ItemRequest {
    /// Move a bag item to another bag slot (swaps if the slot is occupied).
    MoveInBag { item: Uuid, to_slot: u16 },
    /// Equip a bag item into the slot its kind belongs to. A previously
    /// equipped item takes the bag slot the new one came from.
    Equip { item: Uuid },
    /// Move an equipped item to the first free bag slot.
    Unequip { item: Uuid },
    /// Permanently destroy a bag item.
    Destroy { item: Uuid },
}

// ---------------------------------------------------------------------------
// Gameplay stream, server -> client
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ServerMsg {
    HelloOk,
    HelloRejected { reason: HelloReject },
    Characters { list: Vec<CharacterSummary> },
    CharacterCreated { character: CharacterSummary },
    /// A `CreateCharacter`, `EnterWorld` or `LeaveWorld` could not be done.
    WorldRequestFailed { error: WorldError },
    EnteredWorld(Box<EnteredWorld>),
    /// The player is no longer in the world and is back at character
    /// selection. The connection stays open.
    LeftWorld { reason: LeaveReason },
    /// The server is about to close the connection.
    Kicked { reason: KickReason },
    Game(GameEvent),
    Pong { nonce: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum HelloReject {
    VersionMismatch { server_version: u16 },
    /// Unknown, expired or already used ticket.
    BadTicket,
    /// The backend cannot validate tickets right now.
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorldError {
    InvalidName,
    NameTaken,
    TooManyCharacters,
    NoSuchCharacter,
    AlreadyInWorld,
    NotInWorld,
    /// The world service or the core hosting the map is not reachable.
    Unavailable,
    Internal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LeaveReason {
    Requested,
    /// The core hosting the map went away.
    CoreUnavailable,
    /// The core removed the character (for example the account logged in
    /// again elsewhere, or the core is shutting down).
    Removed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum KickReason {
    LoggedInElsewhere,
    ProtocolViolation,
    RateLimited,
    ServerShutdown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CharacterSummary {
    pub id: Uuid,
    pub name: String,
    /// Key of the map the character is on (data/maps/<key>.toml).
    pub map: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EnteredWorld {
    pub character_id: Uuid,
    /// Key of the map (data/maps/<key>.toml).
    pub map: String,
    /// The player's own entity.
    pub you: EntityId,
    pub position: Vec3,
    pub yaw: f32,
    pub stats: SelfStats,
    pub dead: bool,
    /// Complete inventory: bag and equipment.
    pub items: Vec<ItemView>,
    /// Sequence number the server expects for the next `MoveInput`.
    pub next_input_seq: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelfStats {
    pub hp: u32,
    pub max_hp: u32,
    /// Attack power including equipment.
    pub attack: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ItemLocation {
    Bag,
    Equipped,
}

/// Equipment slot numbers used in `ItemView::slot` when
/// `location == Equipped`.
pub const EQUIP_SLOT_WEAPON: u16 = 0;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemView {
    pub id: Uuid,
    /// Key from data/items.toml.
    pub template: String,
    pub location: ItemLocation,
    /// Bag index (0..BAG_SLOTS) or equipment slot number.
    pub slot: u16,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum GameEvent {
    /// An entity entered the player's area of interest.
    Spawn(EntitySpawn),
    /// An entity left the area of interest or ceased to exist.
    Despawn { id: EntityId },
    /// One hit. `skill` is None for an auto-attack. Sent to everyone who sees
    /// the attacker or the target.
    Attack { attacker: EntityId, target: EntityId, skill: Option<String>, damage: u32, target_hp: u32 },
    /// Health changed for a reason other than a hit (regeneration, leash reset).
    Health { id: EntityId, hp: u32, max_hp: u32 },
    Died { id: EntityId, killer: Option<EntityId> },
    /// A dead player came back to life.
    Respawned { id: EntityId, position: Vec3, hp: u32 },
    /// A request by this player was refused.
    ActionRejected { action: ActionKind, reason: ActionError },
    /// This player's own stats changed (for example after equipping).
    Stats(SelfStats),
    /// Outcome of a `GameRequest::Item`.
    ItemResult { req: u32, result: Result<(), ItemError> },
    /// This player's inventory changed. Applied after the database commit.
    InventoryChanged { upserts: Vec<ItemView>, removed: Vec<Uuid> },
    /// Another player's visible equipment changed.
    Appearance { id: EntityId, weapon: Option<String> },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EntitySpawn {
    pub id: EntityId,
    pub position: Vec3,
    pub yaw: f32,
    pub kind: EntityKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum EntityKind {
    Player {
        name: String,
        hp: u32,
        max_hp: u32,
        dead: bool,
        /// Item template key of the equipped weapon.
        weapon: Option<String>,
    },
    Monster {
        /// Key from data/monsters.toml.
        monster: String,
        hp: u32,
        max_hp: u32,
    },
    Loot {
        /// Key from data/items.toml.
        item: String,
        /// Whether the receiving player may pick it up.
        yours: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActionKind {
    StartAttack,
    UseSkill,
    PickUp,
    Respawn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActionError {
    InvalidTarget,
    OutOfRange,
    OnCooldown,
    UnknownSkill,
    /// The player is dead (or, for `Respawn`, not dead).
    WrongState,
    NotYours,
    BagFull,
    /// Too many requests, or an earlier item operation is still in progress.
    Busy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ItemError {
    NoSuchItem,
    InvalidSlot,
    NotEquippable,
    WrongLocation,
    BagFull,
    /// Too many pending item operations.
    Busy,
    /// The operation could not be saved; nothing changed.
    Failed,
}

// ---------------------------------------------------------------------------
// Datagrams (movement only)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ClientDatagram {
    Move(MoveInputs),
}

/// The newest inputs of the player, oldest first, at most
/// `MAX_INPUTS_PER_DATAGRAM`. The server applies each sequence number once.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MoveInputs {
    pub inputs: Vec<MoveInput>,
}

/// One fixed step (`TICK_DT`) of intended movement.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MoveInput {
    /// Increases by one per step. Starts at `EnteredWorld::next_input_seq`.
    pub seq: u32,
    /// Wanted direction on the ground plane as (x, z). Length 0 (stand still)
    /// to 1 (full speed). The server clamps it.
    pub dir: [f32; 2],
    /// Facing, radians around Y. Everywhere in the protocol: yaw 0 faces +Z
    /// and a character moving along `dir` faces `atan2(dir.x, dir.z)`.
    pub yaw: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ServerDatagram {
    Move(MoveUpdate),
}

/// Positions at one server tick. A core may produce one large `MoveUpdate`
/// per player; the gateway splits `entities` over several datagrams that
/// repeat `tick` and `ack`, so that each fits the connection's datagram limit.
///
/// Receivers drop stale data: an entity entry is ignored if its tick is not
/// newer than the last one applied to that entity, and entries for entity ids
/// the client has not been told about with `Spawn` are ignored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MoveUpdate {
    pub tick: u32,
    /// The receiving player's own authoritative state.
    pub ack: Option<MoveAck>,
    /// Other entities in the area of interest that moved.
    pub entities: Vec<EntityMove>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MoveAck {
    /// Sequence number of the last input the server applied.
    pub input_seq: u32,
    /// Authoritative position after that input.
    pub position: Vec3,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EntityMove {
    pub id: EntityId,
    pub position: Vec3,
    pub yaw: f32,
}
