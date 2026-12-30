use ids::{ActivityId, ItemId, MapId, MonsterId, NpcId, ObjectId, PersonId, SkillId, StoryId};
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

/// Identifies an entity (player, monster or loot drop) inside one map, across
/// all cores that run areas of it: those use all 32 bits. Not stable across map
/// changes or core restarts: after `EnteredWorld` the client forgets all
/// previous entity ids.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct EntityId(pub u32);

// ---------------------------------------------------------------------------
// Gameplay stream, client -> server
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ClientMsg {
    /// Must be the first message on the stream. Answered with `HelloOk` or
    /// `HelloRejected` (after which the server closes the connection).
    Hello {
        protocol_version: u16,
        ticket: String,
    },
    /// Answered with `Characters`.
    ListCharacters,
    /// Answered with `CharacterCreated` or `WorldRequestFailed`.
    CreateCharacter { name: String },
    /// Answered with `EnteredWorld` or `WorldRequestFailed`.
    EnterWorld { character_id: Uuid },
    /// Ask to go back to character selection. The same as
    /// `Game(GameRequest::Logout)`: it starts the logout countdown and is
    /// answered with `GameEvent::Logout`. `LeftWorld { Requested }` follows
    /// when the countdown has run out. Outside the world: `WorldRequestFailed`.
    LeaveWorld,
    /// Only valid while in the world; silently ignored otherwise.
    Game(GameRequest),
    /// Answered with `Pong` carrying the same nonce.
    Ping { nonce: u32 },
    /// Turns the debug view of the cores on or off, for as long as the
    /// character stays in the world. Answered with `CoreInfo` and `Owners`.
    /// Only valid while in the world; silently ignored otherwise.
    DebugCores(bool),
}

