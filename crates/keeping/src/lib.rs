//! What the cores and the keeper of items and gold say to each other, and the
//! few things both have to agree on. The rules themselves are in `rules`, what
//! the keeper does with a message is in `services/keeper`.
//!
//! A line between a core and the keeper carries [`ToKeeper`] and [`FromKeeper`]
//! in order. Whatever was on its way when a line breaks may be lost; both sides
//! are built for that: the core enters its characters again ([`ToKeeper::Enter`]
//! brings everything up to date) and repeats what was not answered, which the
//! keeper does once only.

pub mod stories;

use gamedata::{GameData, ItemDef};
use protocol::{
    ActionError, ItemError, ItemId, ItemRequest, ShopError, TradeClosed, TradeError, TradeView,
};
use rules::{Item, Layout, Place, TemplateRules};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub use stories::{Progress, StoredStories};

/// What the database can store.
pub const MAX_GOLD: u64 = i64::MAX as u64;

/// Most units in one purchase.
pub const MAX_UNITS: u16 = 99;

pub const LAYOUT: Layout = Layout {
    bag_slots: protocol::BAG_SLOTS,
    equipment_slots: protocol::EQUIP_SLOTS,
};

pub fn template_rules(data: &GameData, template: ItemId) -> TemplateRules {
    let item = data.items.get(template);
    TemplateRules {
        equipment_slot: item.and_then(|i| i.kind.equip_slot()),
        max_stack: item.map_or(1, |i| i.max_stack),
    }
}

/// What a shop pays for one unit.
pub fn sale_price(item: &ItemDef, sell_ratio: f32) -> u32 {
    ((item.value as f32 * sell_ratio).floor() as u32).max(1)
}

/// An item as it goes over a line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ItemState {
    id: Uuid,
    template: ItemId,
    equipped: bool,
    slot: u16,
    quantity: u16,
}

impl From<&Item> for ItemState {
    fn from(item: &Item) -> Self {
        let (equipped, slot) = match item.place {
            Place::Bag(slot) => (false, slot),
            Place::Equipped(slot) => (true, slot),
        };
        Self {
            id: item.id,
            template: item.template,
            equipped,
            slot,
            quantity: item.quantity,
        }
    }
}

impl From<ItemState> for Item {
    fn from(item: ItemState) -> Self {
        let place = if item.equipped {
            Place::Equipped(item.slot)
        } else {
            Place::Bag(item.slot)
        };
        Self {
            id: item.id,
            template: item.template,
            place,
            quantity: item.quantity,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ToKeeper {
    /// All characters that this core has, with their epochs. The first message
    /// on a new line: whoever else the keeper has for this core is gone.
    Present(Vec<(Uuid, i64)>),
    /// This core owns the character now, or wants to know again what it has.
    /// Answered with [`FromKeeper::Entered`].
    Enter {
        character: Uuid,
        epoch: i64,
        /// It comes from the character selection or another map, not over a
        /// border of areas: a trade it had is over.
        fresh: bool,
    },
    /// The character has left the game. Its belongings need not be kept in
    /// memory any more.
    Leave { character: Uuid, epoch: i64 },
    /// Answered with [`FromKeeper::Answer`].
    Ask(Ask),
    /// Something has happened that ends a trade, or an invitation. Nothing if it
    /// is over already.
    End {
        character: Uuid,
        epoch: i64,
        deal: u64,
        /// What the character is told, if anything, and what the other one is.
        own: Option<TradeClosed>,
        others: TradeClosed,
    },
}

/// Something to be done with what a character has: at most once, however often
/// it is asked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ask {
    /// The same whenever it is repeated. It marks every audit row.
    pub id: Uuid,
    pub character: Uuid,
    /// At which the asking core owns the character. Looting needs no owner: see
    /// [`Act::Loot`].
    pub epoch: i64,
    pub act: Act,
    /// The player was told that it failed: if it has not been done yet, it must
    /// never be.
    pub withdrawn: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Act {
    Item(ItemRequest),
    /// A drop becomes an item; the id of the request is that of the drop. The
    /// core that has the drop asks, whoever owns the character: that core alone
    /// can give it away, and only once.
    Loot {
        item: ItemId,
    },
    Earn {
        gold: u32,
    },
    Buy {
        item: ItemId,
        quantity: u16,
    },
    Sell {
        item: Uuid,
        quantity: u16,
    },
    Exchange(Box<Exchange>),
    /// To trade with somebody. The core has checked that they are close.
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
    /// The second confirmation of a version swaps the offers.
    Confirm {
        deal: u64,
        version: u32,
    },
}

/// What a story takes and gives, with everything it remembers of it: written
/// together or not at all.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Exchange {
    /// [`Standing::rev`] of the belongings that `progress` was worked out with.
    pub seen: u64,
    pub take: Vec<(ItemId, u16)>,
    pub take_gold: u32,
    pub give: Vec<(ItemId, u16)>,
    pub give_gold: u32,
    pub progress: Progress,
}

/// Why nothing was done.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Refusal {
    Item(ItemError),
    Loot(ActionError),
    Shop(ShopError),
    Trade(TradeError),
    /// Something is missing, or there is no room.
    Story,
    /// An exchange was worked out with belongings that have changed since.
    Stale,
    /// Another core owns the character, or this one at another epoch.
    NotOwner,
    /// It could not be written, or was withdrawn.
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum FromKeeper {
    Entered {
        character: Uuid,
        epoch: i64,
        result: Result<Standing, EnterError>,
    },
    /// Sent when what was asked is committed, or will not be done.
    Answer {
        id: Uuid,
        character: Uuid,
        epoch: i64,
        result: Result<(), Refusal>,
        /// What it changed, if the asking core owns the character.
        change: Option<Change>,
        /// It was answered before, or done before the keeper started: `change` is
        /// missing.
        repeated: bool,
    },
    /// Something else than a request of this core has changed what a character
    /// of this core has: loot from another area, or a trade.
    Changed {
        character: Uuid,
        change: Change,
    },
    Trade {
        character: Uuid,
        news: TradeNews,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EnterError {
    NotFound,
    NotOwner,
    /// It may work when it is tried again.
    Unavailable,
    /// What is stored contradicts itself.
    Broken,
}

/// Everything a character has.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Standing {
    /// Increases by one with every [`Change`], and never decreases, not even
    /// when the keeper starts again.
    pub rev: u64,
    pub items: Vec<ItemState>,
    pub gold: u64,
    pub deal: Option<Deal>,
    /// How the last one ended, if the keeper remembers.
    pub closed: Option<(u64, Option<TradeClosed>)>,
}

/// What has changed since the state before.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Change {
    /// The state this leads to; it fits only the one before.
    pub rev: u64,
    pub upserts: Vec<ItemState>,
    pub removed: Vec<Uuid>,
    /// All it has now.
    pub gold: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum TradeNews {
    /// It has begun, or is another now.
    Is(Deal),
    Closed {
        deal: u64,
        reason: Option<TradeClosed>,
    },
}

/// An invitation or an open trade, as one of the two sees it. A character has
/// one at most.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Deal {
    /// Increases from one to the next, also when the keeper starts again.
    pub id: u64,
    pub partner: Uuid,
    pub name: String,
    pub stage: Stage,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Stage {
    /// Waiting for the partner to accept.
    Inviting,
    /// Invited by the partner.
    Invited,
    Open(TradeView),
}
