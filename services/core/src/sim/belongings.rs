//! What this core knows of the items and the gold of a character, and the queue
//! of requests about them. The keeper has and writes the originals; here is a
//! copy, to show and to work out attributes with. Requests of one character are
//! asked one at a time, in the order they came.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use keeping::{Act, Ask, Change, Standing, LAYOUT};
use protocol::{ItemId, ItemRequest, ItemView, ShopRequest};
use rules::{Inventory, Item, RuleError};
use uuid::Uuid;

use super::map::item_view;
use super::stories::Recount;
use super::story_state::Order;

/// Requests that may wait while an earlier one is being answered.
pub const MAX_WAITING: usize = 8;

#[derive(Debug, Clone)]
pub(super) enum Kind {
    Item {
        req: u32,
        op: ItemRequest,
    },
    Shop {
        req: u32,
        op: ShopRequest,
    },
    /// Earned by a kill, not requested by anybody.
    Gold {
        amount: u32,
    },
    /// What a run of a story waits for.
    Story {
        order: Arc<Order>,
    },
    /// The rest is about trades. `deal` is the one that there was when the request
    /// arrived; it must not go into a later one.
    Invite {
        partner: Uuid,
    },
    Accept {
        deal: u64,
    },
    Offer {
        deal: u64,
        items: Vec<Uuid>,
        gold: u64,
    },
    Confirm {
        deal: u64,
        version: u32,
    },
}

#[derive(Debug, Clone)]
pub(super) struct Request {
    pub kind: Kind,
    /// False if the session that asked is gone, or has been told something.
    pub answer: bool,
}

impl Request {
    pub fn new(kind: Kind) -> Self {
        Self { kind, answer: true }
    }

    /// Whether a client asked for it. What the character has earned is not
    /// lost with a session.
    pub fn is_requested(&self) -> bool {
        !matches!(self.kind, Kind::Gold { .. } | Kind::Story { .. })
    }
}

#[derive(Debug, Clone)]
pub(super) struct Assets {
    pub inventory: Inventory,
    pub gold: u64,
}

impl Assets {
    /// Fails if it contradicts itself.
    pub fn of(items: impl IntoIterator<Item = Item>, gold: u64) -> Result<Self, RuleError> {
        Ok(Self {
            inventory: Inventory::restore(LAYOUT, items)?,
            gold,
        })
    }

    fn with(&self, change: Change) -> Result<Self, RuleError> {
        let new: HashSet<Uuid> = change.removed.into_iter().collect();
        let upserts: Vec<Item> = change.upserts.into_iter().map(Item::from).collect();
        let kept = self.inventory.items().filter(|item| {
            !new.contains(&item.id) && !upserts.iter().any(|changed| changed.id == item.id)
        });
        let kept: Vec<Item> = kept.cloned().collect();
        Self::of(kept.into_iter().chain(upserts), change.gold)
    }
}

/// What the keeper was asked and has not answered.
#[derive(Debug)]
pub(super) struct Running {
    /// Repeated as it is until it is answered.
    pub ask: Ask,
    pub request: Request,
    /// The consumable that is used up by it.
    pub used: Option<ItemId>,
    /// The ticks at which it was asked for the first time, and last.
    pub asked: u32,
    pub sent: u32,
    /// What a story may see only after the exchange that it waits for: what has
    /// changed by that, and what for other reasons.
    pub by_story: Vec<Recount>,
    pub others: Vec<Recount>,
}

#[derive(Debug)]
pub struct Belongings {
    pub(super) assets: Assets,
    /// [`Standing::rev`] of `assets`.
    pub(super) rev: u64,
    /// The keeper was asked for everything at this tick and has not answered.
    pub(super) syncing: Option<u32>,
    pub(super) running: Option<Running>,
    pub(super) waiting: VecDeque<Request>,
    /// The keeper has not answered for a long time. Nothing new is accepted.
    pub(super) is_stuck: bool,
}

impl Belongings {
    /// Fails if it contradicts itself.
    pub fn new(standing: Standing) -> Result<Self, RuleError> {
        let items = standing.items.into_iter().map(Item::from);
        Ok(Self::with(Assets::of(items, standing.gold)?, standing.rev))
    }

    pub(super) fn with(assets: Assets, rev: u64) -> Self {
        Self {
            assets,
            rev,
            syncing: None,
            running: None,
            waiting: VecDeque::new(),
            is_stuck: false,
        }
    }

    pub fn inventory(&self) -> &Inventory {
        &self.assets.inventory
    }

    pub fn gold(&self) -> u64 {
        self.assets.gold
    }

    /// What a change makes of the assets. `Ok(None)`: they have it already. An
    /// error: something in between is missing.
    pub(super) fn after(&self, change: Change) -> Result<Option<Assets>, ()> {
        if change.rev <= self.rev {
            return Ok(None);
        }
        if change.rev != self.rev + 1 {
            return Err(());
        }
        self.assets.with(change).map(Some).map_err(|_| ())
    }

    /// The number of the state that the exchange of a story is writing.
    pub(super) fn exchange_in_flight(&self) -> Option<i64> {
        match &self.running.as_ref()?.ask.act {
            Act::Exchange(exchange) => Some(exchange.progress.rev),
            _ => None,
        }
    }

    /// Lets a request of a client wait for its turn. False if too many do.
    pub(super) fn enqueue(&mut self, kind: Kind) -> bool {
        let requested = self.waiting.iter().filter(|r| r.is_requested()).count();
        let accepted = requested < MAX_WAITING && !self.is_stuck;
        if accepted {
            self.waiting.push_back(Request::new(kind));
        }
        accepted
    }

    /// Lets earned gold wait to be written, together with what already does.
    pub(super) fn earn(&mut self, earned: u32) {
        for request in &mut self.waiting {
            if let Kind::Gold { amount } = &mut request.kind {
                *amount = amount.saturating_add(earned);
                return;
            }
        }
        let gold = Kind::Gold { amount: earned };
        self.waiting.push_back(Request::new(gold));
    }

    /// Gold that the keeper was not asked to write yet.
    pub(super) fn take_earned(&mut self) -> Vec<u32> {
        let waiting = std::mem::take(&mut self.waiting).into_iter();
        let gold = waiting.filter_map(|request| match request.kind {
            Kind::Gold { amount } => Some(amount),
            _ => None,
        });
        gold.collect()
    }

    /// Forgets waiting requests and the asker of the running one, for a new
    /// session.
    pub(super) fn start_session(&mut self) {
        if let Some(running) = &mut self.running {
            running.request.answer = false;
        }
        self.waiting.retain(|r| !r.is_requested());
    }
}

/// What a client has to be told when one inventory replaces another: items
/// that are new or different, and ids that are gone.
pub(super) fn differences(old: &Inventory, new: &Inventory) -> (Vec<ItemView>, Vec<Uuid>) {
    let before: HashMap<Uuid, &Item> = old.items().map(|i| (i.id, i)).collect();
    let after: HashSet<Uuid> = new.items().map(|i| i.id).collect();
    let changed = new
        .items()
        .filter(|item| before.get(&item.id) != Some(item))
        .map(item_view)
        .collect();
    let removed = old.items().map(|i| i.id).filter(|id| !after.contains(id));
    (changed, removed.collect())
}
