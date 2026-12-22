//! Item operations of characters. Each is checked by the `rules` crate,
//! written to the database, and only after the commit applied in memory and
//! announced. One at a time per character, in the order of the requests; so
//! the inventory in memory always equals the committed rows.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use gamedata::{GameData, ItemKind};
use protocol::{
    ActionError, ActionKind, EntityId, GameEvent, GameRequest, ItemError, ItemRequest, ServerMsg,
    EQUIP_SLOT_WEAPON,
};
use rpc::core::DropReason;
use rules::{Change, Inventory, Item, Layout, Operation, Place, RuleError};
use uuid::Uuid;

use super::map::{item_view, weapon, MapState};
use super::{Phase, Sim};
use crate::persistence::{Job, PickedDrop};
use crate::store::{ItemWrite, StoreError};

/// Requests that may wait while an earlier one is being written.
pub const MAX_WAITING: usize = 8;

pub const LAYOUT: Layout = Layout {
    bag_slots: protocol::BAG_SLOTS,
    equipment_slots: 1,
};

const RETRY_FIRST: Duration = Duration::from_millis(500);
const RETRY_LONGEST: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy)]
enum Request {
    /// `answer` is false if the session that asked is gone.
    Item {
        req: u32,
        op: Operation,
        answer: bool,
    },
    PickUp {
        drop: PickedDrop,
        answer: bool,
    },
}

#[derive(Debug)]
struct Running {
    request: Request,
    changes: Vec<Change>,
    /// Set if the outcome of the write is unknown: the stored items are read
    /// again until that works, and decide.
    check: Option<Check>,
    /// The database knows the drop: it has been an item before, even if that
    /// was destroyed since.
    used_up: bool,
}

#[derive(Debug)]
struct Check {
    due: Instant,
    in_flight: bool,
    failures: u32,
}

/// The inventory of a character and the operations on it.
#[derive(Debug)]
pub struct CharacterItems {
    inventory: Inventory,
    running: Option<Running>,
    waiting: VecDeque<Request>,
}

impl CharacterItems {
    /// Fails if the stored items contradict each other.
    pub fn new(items: Vec<Item>) -> Result<Self, RuleError> {
        Ok(Self {
            inventory: Inventory::restore(LAYOUT, items)?,
            running: None,
            waiting: VecDeque::new(),
        })
    }

    pub fn inventory(&self) -> &Inventory {
        &self.inventory
    }

    /// Forgets waiting requests and the asker of the running one, for a new
    /// session. Returns drops that are no longer being picked up.
    pub fn start_session(&mut self) -> Vec<PickedDrop> {
        if let Some(Running {
            request: Request::Item { answer, .. } | Request::PickUp { answer, .. },
            ..
        }) = &mut self.running
        {
            *answer = false;
        }
        self.waiting.drain(..).filter_map(picked).collect()
    }

    /// The character leaves the map. Returns the drops that become available
    /// again. The one of a write that is still under way is not among them:
    /// its fate is decided by the result of the write.
    pub fn abandon(&mut self) -> Vec<PickedDrop> {
        let mut freed = self.start_session();
        if let Some(running) = self.running.take() {
            if running.check.is_some() {
                freed.extend(picked(running.request));
            }
        }
        freed
    }
}

fn picked(request: Request) -> Option<PickedDrop> {
    match request {
        Request::PickUp { drop, .. } => Some(drop),
        Request::Item { .. } => None,
    }
}

/// In which equipment slot an item goes, according to the game data.
fn equipment_slot(data: &GameData, template: &str) -> Option<u16> {
    match data.items.get(template)?.kind {
        ItemKind::Weapon => Some(EQUIP_SLOT_WEAPON),
        ItemKind::Material => None,
    }
}

fn operation(request: ItemRequest) -> Operation {
    match request {
        ItemRequest::MoveInBag { item, to_slot } => Operation::MoveInBag { item, to_slot },
        ItemRequest::Equip { item } => Operation::Equip { item },
        ItemRequest::Unequip { item } => Operation::Unequip { item },
        ItemRequest::Destroy { item } => Operation::Destroy { item },
    }
}

fn item_error(error: RuleError) -> ItemError {
    match error {
        RuleError::NoSuchItem => ItemError::NoSuchItem,
        RuleError::InvalidSlot => ItemError::InvalidSlot,
        RuleError::NotEquippable => ItemError::NotEquippable,
        RuleError::WrongLocation => ItemError::WrongLocation,
        RuleError::BagFull => ItemError::BagFull,
        RuleError::Inconsistent => ItemError::Failed,
    }
}

