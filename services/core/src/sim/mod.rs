//! The simulation: all game state and everything that changes it.
//!
//! [`Sim`] is plain synchronous code driven by [`runner`], which feeds it
//! commands and calls [`Sim::tick`] 20 times per second. It never waits: jobs
//! and messages leave through channels.
//!
//! This file is about *characters*: loading, attaching to a gateway session,
//! saving, and leaving. Their items and gold are in [`operations`], their
//! quests and conversations in [`stories`] and [`talk`], moving to other maps is in [`transfer`], what happens on a map is in [`map`].
//!
//! ```text
//!  admit ─▶ Loading ─▶ Waiting ─attach─▶ Active ─▶ Leaving ─saved─▶ (gone, released)
//!                         └───── nobody attached ─────▲
//! ```
//!
//! An active character leaves when its logout countdown has run out, when its
//! client has been gone for as long, or at once if world evicts it.

mod attributes;
pub mod belongings;
mod border;
mod combat;
mod fixtures;
pub mod grid;
mod hints;
pub mod input;
mod keeper;
mod logout;
mod loot;
pub mod map;
mod monsters;
mod offers;
mod operations;
pub mod outbox;
mod places;
mod progress;
mod reload;
pub mod runner;
mod shop;
mod stories;
mod story_state;
mod talk;
mod timers;
mod townsfolk;
mod trade;
mod transfer;
pub mod view;
mod wire;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Context;
use gamedata::areas::AreaGrid;
use gamedata::GameData;
use keeping::{Act, Ask, EnterError, FromKeeper, Progress, Standing, ToKeeper};
use protocol::{EntityId, GameRequest, MapId, MoveInput};
use rpc::core::DropReason;
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

use crate::area::{unix_ms, AreaStart};
use crate::config::Timings;
use crate::persistence::{Job, JobResult, StayId};
use crate::social::{Parties, PartyChange};
use crate::store::{CharacterSave, LastSave, StoreError, StoredCharacter};
use crate::world::{Release, TransferCall, TransferOutcome};
use belongings::Belongings;
use border::crossing::{Crossing, Early, Gone};
use border::{Area, Said};
use keeper::KeeperLine;
use map::{Character, MapState};
use outbox::{Link, LinkId, LinkSender, Session};
use story_state::StoryState;
use timers::{Arrival, Timers};
use transfer::{Handover, Transfer};

/// Requests from world, database results and the stop signal. Few, so their
/// channel is unbounded and always accepted.
#[derive(Debug)]
pub enum Control {
    Admit {
        character: Uuid,
        epoch: i64,
        reply: AdmitReply,
    },
    /// Answered with whether the character was loaded, after its save has
    /// committed.
    Evict {
        character: Uuid,
        reply: oneshot::Sender<bool>,
    },
    Job(JobResult),
    Transferred {
        stay: StayId,
        outcome: TransferOutcome,
    },
    Parties(PartyChange),
    /// The line to the keeper is there, or there again.
    KeeperBack,
    Keeper(FromKeeper),
    /// The same data with other stories.
    Stories(Arc<GameData>),
    Shutdown,
}

/// Answered with the character's map.
pub type AdmitReply = oneshot::Sender<Result<MapId, AdmitError>>;

#[derive(Debug, thiserror::Error)]
pub enum AdmitError {
    #[error("the character does not exist")]
    NotFound,
    #[error("this core does not own the character at that epoch")]
    NotOwner,
    #[error("this core does not host map {0}")]
    MapNotHosted(String),
    #[error("the character is being unloaded")]
    Unloading,
    #[error("another request replaced this one")]
    Superseded,
    #[error("the character could not be loaded: {0}")]
    LoadFailed(String),
    #[error("the core is shutting down")]
    ShuttingDown,
}

/// Traffic of gateway links, in the order the gateway sent it.
pub enum FromLink {
    /// `open` is dropped once the simulation is done with the link.
    Opened {
        link: LinkId,
        sender: LinkSender,
        open: oneshot::Sender<()>,
    },
    Closed {
        link: LinkId,
    },
    Attach {
        link: LinkId,
        character: Uuid,
        epoch: i64,
        session: Arc<str>,
    },
    /// As `Attach`, for a character that comes over the border line from another
    /// area. The contract is at `Attach` in proto/core.proto: no `EnteredWorld`,
    /// input numbers go on, and the character may not have arrived yet.
    AttachHandedOver {
        link: LinkId,
        character: Uuid,
        epoch: i64,
        session: Arc<str>,
    },
    /// The client's debug view of the cores; see [`crate::area::OwnerView`].
    DebugCores {
        character: Uuid,
        session: Arc<str>,
        on: bool,
    },
    Detach {
        character: Uuid,
        session: Arc<str>,
    },
    Move {
        character: Uuid,
        session: Arc<str>,
        inputs: Vec<MoveInput>,
    },
    Game {
        character: Uuid,
        session: Arc<str>,
        request: GameRequest,
    },
}

/// Channels through which the simulation acts on the outside.
pub struct Outputs {
    pub jobs: mpsc::UnboundedSender<Job>,
    pub releases: mpsc::UnboundedSender<Release>,
    pub transfers: mpsc::UnboundedSender<TransferCall>,
    /// See [`keeping`]. What is sent while there is no line is lost; that is made
    /// up for after [`Control::KeeperBack`].
    pub keeper: mpsc::UnboundedSender<ToKeeper>,
}

