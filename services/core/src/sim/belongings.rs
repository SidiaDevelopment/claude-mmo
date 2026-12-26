//! The items and the gold of a character, and the queue of operations on
//! them. Operations of one character run one at a time, in the order of the
//! requests; so what is in memory always equals the committed rows.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::Instant;

use protocol::{ItemRequest, ItemView, ShopRequest};
use rules::{Inventory, Item, Layout, RuleError};
use uuid::Uuid;

use super::map::item_view;
use super::story_state::Order;
use crate::persistence::PickedDrop;
use crate::store::Possessions;

/// Requests that may wait while an earlier one is being written.
pub const MAX_WAITING: usize = 8;

/// What the database can store.
pub const MAX_GOLD: u64 = i64::MAX as u64;

pub const LAYOUT: Layout = Layout {
    bag_slots: protocol::BAG_SLOTS,
    equipment_slots: protocol::EQUIP_SLOTS,
};

#[derive(Debug, Clone)]
pub(super) enum Kind {
    Item {
        req: u32,
        op: ItemRequest,
    },
    PickUp {
        drop: PickedDrop,
    },
    Shop {
        req: u32,
        op: ShopRequest,
    },
    /// Earned by a kill, not requested by anybody.
    Gold {
        op: Uuid,
        amount: u32,
        failures: u8,
    },
    /// The next two only change the open trade. They wait in the queue so
    /// that they see the outcome of everything requested before. `deal` is
    /// the trade that was open when the request arrived; they must not run
    /// in a later one.
    Offer {
        deal: u64,
        items: Vec<Uuid>,
        gold: u64,
    },
    Confirm {
        deal: u64,
        version: u32,
    },
    /// What a run of a story waits for.
    Story {
        order: Arc<Order>,
    },
    /// One side of a trade that both have confirmed. Never waits.
    Trade,
}

#[derive(Debug, Clone)]
pub(super) struct Request {
    pub kind: Kind,
    /// False if the session that asked is gone.
    pub answer: bool,
}

impl Request {
    pub fn new(kind: Kind) -> Self {
        Self { kind, answer: true }
    }

    /// Whether a client asked for it. What the character has earned is not
    /// lost with a session.
    fn is_requested(&self) -> bool {
        !matches!(self.kind, Kind::Gold { .. } | Kind::Story { .. })
    }

    fn picked(&self) -> Option<PickedDrop> {
        match self.kind {
            Kind::PickUp { drop } => Some(drop),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct Assets {
    pub inventory: Inventory,
    pub gold: u64,
}

impl Assets {
    /// Fails if what is stored contradicts itself.
    pub fn restore(stored: Possessions) -> Result<Self, RuleError> {
        Ok(Self {
            inventory: Inventory::restore(LAYOUT, stored.items)?,
            gold: u64::try_from(stored.gold).map_err(|_| RuleError::Inconsistent)?,
        })
    }
}

/// An operation that is being written.
#[derive(Debug)]
pub(super) struct Running {
    pub op: Uuid,
    pub request: Request,
    /// What the character has if the write succeeds.
    pub after: Assets,
    /// Set if the outcome of the write is unknown: the stored state is read
    /// until that works, and decides.
    pub check: Option<Check>,
    /// An earlier attempt at the same operation had been written already.
    pub repeated: bool,
    /// Of the exchange of a story: the number of the state it writes.
    pub rev: Option<i64>,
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

#[derive(Debug)]
pub struct Belongings {
    pub(super) assets: Assets,
    pub(super) running: Option<Running>,
    pub(super) waiting: VecDeque<Request>,
}

impl Belongings {
    /// Fails if what is stored contradicts itself.
    pub fn new(stored: Possessions) -> Result<Self, RuleError> {
        Ok(Self {
            assets: Assets::restore(stored)?,
            running: None,
            waiting: VecDeque::new(),
        })
    }

    pub fn inventory(&self) -> &Inventory {
        &self.assets.inventory
    }

    pub fn gold(&self) -> u64 {
        self.assets.gold
    }

    pub(super) fn is_idle(&self) -> bool {
        self.running.is_none() && self.waiting.is_empty()
    }

    /// Whether a completed trade is being written.
    pub(super) fn is_trading(&self) -> bool {
        self.running
            .as_ref()
            .is_some_and(|r| matches!(r.request.kind, Kind::Trade))
    }

    /// The number of the state that the exchange of a story is writing.
    pub(super) fn exchange_in_flight(&self) -> Option<i64> {
        self.running.as_ref().and_then(|r| r.rev)
    }

    /// Lets a request of a client wait for its turn. False if too many do.
    pub(super) fn enqueue(&mut self, kind: Kind) -> bool {
        let requested = self.waiting.iter().filter(|r| r.is_requested()).count();
        let accepted = requested < MAX_WAITING;
        if accepted {
            self.waiting.push_back(Request::new(kind));
        }
        accepted
    }

    /// Lets earned gold wait to be written, together with what already does.
    pub(super) fn earn(&mut self, earned: u32) {
        for request in &mut self.waiting {
            if let Kind::Gold { amount, .. } = &mut request.kind {
                *amount = amount.saturating_add(earned);
                return;
            }
        }
        self.waiting.push_back(Request::new(Kind::Gold {
            op: Uuid::new_v4(),
            amount: earned,
            failures: 0,
        }));
    }

    /// Forgets waiting requests and the asker of the running one, for a new
    /// session. Returns drops that are no longer being picked up.
    pub(super) fn start_session(&mut self) -> Vec<PickedDrop> {
        if let Some(running) = &mut self.running {
            running.request.answer = false;
        }
        let freed = self.waiting.iter().filter_map(Request::picked).collect();
        self.waiting.retain(|r| !r.is_requested());
        freed
    }

    /// The character leaves the map. Returns the drops that become available
    /// again. The one of a write that is still under way is not among them:
    /// its fate is decided by the result of the write.
    pub(super) fn abandon(&mut self) -> Vec<PickedDrop> {
        let mut freed = self.start_session();
        if let Some(running) = self.running.take() {
            if running.check.is_some() {
                freed.extend(running.request.picked());
            }
        }
        freed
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
