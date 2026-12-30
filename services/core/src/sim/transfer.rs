//! Taking a character through a portal to another map, which may be on
//! another core (docs/architecture.md, section 15).
//!
//! ```text
//!  Draining ─nothing pending─▶ Saving ─saved─▶ Calling ─moved─▶ gone, Transferred
//!      └── took too long ──┬── failed ──┘         │ └─ lost ─▶ gone, Dropped
//!                          ▼                      │ no answer
//!                      unfrozen ◀── still ours ── Checking ── not ours ─▶ gone, Dropped
//! ```
//!
//! The character is frozen all the time. Until world has moved it, this core
//! owns it and nothing has changed; afterwards this core cannot write to it
//! any more. So whatever is lost on the way, the character is in one place.

use std::time::Instant;

use protocol::{LogoutCancel, MapId, TradeClosed};
use rpc::core::DropReason;
use uuid::Uuid;

use super::fixtures::PortalEntry;
use super::outbox::Session;
use super::{Phase, Sim};
use crate::persistence::{Job, StayId};
use crate::store::StoreError;
use crate::world::{TransferCall, TransferOutcome};

pub(super) struct Transfer {
    target_map: MapId,
    target: [f32; 2],
    step: Step,
}

enum Step {
    /// Waiting for pending operations on items and gold.
    Draining { give_up: Instant },
    /// `submitted` is false while an earlier save is still under way.
    Saving { submitted: bool },
    /// World has been asked.
    Calling,
    /// World has not answered; the database is asked who the owner is.
    Checking(Check),
}

/// Repeated reading of something in the database.
#[derive(Debug)]
pub(super) struct Check {
    pub due: Instant,
    pub in_flight: bool,
    pub failures: u32,
}

impl Check {
    pub fn new(now: Instant) -> Self {
        Self {
            due: now,
            in_flight: false,
            failures: 0,
        }
    }

    /// Whether it is time to read (again). If so, it counts as started.
    pub fn start(&mut self, now: Instant) -> bool {
        let start = !self.in_flight && now >= self.due;
        self.in_flight |= start;
        start
    }

    pub fn failed(&mut self, now: Instant) {
        self.due = now + super::retry_delay(self.failures);
        self.in_flight = false;
        self.failures = self.failures.saturating_add(1);
    }
}

/// The client of a character that was admitted again, by the same core, before
/// world had answered: both maps are here.
pub(super) struct Handover {
    pub character: Uuid,
    pub session: Session,
    target_map: MapId,
}

impl Sim {
    fn transfer_mut(&mut self, character: Uuid) -> Option<&mut Transfer> {
        match &mut self.stays.get_mut(&character)?.phase {
            Phase::Active { transfer, .. } => transfer.as_mut(),
            _ => None,
        }
    }

    pub(super) fn is_transferring(&self, character: Uuid) -> bool {
        self.stays.get(&character).is_some_and(|s| {
            matches!(
                s.phase,
                Phase::Active {
                    transfer: Some(_),
                    ..
                }
            )
        })
    }

    /// Starts the transfers of everybody who has just walked into a portal.
    pub(super) fn enter_portals(&mut self, now: Instant) {
        for map in 0..self.maps.len() {
            for entry in std::mem::take(&mut self.maps[map].portal_entries) {
                self.enter_portal(map, entry, now);
            }
        }
    }

    fn enter_portal(&mut self, map: usize, entry: PortalEntry, now: Instant) {
        let state = &mut self.maps[map];
        let Some(player) = state.player(entry.player) else {
            return;
        };
        let character = player.character.id;
        let Some(portal) = state.def.portal.get(entry.portal) else {
            return;
        };
        let Some(Phase::Active { transfer, .. }) =
            self.stays.get_mut(&character).map(|s| &mut s.phase)
        else {
            return;
        };
        *transfer = Some(Transfer {
            target_map: portal.target_map,
            target: portal.target_pos,
            step: Step::Draining {
                give_up: now + self.timings.transfer_patience,
            },
        });
        state.leave_deal(
            entry.player,
            TradeClosed::PartnerLeft,
            Some(TradeClosed::Cancelled),
        );
        state.end_talk(entry.player, None);
        state.lose_followers(entry.player);
        state.cancel_logout(entry.player, LogoutCancel::MapChange);
        state.freeze(entry.player);
        // Goes on at once if nothing is pending.
        self.run(character);
    }

    /// All operations are done: nothing changes any more, so save it.
    pub(super) fn save_for_transfer(&mut self, character: Uuid) {
        let Some(transfer) = self.transfer_mut(character) else {
            return;
        };
        if let Step::Draining { .. } = transfer.step {
            transfer.step = Step::Saving { submitted: false };
            self.submit_transfer_save(character);
        }
    }

    fn submit_transfer_save(&mut self, character: Uuid) {
        let submitted = self.start_save(character);
        if let Some(transfer) = self.transfer_mut(character) {
            transfer.step = Step::Saving { submitted };
        }
    }

