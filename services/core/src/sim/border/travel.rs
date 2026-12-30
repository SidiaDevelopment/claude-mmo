//! Everything that is known about a player, on its way to another core.
//!
//! What cannot travel is ended: a trade, a conversation, somebody who follows. Nothing is being
//! written for the character at that moment, see [`super::crossing`]; what waits to be written
//! travels.

use std::collections::HashSet;
use std::sync::Arc;

use gamedata::areas::KEEP_AFTER_HANDOVER_SECS;
use gamedata::ids::AreaId;
use protocol::{EntityId, ItemId, ItemRequest, ShopRequest, StoryId, TradeClosed, Vec3, TICK_HZ};
use rules::{Item, Place};
use serde::{Deserialize, Serialize};
use story::NodeId;
use uuid::Uuid;

use super::copies::PATIENCE;
use super::{Ghost, Shape, Vital};
use crate::persistence::PickedDrop;
use crate::sim::belongings::{Assets, Belongings, Kind, Request};
use crate::sim::combat::{BlastState, Fighter};
use crate::sim::grid::GridEntry;
use crate::sim::hints::Hints;
use crate::sim::input::InputQueue;
use crate::sim::loot::Drop;
use crate::sim::map::{Character, MapState, Player};
use crate::sim::offers::Offer;
use crate::sim::outbox::Session;
use crate::sim::story_state::{Order, StoryState};
use crate::sim::wire;
use crate::store::Possessions;

/// Ticks for which what somebody was told elsewhere is remembered. Longer than any packet is on
/// its way.
const REMEMBER: u32 = 40;
/// Whoever has neither dealt nor received damage for so long, and is not chased, fights no more.
const FIGHT_TICKS: u32 = 5 * TICK_HZ;

#[derive(Debug, Serialize, Deserialize)]
struct ItemState {
    id: Uuid,
    template: ItemId,
    equipped: bool,
    slot: u16,
    quantity: u16,
}