const RETRY_FIRST: Duration = Duration::from_millis(500);
const RETRY_LONGEST: Duration = Duration::from_secs(5);
/// How long a character that leaves waits for the keeper to write what it has
/// earned, and how often the keeper is asked.
const DEBT_LIMIT: Duration = Duration::from_secs(8);
const DEBT_REPEAT: Duration = Duration::from_secs(1);
/// How long a character may take to be loaded.
const LOAD_LIMIT: Duration = Duration::from_secs(9);

/// How long to wait after so many failures of the same thing before.
fn retry_delay(failures: u32) -> Duration {
    (RETRY_FIRST * 2u32.pow(failures.min(8))).min(RETRY_LONGEST)
}

/// One stay of a character on this core.
struct Stay {
    /// Tells results of database jobs of this stay from those of earlier ones.
    instance: u64,
    epoch: i64,
    saving: Saving,
    phase: Phase,
}

struct Saving {
    /// At most one save per character is under way, so they stay in order.
    in_flight: bool,
    /// When the next save is started, if none is in flight.
    due: Instant,
    failures: u32,
    /// [`LastSave::id`] of the newest save that is known to have succeeded.
    last: Option<i64>,
}

/// A character that has left this core a moment ago.
struct Departed {
    timers: Timers,
    left: u32,
    /// If the character comes back with another save, it has been elsewhere.
    last_save: Option<i64>,
}

enum Phase {
    /// Waiting for the database, and for the keeper.
    Loading(Box<Loading>),
    /// Loaded, not on the map until a gateway attaches.
    Waiting {
        character: Box<Character>,
        map: usize,
        loaded: Instant,
        last_save: LastSave,
    },
    /// On the map. `leaves_at` is set while its client is gone.
    Active {
        map: usize,
        entity: EntityId,
        leaves_at: Option<Instant>,
        transfer: Option<Transfer>,
        /// Never at the same time as a transfer.
        crossing: Option<Crossing>,
        /// Until when its gateway may take to follow it from another core.
        expected: Option<Instant>,
    },
    /// Off the map; its final state is being saved.
    Leaving(Leaving),
}

#[derive(Default)]
struct Loading {
    replies: Vec<AdmitReply>,
    since: Option<Instant>,
    stored: Option<Result<StoredCharacter, StoreError>>,
    standing: Option<Result<Standing, EnterError>>,
}

struct Leaving {
    save: CharacterSave,
    /// Whether the save in flight is the final one (and not a periodic one
    /// started before the character left).
    submitted: bool,
    evictions: Vec<oneshot::Sender<bool>>,
    /// Told `Dropped` with this reason once the save is done.
    farewell: Option<(Session, DropReason)>,
    is_saved: bool,
    /// Gold it has earned that the keeper has not written yet. Until then it stays,
    /// but not for ever.
    owed: Vec<Ask>,
    since: Instant,
    /// When the keeper was asked for it last.
    asked: Instant,
}

pub struct Sim {
    /// The area of this core, its clock and its line to the other areas.
    pub start: AreaStart,
    data: Arc<GameData>,
    timings: Timings,
    maps: Vec<MapState>,
    stays: HashMap<Uuid, Stay>,
    /// An entry lives for the longest cooldown there is, so there are never
    /// more than characters that left within that time.
    departed: HashMap<Uuid, Departed>,
    longest_timer: u32,
    /// By the instance of the stay that has ended.
    handovers: HashMap<u64, Handover>,
    /// Clients that are here before their character.
    early: HashMap<Uuid, Early>,
    /// Clients of characters that were handed to another core a moment ago.
    gone: HashMap<Uuid, Gone>,
    parties: Parties,
    links: HashMap<LinkId, Arc<Link>>,
    outputs: Outputs,
    last_instance: u64,
    tick: u32,
    /// To take the place of `data` as soon as possible.
    new_stories: Option<Arc<GameData>>,
    /// Set by the stop signal: when to give up on saving.
    stop_by: Option<Instant>,
}

impl Sim {
    pub fn new(
        start: AreaStart,
        data: &GameData,
        map_ids: &[MapId],
        timings: Timings,
        outputs: Outputs,
    ) -> anyhow::Result<Self> {
        // Noted once, before the first tick, and counted in ticks from then on: a clock
        // that is set while the core runs must not make the world jump.
        let world_time = start.tick_zero_unix_ms as f64 / 1000.0;
        Self::build(start, world_time, data, map_ids, timings, outputs)
    }

    /// The same at any world time, for tests.
    pub fn starting_at(
        world_time: f64,
        data: &GameData,
        map_ids: &[MapId],
        timings: Timings,
        outputs: Outputs,
    ) -> anyhow::Result<Self> {
        let start = AreaStart::whole_maps();
        Self::build(start, world_time, data, map_ids, timings, outputs)
    }