/// Intentions of a player who is in the world. Never results.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum GameRequest {
    /// Start auto-attacking. Continues until `StopAttack`, the target dies or
    /// despawns, or the player dies.
    StartAttack {
        target: EntityId,
    },
    StopAttack,
    /// `skill` is from data/skills.toml. `target` is required for
    /// skills that target an enemy and ignored for the others.
    UseSkill {
        skill: SkillId,
        target: Option<EntityId>,
    },
    /// Pick up a loot drop entity.
    PickUp {
        drop: EntityId,
    },
    /// `req` is chosen by the client and echoed in `GameEvent::ItemResult`.
    Item {
        req: u32,
        op: ItemRequest,
    },
    /// Only valid while dead.
    Respawn,
    /// Buy from or sell to a shop NPC. `req` is echoed in
    /// `GameEvent::ShopResult`.
    Shop {
        req: u32,
        op: ShopRequest,
    },
    Trade(TradeRequest),
    /// Start the logout countdown. Refused while in combat. Answered with
    /// `GameEvent::Logout`. Repeating it while a countdown runs changes
    /// nothing.
    Logout,
    /// Stop a running logout countdown. Ignored if none is running.
    CancelLogout,
    /// Speak to an NPC or a townsperson within `TALK_RANGE`. Ends a
    /// conversation that is still open. Answered with `TalkLine`,
    /// `TalkOptions`, or `TalkEnded` if they have nothing to say.
    ///
    /// Like the three below it is ignored if it does not fit: the player is
    /// dead, trading or logging out, the target is too far away, or the
    /// conversation does not wait for this.
    Talk {
        target: EntityId,
    },
    /// The player has read the last `TalkLine`.
    TalkContinue,
    /// `option` is a position in the last `TalkOptions`.
    TalkChoose {
        option: u8,
    },
    /// Walk away. Answered with `TalkEnded`.
    TalkLeave,
    /// Use an `[[object]]` of the map within `USE_RANGE`. Ignored if nothing
    /// would come of it (see `GameEvent::Useful`), or if the player is dead,
    /// trading or logging out. What comes of it arrives as other events.
    Use {
        object: ObjectId,
    },
    /// Answer to `GameEvent::QuestOffered`. Ignored if there is no such offer.
    AnswerQuest {
        story: StoryId,
        accept: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ShopRequest {
    /// `item` is one that the NPC sells.
    Buy {
        npc: EntityId,
        item: ItemId,
        quantity: u16,
    },
    /// Sell `quantity` units of a bag item (the whole stack or part of it).
    Sell {
        npc: EntityId,
        item: Uuid,
        quantity: u16,
    },
}

/// Player-to-player trading. Both players must be alive, on the same map and
/// close to each other. See docs/architecture.md, "Trading".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum TradeRequest {
    /// Ask another player to trade. They receive `TradeEvent::Invited`.
    Invite {
        target: EntityId,
    },
    /// Answer an invitation from `from`.
    Accept {
        from: EntityId,
    },
    Decline {
        from: EntityId,
    },
    /// Replace this player's whole offer. `items` are bag items (whole
    /// stacks). Any change clears BOTH confirmations and increases the trade
    /// version.
    SetOffer {
        items: Vec<Uuid>,
        gold: u64,
    },
    /// Confirm the trade exactly as shown at `version`. Ignored (with
    /// `TradeError::StaleVersion`) if the trade has changed since.
    Confirm {
        version: u32,
    },
    /// Leave the trade (or withdraw an invitation). Nothing changes hands.
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ItemRequest {
    /// Move a bag item to another bag slot. If the slot holds a stack of the
    /// same template the stacks merge (up to the template's max_stack);
    /// otherwise the two items swap.
    MoveInBag { item: Uuid, to_slot: u16 },
    /// Equip a bag item into the slot its kind belongs to. A previously
    /// equipped item takes the bag slot the new one came from.
    Equip { item: Uuid },
    /// Move an equipped item to the first free bag slot.
    Unequip { item: Uuid },
    /// Permanently destroy a bag item (the whole stack).
    Destroy { item: Uuid },
    /// Use one unit of a consumable bag item (a potion).
    Use { item: Uuid },
}

// ---------------------------------------------------------------------------
// Gameplay stream, server -> client
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ServerMsg {
    HelloOk,
    HelloRejected {
        reason: HelloReject,
    },
    Characters {
        list: Vec<CharacterSummary>,
    },
    CharacterCreated {
        character: CharacterSummary,
    },
    /// A `CreateCharacter`, `EnterWorld` or `LeaveWorld` could not be done.
    WorldRequestFailed {
        error: WorldError,
    },
    EnteredWorld(Box<EnteredWorld>),
    /// The player is no longer in the world and is back at character
    /// selection. The connection stays open.
    LeftWorld {
        reason: LeaveReason,
    },
    /// The server is about to close the connection.
    Kicked {
        reason: KickReason,
    },
    Game(GameEvent),
    Pong {
        nonce: u32,
    },
    /// Only while `ClientMsg::DebugCores` is on: which core runs the player's
    /// character. Sent when the view is turned on and whenever it changes.
    CoreInfo {
        /// The area of the map this core runs; see `gamedata::areas::AreaGrid`. 0 for
        /// a core that runs whole maps.
        area: u8,
        /// Name of the core, for people.
        core: String,
    },
    /// Only while `ClientMsg::DebugCores` is on: the area whose core owns these
    /// entities. Only what is new or has changed since the last one; the first
    /// after a `CoreInfo` names everything in view. An entity whose area
    /// is not that of `CoreInfo` is a copy that came over the border.
    Owners(Vec<(EntityId, u8)>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum HelloReject {
    VersionMismatch {
        server_version: u16,
    },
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
    /// A portal transfer could not be completed. The character is safe on
    /// the map it came from; enter the world again.
    TransferFailed,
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
    /// The map the character is on.
    pub map: MapId,
}

/// Sent after `EnterWorld`, and again WITHOUT a preceding `LeftWorld` when
/// the character has gone through a portal to another map: the client then
/// forgets every entity and loads the new map.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EnteredWorld {
    pub character_id: Uuid,
    pub map: MapId,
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
    /// World time, in seconds, at tick 0 of this map's simulation. The world
    /// time of tick `t` is this plus `t * TICK_DT`. It is the server's wall
    /// clock (seconds since 1970), so it goes on across restarts and is the
    /// same on every map. Time of day, weather and the townsfolk's routines
    /// are functions of world time (crate `worldclock`).
    pub world_time_at_tick_zero: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelfStats {
    pub hp: u32,
    pub max_hp: u32,
    pub mana: u32,
    pub max_mana: u32,
    /// Attack power including level and equipment.
    pub attack: u32,
    /// Damage subtracted from every hit taken (a hit always does at least 1).
    pub defense: u32,
    pub level: u8,
    /// Experience gained within the current level.
    pub xp: u32,
    /// Experience needed to finish the current level; 0 at the maximum level.
    pub xp_next: u32,
    pub gold: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ItemLocation {
    Bag,
    Equipped,
}

/// Equipment slot numbers used in `ItemView::slot` when
/// `location == Equipped`.
pub const EQUIP_SLOT_WEAPON: u16 = 0;
pub const EQUIP_SLOT_HEAD: u16 = 1;
pub const EQUIP_SLOT_CHEST: u16 = 2;
pub const EQUIP_SLOT_RING: u16 = 3;
pub const EQUIP_SLOTS: u16 = 4;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemView {
    pub id: Uuid,
    /// What kind of item it is.
    pub template: ItemId,
    pub location: ItemLocation,
    /// Bag index (0..BAG_SLOTS) or equipment slot number.
    pub slot: u16,
    /// Units in this stack; 1 for anything that does not stack.
    pub quantity: u16,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum GameEvent {
    /// An entity entered the player's area of interest.
    Spawn(EntitySpawn),
    /// An entity left the area of interest or ceased to exist.
    Despawn {
        id: EntityId,
    },
    /// A townsperson in view began something else. See
    /// `EntityKind::Townsperson::doing`.
    Doing {
        id: EntityId,
        doing: ActivityId,
    },
    /// One hit. `skill` is None for an auto-attack. Sent to everyone who sees
    /// the attacker or the target.
    Attack {
        attacker: EntityId,
        target: EntityId,
        skill: Option<SkillId>,
        damage: u32,
        target_hp: u32,
    },
    /// Health changed for a reason other than a hit (regeneration, leash reset).
    Health {
        id: EntityId,
        hp: u32,
        max_hp: u32,
    },
    Died {
        id: EntityId,
        killer: Option<EntityId>,
    },
    /// A dead player came back to life.
    Respawned {
        id: EntityId,
        position: Vec3,
        hp: u32,
    },
    /// A request by this player was refused.
    ActionRejected {
        action: ActionKind,
        reason: ActionError,
    },
    /// This player's own stats changed (health aside, which arrives through
    /// `Attack` and `Health`): mana, equipment, level, experience, gold.
    Stats(SelfStats),
    /// Outcome of a `GameRequest::Item`.
    ItemResult {
        req: u32,
        result: Result<(), ItemError>,
    },
    /// This player's inventory changed. Applied after the database commit.
    InventoryChanged {
        upserts: Vec<ItemView>,
        removed: Vec<Uuid>,
    },
    /// Another player's visible equipment changed.
    Appearance {
        id: EntityId,
        weapon: Option<ItemId>,
    },
    /// A skill was used successfully. Sent to everyone who sees the caster,
    /// including the caster (who starts the cooldown on it). Damage and
    /// healing it caused follow as `Attack` / `Health` events, those of a
    /// `blast` after its delay.
    SkillUsed {
        caster: EntityId,
        skill: SkillId,
        /// The place that a `blast` will strike.
        at: Option<Vec3>,
    },
    /// This player gained experience (their share, if in a party).
    XpGained {
        amount: u32,
    },
    /// A player in view reached a new level.
    LevelUp {
        id: EntityId,
        level: u8,
    },
    /// This player's gold changed by looting (`amount` > 0). Shop and trade
    /// changes are reported by their own results; the new total is in `Stats`.
    GoldLooted {
        amount: u32,
    },
    /// Outcome of a `GameRequest::Shop`.
    ShopResult {
        req: u32,
        result: Result<(), ShopError>,
    },
    Trade(TradeEvent),
    Logout(LogoutEvent),
    /// Somebody says something in the player's conversation, which then waits
    /// for `TalkContinue`. `text` is ready to be shown and has at most
    /// `MAX_TALK_TEXT` characters.
    TalkLine {
        speaker: TalkSpeaker,
        text: String,
    },
    /// The conversation waits for `TalkChoose` with a position in this list
    /// of 1 to `MAX_TALK_OPTIONS` texts: answers to the last line, or, before
    /// any line, what the player wants to talk about.
    TalkOptions {
        options: Vec<String>,
    },
    /// The conversation is over, whoever or whatever ended it. If `shop` is
    /// set, the shop of that NPC is to be opened.
    TalkEnded {
        shop: Option<EntityId>,
    },
    /// The state of one of this player's quests. Sent for each quest that was
    /// ever begun after `EnteredWorld`, and again whenever it changes. What
    /// it is called and asks for is in data/stories, under these ids.
    Quest {
        story: StoryId,
        phase: QuestPhase,
        /// The node of the stage it is in. None if it is not active, or has
        /// no stage yet.
        stage: Option<u16>,
        /// How much of each objective of the stage is done, in their order.
        /// At most `MAX_TALK_OPTIONS`.
        counts: Vec<u16>,
        /// The numbers that the text of the stage shows, in the order in which
        /// it shows them. At most `MAX_TALK_OPTIONS`.
        values: Vec<i64>,
        /// Seconds until the time of the stage is over, if it has a limit.
        time_left: Option<u32>,
    },
    /// A message to show on the screen for a moment, of at most
    /// `MAX_TALK_TEXT` characters.
    Notice {
        text: String,
    },
    /// What some of the NPCs and townspeople in view have for this player now.
    /// One who has not been in here since the last `Spawn` has nothing. Sent again only for those who have changed.
    Marks {
        marks: Vec<(EntityId, Mark)>,
    },
    /// All objects of the map that this player can use now, near or far. None
    /// until the first of these after `EnteredWorld`.
    Useful {
        objects: Vec<ObjectId>,
    },
    /// Somebody in the party has begun a quest that this player can begin as
    /// well. To be answered with `AnswerQuest` within so many seconds.
    QuestOffered {
        story: StoryId,
        /// The name of the one who has begun it.
        from: String,
        seconds: u8,
    },
    /// Development only: the server has read data/stories again, and the
    /// client has to do the same. All quests, marks and useful objects follow
    /// as after `EnteredWorld`; what was sent before no longer holds.
    StoriesReloaded,
}

/// What somebody has for a player, to be shown above their head.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Mark {
    #[default]
    Nothing,
    /// Something to say that moves no quest.
    Talk,
    /// A step of an active quest.
    Step,
    /// A quest that can begin.
    New,
    /// A quest that can be done here.
    HandIn,
}

/// Who says a line of a conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TalkSpeaker {
    /// An NPC or townsperson on the map, mostly the one spoken to.
    Entity(EntityId),
    /// The player.
    Player,
    /// Nobody: a description of what happens.
    Narrator,
}

/// How far a quest is that was begun at some time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum QuestPhase {
    Active,
    Done,
    /// It may be possible to begin it again.
    Failed,
}

/// Leaving the world takes time: the character stays in the world, and can
/// be attacked, until the countdown has run out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LogoutEvent {
    /// The countdown runs. `LeftWorld { Requested }` follows after `seconds`
    /// unless it is cancelled.
    Started { seconds: u8 },
    /// The countdown was stopped; the character stays in the world.
    Cancelled { reason: LogoutCancel },
    /// No countdown was started: the character is in combat for another
    /// `seconds_left` seconds (rounded up).
    InCombat { seconds_left: u8 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LogoutCancel {
    /// `CancelLogout` was sent.
    Requested,
    /// The character was hit, or hit something.
    Combat,
    /// The character went through a portal.
    MapChange,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum TradeEvent {
    /// Another player wants to trade. Answer with Accept or Decline.
    Invited { from: EntityId, name: String },
    /// A trade window is open with this player. Followed by `Updated`.
    Opened { with: EntityId, name: String },
    /// The complete current state of the open trade.
    Updated(TradeView),
    /// The trade is over. Items and gold changed hands only if `reason` is
    /// `Completed` (then `InventoryChanged` and `Stats` describe the result).
    Closed { reason: TradeClosed },
    /// A trade request by this player was refused; an open trade continues.
    Rejected { reason: TradeError },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TradeView {
    /// Increases whenever either offer changes. `Confirm` must name it.
    pub version: u32,
    pub mine: TradeOffer,
    pub theirs: TradeOffer,
    pub my_confirmed: bool,
    pub their_confirmed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TradeOffer {
    pub items: Vec<ItemView>,
    pub gold: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TradeClosed {
    Completed,
    /// One of the two players cancelled.
    Cancelled,
    Declined,
    /// The invitation was not answered in time.
    Expired,
    /// The other player disconnected, left the world or changed map.
    PartnerLeft,
    TooFar,
    Died,
    /// One side has no room for what it would receive. Nothing changed.
    BagFull,
    /// The trade could not be saved. Nothing changed.
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TradeError {
    InvalidTarget,
    OutOfRange,
    /// This player or the other one is already trading or invited.
    Busy,
    /// Dead, or no such invitation / no open trade.
    WrongState,
    /// An offered item does not exist, is equipped, or is listed twice.
    InvalidItem,
    NotEnoughGold,
    /// `Confirm` named an old version.
    StaleVersion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShopError {
    /// No such NPC in view, or it has no shop.
    InvalidNpc,
    OutOfRange,
    /// The NPC does not sell that item.
    NotSold,
    InvalidQuantity,
    NotEnoughGold,
    BagFull,
    /// Unknown item, equipped item, or an item with no sale value.
    InvalidItem,
    WrongState,
    Busy,
    /// The purchase could not be saved; nothing changed.
    Failed,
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
        /// The equipped weapon.
        weapon: Option<ItemId>,
        level: u8,
    },
    Monster {
        monster: MonsterId,
        hp: u32,
        max_hp: u32,
    },
    Loot {
        item: ItemId,
        /// Whether the receiving player may pick it up.
        yours: bool,
    },
    /// A non-player character.
    Npc { npc: NpcId },
    /// Somebody who lives in the town and follows a daily routine. Cannot be
    /// fought, traded with or bought from. Moves like any entity
    /// (`MoveUpdate`).
    Townsperson {
        /// A `[[person]]` in the map's people file
        /// (data/maps/<map>.map), which has name, role and look.
        person: PersonId,
        /// What they are doing now, such as hammering, sitting, or walking
        /// to the next place (data/activities.toml). Later changes come as
        /// `GameEvent::Doing`. Clients show an activity they do not know as
        /// standing.
        doing: ActivityId,
    },
    /// Walking into it moves the character to another map.
    Portal { name: String, target_map: MapId },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActionKind {
    StartAttack,
    UseSkill,
    PickUp,
    Respawn,
}

// (ActionKind::UseSkill covers every skill; shop and trade requests have
// their own result types.)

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
    NotEnoughMana,
    /// Fighting is not allowed on this map.
    SafeZone,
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
    /// `Use` on something that is not a consumable.
    NotUsable,
    /// Potions share a cooldown.
    OnCooldown,
    /// Dead players cannot use items.
    WrongState,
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