/// How an operation ended.
enum Outcome {
    Done,
    Refused(ItemError),
}

impl Sim {
    /// The committed items of a character on the map.
    pub fn inventory(&self, character: Uuid) -> Option<&Inventory> {
        let Phase::Active { map, entity, .. } = self.stays.get(&character)?.phase else {
            return None;
        };
        Some(self.maps[map].player(entity)?.character.items.inventory())
    }

    /// Handles a request of the session attached to a player.
    pub(super) fn request(
        &mut self,
        character: Uuid,
        map: usize,
        entity: EntityId,
        request: GameRequest,
    ) {
        let state = &mut self.maps[map];
        let (action, result) = match request {
            GameRequest::StartAttack { target } => {
                (ActionKind::StartAttack, state.start_attack(entity, target))
            }
            GameRequest::StopAttack => {
                state.stop_attack(entity);
                return;
            }
            GameRequest::UseSkill { skill, target } => (
                ActionKind::UseSkill,
                state.use_skill(entity, &skill, target),
            ),
            GameRequest::Respawn => (ActionKind::Respawn, state.respawn_player(entity)),
            GameRequest::PickUp { drop } => {
                let reserved = state
                    .reserve_drop(entity, drop)
                    .map(|drop| PickedDrop { map, ..drop });
                let queued = reserved.and_then(|drop| {
                    if self.enqueue(map, entity, Request::PickUp { drop, answer: true }) {
                        return Ok(());
                    }
                    self.maps[map].free_drop(drop);
                    Err(ActionError::Busy)
                });
                self.run_items(character);
                (ActionKind::PickUp, queued)
            }
            GameRequest::Item { req, op } => {
                if self.enqueue(
                    map,
                    entity,
                    Request::Item {
                        req,
                        op: operation(op),
                        answer: true,
                    },
                ) {
                    self.run_items(character);
                } else {
                    send(
                        &self.maps[map],
                        entity,
                        GameEvent::ItemResult {
                            req,
                            result: Err(ItemError::Busy),
                        },
                    );
                }
                return;
            }
        };
        if let Err(reason) = result {
            send(
                &self.maps[map],
                entity,
                GameEvent::ActionRejected { action, reason },
            );
        }
    }

    /// False if too many requests are waiting already.
    fn enqueue(&mut self, map: usize, entity: EntityId, request: Request) -> bool {
        let Some(player) = self.maps[map].player_mut(entity) else {
            return false;
        };
        let items = &mut player.character.items;
        let accepted = items.waiting.len() < MAX_WAITING;
        if accepted {
            items.waiting.push_back(request);
        }
        accepted
    }

    /// Starts waiting operations until one has to be written.
    fn run_items(&mut self, character: Uuid) {
        let Some(stay) = self.stays.get(&character) else {
            return;
        };
        let (instance, epoch) = (stay.instance, stay.epoch);
        let Phase::Active { map, entity, .. } = stay.phase else {
            return;
        };
        loop {
            let data = self.data.clone();
            let state = &mut self.maps[map];
            let Some(player) = state.player_mut(entity) else {
                return;
            };
            let items = &mut player.character.items;
            if items.running.is_some() {
                return;
            }
            let Some(request) = items.waiting.pop_front() else {
                return;
            };
            let planned = match request {
                Request::Item { op, .. } => items.inventory.plan(op, |t| equipment_slot(&data, t)),
                Request::PickUp { drop, .. } if items.inventory.get(drop.drop_id).is_some() => {
                    // An earlier pick-up did succeed, though its answer was
                    // lost.
                    state.take_drop(drop);
                    Err(RuleError::NoSuchItem)
                }
                Request::PickUp { drop, .. } => {
                    let template = state.drop_template(drop).map(str::to_owned);
                    let player = state.player(entity);
                    template.zip(player).ok_or(RuleError::NoSuchItem).and_then(
                        |(template, player)| {
                            let inventory = &player.character.items.inventory;
                            Ok(vec![inventory.plan_mint(drop.drop_id, &template)?])
                        },
                    )
                }
            };
            match planned {
                Err(error) => {
                    self.finish(map, entity, request, Outcome::Refused(item_error(error)))
                }
                Ok(changes) if changes.is_empty() => {
                    self.finish(map, entity, request, Outcome::Done)
                }
                Ok(changes) => {
                    if let Some(player) = self.maps[map].player_mut(entity) {
                        player.character.items.running = Some(Running {
                            request,
                            changes: changes.clone(),
                            check: None,
                            used_up: false,
                        });
                    }
                    let write = ItemWrite {
                        character,
                        epoch,
                        changes,
                    };
                    self.submit(Job::WriteItems {
                        instance,
                        write,
                        drop: picked(request),
                    });
                    return;
                }
            }
        }
    }