    fn build(
        start: AreaStart,
        world_time: f64,
        data: &GameData,
        map_ids: &[MapId],
        timings: Timings,
        outputs: Outputs,
    ) -> anyhow::Result<Self> {
        // The cores of a map that is cut count the same ticks; others begin with 0.
        let tick = start.area.map_or(0, |_| start.tick_at(unix_ms()));
        anyhow::ensure!(!map_ids.is_empty(), "CORE_MAPS names no map");
        let data = Arc::new(data.clone());
        let maps = map_ids
            .iter()
            .map(|id| {
                let def = data
                    .maps
                    .get(*id)
                    .with_context(|| format!("{} does not exist", data.maps.label(*id)))?;
                let area = start.area.map(|index| {
                    let grid = AreaGrid::of(def)
                        .with_context(|| format!("map {} is not cut into areas", def.key))?;
                    anyhow::ensure!(index < grid.count(), "area {index} does not exist");
                    let view_distance = data.game.world.view_distance;
                    Ok(Area::new(grid, index, view_distance))
                });
                MapState::new(
                    def.clone(),
                    data.clone(),
                    KeeperLine(outputs.keeper.clone()),
                    world_time,
                    area.transpose()?,
                    tick,
                )
            })
            .collect::<anyhow::Result<_>>()?;
        Ok(Self {
            start,
            longest_timer: timers::longest(&data),
            data,
            timings,
            maps,
            stays: HashMap::new(),
            departed: HashMap::new(),
            handovers: HashMap::new(),
            early: HashMap::new(),
            gone: HashMap::new(),
            parties: Parties::new(),
            links: HashMap::new(),
            outputs,
            last_instance: 0,
            tick,
            new_stories: None,
            stop_by: None,
        })
    }

    /// Characters this core is responsible for.
    pub fn character_count(&self) -> usize {
        self.stays.len()
    }

    /// The tick that comes next has at least this number. For cores that count the same ticks.
    pub fn skip_to(&mut self, tick: u32) {
        self.tick = self.tick.max(tick.saturating_sub(1));
    }

    /// Ticks since the start.
    pub fn current_tick(&self) -> u32 {
        self.tick
    }

    pub fn monster_count(&self) -> usize {
        self.maps.iter().map(MapState::monster_count).sum()
    }

    pub fn handle_control(&mut self, message: Control, now: Instant) {
        match message {
            Control::Admit {
                character,
                epoch,
                reply,
            } => self.admit(character, epoch, reply, now),
            Control::Evict { character, reply } => self.evict(character, reply, now),
            Control::Job(JobResult::Loaded { stay, result }) => self.loaded(stay, result, now),
            Control::Job(JobResult::Saved { stay, result }) => self.saved(stay, result, now),
            Control::Job(JobResult::Owns { stay, result }) => self.owner_read(stay, result, now),
            Control::Transferred { stay, outcome } => self.transferred(stay, outcome, now),
            Control::Parties(change) => change.apply(&mut self.parties),
            Control::KeeperBack => self.keeper_is_back(),
            Control::Keeper(message) => self.heed_keeper(message, now),
            Control::Stories(data) => self.new_stories = Some(data),
            Control::Shutdown => self.shut_down(now),
        }
    }

    pub fn handle_link(&mut self, message: FromLink, now: Instant) {
        match message {
            FromLink::Opened { link, sender, open } => {
                self.links
                    .insert(link, Arc::new(Link::new(link, sender, open)));
            }
            FromLink::Closed { link } => self.close_link(link, now),
            FromLink::Attach {
                link,
                character,
                epoch,
                session,
            } => self.attach(link, character, epoch, session, now),
            FromLink::AttachHandedOver {
                link,
                character,
                epoch,
                session,
            } => self.attach_handed_over(link, character, epoch, session, now),
            FromLink::DebugCores {
                character,
                session,
                on,
            } => self.said(character, &session, Said::DebugCores(on), now),
            FromLink::Detach { character, session } => {
                self.said(character, &session, Said::Gone, now);
                self.handovers
                    .retain(|_, h| h.character != character || h.session.id != session);
            }
            FromLink::Game {
                character,
                session,
                request,
            } => self.said(character, &session, Said::Game(request), now),
            FromLink::Move {
                character,
                session,
                inputs,
            } => self.said(character, &session, Said::Moves(inputs), now),
        }
    }

    /// Advances the simulation by one step. Returns false when the
    /// simulation has shut down and must not be ticked again.
    pub fn tick(&mut self, now: Instant) -> bool {
        self.tick = self.tick.wrapping_add(1);
        self.swap_stories();
        for map in &mut self.maps {
            map.begin_tick(self.tick);
        }
        self.drain_border(now);
        for map in &mut self.maps {
            map.tick(&self.parties);
        }
        self.collect_earnings();
        for map in 0..self.maps.len() {
            for character in std::mem::take(&mut self.maps[map].stirred) {
                self.run(character);
            }
        }
        self.enter_portals(now);
        self.cross_borders(now);
        let (tick, longest) = (self.tick, self.longest_timer);
        self.departed
            .retain(|_, d| tick < d.left.saturating_add(longest));
        self.close_broken_links(now);
        self.expire(now);
        self.start_due_saves(now);
        self.check_owners(now);
        self.check_crossings(now);
        self.fill_border();
        self.stop_by
            .is_none_or(|stop_by| !self.finish_shutdown(now >= stop_by))
    }

    /// The map and entity of a character that is on a map.
    fn on_map(&self, character: Uuid) -> Option<(usize, EntityId)> {
        match self.stays.get(&character)?.phase {
            Phase::Active { map, entity, .. } => Some((map, entity)),
            _ => None,
        }
    }

