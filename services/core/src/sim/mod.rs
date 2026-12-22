//! The simulation: all game state and everything that changes it.
//!
//! [`Sim`] is plain synchronous code driven by [`runner`], which feeds it
//! commands and calls [`Sim::tick`] 20 times per second. It never waits: jobs
//! and messages leave through channels.
//!
//! This file is about *characters*: loading, attaching to a gateway session,
//! saving, and leaving. Their items are in [`items`], what happens on a map is
//! in [`map`].
//!
//! ```text
//!  admit ─▶ Loading ─▶ Waiting ─attach─▶ Active ─▶ Leaving ─saved─▶ (gone, released)
//!                         └───── nobody attached ─────▲
//! ```

mod combat;
pub mod grid;
pub mod input;
pub mod items;
mod loot;
pub mod map;
mod monsters;
pub mod outbox;
mod path;
pub mod runner;
pub mod view;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Context;
use gamedata::GameData;
use protocol::{EntityId, GameRequest, MoveInput};
use rpc::core::DropReason;
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

use crate::config::Timings;
use crate::persistence::{Job, JobResult};
use crate::store::{CharacterSave, StoreError, StoredCharacter};
use crate::world::Release;
use items::CharacterItems;
use map::{Character, MapState, Timers};
use outbox::{Link, LinkId, LinkSender, Session};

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
    Shutdown,
}

/// Answered with the key of the character's map.
pub type AdmitReply = oneshot::Sender<Result<String, AdmitError>>;

#[derive(Debug, thiserror::Error)]
pub enum AdmitError {
    #[error("the character does not exist")]
    NotFound,
    #[error("this core does not own the character at that epoch")]
    NotOwner,
    #[error("this core does not host map {0:?}")]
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
}

const RETRY_FIRST: Duration = Duration::from_millis(500);
const RETRY_LONGEST: Duration = Duration::from_secs(5);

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
}

enum Phase {
    /// Waiting for the database.
    Loading { replies: Vec<AdmitReply> },
    /// Loaded, not on the map until a gateway attaches.
    Waiting {
        character: Character,
        map: usize,
        deadline: Instant,
    },
    /// On the map. `abandoned` is set while the gateway link is broken.
    Active {
        map: usize,
        entity: EntityId,
        abandoned: Option<Instant>,
    },
    /// Off the map; its final state is being saved.
    Leaving(Leaving),
}

struct Leaving {
    save: CharacterSave,
    /// Whether the save in flight is the final one (and not a periodic one
    /// started before the character left).
    submitted: bool,
    evictions: Vec<oneshot::Sender<bool>>,
    /// Told `Dropped { SHUTDOWN }` once the save is done.
    farewell: Option<Session>,
}

pub struct Sim {
    data: Arc<GameData>,
    timings: Timings,
    maps: Vec<MapState>,
    stays: HashMap<Uuid, Stay>,
    /// Of characters that left a moment ago. An entry lives until its last
    /// timer has run out, so there are never more than characters that left
    /// within the longest cooldown.
    departed: HashMap<Uuid, Timers>,
    links: HashMap<LinkId, Arc<Link>>,
    outputs: Outputs,
    last_instance: u64,
    tick: u32,
    /// Set by the stop signal: when to give up on saving.
    stop_by: Option<Instant>,
}

impl Sim {
    pub fn new(
        data: &GameData,
        map_keys: &[String],
        timings: Timings,
        outputs: Outputs,
    ) -> anyhow::Result<Self> {
        anyhow::ensure!(!map_keys.is_empty(), "CORE_MAPS names no map");
        let data = Arc::new(data.clone());
        let maps = map_keys
            .iter()
            .map(|key| {
                let def = data
                    .maps
                    .get(key)
                    .with_context(|| format!("CORE_MAPS: map {key:?} does not exist"))?;
                MapState::new(def.clone(), data.clone())
            })
            .collect::<anyhow::Result<_>>()?;
        Ok(Self {
            data,
            timings,
            maps,
            stays: HashMap::new(),
            departed: HashMap::new(),
            links: HashMap::new(),
            outputs,
            last_instance: 0,
            tick: 0,
            stop_by: None,
        })
    }