    pub(super) fn items_written(
        &mut self,
        instance: u64,
        character: Uuid,
        drop: Option<PickedDrop>,
        result: Result<(), StoreError>,
        now: Instant,
    ) {
        let active = self
            .stays
            .get(&character)
            .filter(|s| s.instance == instance)
            .and_then(|s| match s.phase {
                Phase::Active { map, entity, .. } => Some((map, entity)),
                _ => None,
            });
        let running = active.and_then(|(map, entity)| {
            let items = &mut self.maps[map].player_mut(entity)?.character.items;
            Some((map, entity, items.running.take()?))
        });
        let Some((map, entity, mut running)) = running else {
            // The character has left meanwhile; only the drop is still here.
            // If the outcome is unknown the drop stays: should it be an item
            // already, picking it up again is refused by the database.
            if let Some(drop) = drop {
                match result {
                    Ok(()) | Err(StoreError::AlreadyMinted) => self.maps[drop.map].take_drop(drop),
                    Err(_) => self.maps[drop.map].free_drop(drop),
                }
            }
            return;
        };
        match result {
            Ok(()) => {
                let applied = self.maps[map]
                    .player_mut(entity)
                    .is_some_and(|p| p.character.items.inventory.apply(&running.changes).is_ok());
                if applied {
                    self.announce(map, entity, &running.changes);
                    self.finish(map, entity, running.request, Outcome::Done);
                    self.run_items(character);
                    return;
                }
                tracing::error!(%character, "committed item changes do not fit; reading the items again");
            }
            Err(StoreError::Unavailable(error)) => {
                tracing::warn!(%character, %error, "item operation failed");
                self.finish(
                    map,
                    entity,
                    running.request,
                    Outcome::Refused(ItemError::Failed),
                );
                self.run_items(character);
                return;
            }
            Err(StoreError::NotOwner | StoreError::NotFound) => {
                tracing::warn!(%character, "item operation rejected: no longer the owner; unloading");
                if let Some(drop) = drop {
                    self.maps[map].free_drop(drop);
                }
                self.discard(character, DropReason::NotOwner);
                return;
            }
            Err(error @ (StoreError::AlreadyMinted | StoreError::Uncertain(_))) => {
                running.used_up = matches!(error, StoreError::AlreadyMinted);
                tracing::warn!(%character, %error, "reading the items again");
            }
        }
        running.check = Some(Check {
            due: now,
            in_flight: false,
            failures: 0,
        });
        if let Some(player) = self.maps[map].player_mut(entity) {
            player.character.items.running = Some(running);
        }
        self.start_item_checks(now);
    }

    /// Reads the stored items of characters with an operation of unknown
    /// outcome.
    pub(super) fn start_item_checks(&mut self, now: Instant) {
        let mut jobs = Vec::new();
        for (character, stay) in &self.stays {
            let Phase::Active { map, entity, .. } = stay.phase else {
                continue;
            };
            let Some(player) = self.maps[map].player_mut(entity) else {
                continue;
            };
            let check = player
                .character
                .items
                .running
                .as_mut()
                .and_then(|r| r.check.as_mut());
            if let Some(check) = check.filter(|c| !c.in_flight && now >= c.due) {
                check.in_flight = true;
                jobs.push(Job::LoadItems {
                    instance: stay.instance,
                    character: *character,
                    epoch: stay.epoch,
                });
            }
        }
        for job in jobs {
            self.submit(job);
        }
    }