    fn is_current(&self, stay: StayId) -> bool {
        let current = self.stays.get(&stay.character);
        current.is_some_and(|s| s.instance == stay.instance)
    }

    // ------------------------------------------------------------ entering

    fn admit(&mut self, character: Uuid, epoch: i64, reply: AdmitReply, now: Instant) {
        if self.stop_by.is_some() {
            let _ = reply.send(Err(AdmitError::ShuttingDown));
            return;
        }
        if let Some(stay) = self.stays.get_mut(&character) {
            if epoch < stay.epoch {
                let _ = reply.send(Err(AdmitError::NotOwner));
                return;
            }
            if epoch == stay.epoch {
                // World repeats a request whose answer it did not get.
                match &mut stay.phase {
                    Phase::Loading(loading) => loading.replies.push(reply),
                    Phase::Waiting { map, .. } | Phase::Active { map, .. } => {
                        let _ = reply.send(Ok(self.maps[*map].id));
                    }
                    Phase::Leaving(_) => {
                        let _ = reply.send(Err(AdmitError::Unloading));
                    }
                }
                return;
            }
            // Ownership has moved on since, so what is loaded is outdated
            // and could not be saved any more.
            tracing::info!(%character, old = stay.epoch, new = epoch, "admitted again at a newer epoch");
            let reason = if self.is_transferring(character) {
                DropReason::TransferFailed
            } else {
                DropReason::Evicted
            };
            self.hand_over(character);
            self.discard(character, reason);
        }
        self.last_instance += 1;
        let instance = self.last_instance;
        let saving = Saving {
            in_flight: false,
            due: now,
            failures: 0,
            last: None,
        };
        self.stays.insert(
            character,
            Stay {
                instance,
                epoch,
                saving,
                phase: Phase::Loading(Box::new(Loading {
                    replies: vec![reply],
                    since: Some(now),
                    ..Loading::default()
                })),
            },
        );
        let stay = StayId {
            character,
            instance,
        };
        self.submit(Job::Load { stay, epoch });
        self.tell_keeper(ToKeeper::Enter {
            character,
            epoch,
            fresh: true,
        });
    }

    fn tell_keeper(&self, message: ToKeeper) {
        KeeperLine(self.outputs.keeper.clone()).say(message);
    }

    fn loaded(&mut self, id: StayId, result: Result<StoredCharacter, StoreError>, now: Instant) {
        let character = id.character;
        if !self.is_current(id) {
            return;
        }
        if let Some(Phase::Loading(loading)) = self.stays.get_mut(&character).map(|s| &mut s.phase)
        {
            loading.stored = Some(result);
        }
        self.loaded_all(character, now);
    }

    /// Goes on once both the database and the keeper have answered, or one of them
    /// has said that it is not possible.
    fn loaded_all(&mut self, character: Uuid, now: Instant) {
        let Some(Phase::Loading(loading)) = self.stays.get_mut(&character).map(|s| &mut s.phase)
        else {
            return;
        };
        let failed = |why: String| Err(AdmitError::LoadFailed(why));
        let stored = match loading.stored.take() {
            None => None,
            Some(Ok(stored)) => Some(stored),
            Some(Err(StoreError::NotFound)) => {
                return self.admitted(character, Err(AdmitError::NotFound), now)
            }
            Some(Err(StoreError::NotOwner)) => {
                return self.admitted(character, Err(AdmitError::NotOwner), now)
            }
            Some(Err(error)) => return self.admitted(character, failed(error.to_string()), now),
        };
        let standing = match loading.standing.take() {
            None => None,
            Some(Ok(standing)) => Some(standing),
            Some(Err(EnterError::NotFound)) => {
                return self.admitted(character, Err(AdmitError::NotFound), now)
            }
            Some(Err(EnterError::NotOwner)) => {
                return self.admitted(character, Err(AdmitError::NotOwner), now)
            }
            Some(Err(error)) => {
                let why = format!("its belongings: {error:?}");
                return self.admitted(character, failed(why), now);
            }
        };
        match (stored, standing) {
            (Some(stored), Some(standing)) => {
                let restored = self.restore(character, stored, standing);
                self.admitted(character, restored, now);
            }
            (stored, standing) => {
                loading.stored = stored.map(Ok);
                loading.standing = standing.map(Ok);
            }
        }
    }

    fn admitted(
        &mut self,
        character: Uuid,
        outcome: Result<(usize, Character, LastSave), AdmitError>,
        now: Instant,
    ) {
        let Some(stay) = self.stays.get_mut(&character) else {
            return;
        };
        let Phase::Loading(loading) = &mut stay.phase else {
            return;
        };
        let replies = std::mem::take(&mut loading.replies);
        match outcome {
            Ok((map, restored, last_save)) => {
                let map_id = self.maps[map].id;
                stay.saving.last = Some(last_save.id);
                stay.phase = Phase::Waiting {
                    character: Box::new(restored),
                    map,
                    loaded: now,
                    last_save,
                };
                for reply in replies {
                    let _ = reply.send(Ok(map_id));
                }
                let map = self.data.maps.label(map_id);
                tracing::info!(%character, epoch = stay.epoch, %map, "character admitted");
            }
            Err(error) => {
                let epoch = stay.epoch;
                tracing::warn!(%character, epoch, %error, "character not admitted");
                self.stays.remove(&character);
                self.tell_keeper(ToKeeper::Leave { character, epoch });
                let mut error = Some(error);
                for reply in replies {
                    // Repeated requests are rare; the first gets the details.
                    let _ = reply.send(Err(error.take().unwrap_or(AdmitError::Superseded)));
                }
            }
        }
    }