impl ItemState {
    fn of(item: &Item) -> Self {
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

    fn item(&self) -> Item {
        let place = if self.equipped {
            Place::Equipped(self.slot)
        } else {
            Place::Bag(self.slot)
        };
        Item {
            id: self.id,
            template: self.template,
            place,
            quantity: self.quantity,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct AssetsState {
    items: Vec<ItemState>,
    gold: u64,
}

impl AssetsState {
    fn of(assets: &Assets) -> Self {
        Self {
            items: assets.inventory.items().map(ItemState::of).collect(),
            gold: assets.gold,
        }
    }

    fn assets(&self) -> Option<Assets> {
        let stored = Possessions {
            items: self.items.iter().map(ItemState::item).collect(),
            gold: i64::try_from(self.gold).ok()?,
        };
        Assets::restore(stored).ok()
    }
}

/// Something that waits for its turn, or is being written.
#[derive(Debug, Serialize, Deserialize)]
enum Asked {
    Item { req: u32, op: ItemRequest },
    PickUp { entity: EntityId, drop_id: Uuid },
    Shop { req: u32, op: ShopRequest },
    Gold { op: Uuid, amount: u32, failures: u8 },
    Story(#[serde(with = "wire::order")] Arc<Order>),
}

impl Asked {
    fn of(kind: &Kind) -> Option<Self> {
        Some(match kind {
            Kind::Item { req, op } => Asked::Item {
                req: *req,
                op: op.clone(),
            },
            Kind::PickUp { drop } => Asked::PickUp {
                entity: drop.entity,
                drop_id: drop.drop_id,
            },
            Kind::Shop { req, op } => Asked::Shop {
                req: *req,
                op: op.clone(),
            },
            Kind::Gold {
                op,
                amount,
                failures,
            } => Asked::Gold {
                op: *op,
                amount: *amount,
                failures: *failures,
            },
            // Of a trade that is over.
            Kind::Offer { .. } | Kind::Confirm { .. } => return None,
            Kind::Story { order } => Asked::Story(order.clone()),
            // Never waits.
            Kind::Trade => return None,
        })
    }

    fn kind(self, map: usize) -> Kind {
        match self {
            Asked::Item { req, op } => Kind::Item { req, op },
            Asked::PickUp { entity, drop_id } => Kind::PickUp {
                drop: PickedDrop {
                    map,
                    entity,
                    drop_id,
                },
            },
            Asked::Shop { req, op } => Kind::Shop { req, op },
            Asked::Gold {
                op,
                amount,
                failures,
            } => Kind::Gold {
                op,
                amount,
                failures,
            },
            Asked::Story(order) => Kind::Story { order },
        }
    }
}

/// A drop, whole: whoever has this has the only one.
#[derive(Debug, Serialize, Deserialize)]
pub(in crate::sim) struct DropState {
    pub id: EntityId,
    pub hop: u32,
    drop_id: Uuid,
    template: ItemId,
    owner: Uuid,
    position: Vec3,
    expires: u32,
    reserved: bool,
}

impl DropState {
    /// After one more hop.
    pub fn of(id: EntityId, drop: Drop) -> Self {
        Self {
            id,
            hop: drop.hop.saturating_add(1),
            drop_id: drop.drop_id,
            template: drop.template,
            owner: drop.owner,
            position: drop.position,
            expires: drop.expires,
            reserved: drop.reserved,
        }
    }

    pub fn into_drop(self) -> Drop {
        Drop {
            drop_id: self.drop_id,
            template: self.template,
            owner: self.owner,
            position: self.position,
            expires: self.expires,
            reserved: self.reserved,
            hop: self.hop,
        }
    }

    /// The copy that stays, until so many ticks later its new owner has shown it.
    pub fn ghost(&self, area: u8, confirm_by: u32) -> Ghost {
        Ghost {
            area,
            hop: self.hop,
            position: self.position,
            yaw: 0.0,
            shape: Shape::Loot {
                item: self.template,
                owner: self.owner,
            },
            vital: Vital::Still,
            confirm_by: Some(confirm_by),
        }
    }
}

/// See the module.
#[derive(Debug, Serialize, Deserialize)]
pub(in crate::sim) struct Traveller {
    pub character: Uuid,
    pub entity: EntityId,
    hop: u32,
    /// The receiver owns it in the database at this epoch.
    pub epoch: i64,
    /// Identifies its last save.
    pub last_save: Option<i64>,
    /// Milliseconds until the next. Whoever crosses borders all the time is saved as well.
    pub save_in: u32,
    pub session: Option<String>,
    /// Milliseconds until it leaves, while its client is gone.
    pub leaves_in: Option<u32>,
    /// The last tick of each area whose events the client was told.
    heard: Vec<u32>,
    name: String,
    position: Vec3,
    yaw: f32,
    hp: u32,
    mana: u32,
    xp: u64,
    assets: AssetsState,
    waiting: Vec<(Asked, bool)>,
    /// Drops of other cores that it has asked for. The next core asks again: what comes here
    /// now is of no use to it.
    pub wishes: Vec<EntityId>,
    /// What waiting requests want to pick up.
    drops: Vec<DropState>,
    stories: StoryState,
    input: InputQueue,
    fighter: Fighter,
    blasts: Vec<BlastState>,
    logout: Option<u32>,
    places: Vec<(StoryId, NodeId, story::Place)>,
    areas: Vec<AreaId>,
    use_ready: u32,
    offers: Vec<Offer>,
    hints: Hints,
    portal_ready: u32,
    stats_changed: bool,
    view: Vec<EntityId>,
}

/// What the core knows about the character beside the map.
pub(super) struct Papers {
    pub epoch: i64,
    pub last_save: Option<i64>,
    pub save_in: u32,
    pub leaves_in: Option<u32>,
}

/// What a player who arrived has been told where it came from.
#[derive(Debug)]
pub(in crate::sim) struct Heard {
    ticks: Vec<u32>,
    /// It was not told anything here yet.
    pub is_new: bool,
    until: u32,
}

impl Heard {
    pub fn knows(&self, (area, tick): (u8, u32)) -> bool {
        let last = self.ticks.get(usize::from(area));
        last.is_some_and(|last| tick <= *last)
    }

    pub fn is_over(&self, tick: u32) -> bool {
        tick >= self.until
    }
}

/// The players that monsters are after, ours or copies. Only looked up if somebody asks.
#[derive(Default)]
struct Pursued(Option<HashSet<EntityId>>);

impl Pursued {
    fn has(&mut self, map: &MapState, player: EntityId) -> bool {
        let all = self.0.get_or_insert_with(|| {
            let own = map.monsters.values().filter_map(|m| m.prey());
            let copies = map.ghosts.values().filter_map(|g| match g.vital {
                Vital::Monster { prey, .. } => prey,
                _ => None,
            });
            own.chain(copies).collect()
        });
        all.contains(&player)
    }
}

impl MapState {
    /// Who has to be handed to another core, and which. Nobody in the overlap zone, and nobody
    /// who fights a little beyond it.
    pub(super) fn strays(&self) -> Vec<(EntityId, Uuid, u8)> {
        let Some(area) = &self.area else {
            return Vec::new();
        };
        let mut pursued = Pursued::default();
        let strays = self.players.iter().filter_map(|(id, player)| {
            let at = player.character.position;
            let to = area.strayed_to(at)?;
            // Without a client nobody walks. Others have to be known to their gateway here
            // before it is sent on.
            let ready = !player.frozen
                && player.session.as_ref().is_some_and(Session::is_linked)
                && self.tick >= player.stays_until
                && area.is_alive(to);
            if !ready {
                return None;
            }
            let fought = player.fighter.fought_at;
            let stays = !area.is_too_far(at)
                && (self.tick < player.settles_until
                    || fought.is_some_and(|at| self.tick.saturating_sub(at) < FIGHT_TICKS)
                    || pursued.has(self, *id));
            (!stays).then_some((*id, player.character.id, to))
        });
        strays.collect()
    }

    /// Takes a player off this core. A copy of it stays. Returns it and its session.
    pub(super) fn send_off(
        &mut self,
        id: EntityId,
        to: u8,
        papers: Papers,
    ) -> Option<(Traveller, Option<Session>)> {
        // What cannot travel.
        let closed = [TradeClosed::PartnerLeft, TradeClosed::Cancelled];
        self.leave_deal(id, closed[0], Some(closed[1]));
        self.end_talk(id, None);
        self.lose_followers(id);

        let vital = self.vital_of(self.player(id)?);
        let area = self.area.as_mut()?;
        let wishes = area.wanted.extract_if(|_, w| w.player == id);
        let wishes = wishes.map(|(drop, _)| drop).collect();
        let heard = (0u8..).zip(&area.neighbours).map(|(index, other)| {
            if index == area.index {
                self.tick
            } else {
                other.tick
            }
        });
        let heard = heard.collect();
        let player = self.players.remove(&id)?;
        // The copy gets an entry of its own.
        self.grid.remove(id, player.character.position);
        let character = player.character;
        let hop = player.hop.saturating_add(1);
        let waiting = character.belongings.waiting.iter();
        let waiting: Vec<(Asked, bool)> = waiting
            .filter_map(|r| Some((Asked::of(&r.kind)?, r.answer)))
            .collect();
        let wanted = waiting.iter().filter_map(|(asked, _)| match asked {
            Asked::PickUp { entity, .. } => Some(*entity),
            _ => None,
        });
        let drops = wanted.filter_map(|drop| self.send_drop_off(drop, to));
        let drops = drops.collect();
        let blasts = self.take_blasts(id);
        let traveller = Traveller {
            character: character.id,
            entity: id,
            hop,
            epoch: papers.epoch,
            last_save: papers.last_save,
            save_in: papers.save_in,
            session: player.session.as_ref().map(|s| s.id.to_string()),
            leaves_in: papers.leaves_in,
            heard,
            xp: character.xp(),
            name: character.name,
            position: character.position,
            yaw: character.yaw,
            hp: character.hp,
            mana: character.mana,
            assets: AssetsState::of(&character.belongings.assets),
            waiting,
            wishes,
            drops,
            stories: character.stories,
            input: player.input,
            fighter: player.fighter,
            blasts,
            logout: player.logout,
            places: player.places,
            areas: player.areas,
            use_ready: player.use_ready,
            offers: player.offers,
            hints: player.hints,
            portal_ready: player.portal_ready,
            stats_changed: player.stats_changed,
            view: player.view,
        };
        let ghost = Ghost {
            area: to,
            hop,
            position: traveller.position,
            yaw: traveller.yaw,
            shape: Shape::Player {
                character: traveller.character,
                name: traveller.name.clone(),
            },
            vital,
            // Should it never arrive.
            confirm_by: Some(self.tick.saturating_add(PATIENCE)),
        };
        self.put_ghost(id, ghost);
        if let Some(area) = &mut self.area {
            area.passed.insert(id, (to, hop));
        }
        Some((traveller, player.session))
    }

    /// The other half of [`send_off`](Self::send_off). `map`: the place of this map in the
    /// core. False if it makes no sense.
    pub(super) fn take_in(
        &mut self,
        traveller: Traveller,
        session: Option<Session>,
        map: usize,
    ) -> bool {
        let finite = traveller.position.is_finite() && traveller.yaw.is_finite();
        let assets = traveller.assets.assets();
        let Some(assets) = assets.filter(|_| finite && !self.owns(traveller.entity)) else {
            return false;
        };
        let waiting = traveller.waiting.into_iter();
        let waiting = waiting.map(|(asked, answer)| Request {
            kind: asked.kind(map),
            answer,
        });
        let belongings = Belongings {
            assets,
            running: None,
            waiting: waiting.collect(),
        };
        let mut character = Character::new(
            traveller.character,
            traveller.name,
            traveller.xp,
            belongings,
            &self.data,
        );
        character.position = traveller.position;
        character.yaw = traveller.yaw;
        character.hp = traveller.hp;
        character.mana = traveller.mana;
        character.stories = traveller.stories;
        for drop in traveller.drops {
            self.receive_drop(drop);
        }
        self.add_blasts(traveller.entity, traveller.blasts);
        let mut input = traveller.input;
        input.await_missing();
        let id = traveller.entity;
        let (position, yaw) = (character.position, character.yaw);
        let player = Player {
            character,
            session,
            input,
            fighter: traveller.fighter,
            deal: None,
            frozen: false,
            logout: traveller.logout,
            talk: None,
            places: traveller.places,
            areas: traveller.areas,
            use_ready: traveller.use_ready,
            offers: traveller.offers,
            hints: traveller.hints,
            portal_ready: traveller.portal_ready,
            stats_changed: traveller.stats_changed,
            // The gateway repeats that wish.
            owners: None,
            view: traveller.view,
            hop: traveller.hop,
            crossing: false,
            stays_until: self.tick,
            settles_until: self.tick + KEEP_AFTER_HANDOVER_SECS * TICK_HZ,
            heard: Some(Heard {
                ticks: traveller.heard,
                is_new: true,
                until: self.tick.saturating_add(REMEMBER),
            }),
        };
        let moved_tick = self.tick;
        let entry = GridEntry {
            id,
            is_player: true,
            position,
            yaw,
            moved_tick,
        };
        // Its copy, if there was one.
        match self.ghosts.remove(&id) {
            Some(ghost) => self.grid.update(ghost.position, entry),
            None => self.grid.insert(entry),
        }
        self.players.insert(id, player);
        true
    }
}