    pub(super) fn items_loaded(
        &mut self,
        instance: u64,
        character: Uuid,
        result: Result<Vec<Item>, StoreError>,
        now: Instant,
    ) {
        let Some(stay) = self
            .stays
            .get(&character)
            .filter(|s| s.instance == instance)
        else {
            return;
        };
        let Phase::Active { map, entity, .. } = stay.phase else {
            return;
        };
        let Some(player) = self.maps[map].player_mut(entity) else {
            return;
        };
        let items = &mut player.character.items;
        let Some(check) = items.running.as_mut().and_then(|r| r.check.as_mut()) else {
            return;
        };
        let stored = match result {
            Ok(stored) => Inventory::restore(LAYOUT, stored).map_err(|e| e.to_string()),
            Err(StoreError::NotOwner | StoreError::NotFound) => {
                self.discard(character, DropReason::NotOwner);
                return;
            }
            Err(error) => Err(error.to_string()),
        };
        let stored = match stored {
            Ok(stored) => stored,
            Err(error) => {
                let delay = (RETRY_FIRST * 2u32.pow(check.failures.min(8))).min(RETRY_LONGEST);
                *check = Check {
                    due: now + delay,
                    in_flight: false,
                    failures: check.failures.saturating_add(1),
                };
                tracing::warn!(%character, %error, "could not read the items; trying again");
                return;
            }
        };
        let Some(running) = items.running.take() else {
            return;
        };
        let happened = running
            .changes
            .iter()
            .all(|c| stored.get(c.item).map(|i| i.place) == c.to);
        let difference = differences(&items.inventory, &stored);
        items.inventory = stored;
        if !difference.is_empty() {
            self.announce(map, entity, &difference);
        }
        let outcome = match running.request {
            _ if happened => Outcome::Done,
            Request::PickUp { drop, .. } if running.used_up => {
                self.maps[map].take_drop(drop);
                Outcome::Refused(ItemError::NoSuchItem)
            }
            _ => Outcome::Refused(ItemError::Failed),
        };
        self.finish(map, entity, running.request, outcome);
        self.run_items(character);
    }

    /// Tells the player (and those who see it) about changes that are
    /// committed and applied.
    fn announce(&mut self, map: usize, entity: EntityId, changes: &[Change]) {
        let state = &mut self.maps[map];
        let Some(player) = state.player(entity) else {
            return;
        };
        let inventory = player.character.items.inventory();
        let upserts = changes
            .iter()
            .filter_map(|c| inventory.get(c.item))
            .map(item_view)
            .collect();
        let removed = changes
            .iter()
            .filter(|c| c.to.is_none())
            .map(|c| c.item)
            .collect();
        send(
            state,
            entity,
            GameEvent::InventoryChanged { upserts, removed },
        );
        let worn = |place: Option<Place>| matches!(place, Some(Place::Equipped(_)));
        if changes.iter().any(|c| worn(c.from) || worn(c.to)) {
            send(
                state,
                entity,
                GameEvent::Stats(state.stats(&player.character)),
            );
            let weapon = weapon(&player.character);
            state.broadcast_to_others(entity, GameEvent::Appearance { id: entity, weapon });
        }
    }

    /// Answers a request and settles the drop it was about.
    fn finish(&mut self, map: usize, entity: EntityId, request: Request, outcome: Outcome) {
        let state = &mut self.maps[map];
        let (event, answer) = match (request, outcome) {
            (Request::Item { req, answer, .. }, Outcome::Done) => (
                GameEvent::ItemResult {
                    req,
                    result: Ok(()),
                },
                answer,
            ),
            (Request::Item { req, answer, .. }, Outcome::Refused(error)) => (
                GameEvent::ItemResult {
                    req,
                    result: Err(error),
                },
                answer,
            ),
            (Request::PickUp { drop, .. }, Outcome::Done) => {
                state.take_drop(drop);
                return;
            }
            (Request::PickUp { drop, answer }, Outcome::Refused(error)) => {
                state.free_drop(drop);
                let reason = match error {
                    ItemError::BagFull => ActionError::BagFull,
                    ItemError::NoSuchItem => ActionError::InvalidTarget,
                    _ => ActionError::Busy,
                };
                (
                    GameEvent::ActionRejected {
                        action: ActionKind::PickUp,
                        reason,
                    },
                    answer,
                )
            }
        };
        if answer {
            send(state, entity, event);
        }
    }
}

/// The changes that turn one inventory into another.
fn differences(old: &Inventory, new: &Inventory) -> Vec<Change> {
    let before: HashMap<Uuid, &Item> = old.items().map(|i| (i.id, i)).collect();
    let after: HashSet<Uuid> = new.items().map(|i| i.id).collect();
    let change = |item: &Item, from, to| Change {
        item: item.id,
        template: item.template.clone(),
        from,
        to,
        reason: rules::Reason::Rearrange,
    };
    let moved = new.items().filter_map(|item| {
        let from = before.get(&item.id).map(|i| i.place);
        (from != Some(item.place)).then(|| change(item, from, Some(item.place)))
    });
    let removed = old
        .items()
        .filter(|i| !after.contains(&i.id))
        .map(|i| change(i, Some(i.place), None));
    moved.chain(removed).collect()
}

fn send(map: &MapState, entity: EntityId, event: GameEvent) {
    if let Some(player) = map.player(entity) {
        player.send(&ServerMsg::Game(event));
    }
}