    /// Builds a character from what is stored.
    fn restore(
        &self,
        id: Uuid,
        stored: StoredCharacter,
        standing: Standing,
    ) -> Result<(usize, Character, LastSave), AdmitError> {
        let map = self.maps.iter().position(|m| m.id == stored.map);
        let map = map.ok_or_else(|| {
            AdmitError::MapNotHosted(self.data.maps.label(stored.map).into_owned())
        })?;
        // Never play with items that are not certain: refuse instead.
        let belongings =
            Belongings::new(standing).map_err(|e| AdmitError::LoadFailed(e.to_string()))?;
        let xp = u64::try_from(stored.xp).unwrap_or(0);
        let mut character = Character::new(id, stored.name, xp, belongings, &self.data);
        character.stories =
            StoryState::restore(&self.data.stories, stored.stories, stored.progress_rev);
        character.position = self.maps[map].entry_position(stored.position);
        if stored.yaw.is_finite() {
            character.yaw = stored.yaw;
        }
        character.hp = u32::try_from(stored.hp).unwrap_or(0).min(character.hp);
        // World creates characters without mana. They start with all of it.
        if stored.last_save.age.is_some() {
            character.mana = u32::try_from(stored.mana).unwrap_or(0).min(character.mana);
        }
        Ok((map, character, stored.last_save))
    }

    /// What is known about the timers of a character that enters.
    fn arrival(&mut self, character: Uuid, last_save: LastSave, waited: Duration) -> Arrival {
        let departed = self.departed.remove(&character);
        if let Some(departed) = departed.filter(|d| d.last_save == Some(last_save.id)) {
            return Arrival::Back(departed.timers);
        }
        match last_save.age {
            None => Arrival::New,
            Some(age) => {
                let ticks = (age + waited).as_millis() / runner::TICK.as_millis();
                let ticks = u32::try_from(ticks).unwrap_or(u32::MAX);
                Arrival::Unknown { ticks }
            }
        }
    }

    fn attach(
        &mut self,
        link: LinkId,
        character: Uuid,
        epoch: i64,
        session: Arc<str>,
        now: Instant,
    ) {
        let Some(link) = self.links.get(&link).cloned() else {
            return;
        };
        let stopping = self.stop_by.is_some();
        let refuse = || {
            let reason = if stopping {
                DropReason::Shutdown
            } else {
                DropReason::NotOwner
            };
            link.send_dropped(&session, character, reason);
        };
        let Some(stay) = self.stays.get_mut(&character).filter(|s| s.epoch == epoch) else {
            return refuse();
        };
        let (map, entity) = match &mut stay.phase {
            Phase::Waiting { .. } => {
                let placeholder = Phase::Loading(Box::default());
                let taken = std::mem::replace(&mut stay.phase, placeholder);
                let Phase::Waiting {
                    character: waiting,
                    map,
                    loaded,
                    last_save,
                } = taken
                else {
                    return;
                };
                let waited = now.saturating_duration_since(loaded);
                let arrival = self.arrival(character, last_save, waited);
                let entity = self.maps[map].insert_player(*waiting, epoch, arrival);
                let Some(stay) = self.stays.get_mut(&character) else {
                    return;
                };
                stay.phase = Phase::Active {
                    map,
                    entity,
                    leaves_at: None,
                    transfer: None,
                    crossing: None,
                    expected: None,
                };
                // Spread the periodic saves of players who enter together.
                stay.saving.due = now + self.timings.save_interval.mul_f32(fastrand::f32());
                (map, entity)
            }
            Phase::Active {
                map,
                entity,
                leaves_at,
                expected,
                ..
            } => {
                (*leaves_at, *expected) = (None, None);
                (*map, *entity)
            }
            Phase::Loading(_) | Phase::Leaving(_) => return refuse(),
        };
        let state = &mut self.maps[map];
        if let Some(previous) = state.player_mut(entity).and_then(|p| p.session.take()) {
            if previous.id != session {
                previous.send_dropped(character, DropReason::Evicted);
            }
        }
        state.attach(entity, Session::new(link, session));
    }

    /// The map and entity of a character, if `session` is the one attached.
    fn find_active(&self, character: Uuid, session: &str) -> Option<(usize, EntityId)> {
        let Phase::Active { map, entity, .. } = self.stays.get(&character)?.phase else {
            return None;
        };
        let attached = self.maps[map].player(entity)?.session.as_ref()?;
        (*attached.id == *session).then_some((map, entity))
    }

    // ------------------------------------------------------------- leaving

    fn logout_time(&self) -> Duration {
        Duration::from_secs(self.data.game.logout.seconds.into())
    }