    /// A save of a character with a transfer has ended.
    pub(super) fn saved_for_transfer(&mut self, character: Uuid, success: bool) {
        let Some(stay) = self.stays.get_mut(&character) else {
            return;
        };
        let Phase::Active {
            map,
            entity,
            transfer: Some(transfer),
            ..
        } = &mut stay.phase
        else {
            return;
        };
        let Step::Saving { submitted } = transfer.step else {
            return;
        };
        if !submitted {
            return self.submit_transfer_save(character);
        }
        if !success {
            return self.stay_here(character);
        }
        let state = &self.maps[*map];
        let Some(player) = state.player(*entity) else {
            return;
        };
        transfer.step = Step::Calling;
        let call = TransferCall {
            stay: StayId {
                character,
                instance: stay.instance,
            },
            epoch: stay.epoch,
            source_map: state.id,
            source: player.character.position,
            target_map: transfer.target_map,
            target: transfer.target,
        };
        if self.outputs.transfers.send(call).is_err() {
            tracing::error!("the transfer worker is gone");
        }
    }

    /// World has answered, or has not.
    pub(super) fn transferred(&mut self, stay: StayId, outcome: TransferOutcome, now: Instant) {
        let character = stay.character;
        if let Some(handover) = self.handovers.remove(&stay.instance) {
            let Handover {
                session,
                target_map,
                ..
            } = handover;
            match outcome {
                TransferOutcome::Moved {
                    core_grpc_addr,
                    epoch,
                } => session.send_transferred(character, core_grpc_addr, epoch, target_map),
                _ => session.send_dropped(character, DropReason::TransferFailed),
            }
            return;
        }
        if !self.is_current(stay) {
            return;
        }
        let Some(transfer) = self.transfer_mut(character) else {
            return;
        };
        match outcome {
            TransferOutcome::Moved {
                core_grpc_addr,
                epoch,
            } => {
                let target_map = transfer.target_map;
                let map = self.data.maps.label(target_map);
                tracing::info!(%character, %map, epoch, "character transferred");
                if let Some(session) = self.forget(character) {
                    session.send_transferred(character, core_grpc_addr, epoch, target_map);
                }
            }
            TransferOutcome::StillOwner => self.stay_here(character),
            TransferOutcome::Lost => self.discard(character, DropReason::TransferFailed),
            TransferOutcome::Unknown => {
                transfer.step = Step::Checking(Check::new(now));
                self.check_owners(now);
            }
        }
    }

    /// The transfer did not happen: the character is where it was.
    fn stay_here(&mut self, character: Uuid) {
        if let Some(Phase::Active {
            map,
            entity,
            transfer,
            ..
        }) = self.stays.get_mut(&character).map(|s| &mut s.phase)
        {
            tracing::info!(%character, "the character stays on its map");
            *transfer = None;
            self.maps[*map].unfreeze(*entity);
        }
    }

    /// Gives up transfers that cannot even start.
    pub(super) fn expire_transfers(&mut self, now: Instant) {
        let late: Vec<Uuid> = self
            .stays
            .iter()
            .filter(|(_, stay)| match &stay.phase {
                Phase::Active {
                    transfer: Some(transfer),
                    ..
                } => matches!(transfer.step, Step::Draining { give_up } if now >= give_up),
                _ => false,
            })
            .map(|(id, _)| *id)
            .collect();
        for character in late {
            self.stay_here(character);
        }
    }

    pub(super) fn check_owners(&mut self, now: Instant) {
        let mut jobs = Vec::new();
        for (character, stay) in &mut self.stays {
            let Phase::Active {
                transfer:
                    Some(Transfer {
                        step: Step::Checking(check),
                        ..
                    }),
                ..
            } = &mut stay.phase
            else {
                continue;
            };
            if check.start(now) {
                jobs.push(Job::Owns {
                    stay: StayId {
                        character: *character,
                        instance: stay.instance,
                    },
                    epoch: stay.epoch,
                });
            }
        }
        for job in jobs {
            self.submit(job);
        }
    }

    pub(super) fn owner_read(
        &mut self,
        stay: StayId,
        result: Result<bool, StoreError>,
        now: Instant,
    ) {
        let character = stay.character;
        if !self.is_current(stay) {
            return;
        }
        if self.owner_read_for_crossing(character, &result, now) {
            return;
        }
        let Some(Transfer {
            step: Step::Checking(check),
            ..
        }) = self.transfer_mut(character)
        else {
            return;
        };
        match result {
            Ok(true) => self.stay_here(character),
            Ok(false) => self.discard(character, DropReason::TransferFailed),
            Err(error) => {
                tracing::warn!(%character, %error, "could not read the owner; trying again");
                check.failed(now);
            }
        }
    }

    /// The character is admitted again before world has answered. Its client
    /// waits for the answer without it.
    pub(super) fn hand_over(&mut self, character: Uuid) {
        let Some(stay) = self.stays.get_mut(&character) else {
            return;
        };
        let instance = stay.instance;
        let Phase::Active {
            map,
            entity,
            transfer: Some(transfer),
            ..
        } = &mut stay.phase
        else {
            return;
        };
        if !matches!(transfer.step, Step::Calling) {
            return;
        }
        let target_map = transfer.target_map;
        let player = self.maps[*map].player_mut(*entity);
        if let Some(session) = player.and_then(|p| p.session.take()) {
            self.handovers.insert(
                instance,
                Handover {
                    character,
                    session,
                    target_map,
                },
            );
        }
    }
}