    /// Characters this core is responsible for.
    pub fn character_count(&self) -> usize {
        self.stays.len()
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
            Control::Job(JobResult::Loaded {
                instance,
                character,
                result,
            }) => self.loaded(instance, character, result, now),
            Control::Job(JobResult::Saved {
                instance,
                character,
                result,
            }) => self.saved(instance, character, result, now),
            Control::Job(JobResult::ItemsWritten {
                instance,
                character,
                drop,
                result,
            }) => self.items_written(instance, character, drop, result, now),
            Control::Job(JobResult::ItemsLoaded {
                instance,
                character,
                result,
            }) => self.items_loaded(instance, character, result, now),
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
            FromLink::Detach { character, session } => {
                if self.find_active(character, &session).is_some() {
                    self.leave(character, now);
                }
            }
            FromLink::Game {
                character,
                session,
                request,
            } => {
                if let Some((map, entity)) = self.find_active(character, &session) {
                    self.request(character, map, entity, request);
                }
            }
            FromLink::Move {
                character,
                session,
                inputs,
            } => {
                if let Some((map, entity)) = self.find_active(character, &session) {
                    self.maps[map].push_inputs(entity, &inputs);
                }
            }
        }
    }

    /// Advances the simulation by one step. Returns false when the
    /// simulation has shut down and must not be ticked again.
    pub fn tick(&mut self, now: Instant) -> bool {
        self.tick = self.tick.wrapping_add(1);
        for map in &mut self.maps {
            map.tick(self.tick);
        }
        self.departed
            .retain(|_, timers| !timers.are_over(self.tick));
        self.close_broken_links(now);
        self.expire(now);
        self.start_due_saves(now);
        self.start_item_checks(now);
        self.stop_by
            .is_none_or(|stop_by| !self.finish_shutdown(now >= stop_by))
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
                    Phase::Loading { replies } => replies.push(reply),
                    Phase::Waiting { map, .. } | Phase::Active { map, .. } => {
                        let _ = reply.send(Ok(self.maps[*map].key.to_string()));
                    }
                    Phase::Leaving(_) => {
                        let _ = reply.send(Err(AdmitError::Unloading));
                    }
                }
                return;
            }
            // Ownership has moved on since, so what is loaded is outdated
            // and could not be saved any more.
            tracing::warn!(%character, old = stay.epoch, new = epoch, "admitted again at a newer epoch");
            self.discard(character, DropReason::Evicted);
        }
        self.last_instance += 1;
        let instance = self.last_instance;
        let saving = Saving {
            in_flight: false,
            due: now,
            failures: 0,
        };
        self.stays.insert(
            character,
            Stay {
                instance,
                epoch,
                saving,
                phase: Phase::Loading {
                    replies: vec![reply],
                },
            },
        );
        self.submit(Job::Load {
            instance,
            character,
            epoch,
        });
    }

    fn loaded(
        &mut self,
        instance: u64,
        character: Uuid,
        result: Result<StoredCharacter, StoreError>,
        now: Instant,
    ) {
        let Some(stay) = self
            .stays
            .get_mut(&character)
            .filter(|s| s.instance == instance)
        else {
            return;
        };
        let Phase::Loading { replies } = &mut stay.phase else {
            return;
        };
        let replies = std::mem::take(replies);

        let outcome = result
            .map_err(|e| match e {
                StoreError::NotFound => AdmitError::NotFound,
                StoreError::NotOwner => AdmitError::NotOwner,
                error => AdmitError::LoadFailed(error.to_string()),
            })
            .and_then(|stored| {
                let map = self.maps.iter().position(|m| *m.key == *stored.map_key);
                let map = map.ok_or(AdmitError::MapNotHosted(stored.map_key))?;
                // Never play with items that are not certain: refuse instead.
                let items = CharacterItems::new(stored.items)
                    .map_err(|e| AdmitError::LoadFailed(e.to_string()))?;
                let position = self.maps[map].entry_position(stored.position);
                let yaw = if stored.yaw.is_finite() {
                    stored.yaw
                } else {
                    0.0
                };
                let hp = u32::try_from(stored.hp)
                    .unwrap_or(0)
                    .min(self.data.game.player.max_hp);
                Ok((
                    map,
                    Character {
                        id: character,
                        name: stored.name,
                        position,
                        yaw,
                        hp,
                        items,
                    },
                ))
            });
        match outcome {
            Ok((map, loaded)) => {
                let key = &self.maps[map].key;
                let deadline = now + self.timings.attach_timeout;
                stay.phase = Phase::Waiting {
                    character: loaded,
                    map,
                    deadline,
                };
                for reply in replies {
                    let _ = reply.send(Ok(key.to_string()));
                }
                tracing::info!(%character, epoch = stay.epoch, map = %key, "character admitted");
            }
            Err(error) => {
                tracing::warn!(%character, epoch = stay.epoch, %error, "character not admitted");
                self.stays.remove(&character);
                let mut error = Some(error);
                for reply in replies {
                    // Repeated requests are rare; the first gets the details.
                    let _ = reply.send(Err(error.take().unwrap_or(AdmitError::Superseded)));
                }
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
                let taken = std::mem::replace(
                    &mut stay.phase,
                    Phase::Loading {
                        replies: Vec::new(),
                    },
                );
                let Phase::Waiting {
                    character: loaded,
                    map,
                    ..
                } = taken
                else {
                    return;
                };
                let entity = self.maps[map].insert_player(loaded, self.departed.remove(&character));
                stay.phase = Phase::Active {
                    map,
                    entity,
                    abandoned: None,
                };
                // Spread the periodic saves of players who enter together.
                stay.saving.due = now + self.timings.save_interval.mul_f32(fastrand::f32());
                (map, entity)
            }
            Phase::Active {
                map,
                entity,
                abandoned,
            } => {
                *abandoned = None;
                (*map, *entity)
            }
            Phase::Loading { .. } | Phase::Leaving(_) => return refuse(),
        };
        let state = &mut self.maps[map];
        if let Some(previous) = state.player_mut(entity).and_then(|p| p.session.take()) {
            if previous.id != session {
                previous.send_dropped(character, DropReason::Evicted);
            }
        }
        state.attach(entity, Session { link, id: session });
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

    fn evict(&mut self, character: Uuid, reply: oneshot::Sender<bool>, now: Instant) {
        match self.stays.get(&character).map(|s| &s.phase) {
            None => {
                let _ = reply.send(false);
                return;
            }
            Some(Phase::Loading { .. }) => {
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
        let stay = self.stays.get_mut(&character)?;
        let (save, session) = match &stay.phase {
            Phase::Waiting { character, map, .. } => {
                (snapshot(character, stay.epoch, &self.maps[*map]), None)
            }
            Phase::Active { map, entity, .. } => {
                let departed = self.maps[*map].remove_player(*entity)?;
                self.departed.insert(character, departed.timers);
                (
                    snapshot(&departed.character, stay.epoch, &self.maps[*map]),
                    departed.session,
                )
            }
            Phase::Loading { .. } | Phase::Leaving(_) => return None,
        };
        stay.phase = Phase::Leaving(Leaving {
            save,
            submitted: false,
            evictions: Vec::new(),
            farewell: None,
        });
        stay.saving.due = now;
        self.start_save(character);
        session
    }

    /// Forgets a character without saving it.
    fn discard(&mut self, character: Uuid, reason: DropReason) {
        let Some(stay) = self.stays.remove(&character) else {
            return;
        };
        match stay.phase {
            Phase::Loading { replies } => {
                for reply in replies {
                    let _ = reply.send(Err(AdmitError::Superseded));
                }
            }
            Phase::Waiting { .. } => {}
            Phase::Active { map, entity, .. } => {
                if let Some(departed) = self.maps[map].remove_player(entity) {
                    self.departed.insert(character, departed.timers);
                    if let Some(session) = departed.session {
                        session.send_dropped(character, reason);
                    }
                }
            }
            Phase::Leaving(leaving) => {
                for eviction in leaving.evictions {
                    let _ = eviction.send(true);
                }
                if let Some(session) = leaving.farewell {
                    session.send_dropped(character, DropReason::Shutdown);
                }
            }
        }
    }

    /// Handles everything that ends by itself after a while.
    fn expire(&mut self, now: Instant) {
        let expired: Vec<Uuid> = self
            .stays
            .iter()
            .filter(|(_, stay)| match &stay.phase {
                Phase::Waiting { deadline, .. } => now >= *deadline,
                Phase::Active {
                    abandoned: Some(since),
                    ..
                } => now >= *since + self.timings.link_grace,
                _ => false,
            })
            .map(|(id, _)| *id)
            .collect();
        for character in expired {
            tracing::info!(%character, "unloading a character without a gateway");
            self.leave(character, now);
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
        let mut affected = 0;
        for stay in self.stays.values_mut() {
            let Phase::Active {
                map,
                entity,
                abandoned,
            } = &mut stay.phase
            else {
                continue;
            };
            let Some(player) = self.maps[*map].player_mut(*entity) else {
                continue;
            };
            if player.session.as_ref().is_some_and(|s| s.link.id == link) {
                player.session = None;
                *abandoned = Some(now);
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
                let saveable = matches!(s.phase, Phase::Active { .. } | Phase::Leaving(_));
                saveable && !s.saving.in_flight && now >= s.saving.due
            })
            .map(|(id, _)| *id)
            .collect();
        for character in due {
            self.start_save(character);
        }
    }

    /// Submits a save of the current state unless one is under way.
    fn start_save(&mut self, character: Uuid) {
        let Some(stay) = self.stays.get_mut(&character) else {
            return;
        };
        if stay.saving.in_flight {
            return;
        }
        let save = match &mut stay.phase {
            Phase::Active { map, entity, .. } => {
                let state = &self.maps[*map];
                let Some(player) = state.player(*entity) else {
                    return;
                };
                snapshot(&player.character, stay.epoch, state)
            }
            Phase::Leaving(leaving) => {
                leaving.submitted = true;
                leaving.save.clone()
            }
            Phase::Loading { .. } | Phase::Waiting { .. } => return,
        };
        stay.saving.in_flight = true;
        let instance = stay.instance;
        self.submit(Job::Save { instance, save });
    }

    fn saved(
        &mut self,
        instance: u64,
        character: Uuid,
        result: Result<(), StoreError>,
        now: Instant,
    ) {
        let Some(stay) = self
            .stays
            .get_mut(&character)
            .filter(|s| s.instance == instance)
        else {
            return;
        };
        stay.saving.in_flight = false;
        match result {
            Ok(()) => {
                stay.saving.failures = 0;
                stay.saving.due = now + self.timings.save_interval;
                match &stay.phase {
                    Phase::Leaving(leaving) if leaving.submitted => self.left(character),
                    // That was a periodic save from before it left.
                    Phase::Leaving(_) => self.start_save(character),
                    _ => {}
                }
            }
            Err(StoreError::NotOwner | StoreError::NotFound) => {
                tracing::warn!(%character, epoch = stay.epoch, "save rejected: no longer the owner; unloading");
                self.discard(character, DropReason::NotOwner);
            }
            Err(error) => {
                let delay =
                    (RETRY_FIRST * 2u32.pow(stay.saving.failures.min(8))).min(RETRY_LONGEST);
                stay.saving.failures = stay.saving.failures.saturating_add(1);
                stay.saving.due = now + delay;
                tracing::warn!(%character, %error, attempt = stay.saving.failures, "save failed; trying again");
            }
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
        let characters: Vec<Uuid> = self.stays.keys().copied().collect();
        for character in characters {
            let Some(stay) = self.stays.get_mut(&character) else {
                continue;
            };
            if let Phase::Loading { replies } = &mut stay.phase {
                for reply in std::mem::take(replies) {
                    let _ = reply.send(Err(AdmitError::ShuttingDown));
                }
                self.stays.remove(&character);
                continue;
            }
            let session = self.leave(character, now);
            if let Some(Phase::Leaving(leaving)) =
                self.stays.get_mut(&character).map(|s| &mut s.phase)
            {
                leaving.farewell = leaving.farewell.take().or(session);
            }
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

fn snapshot(character: &Character, epoch: i64, map: &MapState) -> CharacterSave {
    CharacterSave {
        character: character.id,
        epoch,
        map_key: map.key.clone(),
        position: character.position,
        yaw: character.yaw,
        hp: character.hp,
    }
}