    /// The client of a character is gone. The character stays for a while.
    fn disconnected(&mut self, character: Uuid, map: usize, entity: EntityId, now: Instant) {
        let wait = self.logout_time();
        // On the way to another map it is out of the game already.
        if self.is_transferring(character) || wait.is_zero() && !self.is_crossing(character) {
            self.leave(character, now);
            return;
        }
        self.maps[map].disconnect(entity);
        if let Some(Phase::Active {
            leaves_at,
            expected,
            ..
        }) = self.stays.get_mut(&character).map(|s| &mut s.phase)
        {
            (*leaves_at, *expected) = (Some(now + wait), None);
        }
    }

    fn evict(&mut self, character: Uuid, reply: oneshot::Sender<bool>, now: Instant) {
        match self.stays.get(&character).map(|s| &s.phase) {
            None => {
                let _ = reply.send(false);
                return;
            }
            Some(Phase::Loading(_)) => {
                self.discard(character, DropReason::Evicted);
                let _ = reply.send(false);
                return;
            }
            Some(_) => {}
        }
        if let Some(session) = self.leave(character, now) {
            session.send_dropped(character, DropReason::Evicted);
        }
        if let Some(Phase::Leaving(leaving)) = self.stays.get_mut(&character).map(|s| &mut s.phase)
        {
            leaving.evictions.push(reply);
        }
    }

    /// Takes a character off its map and starts its final save. Returns the
    /// session that was attached. Does nothing if it is already leaving.
    fn leave(&mut self, character: Uuid, now: Instant) -> Option<Session> {
        let last_save = self.stays.get(&character)?.saving.last;
        let stay = self.stays.get_mut(&character)?;
        let mut owed = Vec::new();
        let (save, session) = match &mut stay.phase {
            Phase::Waiting { character, map, .. } => (
                full_snapshot(character, stay.epoch, self.maps[*map].id, &self.data),
                None,
            ),
            Phase::Active { map, entity, .. } => {
                let mut departed = self.maps[*map].remove_player(*entity)?;
                // It has earned that, and nobody else knows.
                let belongings = &mut departed.character.belongings;
                let running = belongings.running.take().map(|running| running.ask);
                owed.extend(running.filter(|ask| matches!(ask.act, Act::Earn { .. })));
                for gold in belongings.take_earned() {
                    let ask = Ask {
                        id: Uuid::new_v4(),
                        character,
                        epoch: stay.epoch,
                        act: Act::Earn { gold },
                        withdrawn: false,
                    };
                    KeeperLine(self.outputs.keeper.clone()).say(ToKeeper::Ask(ask.clone()));
                    owed.push(ask);
                }
                let left = departed.timers.left;
                self.departed.insert(
                    character,
                    Departed {
                        timers: departed.timers,
                        left,
                        last_save,
                    },
                );
                (
                    full_snapshot(
                        &mut departed.character,
                        stay.epoch,
                        self.maps[*map].id,
                        &self.data,
                    ),
                    departed.session,
                )
            }
            Phase::Loading(_) | Phase::Leaving(_) => return None,
        };
        stay.phase = Phase::Leaving(Leaving {
            save,
            submitted: false,
            evictions: Vec::new(),
            farewell: None,
            is_saved: false,
            owed,
            since: now,
            asked: now,
        });
        stay.saving.due = now;
        self.start_save(character);
        session
    }

    /// Forgets a character without saving it and tells its gateway.
    fn discard(&mut self, character: Uuid, reason: DropReason) {
        if let Some(session) = self.forget(character) {
            session.send_dropped(character, reason);
        }
    }

    /// Forgets a character without saving it. Returns the session that was
    /// attached.
    fn forget(&mut self, character: Uuid) -> Option<Session> {
        let stay = self.stays.remove(&character)?;
        let epoch = stay.epoch;
        self.tell_keeper(ToKeeper::Leave { character, epoch });
        match stay.phase {
            Phase::Loading(loading) => {
                for reply in loading.replies {
                    let _ = reply.send(Err(AdmitError::Superseded));
                }
            }
            Phase::Waiting { .. } => {}
            Phase::Active { map, entity, .. } => {
                let departed = self.maps[map].remove_player(entity)?;
                let entry = Departed {
                    left: departed.timers.left,
                    timers: departed.timers,
                    last_save: stay.saving.last,
                };
                self.departed.insert(character, entry);
                return departed.session;
            }
            Phase::Leaving(leaving) => {
                for eviction in leaving.evictions {
                    let _ = eviction.send(true);
                }
                if let Some((session, reason)) = leaving.farewell {
                    session.send_dropped(character, reason);
                }
            }
        }
        None
    }

    /// Handles everything that ends by itself after a while.
    fn expire(&mut self, now: Instant) {
        self.expire_transfers(now);
        self.collect_debts(now);
        let late = |stay: &Stay| {
            matches!(&stay.phase, Phase::Loading(loading)
                if loading.since.is_some_and(|since| now >= since + LOAD_LIMIT))
        };
        let late: Vec<Uuid> = self
            .stays
            .iter()
            .filter(|(_, stay)| late(stay))
            .map(|(id, _)| *id)
            .collect();
        for character in late {
            let error = AdmitError::LoadFailed("the keeper does not answer".into());
            self.admitted(character, Err(error), now);
        }
        let expired: Vec<Uuid> = self
            .stays
            .iter()
            .filter(|(_, stay)| match &stay.phase {
                Phase::Waiting { loaded, .. } => now >= *loaded + self.timings.attach_timeout,
                // Not while it is being given to another core: that lets it go then.
                Phase::Active {
                    leaves_at: Some(at),
                    crossing: None,
                    ..
                } => now >= *at,
                _ => false,
            })
            .map(|(id, _)| *id)
            .collect();
        for character in expired {
            tracing::info!(%character, "unloading a character without a gateway");
            self.leave(character, now);
        }
        let logged_out: Vec<Uuid> = self
            .stays
            .iter()
            .filter(|(_, stay)| {
                matches!(stay.phase, Phase::Active { map, entity, crossing: None, .. }
                    if self.maps[map].is_logged_out(entity))
            })
            .map(|(id, _)| *id)
            .collect();
        for character in logged_out {
            let session = self.leave(character, now);
            self.say_farewell(character, session, DropReason::LoggedOut);
        }
    }

    /// Tells the client of a leaving character why, once it is saved.
    fn say_farewell(&mut self, character: Uuid, session: Option<Session>, reason: DropReason) {
        if let Some(Phase::Leaving(leaving)) = self.stays.get_mut(&character).map(|s| &mut s.phase)
        {
            let farewell = session.map(|session| (session, reason));
            leaving.farewell = leaving.farewell.take().or(farewell);
        }
    }

    fn close_broken_links(&mut self, now: Instant) {
        let broken: Vec<LinkId> = self
            .links
            .values()
            .filter(|l| l.is_broken())
            .map(|l| l.id)
            .collect();
        for link in broken {
            self.close_link(link, now);
        }
    }

    fn close_link(&mut self, link: LinkId, now: Instant) {
        if self.links.remove(&link).is_none() {
            return;
        }
        let leave = now + self.logout_time().max(self.timings.link_grace);
        let mut affected = 0;
        for stay in self.stays.values_mut() {
            let Phase::Active {
                map,
                entity,
                leaves_at,
                ..
            } = &mut stay.phase
            else {
                continue;
            };
            let state = &mut self.maps[*map];
            let session = state.player(*entity).and_then(|p| p.session.as_ref());
            if session.is_some_and(|s| s.is_on(link)) {
                state.disconnect(*entity);
                *leaves_at = Some(leave);
                affected += 1;
            }
        }
        tracing::info!(link, characters = affected, "gateway link closed");
    }

    // -------------------------------------------------------------- saving

    fn start_due_saves(&mut self, now: Instant) {
        let due: Vec<Uuid> = self
            .stays
            .iter()
            .filter(|(_, s)| {
                // A transfer saves for itself, and after that nothing may be
                // written: the character could belong to another core already.
                let saveable = matches!(
                    s.phase,
                    Phase::Active {
                        transfer: None,
                        crossing: None,
                        ..
                    } | Phase::Leaving(Leaving {
                        is_saved: false,
                        ..
                    })
                );
                saveable && !s.saving.in_flight && now >= s.saving.due
            })
            .map(|(id, _)| *id)
            .collect();
        for character in due {
            self.start_save(character);
        }
    }

    /// Submits a save of the current state unless one is under way. Returns
    /// whether it did.
    fn start_save(&mut self, character: Uuid) -> bool {
        let Some(stay) = self.stays.get_mut(&character) else {
            return false;
        };
        if stay.saving.in_flight {
            return false;
        }
        let save = match &mut stay.phase {
            Phase::Active { map, entity, .. } => {
                let state = &mut self.maps[*map];
                let map = state.id;
                let Some(player) = state.player_mut(*entity) else {
                    return false;
                };
                // A state from before the exchange would be the newer one: the
                // exchange could not be written any more. So only the rest is saved,
                // with a number that is older than any.
                if player.character.belongings.exchange_in_flight().is_some() {
                    let progress = Progress {
                        rev: -1,
                        level: player.character.level(),
                        xp: player.character.xp(),
                        stories: None,
                    };
                    snapshot(&player.character, stay.epoch, map, progress)
                } else {
                    full_snapshot(&mut player.character, stay.epoch, map, &self.data)
                }
            }
            Phase::Leaving(leaving) => {
                leaving.submitted = true;
                leaving.save.clone()
            }
            Phase::Loading(_) | Phase::Waiting { .. } => return false,
        };
        stay.saving.in_flight = true;
        let stay = StayId {
            character,
            instance: stay.instance,
        };
        self.submit(Job::Save { stay, save });
        true
    }

    fn saved(&mut self, id: StayId, result: Result<i64, StoreError>, now: Instant) {
        let character = id.character;
        if !self.is_current(id) {
            return;
        }
        let Some(stay) = self.stays.get_mut(&character) else {
            return;
        };
        stay.saving.in_flight = false;
        match result {
            Ok(save) => {
                stay.saving.failures = 0;
                stay.saving.due = now + self.timings.save_interval;
                stay.saving.last = Some(save);
                match &mut stay.phase {
                    Phase::Leaving(leaving) if leaving.submitted => {
                        leaving.is_saved = true;
                        if let Some(departed) = self.departed.get_mut(&character) {
                            departed.last_save = Some(save);
                        }
                        self.left_if_paid(character);
                    }
                    // That was a periodic save from before it left.
                    Phase::Leaving(_) => {
                        self.start_save(character);
                    }
                    _ => self.saved_for_transfer(character, true),
                }
            }
            Err(StoreError::NotOwner | StoreError::NotFound) => {
                tracing::warn!(%character, epoch = stay.epoch, "save rejected: no longer the owner; unloading");
                self.discard(character, DropReason::NotOwner);
            }
            Err(error) => {
                stay.saving.due = now + retry_delay(stay.saving.failures);
                stay.saving.failures = stay.saving.failures.saturating_add(1);
                tracing::warn!(%character, %error, attempt = stay.saving.failures, "save failed; trying again");
                self.saved_for_transfer(character, false);
            }
        }
    }

    /// The keeper has written gold that a character on its way out has earned, or
    /// never will.
    fn paid(&mut self, character: Uuid, id: Uuid, result: Result<(), keeping::Refusal>) {
        let stay = self.stays.get_mut(&character);
        let Some(Phase::Leaving(leaving)) = stay.map(|s| &mut s.phase) else {
            return;
        };
        if result == Err(keeping::Refusal::Failed) {
            return;
        }
        leaving.owed.retain(|ask| ask.id != id);
        self.left_if_paid(character);
    }

    fn left_if_paid(&mut self, character: Uuid) {
        let phase = self.stays.get(&character).map(|s| &s.phase);
        if matches!(phase, Some(Phase::Leaving(l)) if l.is_saved && l.owed.is_empty()) {
            self.left(character);
        }
    }

    /// Asks again for gold that is still owed, and gives up in the end.
    fn collect_debts(&mut self, now: Instant) {
        let keeper = KeeperLine(self.outputs.keeper.clone());
        let mut given_up = Vec::new();
        for (character, stay) in &mut self.stays {
            let Phase::Leaving(leaving) = &mut stay.phase else {
                continue;
            };
            if leaving.owed.is_empty() {
                continue;
            }
            if now >= leaving.since + DEBT_LIMIT {
                tracing::error!(%character, asks = ?leaving.owed, "earned gold could not be written");
                leaving.owed.clear();
                given_up.push(*character);
            } else if now >= leaving.asked + DEBT_REPEAT {
                leaving.asked = now;
                for ask in &leaving.owed {
                    keeper.say(ToKeeper::Ask(ask.clone()));
                }
            }
        }
        for character in given_up {
            self.left_if_paid(character);
        }
    }

    /// The final save of a character has committed.
    fn left(&mut self, character: Uuid) {
        let Some(stay) = self.stays.get(&character) else {
            return;
        };
        // After an eviction world assigns a new owner itself.
        let evicted = matches!(&stay.phase, Phase::Leaving(l) if !l.evictions.is_empty());
        if !evicted {
            let _ = self.outputs.releases.send(Release {
                character,
                epoch: stay.epoch,
            });
        }
        tracing::info!(%character, epoch = stay.epoch, evicted, "character saved and unloaded");
        self.discard(character, DropReason::Unspecified);
    }

    fn submit(&self, job: Job) {
        if self.outputs.jobs.send(job).is_err() {
            tracing::error!("the persistence worker is gone");
        }
    }

    // ------------------------------------------------------------ shutdown

    fn shut_down(&mut self, now: Instant) {
        if self.stop_by.is_some() {
            return;
        }
        self.stop_by = Some(now + self.timings.shutdown_save_limit);
        tracing::info!(characters = self.stays.len(), "saving all characters");
        for (_, handover) in self.handovers.drain() {
            handover
                .session
                .send_dropped(handover.character, DropReason::Shutdown);
        }
        let characters: Vec<Uuid> = self.stays.keys().copied().collect();
        for character in characters {
            let Some(stay) = self.stays.get_mut(&character) else {
                continue;
            };
            if let Phase::Loading(loading) = &mut stay.phase {
                for reply in std::mem::take(&mut loading.replies) {
                    let _ = reply.send(Err(AdmitError::ShuttingDown));
                }
                self.stays.remove(&character);
                continue;
            }
            let session = self.leave(character, now);
            self.say_farewell(character, session, DropReason::Shutdown);
        }
    }

    /// Returns true when nothing is left to wait for.
    fn finish_shutdown(&mut self, out_of_time: bool) -> bool {
        if out_of_time && !self.stays.is_empty() {
            tracing::error!(
                characters = self.stays.len(),
                "giving up on saving characters"
            );
            let characters: Vec<Uuid> = self.stays.keys().copied().collect();
            for character in characters {
                self.discard(character, DropReason::Shutdown);
            }
        }
        self.stays.is_empty()
    }
}

fn full_snapshot(
    character: &mut Character,
    epoch: i64,
    map: MapId,
    data: &GameData,
) -> CharacterSave {
    let (level, xp) = (character.level(), character.xp());
    let progress = Progress {
        rev: character.stories.next_rev(),
        level,
        xp,
        stories: character.stories.take_for_save(&data.stories),
    };
    snapshot(character, epoch, map, progress)
}

fn snapshot(character: &Character, epoch: i64, map: MapId, progress: Progress) -> CharacterSave {
    CharacterSave {
        character: character.id,
        epoch,
        map,
        position: character.position,
        yaw: character.yaw,
        hp: character.hp,
        mana: character.mana,
        progress,
        uncertain: character.stories.uncertain,
    }
}
